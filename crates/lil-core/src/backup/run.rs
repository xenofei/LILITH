//! A whole backup run of one workspace to one drive destination (OPS-061, OPS-063, OPS-071 to
//! OPS-076, OPS-080, OPS-081; Appendix L "What a backup holds", "The stage folder and the two
//! phases", "Retention and the monthly check", "restic's exit codes").
//!
//! [`backup`] takes the core's [`BackupLock`](super::BackupLock) (held: `backup.busy` at once,
//! nothing recorded), then, in this order:
//! 1. **Checks, before restic runs at all.** The drive by identity (`drive::find`:
//!    `backup.destination_missing`), the repository folder and the workspace for a synced
//!    folder (`backup.synced_folder`), the drive's physical disk against the workspace's
//!    (`backup.same_disk`), and the destination's password entry on this PC
//!    (`backup.wrong_password`, so a missing entry never reaches restic as a `backup.tool`).
//! 2. **The stage** (`stage::make`), only when this core holds the workspace's database
//!    read-write (so it holds `core.lock`, and every writer of the workspace is behind this
//!    core's write gate); otherwise `state.unavailable`, nothing recorded.
//! 3. **The first pass**: `restic backup` of the workspace folder, the settings folder, the stage
//!    and the live items' folders the stage map lists, with `--host <machine id>`, the tags
//!    `manual` (the run's tag) and `ws-<workspace id>`, [`exclude::list`]'s patterns as
//!    `--iexclude`, and the staged originals in an `--iexclude-file` written into the stage.
//! 4. **The second pass**: the same with `--parent <first>`; its snapshot is the one kept, the
//!    run's `backup_id`.
//! 5. **`restic forget <first>`**, only once the second is saved (OPS-074). When the second pass
//!    fails, the first pass's backup is the run's: it is kept and recorded (`last_ok`, its
//!    outcome), with `failed_step` `second pass` and the second pass's code and message (a
//!    `warning`).
//! 6. **The record**: `last_run` and `last_ok` in the suite database, and when its backup was
//!    saved, the workspace's newest backup to the destination (the status line's); the README
//!    beside the repository, when none is there ([`readme`]); then
//!    [`retention::run`](super::retention::run): the check when it is due, and the removal of
//!    old backups, which a check that failed or was cancelled stops. A failed step is recorded
//!    as `failed_step` with its code and message, the backup kept. Only the first step that
//!    failed is recorded: a failed check, retention or prune after a failed second pass leaves
//!    `second pass`. Then the repository folder's size.
//!
//! A run is `partial` when the pass whose backup it keeps ended with restic's exit code 3
//! (OPS-076), whatever it said about the files: `partial_count` is the files it named (each once),
//! and at least 1.
//!
//! Every restic call follows OPS-081 (exit code 11: `unlock`, then one retry). The stage is
//! removed when the run ends, whatever the end.
//!
//! **Cancelling.** The run's own task does the work and holds the lock until it ends: dropping
//! the future [`backup`] returns doesn't stop it, so a stage still being copied never meets the
//! next run. Cancelling [`RunCtx::cancel`] stops the restic that runs at its next output line
//! (restic's `--json` progress comes several times a second during a backup). A cancel before
//! the first pass is saved ends the run with [`Cancelled`]: nothing is recorded. A cancel during
//! the second pass keeps the first pass's backup, recorded like a failed second pass (code
//! `null`, Appendix L gives a cancel none; its message says it was cancelled), and retention
//! doesn't run. Once the second pass is saved, a cancel only skips the rest of retention; the
//! backup is kept and recorded.
//!
//! Secrets: the password reaches restic only through its password command (`lil backup
//! password-command`, answered by `backup/password` while the run's operation is open). No
//! path is ever in a log line here: only the destination id, codes and counts.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use lil_platform::fs::SyncProvider;
use lil_platform::volume::Volume;
use lil_platform::{Clock, Env};
use lil_protocol::ErrorBody;
use lil_protocol::codes::{self, CodeSpec};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::drive::{self, Found, Location, Missing, Protected};
use super::exclude;
use super::readme;
use super::records::{self, ITEMS_LISTED, LastRun, Record, RunOutcome, Step};
use super::restic::{self, End, Failure, Message, Outcome, RepoAddr, Restic};
use super::retention::{self, Retained, RetentionCtx, RetentionPhase};
use super::secret::{SecretEnv, entry};
use super::stage::{self, StageCtx, Staged, Tokens};
use super::{BackupGuard, Shared};
use crate::events::{Op, PlacedSink};
use crate::state::{StateDb, StateRegistry, WorkspaceRef};

/// The tag of the backups you start (OPS-078); the only one a run takes for now (`scheduled`
/// and `models` are reserved).
pub const TAG_MANUAL: &str = "manual";

/// The file in the stage that lists the staged originals for `--iexclude-file`.
pub const EXCLUDES_FILE: &str = "backup-excludes.txt";

/// A run's phase, as `backup.status` and the job's progress name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Staging,
    Backup,
    SecondPass,
    Retention,
    Check,
}

impl Phase {
    pub fn as_str(self) -> &'static str {
        match self {
            Phase::Staging => "staging",
            Phase::Backup => "backup",
            Phase::SecondPass => "second pass",
            Phase::Retention => "retention",
            Phase::Check => "check",
        }
    }
}

/// Hears each phase as it starts (percent `None`) and restic's progress in it (a whole percent).
pub type OnProgress = Arc<dyn Fn(Phase, Option<u8>) + Send + Sync>;

/// The program that syncs a folder, if one does.
pub type SyncedBy = dyn Fn(&Path) -> Option<SyncProvider> + Send + Sync;
/// Where a folder lies and its physical disks.
pub type WhereIs = dyn Fn(&Path) -> (Location, Vec<u32>) + Send + Sync;
/// The bytes free on the volume that holds a folder (or would hold it).
pub type FreeBytes = dyn Fn(&Path) -> std::io::Result<u64> + Send + Sync;

/// The facts of this PC a run checks before restic runs: production's are
/// [`Facts::system`]; a test gives its own (OPS-090).
#[derive(Clone)]
pub struct Facts {
    /// The mounted volumes (`lil_platform::volume::volumes`).
    pub volumes: Arc<dyn Fn() -> Vec<Volume> + Send + Sync>,
    /// The program that syncs a folder, if one does (`lil_platform::fs::synced_by`).
    pub synced_by: Arc<SyncedBy>,
    /// Where a folder lies and its physical disks (`volume_info`'s `remote`, `disks_of`).
    pub protected: Arc<WhereIs>,
    /// The bytes free where a restore would write (`lil_platform::volume::free_bytes`).
    pub free_bytes: Arc<FreeBytes>,
}

impl Facts {
    /// This PC's.
    pub fn system() -> Facts {
        Facts {
            volumes: Arc::new(lil_platform::volume::volumes),
            synced_by: Arc::new(lil_platform::fs::synced_by),
            protected: Arc::new(|path| {
                let remote = lil_platform::fs::volume_info(path).is_ok_and(|i| i.remote);
                let location = if remote {
                    Location::Remote
                } else {
                    Location::Local
                };
                (location, lil_platform::volume::disks_of(path))
            }),
            free_bytes: Arc::new(lil_platform::volume::free_bytes),
        }
    }
}

impl std::fmt::Debug for Facts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Facts")
    }
}

/// How the core's backup operations reach restic and this PC: [`Setup::for_env`]'s, or an
/// in-process test's own volumes, stand-in restic and its variables (OPS-090).
#[derive(Debug, Clone)]
pub struct Setup {
    pub facts: Facts,
    /// restic (`Env::tool_path("restic")`).
    pub restic_exe: PathBuf,
    /// What `restic_exe` must be before it is run: the compiled pin, or on a test channel
    /// `LIL_TEST_RESTIC_PIN`'s hash ([`super::pin`]).
    pub restic_pin: super::pin::Pin,
    /// The `lil.exe` restic runs as its password command.
    pub lil_exe: PathBuf,
    /// Variables for restic's environment only.
    pub restic_env: SecretEnv,
    /// How long the stage waits for running writes.
    pub drain_within: Duration,
    /// The longest one restic call may run.
    pub restic_within: Duration,
    /// How long an add that made the password waits, once its answer is in the pipe, for the
    /// app that asked to say its recovery sheet is on screen (`backup/sheet_shown`):
    /// [`SHEET_ACK_WITHIN`]; tests shorten it.
    pub sheet_ack_within: Duration,
    /// How often the core decides again on a new drive a stopped core left marked whose
    /// backups couldn't be read, whose undo failed or whose add's key couldn't be released
    /// ([`LEFT_RETRY`]; on a test channel `LIL_TEST_LEFT_RETRY_MS`).
    pub left_retry: Duration,
    /// How often it looks whether such a drive that wasn't connected is now ([`AWAY_POLL`], or
    /// `left_retry` when that is shorter).
    pub away_poll: Duration,
    /// A test's hook, run in each stage's pause; `None` outside the tests.
    #[doc(hidden)]
    pub while_paused: Option<PauseHook>,
}

/// A test's hook run while a stage's pause holds the state databases parked
/// ([`stage::WhilePaused`]), for every run, given the run's [`OnProgress`].
#[doc(hidden)]
#[derive(Clone)]
pub struct PauseHook(pub Arc<dyn Fn(OnProgress) -> stage::PausedFuture + Send + Sync>);

impl std::fmt::Debug for PauseHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PauseHook")
    }
}

impl Setup {
    /// `env`'s restic and `lil_exe`, with this PC's facts; a test channel sees no volume at
    /// all, so no test core reaches a real drive (OPS-090) unless its test gives it volumes.
    pub fn for_env(env: &Env, lil_exe: PathBuf) -> Setup {
        let facts = match env.channel() {
            lil_platform::Channel::Test(_) => Facts {
                volumes: Arc::new(Vec::new),
                synced_by: Arc::new(|_: &Path| None),
                protected: Arc::new(|_: &Path| (Location::Local, Vec::new())),
                // Reading the free space where a test restores writes nothing anywhere.
                free_bytes: Arc::new(lil_platform::volume::free_bytes),
            },
            _ => Facts::system(),
        };
        Setup {
            facts,
            restic_exe: env.tool_path("restic").unwrap_or_default(),
            restic_pin: super::pin::Pin::compiled(),
            lil_exe,
            restic_env: SecretEnv::none(),
            drain_within: crate::write_gate::DRAIN_WITHIN,
            restic_within: restic::RUN_LIMIT,
            sheet_ack_within: SHEET_ACK_WITHIN,
            left_retry: LEFT_RETRY,
            away_poll: AWAY_POLL,
            while_paused: None,
        }
    }
}

/// How often a left drive whose backups couldn't be read, whose undo failed or whose add's
/// key couldn't be released is decided again: every minute (Appendix L "The recovery sheet").
pub const LEFT_RETRY: Duration = Duration::from_secs(60);

/// How often the core looks whether a left drive that wasn't connected is now: every 10 s.
pub const AWAY_POLL: Duration = Duration::from_secs(10);

/// How long an add that made the password waits for its recovery sheet's acknowledgement
/// (`backup/sheet_shown`) once its answer is in the pipe: 2 minutes (Appendix L "The recovery
/// sheet").
pub const SHEET_ACK_WITHIN: Duration = Duration::from_secs(120);

/// What a run needs.
#[derive(Clone)]
pub struct RunCtx {
    pub env: Env,
    /// The core's lock, operations and secret store.
    pub shared: Shared,
    /// The core's state databases: the suite one, and the workspace's read-write one.
    pub states: Arc<StateRegistry>,
    /// The workspace backed up: the session's.
    pub workspace: WorkspaceRef,
    /// restic (`Env::tool_path("restic")`).
    pub restic_exe: PathBuf,
    /// [`Setup::restic_pin`].
    pub restic_pin: super::pin::Pin,
    /// The `lil.exe` restic runs as its password command.
    pub lil_exe: PathBuf,
    pub clock: Arc<dyn Clock>,
    pub facts: Facts,
    /// Variables for restic's environment only (tests: the stand-in's script, the test
    /// channel's variables for the password command).
    pub restic_env: SecretEnv,
    pub on_progress: OnProgress,
    pub cancel: CancellationToken,
    /// How long the stage waits for running writes (`write_gate::DRAIN_WITHIN`).
    pub drain_within: Duration,
    /// The longest one restic call may run (`restic::RUN_LIMIT`).
    pub restic_within: Duration,
    /// Hears what goes wrong beside the run's own result (QA-106).
    pub diagnostics: PlacedSink,
    /// [`Setup::while_paused`].
    #[doc(hidden)]
    pub while_paused: Option<PauseHook>,
}

impl std::fmt::Debug for RunCtx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunCtx")
            .field("workspace", &self.workspace.id)
            .finish_non_exhaustive()
    }
}

/// How a run to one destination ended (`backup.run`'s result row, with the files for the
/// Backups panel).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunResult {
    pub destination: String,
    pub outcome: RunOutcome,
    /// The run's failure; else its failed step's; else `backup.partial` for a partial run.
    pub code: Option<String>,
    pub message: Option<String>,
    /// restic's own text for a `backup.tool` failure ([`Failure::details`]), when it gave any.
    pub detail: Option<String>,
    pub failed_step: Option<Step>,
    /// The kept snapshot (the second pass's).
    pub backup_id: Option<String>,
    /// What both passes added to the repository.
    pub bytes_added: Option<u64>,
    /// The files restic couldn't read, as token paths (`<workspace>/a/b.png`), all of them.
    pub files_unread: Vec<PathBuf>,
    pub partial_count: u64,
    pub ms: u64,
}

/// The run was cancelled before its backup was saved: nothing was recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cancelled;

/// `backup.destination_missing`'s message for the drive `label`, whose backups are `missing` so.
pub fn missing_message(label: &str, missing: Missing) -> String {
    match missing {
        Missing::Away | Missing::Copied => {
            format!("The backup drive {label} isn't connected. Connect it, then back up again.")
        }
        Missing::NoBackups => {
            format!("The backup drive {label} is connected, but LILITH's backups aren't on it.")
        }
        Missing::Unopened => format!(
            "The backup drive {label} is connected, but LILITH can't open its backups: a file they \
             need is missing."
        ),
    }
}

/// [`missing_message`] of a run that wrote nothing to a drive with [`Missing::NoBackups`].
pub fn backups_missing_message(label: &str) -> String {
    format!(
        "The backup drive {label} is connected, but LILITH's backups aren't on it. Nothing was \
         written to it."
    )
}

/// `backup.wrong_password`'s message.
pub fn wrong_password_message(label: &str) -> String {
    format!(
        "The backup password on this PC doesn't open the backups on {label}. Reconnect them \
         with your recovery sheet: lil backup reconnect."
    )
}

/// What follows a `backup.tool` failure's line when restic said why: its text is then the
/// error's `detail`, shown collapsed under the line (Appendix L "restic's exit codes").
pub const DETAILS_BELOW: &str = " Details below.";

/// The plain line of a restic call that ended `end`, for the backup drive `label` (Appendix L
/// "restic's exit codes"). restic's own text is never in it.
pub fn end_line(end: End, label: &str) -> String {
    match end {
        End::Fatal => format!("The backup tool couldn't finish its work on {label}."),
        End::Interrupted => {
            format!("The backup tool was stopped before it finished its work on {label}.")
        }
        End::Locked => format!(
            "The backups on {label} are locked: another backup tool may be using them. Close it, \
             then try again."
        ),
        End::TimedOut => "The backup tool ran past its time limit, so LILITH stopped it.".into(),
        End::DiskFull => format!(
            "A disk ran out of space, {label} or this PC's. Free some space, then try again."
        ),
        End::Denied => format!(
            "Windows denied the backup tool access to a file, or {label} is write-protected."
        ),
        End::Damaged => format!("Some backup data on {label} is damaged."),
        End::CantOpen => format!("The backups on {label} couldn't be opened."),
        End::Exe(words) => format!("The backup tool failed: {words}."),
        End::NotStarted => "LILITH couldn't start the backup tool.".into(),
        End::Unexpected => "The backup tool's work stopped unexpectedly. Try again.".into(),
        End::Other => "The backup tool stopped with an error.".into(),
    }
}

/// `backup.tool`'s message for `failure` on the drive `label`: its line, then
/// [`DETAILS_BELOW`] when it has details.
pub fn tool_message(failure: &Failure, label: &str) -> String {
    let line = end_line(failure.end, label);
    if failure.details.is_empty() {
        line
    } else {
        line + DETAILS_BELOW
    }
}

/// `failure`'s details, when it has any: the error's `detail` ([`tool_error`]).
pub fn tool_detail(failure: &Failure) -> Option<String> {
    (!failure.details.is_empty()).then(|| failure.details.clone())
}

/// `backup.tool`'s error for `failure` on the drive `label`: its message ([`tool_message`]),
/// and restic's text as its `detail`, untrusted (ARCH-060).
pub fn tool_error(failure: &Failure, label: &str, trace_id: &str) -> ErrorBody {
    with_detail(
        ErrorBody::new(&codes::BACKUP_TOOL, tool_message(failure, label), trace_id),
        tool_detail(failure),
    )
}

/// `error` with `detail` (restic's text) as its untrusted `detail` (ARCH-060), when there is
/// one.
pub fn with_detail(mut error: ErrorBody, detail: Option<String>) -> ErrorBody {
    error.detail = detail.map(|text| lil_protocol::Detail {
        text,
        untrusted: true,
    });
    error
}

/// `message` without [`DETAILS_BELOW`]: the plain line a warning line or `lil doctor` embeds,
/// where nothing is below it.
pub fn plain(message: &str) -> &str {
    message.strip_suffix(DETAILS_BELOW).unwrap_or(message)
}

/// The kinds of plan 6c's jobs, whose error may carry restic's own text as its `detail`.
pub const DETAIL_KINDS: [&str; 3] = ["backup.run", "backup.restore", "integrity.run"];

/// A 6c job's error as a caller that may not see paths gets it (only `ui:*` and `cli` may,
/// Appendix L "Paths"): its plain line, never restic's text, so no `detail` and no " Details
/// below." pointing at one. Any other kind's error is left as it is. Whether it changed.
pub fn path_blind_error(kind: &str, error: &mut ErrorBody) -> bool {
    if !DETAIL_KINDS.contains(&kind) {
        return false;
    }
    let message = plain(&error.message).to_string();
    let changed = error.detail.is_some() || message != error.message;
    error.detail = None;
    error.message = message;
    changed
}

/// [`path_blind_error`] on a job as JSON (a `JobSummary`). Whether it changed.
pub fn path_blind_job_value(job: &mut serde_json::Value) -> bool {
    let Some(kind) = job.get("kind").and_then(|k| k.as_str()).map(str::to_string) else {
        return false;
    };
    let Some(error) = job.get_mut("error").filter(|e| e.is_object()) else {
        return false;
    };
    let Ok(mut body) = serde_json::from_value::<ErrorBody>(error.clone()) else {
        return false;
    };
    if !path_blind_error(&kind, &mut body) {
        return false;
    }
    *error = serde_json::to_value(body).expect("an error body serialises");
    true
}

/// A `lil/event` line of the `jobs` or a `job:<id>` topic as a caller that may not see paths
/// gets it: its job's error through [`path_blind_error`], whether the job is the event's
/// `data.job` (a `job` or `status` event) or its `data` itself (a `job:<id>` snapshot, a bare
/// `JobSummary`); `None` when it needs no change.
pub fn path_blind_event(topic: &str, line: &str) -> Option<String> {
    if (topic != "jobs" && !topic.starts_with("job:")) || !line.contains("\"error\"") {
        return None;
    }
    let mut event: serde_json::Value = serde_json::from_str(line.trim_end()).ok()?;
    let data = event.get_mut("params")?.get_mut("data")?;
    let job = if data.get("job").is_some_and(serde_json::Value::is_object) {
        data.get_mut("job")?
    } else if data.get("job_id").is_some() {
        data
    } else {
        return None;
    };
    if !path_blind_job_value(job) {
        return None;
    }
    let mut out = event.to_string();
    out.push_str(&line[line.trim_end().len()..]);
    Some(out)
}

/// `backup.tool`'s message for a backup restic ended well but named no backup for.
pub fn no_backup_saved(label: &str) -> String {
    format!("The backup tool ended without saving a backup on {label}.")
}

/// `backup.partial`'s message.
pub fn partial_message(count: u64) -> String {
    let files = if count == 1 {
        "1 file".to_string()
    } else {
        format!("{count} files")
    };
    format!("Partial backup: {files} could not be read")
}

/// `backup.busy`'s message when a run holds the lock.
pub const BUSY_MESSAGE: &str = "A backup is already running. Wait for it to finish.";
/// `backup.busy`'s message when a restore holds the lock: for a run, a restore or any other
/// call that waits for it (Appendix L).
pub const RESTORE_BUSY_MESSAGE: &str = "A restore is running. Wait for it to finish.";
/// `backup.busy`'s message for a restore while a run is out (Appendix L).
pub const RUN_BUSY_FOR_RESTORE_MESSAGE: &str =
    "A backup is running. Wait for it to finish, then restore.";
/// `backup.busy`'s message when a reconnect (`lil backup reconnect`) holds the lock: for a
/// run, a restore or another reconnect (Appendix L).
pub const RECONNECT_BUSY_MESSAGE: &str =
    "LILITH is reconnecting a backup drive. Wait for it to finish.";

/// Backs up the session's workspace to `destination` with the tag `tag` (module docs).
///
/// # Errors
/// [`Cancelled`] when [`RunCtx::cancel`] stopped it before its backup was saved.
pub async fn backup(ctx: RunCtx, destination: &str, tag: &str) -> Result<RunResult, Cancelled> {
    let Some(guard) = ctx.shared.lock.try_take() else {
        tracing::info!(
            destination,
            "a backup run was refused: another run or a restore is out"
        );
        return Ok(refused(
            destination,
            &codes::BACKUP_BUSY,
            ctx.shared.lock.busy_message(),
        ));
    };
    backup_holding(ctx, guard, destination, tag).await
}

/// [`backup`] for a caller that took the lock already (a run to every destination holds it
/// across them). The run's own task holds `guard` until the run ends (module docs).
///
/// # Errors
/// As [`backup`].
pub async fn backup_holding(
    ctx: RunCtx,
    guard: BackupGuard,
    destination: &str,
    tag: &str,
) -> Result<RunResult, Cancelled> {
    let destination = destination.to_string();
    let asked = destination.clone();
    let tag = tag.to_string();
    let task = tokio::spawn(async move {
        let _held = guard;
        let started = ctx.clock.monotonic();
        let result = run(&ctx, &destination, &tag).await;
        // The stage goes whatever the end; the folder isn't there after an early refusal.
        let env = ctx.env.clone();
        if let Err(e) = tokio::task::spawn_blocking(move || stage::remove(&env))
            .await
            .unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())))
        {
            tracing::warn!(error = %e.kind(), "the backup stage couldn't be removed");
            ctx.diagnostics.report(
                &codes::CORE_UPKEEP_FAILED,
                Op::of("backup.remove_stage"),
                "The temporary copies a backup makes couldn't be removed; the next backup removes them.",
                json!({"error": e.kind().to_string()}),
            );
        } else {
            ctx.diagnostics
                .passed(&codes::CORE_UPKEEP_FAILED, Op::of("backup.remove_stage"));
        }
        let ms = u64::try_from(ctx.clock.monotonic().saturating_sub(started).as_millis())
            .unwrap_or(u64::MAX);
        result.map(|mut r| {
            r.ms = ms;
            tracing::info!(
                destination = %r.destination,
                outcome = ?r.outcome,
                code = r.code.as_deref().unwrap_or("-"),
                failed_step = ?r.failed_step,
                partial_count = r.partial_count,
                ms,
                "a backup run ended"
            );
            r
        })
    });
    match task.await {
        Ok(result) => result,
        Err(e) => {
            // The run's task panicked: the lock went with it.
            tracing::error!(panicked = e.is_panic(), "a backup run stopped unexpectedly");
            Ok(RunResult {
                ms: 0,
                ..refused(&asked, &codes::BACKUP_TOOL, &end_line(End::Unexpected, ""))
            })
        }
    }
}

/// A result for a run that ended before its backup, with `spec`'s code.
fn refused(destination: &str, spec: &CodeSpec, message: &str) -> RunResult {
    RunResult {
        destination: destination.to_string(),
        outcome: RunOutcome::Failed,
        code: Some(spec.code.to_string()),
        message: Some(message.to_string()),
        detail: None,
        failed_step: None,
        backup_id: None,
        bytes_added: None,
        files_unread: Vec::new(),
        partial_count: 0,
        ms: 0,
    }
}

fn unix_now(clock: &dyn Clock) -> i64 {
    clock
        .utc_now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// The run, under the lock.
async fn run(ctx: &RunCtx, destination: &str, tag: &str) -> Result<RunResult, Cancelled> {
    if tag != TAG_MANUAL {
        return Ok(refused(
            destination,
            &codes::PARAMS_INVALID,
            "Only a manual backup can be started this way.",
        ));
    }
    let record = match records::find(&ctx.env, destination) {
        Ok(Some(record)) => record,
        Ok(None) => {
            return Ok(refused(
                destination,
                &codes::PARAMS_INVALID,
                records::NO_SUCH_DRIVE,
            ));
        }
        Err(e) => {
            tracing::warn!(destination, code = %e.code(), "the backup destinations can't be read");
            return Ok(refused(
                destination,
                &codes::STORE_IO,
                "The backup destinations in suite.toml can't be read.",
            ));
        }
    };
    let suite_db = ctx.states.suite_db();
    let Some(workspace_db) = ctx.states.workspace_db(&ctx.workspace.id) else {
        tracing::warn!(
            destination,
            "a backup run was refused: this core doesn't hold the workspace read-write"
        );
        return Ok(refused(
            destination,
            &codes::STATE_UNAVAILABLE,
            "This core doesn't hold the workspace open for writing, so its writes can't be \
             paused for a backup. Open the workspace in LILITH, then back up again.",
        ));
    };
    let ended = attempt(ctx, &record, &suite_db, workspace_db, tag).await?;
    let now = unix_now(ctx.clock.as_ref());
    let result = match ended {
        Attempt::Failed {
            spec,
            message,
            detail,
            missing,
        } => {
            // Nothing was written: no backup was saved.
            let message = match missing {
                Some(Missing::NoBackups) => backups_missing_message(&record.label),
                _ => message,
            };
            let result = RunResult {
                detail,
                ..refused(destination, spec, &message)
            };
            record_run(ctx, &record, &suite_db, &result, now, None, missing).await;
            result
        }
        Attempt::Saved(saved) => finish(ctx, &record, &suite_db, saved, now).await,
    };
    Ok(result)
}

/// A backup that was saved: the kept snapshot and what restic said.
struct Saved {
    repo: PathBuf,
    backup_id: String,
    bytes_added: u64,
    /// The kept pass ended with exit code 3.
    partial: bool,
    files_unread: Vec<PathBuf>,
    /// The second pass didn't save its backup, so the first's is kept: how it ended.
    second_pass: Option<SecondPassEnd>,
}

/// Why the second pass saved no backup.
enum SecondPassEnd {
    Failed {
        spec: &'static CodeSpec,
        message: String,
        detail: Option<String>,
        missing: Option<Missing>,
    },
    Cancelled,
}

/// The message of a second pass that was cancelled.
pub const SECOND_PASS_CANCELLED: &str =
    "The second pass was cancelled; the backup from the first pass is kept.";

enum Attempt {
    Failed {
        spec: &'static CodeSpec,
        message: String,
        /// restic's text ([`RunResult::detail`]).
        detail: Option<String>,
        /// Why the backups weren't there, for `backup.destination_missing`.
        missing: Option<Missing>,
    },
    Saved(Saved),
}

fn failed(spec: &'static CodeSpec, message: String) -> Attempt {
    Attempt::Failed {
        spec,
        message,
        detail: None,
        missing: None,
    }
}

/// `backup.destination_missing`'s attempt to `record`, whose backups are `missing` so.
fn not_there(record: &Record, missing: Missing) -> Attempt {
    Attempt::Failed {
        spec: &codes::BACKUP_DESTINATION_MISSING,
        message: missing_message(&record.label, missing),
        detail: None,
        missing: Some(missing),
    }
}

/// Why `record`'s backups aren't there, by a new look at the volumes: restic's exit code 10 is a
/// drive pulled out in the middle, or a broken repository on one that is connected.
pub fn look(facts: &Facts, record: &Record) -> Missing {
    let (volumes, drive) = ((facts.volumes)(), record.drive());
    drive::missing(&drive, &drive::find(&drive, &volumes), &volumes)
}

/// `backup.tool`'s attempt for `failure` on the drive `label` ([`tool_message`]).
fn tool_failed(failure: &Failure, label: &str) -> Attempt {
    Attempt::Failed {
        spec: &codes::BACKUP_TOOL,
        message: tool_message(failure, label),
        detail: tool_detail(failure),
        missing: None,
    }
}

/// The checks, the stage and both passes.
async fn attempt(
    ctx: &RunCtx,
    record: &Record,
    suite_db: &StateDb,
    workspace_db: Arc<StateDb>,
    tag: &str,
) -> Result<Attempt, Cancelled> {
    let id = record.id.as_str();
    // 1. The checks, before restic runs at all.
    let volumes = (ctx.facts.volumes)();
    let repo = match drive::find(&record.drive(), &volumes) {
        Found::Here(repo) => repo,
        found => {
            tracing::info!(
                destination = id,
                imposter = matches!(found, Found::Imposter),
                "the backup drive wasn't found"
            );
            let missing = drive::missing(&record.drive(), &found, &volumes);
            return Ok(not_there(record, missing));
        }
    };
    if let Err(e) = records::set_seen(suite_db, id, unix_now(ctx.clock.as_ref())).await {
        tracing::warn!(
            destination = id,
            kind = e.kind(),
            "the backup drive's last sighting can't be recorded"
        );
        ctx.diagnostics.report(
            &codes::CORE_RECORD_FAILED,
            Op::new("backup.record_seen", id),
            "When a backup drive was last connected couldn't be written down.",
            json!({"destination": id, "error": e.kind()}),
        );
    } else {
        ctx.diagnostics.passed(
            &codes::CORE_RECORD_FAILED,
            Op::new("backup.record_seen", id),
        );
    }
    if let Some(provider) = (ctx.facts.synced_by)(&repo) {
        return Ok(failed(
            &codes::BACKUP_SYNCED_FOLDER,
            format!(
                "This folder is synced by {}: a backup can't live there",
                provider.name()
            ),
        ));
    }
    if let Some(provider) = (ctx.facts.synced_by)(&ctx.workspace.path) {
        return Ok(failed(
            &codes::BACKUP_SYNCED_FOLDER,
            format!(
                "The workspace is in a folder synced by {}, so it can't be backed up. Move it \
                 out of that folder, then back up again.",
                provider.name()
            ),
        ));
    }
    let (location, disks) = (ctx.facts.protected)(&ctx.workspace.path);
    let protected = Protected {
        location,
        disks,
        needed_bytes: 0,
    };
    let on_same_disk = volumes
        .iter()
        .find(|v| v.guid.eq_ignore_ascii_case(&record.volume_guid))
        .is_none_or(|v| drive::same_disk(&protected, v));
    if on_same_disk {
        return Ok(failed(
            &codes::BACKUP_SAME_DISK,
            "A backup can't live on the disk it protects".to_string(),
        ));
    }
    match ctx.shared.secrets.get(&entry(id)) {
        Ok(Some(_)) => {}
        Ok(None) => {
            tracing::warn!(destination = id, "no backup password entry on this PC");
            return Ok(failed(
                &codes::BACKUP_WRONG_PASSWORD,
                wrong_password_message(&record.label),
            ));
        }
        Err(e) => {
            tracing::warn!(destination = id, error = %e, "the backup password entry can't be read");
            return Ok(failed(
                &codes::STORE_IO,
                "The backup password on this PC can't be read.".to_string(),
            ));
        }
    }

    // 2. The stage.
    (ctx.on_progress)(Phase::Staging, None);
    let Ok(workspace_local) = ctx
        .env
        .workspace_local_dir_for(&ctx.workspace.path, &ctx.workspace.id)
    else {
        return Ok(failed(
            &codes::STORE_IO,
            "The workspace's local data folder can't be worked out.".to_string(),
        ));
    };
    let staged = match stage::make(StageCtx {
        env: ctx.env.clone(),
        workspace: ctx.workspace.path.clone(),
        workspace_local: workspace_local.clone(),
        suite_db: ctx.states.suite_db(),
        workspace_db,
        clock: ctx.clock.clone(),
        drain_within: ctx.drain_within,
        while_paused: ctx.while_paused.clone().map(|h| {
            let on_progress = ctx.on_progress.clone();
            let hook: stage::WhilePaused = Box::new(move || (h.0)(on_progress));
            hook
        }),
        log_locked: None,
    })
    .await
    {
        Ok(staged) => staged,
        Err(e) => {
            let spec = if e.code() == codes::BACKUP_BUSY.code {
                &codes::BACKUP_BUSY
            } else {
                &codes::STORE_IO
            };
            return Ok(failed(spec, e.message()));
        }
    };
    if ctx.cancel.is_cancelled() {
        return Err(Cancelled);
    }
    let tokens = Tokens {
        workspace: ctx.workspace.path.clone(),
        data: ctx.env.data_dir(),
        local: ctx.env.local_dir(),
        workspace_local,
    };
    let Some(paths) = backup_args(ctx, &tokens, &staged, tag) else {
        return Ok(failed(
            &codes::STORE_IO,
            "The list of the staged files can't be written.".to_string(),
        ));
    };

    // 3.-5. Both passes and the forget, while the operation is open.
    let operation = ctx.shared.operations.open(id, None);
    let make = |cancel: Option<&CancellationToken>| {
        let restic = Restic::new(
            ctx.restic_exe.clone(),
            ctx.restic_pin.clone(),
            RepoAddr::Folder(repo.clone()),
            ctx.env.local_dir().join("cache").join("restic"),
            restic::password_command(&ctx.lil_exe, id),
            ctx.restic_env.clone(),
            &operation,
        )
        .within(ctx.restic_within);
        match cancel {
            Some(c) => restic.cancelled_by(c.clone()),
            None => restic,
        }
    };
    let restic = make(Some(&ctx.cancel));
    // The forget of the first snapshot comes once the second is saved: a cancel doesn't stop it.
    let cleanup = make(None);

    (ctx.on_progress)(Phase::Backup, None);
    let first = pass(ctx, &restic, Phase::Backup, &paths, None, record).await;
    let first = match first {
        Pass::Saved(saved) => saved,
        Pass::Cancelled => return Err(Cancelled),
        Pass::Failed(attempt) => return Ok(attempt),
    };
    (ctx.on_progress)(Phase::SecondPass, None);
    let second = pass(
        ctx,
        &restic,
        Phase::SecondPass,
        &paths,
        Some(&first.id),
        record,
    )
    .await;
    // The first is forgotten only once the second is saved (OPS-074); else the first's backup
    // is the run's.
    let ended = match second {
        Pass::Saved(second) => second,
        Pass::Cancelled | Pass::Failed(_) => {
            // A pass fails only with `Attempt::Failed`.
            let end = match second {
                Pass::Failed(Attempt::Failed {
                    spec,
                    message,
                    detail,
                    missing,
                }) => SecondPassEnd::Failed {
                    spec,
                    message,
                    detail,
                    missing,
                },
                _ => SecondPassEnd::Cancelled,
            };
            tracing::warn!(
                destination = id,
                cancelled = matches!(end, SecondPassEnd::Cancelled),
                "the second pass saved no backup; the first pass's is kept"
            );
            drop(operation);
            return Ok(Attempt::Saved(Saved {
                repo,
                backup_id: first.id,
                bytes_added: first.bytes_added,
                partial: first.partial,
                files_unread: to_tokens(&first.unread, &tokens, &staged),
                second_pass: Some(end),
            }));
        }
    };
    let forgot = call(&cleanup, vec!["forget".to_string(), first.id.clone()]).await;
    if forgot != Outcome::Ok {
        // The second is saved and kept; the first stays until retention removes it. How the call
        // ended, never restic's own text or a file it named (QA-084).
        let end = Failure::of(forgot).map(|f| f.end);
        tracing::warn!(
            destination = id,
            ?end,
            "the first pass's snapshot couldn't be forgotten; it stays for retention"
        );
        ctx.diagnostics.report(
            &codes::CORE_UPKEEP_FAILED,
            Op::new("backup.forget_first_pass", id),
            "The first of a backup's two passes couldn't be removed from the backup drive; it goes when old backups are removed.",
            json!({"destination": id}),
        );
    } else {
        ctx.diagnostics.passed(
            &codes::CORE_UPKEEP_FAILED,
            Op::new("backup.forget_first_pass", id),
        );
    }
    drop(operation);
    Ok(Attempt::Saved(Saved {
        repo,
        backup_id: ended.id,
        bytes_added: first.bytes_added.saturating_add(ended.bytes_added),
        partial: ended.partial,
        files_unread: to_tokens(&ended.unread, &tokens, &staged),
        second_pass: None,
    }))
}

/// The record, retention and the size, once the backup is saved.
async fn finish(
    ctx: &RunCtx,
    record: &Record,
    suite_db: &StateDb,
    saved: Saved,
    now: i64,
) -> RunResult {
    let id = record.id.as_str();
    let partial_count = if saved.partial {
        (saved.files_unread.len() as u64).max(1)
    } else {
        0
    };
    let (outcome, mut code, mut message) = if saved.partial {
        (
            RunOutcome::Partial,
            Some(codes::BACKUP_PARTIAL.code.to_string()),
            Some(partial_message(partial_count)),
        )
    } else {
        (RunOutcome::Ok, None, None)
    };
    let mut detail = None;
    let mut failed_step = None;
    let mut missing = None;
    let mut cancelled = false;
    match saved.second_pass {
        None => {}
        Some(SecondPassEnd::Failed {
            spec,
            message: m,
            detail: d,
            missing: gone,
        }) => {
            failed_step = Some(Step::SecondPass);
            code = Some(spec.code.to_string());
            message = Some(m);
            detail = d;
            missing = gone;
        }
        Some(SecondPassEnd::Cancelled) => {
            failed_step = Some(Step::SecondPass);
            cancelled = true;
            code = None;
            message = Some(SECOND_PASS_CANCELLED.to_string());
        }
    }
    let mut result = RunResult {
        destination: id.to_string(),
        outcome,
        code,
        message,
        detail,
        failed_step,
        backup_id: Some(saved.backup_id),
        bytes_added: Some(saved.bytes_added),
        files_unread: saved.files_unread,
        partial_count,
        ms: 0,
    };
    record_run(ctx, record, suite_db, &result, now, Some(now), missing).await;
    write_readme(id, &saved.repo, &ctx.diagnostics).await;
    if cancelled {
        // The run was cancelled: the backup is kept and recorded, and no restic runs any more.
        size(suite_db, id, saved.repo, &ctx.diagnostics).await;
        return result;
    }

    // Retention, in a new operation: the backup's ended with its passes.
    let operation = ctx.shared.operations.open(id, None);
    let restic = Restic::new(
        ctx.restic_exe.clone(),
        ctx.restic_pin.clone(),
        RepoAddr::Folder(saved.repo.clone()),
        ctx.env.local_dir().join("cache").join("restic"),
        restic::password_command(&ctx.lil_exe, id),
        ctx.restic_env.clone(),
        &operation,
    )
    .within(ctx.restic_within)
    .cancelled_by(ctx.cancel.clone());
    let on_progress = ctx.on_progress.clone();
    let on_phase = move |phase: RetentionPhase| {
        let phase = match phase {
            RetentionPhase::Retention => Phase::Retention,
            RetentionPhase::Check => Phase::Check,
        };
        on_progress(phase, None);
    };
    let retained = retention::run(
        &RetentionCtx {
            restic: &restic,
            db: suite_db,
            label: &record.label,
            look: &|| look(&ctx.facts, record),
            now,
            on_phase: &on_phase,
            diagnostics: &ctx.diagnostics,
        },
        id,
    )
    .await;
    drop(operation);
    if let Retained::Failed(step) = retained {
        tracing::warn!(destination = id, step = ?step.step, code = step.code, "a step after the backup failed; the backup is kept");
        // Only the first step that failed is recorded.
        if result.failed_step.is_none() {
            result.failed_step = Some(step.step);
            result.code = Some(step.code.to_string());
            result.message = Some(step.message);
            result.detail = step.detail;
            record_run(ctx, record, suite_db, &result, now, None, step.missing).await;
        }
    }
    size(suite_db, id, saved.repo, &ctx.diagnostics).await;
    result
}

/// Leaves the README beside the repository `repo` ([`readme::write_if_absent`]). The backup is
/// made whether or not it can be written.
async fn write_readme(id: &str, repo: &Path, diagnostics: &PlacedSink) {
    let root = repo.parent().unwrap_or(repo).to_path_buf();
    let written = tokio::task::spawn_blocking(move || {
        readme::write_if_absent(&root, &crate::store::FailPoints::none())
    })
    .await
    .unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())));
    if let Err(e) = written {
        tracing::warn!(destination = id, error = %e.kind(), "the README on the backup drive couldn't be written");
        diagnostics.report(
            &codes::CORE_UPKEEP_FAILED,
            Op::new("backup.write_readme", id),
            "The README on a backup drive couldn't be written, so the drive doesn't yet explain how to restore without LILITH.",
            json!({"destination": id, "error": e.kind().to_string()}),
        );
    } else {
        diagnostics.passed(
            &codes::CORE_UPKEEP_FAILED,
            Op::new("backup.write_readme", id),
        );
    }
}

/// Records the size of the repository folder `repo`.
async fn size(suite_db: &StateDb, id: &str, repo: PathBuf, diagnostics: &PlacedSink) {
    match tokio::task::spawn_blocking(move || folder_size(&repo)).await {
        Ok(Ok(bytes)) => {
            if let Err(e) = records::set_size(suite_db, id, bytes).await {
                tracing::warn!(
                    destination = id,
                    kind = e.kind(),
                    "the backups' size can't be recorded"
                );
                diagnostics.report(
                    &codes::CORE_RECORD_FAILED,
                    Op::new("backup.record_size", id),
                    "How much space the backups on a drive take couldn't be written down.",
                    json!({"destination": id, "error": e.kind()}),
                );
            } else {
                diagnostics.passed(
                    &codes::CORE_RECORD_FAILED,
                    Op::new("backup.record_size", id),
                );
            }
        }
        _ => tracing::info!(destination = id, "the backups' size couldn't be read"),
    }
}

/// [`LastRun::away`] of a run to `record` whose backups were `missing` so, by the look its words go
/// by. What the run before it left stands ([`left_a_fault`]), as does a record that can't be read.
async fn was_away(record: &Record, db: &StateDb, missing: Option<Missing>) -> bool {
    if missing != Some(Missing::Away) {
        return false;
    }
    // A database that fails is reported when the run is recorded in it, next.
    let before = records::learned(db, &record.id).await;
    before.is_ok_and(|learned| !learned.last_run.is_some_and(|r| left_a_fault(&r)))
}

/// Whether `run` left a fault that only a run which succeeds clears: it failed, or a step after its
/// backup did, and not because the drive was merely away. A step without a code is a second pass
/// you cancelled. A failed check isn't asked for here: it is kept on its own
/// ([`records::Learned::check_failed`]), with words of its own in the status, which a failed run
/// would hide.
fn left_a_fault(run: &LastRun) -> bool {
    let step_failed = run.code.is_some()
        && matches!(
            run.failed_step,
            Some(Step::SecondPass | Step::Retention | Step::Prune)
        );
    !run.away && (run.outcome == RunOutcome::Failed || step_failed)
}

/// Records `result`, a run to `record`, as the destination's `last_run` (and `last_ok`, and the
/// run's workspace's newest backup to it, with `saved_at`). `missing`: [`was_away`]'s.
async fn record_run(
    ctx: &RunCtx,
    record: &Record,
    db: &StateDb,
    result: &RunResult,
    now: i64,
    saved_at: Option<i64>,
    missing: Option<Missing>,
) {
    let run = LastRun {
        at: lil_schema::time::rfc3339(now),
        outcome: result.outcome,
        code: result.code.clone(),
        message: result.message.clone(),
        detail: result.detail.clone(),
        failed_step: result.failed_step,
        partial_count: result.partial_count,
        files_unread: result
            .files_unread
            .iter()
            .take(ITEMS_LISTED)
            .map(|p| p.display().to_string())
            .collect(),
        away: was_away(record, db, missing).await,
    };
    let saved = records::set_run(db, &record.id, &ctx.workspace.id, &run, saved_at).await;
    if let Err(e) = saved {
        tracing::warn!(destination = %record.id, kind = e.kind(), "the backup run can't be recorded");
        ctx.diagnostics.report(
            &codes::CORE_RECORD_FAILED,
            Op::new("backup.record_run", &record.id),
            "How a backup ended couldn't be written down, so the Backups panel may show the one before it.",
            json!({"destination": record.id, "error": e.kind()}),
        );
    } else {
        ctx.diagnostics.passed(
            &codes::CORE_RECORD_FAILED,
            Op::new("backup.record_run", &record.id),
        );
    }
}

/// The arguments both passes share, after `backup` (and `--parent`): host, tags, excludes,
/// then the paths. `None` when the excludes file can't be written.
fn backup_args(ctx: &RunCtx, tokens: &Tokens, staged: &Staged, tag: &str) -> Option<Vec<String>> {
    let mut args = vec![
        "--host".to_string(),
        ctx.env.machine_id(),
        "--tag".to_string(),
        tag.to_string(),
        "--tag".to_string(),
        format!("ws-{}", ctx.workspace.id),
    ];
    for pattern in exclude::list(&ctx.workspace.path, &tokens.workspace_local, &ctx.env) {
        args.push("--iexclude".to_string());
        args.push(pattern);
    }
    let excludes = staged.folder.join(EXCLUDES_FILE);
    let mut originals: Vec<PathBuf> = staged
        .map
        .items
        .iter()
        .filter(|item| item.staged.is_some())
        .filter_map(|item| token_to_path(&item.restores_to, tokens))
        .collect();
    // The list leaves itself out too.
    originals.push(excludes.clone());
    let mut text = exclude::exactly(&originals).join("\n");
    text.push('\n');
    if let Err(e) = crate::store::fsops::write_new_file(
        &excludes,
        ".backup-excludes.txt.tmp",
        text.as_bytes(),
        &crate::store::FailPoints::none(),
    ) {
        tracing::warn!(error = %e.kind(), "the staged originals' list can't be written");
        return None;
    }
    args.push("--iexclude-file".to_string());
    args.push(excludes.display().to_string());
    // The paths: the workspace, the settings folder, the stage and the live items' folders.
    let mut paths = vec![
        tokens.workspace.clone(),
        tokens.data.clone(),
        staged.folder.clone(),
    ];
    paths.extend(
        staged
            .map
            .items
            .iter()
            .filter_map(|item| item.live.as_deref())
            .filter_map(|live| token_to_path(live, tokens)),
    );
    args.extend(
        paths
            .into_iter()
            .filter(|p| p.exists())
            .map(|p| p.display().to_string()),
    );
    Some(args)
}

/// The absolute path of the token path `token_path` (`<token>/a/b`).
fn token_to_path(token_path: &str, tokens: &Tokens) -> Option<PathBuf> {
    let (token, rest) = token_path.split_once('/').unwrap_or((token_path, ""));
    let mut path = tokens.get(token)?.to_path_buf();
    for part in rest.split('/').filter(|p| !p.is_empty()) {
        path.push(part);
    }
    Some(path)
}

/// One pass's end.
enum Pass {
    Saved(PassSaved),
    Failed(Attempt),
    Cancelled,
}

struct PassSaved {
    id: String,
    bytes_added: u64,
    /// It ended with exit code 3.
    partial: bool,
    /// The files restic couldn't read, as it named them, each once.
    unread: Vec<PathBuf>,
}

/// One `restic backup` (with `--parent` for the second pass), its progress going to the run's
/// `on_progress`.
async fn pass(
    ctx: &RunCtx,
    restic: &Restic,
    phase: Phase,
    shared_args: &[String],
    parent: Option<&str>,
    record: &Record,
) -> Pass {
    let label = record.label.as_str();
    let mut args = vec!["backup".to_string()];
    if let Some(parent) = parent {
        args.push("--parent".to_string());
        args.push(parent.to_string());
    }
    args.extend(shared_args.iter().cloned());
    let restic = restic.clone();
    let on_progress = ctx.on_progress.clone();
    let ran = tokio::task::spawn_blocking(move || {
        let mut summary = None;
        let mut last_percent = None;
        let outcome = restic.run_unlocking(&args, |m| match m {
            Message::Status(s) => {
                let percent = (s.percent_done.clamp(0.0, 1.0) * 100.0).floor() as u8;
                if last_percent != Some(percent) {
                    last_percent = Some(percent);
                    on_progress(phase, Some(percent));
                }
            }
            Message::Summary(s) => summary = Some(s),
            Message::Error(_)
            | Message::Initialized { .. }
            | Message::Snapshots(_)
            | Message::Node(_) => {}
        });
        (outcome, summary)
    })
    .await;
    let (outcome, summary) = match ran {
        Ok(ran) => ran,
        Err(e) => {
            tracing::error!(
                panicked = e.is_panic(),
                "a backup pass's restic call stopped unexpectedly"
            );
            return Pass::Failed(tool_failed(&Failure::new(End::Unexpected, ""), label));
        }
    };
    let (partial, unread) = match outcome {
        Outcome::Ok => (false, Vec::new()),
        Outcome::Partial(named) => {
            // Each once, in restic's order.
            let mut seen = std::collections::HashSet::new();
            let unread: Vec<PathBuf> = named
                .into_iter()
                .filter(|path| seen.insert(path.clone()))
                .collect();
            (true, unread)
        }
        Outcome::Cancelled => return Pass::Cancelled,
        Outcome::NoRepo => {
            return Pass::Failed(not_there(record, look(&ctx.facts, record)));
        }
        Outcome::WrongPassword => {
            return Pass::Failed(failed(
                &codes::BACKUP_WRONG_PASSWORD,
                wrong_password_message(label),
            ));
        }
        other @ (Outcome::Failed(_) | Outcome::Locked) => {
            let failure = Failure::of(other).expect("a failure");
            return Pass::Failed(tool_failed(&failure, label));
        }
    };
    match summary.and_then(|s| s.snapshot_id.clone().map(|id| (id, s.data_added))) {
        Some((id, bytes_added)) => Pass::Saved(PassSaved {
            id,
            bytes_added,
            partial,
            unread,
        }),
        None => Pass::Failed(failed(&codes::BACKUP_TOOL, no_backup_saved(label))),
    }
}

/// One restic call under OPS-081, off the async threads.
async fn call(restic: &Restic, args: Vec<String>) -> Outcome {
    let restic = restic.clone();
    tokio::task::spawn_blocking(move || restic.run_unlocking(&args, |_| {}))
        .await
        .unwrap_or_else(|e| {
            tracing::error!(
                panicked = e.is_panic(),
                "a backup step's restic call stopped unexpectedly"
            );
            Outcome::Failed(Failure::new(End::Unexpected, ""))
        })
}

/// `unread` (the paths restic named) as token paths: a file of the stage as the path it was
/// staged from (`restores_to`), any other by the folder it is in, the longest first. restic may
/// name a path in its own form (`/C/a/b`). One that is under none of the folders is
/// [`restic::PATH_MARK`] (`<path>`): it is counted, but no path with a drive letter is kept.
fn to_tokens(unread: &[PathBuf], tokens: &Tokens, staged: &Staged) -> Vec<PathBuf> {
    let mut roots: Vec<(String, PathBuf)> = [
        (stage::WORKSPACE, &tokens.workspace),
        (stage::DATA, &tokens.data),
        (stage::LOCAL, &tokens.local),
        (stage::WORKSPACE_LOCAL, &tokens.workspace_local),
    ]
    .into_iter()
    .map(|(token, path)| (token.to_string(), path.clone()))
    .collect();
    roots.sort_by_key(|(_, path)| std::cmp::Reverse(path.as_os_str().len()));
    unread
        .iter()
        .map(|path| {
            let path = native(path);
            if let Ok(rest) = path.strip_prefix(&staged.folder) {
                let rest = slashed(rest);
                if let Some(item) = staged
                    .map
                    .items
                    .iter()
                    .find(|item| item.staged.as_deref() == Some(rest.as_str()))
                {
                    return PathBuf::from(&item.restores_to);
                }
            }
            for (token, root) in &roots {
                if let Ok(rest) = path.strip_prefix(root) {
                    let rest = slashed(rest);
                    return PathBuf::from(if rest.is_empty() {
                        token.clone()
                    } else {
                        format!("{token}/{rest}")
                    });
                }
            }
            PathBuf::from(restic::PATH_MARK)
        })
        .collect()
}

/// `path` with `/`-separated parts.
fn slashed(path: &Path) -> String {
    path.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// restic's form of a Windows path (`/C/a/b`) as Windows writes it (`C:\a\b`); any other
/// path as it is.
fn native(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    let bytes = text.as_bytes();
    if bytes.len() >= 3 && bytes[0] == b'/' && bytes[1].is_ascii_alphabetic() && bytes[2] == b'/' {
        let drive = char::from(bytes[1]);
        return PathBuf::from(format!("{drive}:\\{}", text[3..].replace('/', "\\")));
    }
    path.to_path_buf()
}

/// The bytes of the files in `folder` and below; links aren't followed.
pub(crate) fn folder_size(folder: &Path) -> std::io::Result<u64> {
    let mut total = 0u64;
    let mut stack = vec![folder.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(lil_platform::fs::long_path(&dir))? {
            let entry = entry?;
            let meta = entry.metadata()?;
            if meta.is_dir() && !meta.file_type().is_symlink() {
                stack.push(dir.join(entry.file_name()));
            } else if meta.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: OPS-076
    fn the_partial_message_counts_files() {
        assert_eq!(
            partial_message(1),
            "Partial backup: 1 file could not be read"
        );
        assert_eq!(
            partial_message(3),
            "Partial backup: 3 files could not be read"
        );
    }

    /// A file of the stage is named by the path it was staged from; any other by its folder's
    /// token, the longest folder first; one outside every folder is `<path>`.
    #[test] // spec: OPS-075, OPS-076
    fn unread_files_are_named_by_token_paths() {
        let tokens = Tokens {
            workspace: PathBuf::from(r"C:\w"),
            data: PathBuf::from(r"C:\d"),
            local: PathBuf::from(r"C:\l"),
            workspace_local: PathBuf::from(r"C:\l\workspaces\w1"),
        };
        let staged = Staged {
            folder: PathBuf::from(r"C:\l\backup-stage"),
            map: stage::StageMap {
                version: stage::MAP_VERSION,
                made: "2026-12-19T10:00:00Z".into(),
                roots: std::collections::BTreeMap::new(),
                items: vec![stage::StageItem {
                    staged: Some("workspace/p/manifest.yaml".into()),
                    live: None,
                    restores_to: "<workspace>/p/manifest.yaml".into(),
                    kind: stage::ItemKind::File,
                    sha256: None,
                }],
            },
            paused_ms: 0,
        };
        let named = to_tokens(
            &[
                PathBuf::from(r"C:\l\backup-stage\workspace\p\manifest.yaml"),
                PathBuf::from("/C/l/workspaces/w1/picks/a.png"),
                PathBuf::from(r"C:\w\notes\a.txt"),
                PathBuf::from(r"C:\d\suite.toml"),
                PathBuf::from(r"E:\elsewhere\x"),
            ],
            &tokens,
            &staged,
        );
        assert_eq!(
            named,
            [
                PathBuf::from("<workspace>/p/manifest.yaml"),
                PathBuf::from("<workspace-local>/picks/a.png"),
                PathBuf::from("<workspace>/notes/a.txt"),
                PathBuf::from("<data>/suite.toml"),
                PathBuf::from("<path>"),
            ]
        );
    }

    #[test] // spec: OPS-076
    fn restics_own_path_form_is_read_as_windows_writes_it() {
        assert_eq!(
            native(Path::new("/C/a/b c.png")),
            PathBuf::from(r"C:\a\b c.png")
        );
        assert_eq!(native(Path::new(r"C:\a\b")), PathBuf::from(r"C:\a\b"));
    }
}
