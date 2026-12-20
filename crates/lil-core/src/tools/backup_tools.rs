//! The backup tools (Appendix L "Tools"; CORE-058, CORE-108, CORE-109, OPS-078), the `backups`
//! topic and the `backup.run` job.
//!
//! | Tool | Effect | Arguments | Answer |
//! |---|---|---|---|
//! | `backup.status` | read | `{}` | the state, its line, each destination and the run that is out ([`status::Status`]) |
//! | `backup.destinations` | read | `{}` | `{destinations: [record], candidates: [drive]}` |
//! | `backup.list` | read | `{destination, cursor?}` | `{destination, backups, next_cursor?}`, newest first |
//! | `backup.run` | write, a job | `{destination?, tag?}` | `{job}`; the job's result `{results}` |
//! | `backup.destination_add` | write, asks every caller | `{kind: "drive", volume_guid, label?}` | `{destination, recovery_sheet}` |
//! | `backup.destination_remove` | write, asks every caller | `{id}` | `{id}` |
//!
//! Every tool declares the module `backup`, which isn't a project module ID, so each can be
//! called whatever a project's `modules` says. The reads are for every caller; `backup.run`,
//! `backup.destination_add` and `backup.destination_remove` are for `ui:*` and `cli` only, and
//! any other caller gets `caller.not_allowed` before anything runs or is asked (the two that
//! ask refuse in their facts function, so no confirmation is made for such a call).
//!
//! **The run's lock.** `backup.run` takes the core's [`BackupLock`](crate::backup::BackupLock)
//! before it submits its job (held: `backup.busy`, no job), and keeps it in a slot under a token
//! the job's arguments carry: the job's handler takes it from there, and a job that ends
//! without running (cancelled while queued) lets it go in its completion. `running` in the
//! status comes from that slot.
//!
//! **Secrets** (Appendix L "The password", "The recovery sheet"). The password is made, or read
//! from the first destination's entry, inside `backup.destination_add`, given to restic only
//! through the operation that answers its password command, and saved to the new destination's
//! entry. The recovery sheet goes once, in the answer to the `ui:*` or `cli` caller that made
//! the password: the stored outcome of the call's idempotency key holds `recovery_sheet: null`
//! ([`ToolMeta::stored`]). No log line, event, job or confirmation record holds either. When
//! the sheet doesn't reach its caller in a stored answer (the row can't be finished because the
//! `state.db` fails just then, or the answer was cut), nobody would see it, and every later
//! drive would inherit a password nobody has: the add that made the password is undone as a
//! failed add is (its record, its password's entry, the folders it made), the answer is
//! `state.unavailable` "Nothing was added. Add <label> as a backup drive again.", and the
//! dispatcher releases the key, so a retry with it adds the drive as a new call
//! ([`ToolMeta::finished`]). A call that ends before that hook (a panic, a dropped future) is
//! undone the same way, by the drop of what the add left in its call's hold
//! ([`CallHold`](crate::tools::CallHold)), and its key is released too. An add that took the
//! existing password made no sheet: it is kept, and an answer that couldn't be stored is the
//! dispatcher's usual `state.unavailable` with `data.ran: true`.
//!
//! **One change of the destinations at a time.** `backup.destination_add` runs from its checks
//! to its password's entry under one lock (an add that made the password, until its call's
//! answer is settled: the guard is in the call's hold, so every end of the call lets it go),
//! which `backup.destination_remove` takes too, and makes its checks again under it: of two
//! adds at once, the second finds the first's destination and takes its password, so one
//! password still covers every repository, and only the first gives a recovery sheet. A
//! `backup.list` while a run is out is `backup.busy`.
//!
//! **Events** on `backups`: `backup_changed {kind, state, line, destination, phase, job}` after a
//! destination is added or removed, and when a run starts, changes phase or destination, and
//! ends. `destination` is the id of the one destination it is about (null at the end of a run
//! of several), `phase` the phase the run is in for it (staging as a run starts; null after an
//! add or remove and as a run ends), `job` the id of the run's job (null after an add or
//! remove, and for a run whose job couldn't be submitted). A run's first change, its
//! announcement, comes once its job is submitted, before its other changes: from the call that
//! submitted the job or from the job once it has the lock, whichever is first. Its snapshot is
//! the status as an agent gets it (no paths). No event holds a path, the password or the sheet;
//! `line` can name a destination by its label (a drive unseen, a failed run).
//!
//! **Sending the changes.** They are queued, in the order made, and one task sends them one at
//! a time. Each keeps the run that was out when it was queued: a run's changes, its
//! announcement included, are `running` with their phase even when the run ended before they
//! were sent, and only its end, queued once the run let go, has the state the run left. With
//! no run out, the state is read when the change is sent, from the suite `state.db`, which a
//! run's stage parks for its pause: only that task waits on it for a change, never a run
//! (which queues its phases and goes on) nor `backup.run` (which queues its announcement). An
//! add, a remove and a run's end wait until their change is sent, so it comes before their
//! answer or the job's end.

use std::fmt;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use lil_platform::volume::Volume;
use lil_platform::{Clock, Env};
use lil_protocol::app::{BackupAddFacts, BackupRemoveFacts, ConfirmFacts, SheetTo};
use lil_protocol::codes::{self, CodeSpec};
use lil_protocol::{CallerKind, EffectClass, ErrorBody, Listed, Outcome, ToolOutput};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::paging::{offset_of, offset_page};
use super::registry::{
    CallCtx, ConfirmPolicy, FinishedCall, Registry, ToolMeta, facts_fn, typed_tool,
};
use crate::backup::drive::{self, BACKUPS_FOLDER, Found, MARKER_FILE, Marker, Protected, WhyNot};
use crate::backup::records::{self, DEFAULT_LABEL, KIND_DRIVE, Record, RunOutcome};
use crate::backup::restic::{self, Message, RepoAddr, Restic};
use crate::backup::run::{self, Cancelled, Phase, RunCtx, RunResult, Setup, TAG_MANUAL};
use crate::backup::secret::{self, Secret, entry};
use crate::backup::status::{self, Known, Running, Status};
use crate::backup::{BackupGuard, Shared, adding, stage};
use crate::events::EventBus;
use crate::jobs::{
    JobCompletion, JobCtx, JobDone, JobFailure, JobFuture, JobHandler, JobSpec, JobSummary, Lane,
    Priority, cancelled_error,
};
use crate::state::{StateError, StateRegistry, WorkspaceRef};
use crate::store::{FailPoints, fsops};

/// The module every backup tool declares.
pub const BACKUP_MODULE: &str = "backup";

/// The kind of `backup.run`'s job.
pub const RUN_KIND: &str = "backup.run";

/// The topic of `backup_changed`.
pub const TOPIC: &str = "backups";

/// `caller.not_allowed`'s message for an agent's `backup.run`, `backup.destination_add` or
/// `backup.destination_remove` (Appendix L).
pub const NOT_ALLOWED: &str = "Backups are started by you, in the Backups panel or with lil \
                               backup; an agent can only read their state.";

/// `backup.no_destination`'s message.
pub const NO_DESTINATION: &str = "There is no backup drive yet. Add one in the Backups panel.";

/// The temp name the marker file is written under, beside it.
const MARKER_TEMP: &str = ".lilith-destination.json.tmp";

/// The most measurements [`Backups::needed`] keeps.
const NEEDED_KEPT: usize = 16;

/// A run slot's token: random, so a job an earlier core left never matches a new slot.
fn new_token() -> u64 {
    let mut bytes = [0u8; 8];
    lil_platform::ids::random_bytes(&mut bytes)
        .expect("the operating system random generator failed");
    u64::from_le_bytes(bytes)
}

/// One call, by its idempotency scope (`<caller>|<workspace id>`) and key, as the dispatcher
/// tells calls apart.
type CallKey = (String, String);

/// The longest the fail point `backup.run_submitted` holds a `backup.run` call.
const SUBMITTED_HOLD: std::time::Duration = std::time::Duration::from_secs(60);

/// An add that made the password, from its body to its [`Backups::finish_add`], in its call's
/// hold ([`CallHold`](crate::tools::CallHold)). Dropped unsettled (the call ended before its
/// hook: a panic, a dropped future), it undoes the add, and lets `changing` go only once that
/// is done.
struct UnsavedAdd {
    backups: Arc<Backups>,
    undo: Option<AddUndo>,
}

/// What undoes an add that made the password, and the lock it holds till then.
struct AddUndo {
    id: String,
    label: String,
    root: std::path::PathBuf,
    repo_id: String,
    /// `LILITH-Backups` was there before the add.
    existed: bool,
    _changing: tokio::sync::OwnedMutexGuard<()>,
}

impl UnsavedAdd {
    /// The hook has it: what it does now is the hook's.
    fn settle(mut self) -> Option<AddUndo> {
        self.undo.take()
    }
}

impl Drop for UnsavedAdd {
    fn drop(&mut self) {
        let Some(undo) = self.undo.take() else {
            return;
        };
        tracing::error!(destination = %undo.id, "a new backup drive's call ended before its answer was settled; the add is undone");
        match tokio::runtime::Handle::try_current() {
            Ok(rt) => {
                let backups = self.backups.clone();
                rt.spawn(async move {
                    backups.undo_add(&undo).await;
                    drop(undo);
                });
            }
            Err(_) => {
                tracing::error!(destination = %undo.id, "no runtime is left to undo the unsettled add; it stays");
            }
        }
    }
}

/// One `backup_changed`, queued (module docs, "Sending the changes").
struct Change {
    destination: Option<String>,
    phase: Option<Phase>,
    job: Option<String>,
    /// The run that was out when it was queued, if any: the change's state and line are of
    /// then, not of when it is sent.
    running: Option<Running>,
    /// Told once it is sent.
    sent: Option<tokio::sync::oneshot::Sender<()>>,
}

/// What the run slot holds while a run is out (module docs).
struct RunSlot {
    token: u64,
    /// The lock, until the job's handler takes it.
    guard: Option<BackupGuard>,
    running: Running,
    /// The run's first destination.
    first: String,
    /// The job the run was announced as ([`Backups::announce`]); none before.
    job: Option<String>,
}

/// The backup tools' services: the core's backup operations, how they reach restic and this
/// PC, and the run that is out.
pub struct Backups {
    me: Weak<Backups>,
    env: Env,
    shared: Shared,
    setup: Setup,
    states: Arc<StateRegistry>,
    clock: Arc<dyn Clock>,
    events: Arc<EventBus>,
    fp: Arc<FailPoints>,
    slot: Mutex<Option<RunSlot>>,
    /// Held from the checks of a `backup.destination_add` to its password's entry, and by a
    /// `backup.destination_remove`: one change of the destinations at a time, so two adds
    /// never both make a password (Appendix L "The password").
    changing: Arc<tokio::sync::Mutex<()>>,
    /// Where `backup_changed`s are queued, for the task that sends them (module docs).
    changes: OnceLock<tokio::sync::mpsc::UnboundedSender<Change>>,
    /// What a backup would read now, by the call (scope and key) of the add that measured it,
    /// so an add walks the workspace once: when it asks, not again for its retry or its body.
    needed: Mutex<Vec<(CallKey, u64)>>,
}

impl fmt::Debug for Backups {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Backups").finish_non_exhaustive()
    }
}

/// The parts [`Backups::new`] takes.
pub struct BackupParts {
    pub env: Env,
    pub shared: Shared,
    pub setup: Setup,
    pub states: Arc<StateRegistry>,
    pub clock: Arc<dyn Clock>,
    pub events: Arc<EventBus>,
    pub fp: Arc<FailPoints>,
}

/// Whether `caller` may start a backup or change the destinations, and see paths: `ui:*` and
/// `cli` (Appendix L).
fn is_owner(caller: &CallerKind) -> bool {
    matches!(caller, CallerKind::Ui(_) | CallerKind::Cli)
}

/// The one destination of a run's `destinations`; none for a run of several.
fn only(destinations: &[String]) -> Option<&str> {
    match destinations {
        [one] => Some(one),
        _ => None,
    }
}

fn owner_only(caller: &CallerKind, trace_id: &str) -> Result<(), ErrorBody> {
    if is_owner(caller) {
        Ok(())
    } else {
        Err(ErrorBody::new(
            &codes::CALLER_NOT_ALLOWED,
            NOT_ALLOWED,
            trace_id,
        ))
    }
}

/// The call of a `backup.destination_add`: its idempotency scope and key.
/// `idempotency.key_required` without a key.
fn add_call(ctx: &CallCtx) -> Result<CallKey, ErrorBody> {
    match &ctx.idem_key {
        Some(key) if !key.is_empty() => Ok((ctx.session.idem_scope(), key.clone())),
        _ => Err(ErrorBody::new(
            &codes::IDEMPOTENCY_KEY_REQUIRED,
            "backup.destination_add changes things, so the call needs an idempotency key.",
            &ctx.trace_id,
        )),
    }
}

fn invalid(message: impl Into<String>, trace_id: &str) -> ErrorBody {
    ErrorBody::new(&codes::PARAMS_INVALID, message, trace_id)
}

fn busy(trace_id: &str) -> ErrorBody {
    ErrorBody::new(&codes::BACKUP_BUSY, run::BUSY_MESSAGE, trace_id)
}

fn state_error(e: &StateError, trace_id: &str) -> ErrorBody {
    ErrorBody::new(
        &codes::STATE_UNAVAILABLE,
        format!("The suite's state database can't be read: {e}"),
        trace_id,
    )
}

/// The code `code` names, `backup.tool` for one this build doesn't know.
fn spec_of(code: &str) -> &'static CodeSpec {
    codes::ALL
        .iter()
        .copied()
        .find(|s| s.code == code)
        .unwrap_or(&codes::BACKUP_TOOL)
}

/// Runs `f` off the async threads.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(f)
        .await
        .expect("a blocking backup step panicked")
}

/// A destination's record as `suite.toml` holds it, with its id (Appendix L).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RecordView {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub created: String,
    pub repo_id: String,
    pub volume_guid: String,
    pub marker: String,
    pub path: String,
}

impl From<&Record> for RecordView {
    fn from(r: &Record) -> RecordView {
        RecordView {
            id: r.id.clone(),
            kind: KIND_DRIVE.to_string(),
            label: r.label.clone(),
            created: r.created.clone(),
            repo_id: r.repo_id.clone(),
            volume_guid: r.volume_guid.clone(),
            marker: r.marker.clone(),
            path: r.path.clone(),
        }
    }
}

/// A drive that could be a destination (`backup.destinations`' `candidates`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct CandidateView {
    pub volume_guid: String,
    /// Its current mount path.
    pub root: String,
    /// Its volume label, `""` when it has none.
    pub label: String,
    pub free_bytes: u64,
    /// `same_disk`, `synced`, `no_room` or `not_fixed_or_removable`; `null` when it can hold
    /// backups.
    pub why_not: Option<String>,
    /// The sync program, with `synced` only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct DestinationsResult {
    destinations: Vec<RecordView>,
    candidates: Vec<CandidateView>,
}

/// One backup in `backup.list` (no path).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct BackupRow {
    pub id: String,
    /// RFC 3339 in UTC.
    pub time: String,
    /// The workspace it holds, from its `ws-<id>` tag.
    pub workspace: Option<String>,
    pub tags: Vec<String>,
    pub files: Option<u64>,
    pub bytes: Option<u64>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct ListResult {
    destination: String,
    backups: Vec<Listed<BackupRow>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_cursor: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct RunSubmitted {
    job: JobSummary,
}

/// One destination's part of `backup.run`'s job result (no path).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RunRow {
    pub destination: String,
    pub outcome: RunOutcome,
    pub code: Option<String>,
    pub backup_id: Option<String>,
    pub bytes_added: Option<u64>,
    pub partial_count: u64,
    pub ms: u64,
}

impl From<&RunResult> for RunRow {
    fn from(r: &RunResult) -> RunRow {
        RunRow {
            destination: r.destination.clone(),
            outcome: r.outcome,
            code: r.code.clone(),
            backup_id: r.backup_id.clone(),
            bytes_added: r.bytes_added,
            partial_count: r.partial_count,
            ms: r.ms,
        }
    }
}

/// The recovery sheet (Appendix L). `Debug` never shows it.
#[derive(Serialize, JsonSchema)]
struct RecoverySheet {
    /// The 52 characters in 13 groups of 4.
    password: String,
    text: String,
}

impl fmt::Debug for RecoverySheet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RecoverySheet(<redacted>)")
    }
}

/// `Debug` shows the record and never the sheet ([`RecoverySheet`]'s own `Debug`).
#[derive(Debug, Serialize, JsonSchema)]
struct AddResult {
    destination: RecordView,
    /// Only to the call that made the password; `null` in the stored outcome.
    recovery_sheet: Option<RecoverySheet>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct RemoveResult {
    id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListArgs {
    destination: String,
    #[serde(default)]
    cursor: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RunArgs {
    /// One destination; every destination, in `suite.toml`'s order, when absent.
    #[serde(default)]
    destination: Option<String>,
    /// `manual`, the default (the only tag a run takes).
    #[serde(default)]
    tag: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AddArgs {
    /// `drive`.
    kind: String,
    /// The drive's volume GUID, `{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}`.
    volume_guid: String,
    /// 1 to 64 characters; the volume's label when absent, else "Backup drive".
    #[serde(default)]
    label: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RemoveArgs {
    id: String,
}

/// The job's arguments: no path, no secret.
#[derive(Debug, Serialize, Deserialize)]
struct JobArgs {
    destinations: Vec<String>,
    tag: String,
    /// The run slot's token (module docs).
    token: u64,
}

/// What `backup.destination_add` checked before anything is written.
struct AddPlan {
    volume: Volume,
    label: String,
    /// The destination whose password the new one gets; `None`: the call makes the password.
    first: Option<Record>,
}

impl Backups {
    pub fn new(parts: BackupParts) -> Arc<Backups> {
        Arc::new_cyclic(|me| Backups {
            me: me.clone(),
            env: parts.env,
            shared: parts.shared,
            setup: parts.setup,
            states: parts.states,
            clock: parts.clock,
            events: parts.events,
            fp: parts.fp,
            slot: Mutex::new(None),
            changing: Arc::new(tokio::sync::Mutex::new(())),
            changes: OnceLock::new(),
            needed: Mutex::new(Vec::new()),
        })
    }

    fn now(&self) -> i64 {
        self.clock
            .utc_now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<RunSlot>> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn records(&self, trace_id: &str) -> Result<Vec<Record>, ErrorBody> {
        records::load(&self.env).map_err(|e| e.to_error(trace_id))
    }

    async fn volumes(&self) -> Vec<Volume> {
        let volumes = self.setup.facts.volumes.clone();
        blocking(move || volumes()).await
    }

    /// Each destination with what runs learned and whether its drive is here now; a drive found
    /// here is recorded as seen.
    async fn known(&self, trace_id: &str) -> Result<Vec<Known>, ErrorBody> {
        let records = self.records(trace_id)?;
        let volumes = self.volumes().await;
        let db = self.states.suite();
        let now = self.now();
        let mut known = Vec::with_capacity(records.len());
        for record in records {
            let seen = matches!(drive::find(&record.drive(), &volumes), Found::Here(_));
            if seen && let Err(e) = records::set_seen(db, &record.id, now).await {
                tracing::warn!(destination = %record.id, error = %e, "the backup drive's last sighting can't be recorded");
            }
            let learned = records::learned(db, &record.id)
                .await
                .map_err(|e| state_error(&e, trace_id))?;
            known.push(Known {
                record,
                learned,
                seen,
            });
        }
        Ok(known)
    }

    /// The status, with paths for a caller that may see them.
    pub(crate) async fn status(&self, paths: bool, trace_id: &str) -> Result<Status, ErrorBody> {
        let known = self.known(trace_id).await?;
        let running = self.slot().as_ref().map(|s| s.running.clone());
        Ok(status::status(&known, running.as_ref(), self.now(), paths))
    }

    /// `backup_changed` on `backups`, with the status as an agent gets it: about `destination`
    /// (an id, never a label or path), in `phase` when a run reports one for it, of the run of
    /// `job`.
    /// Sent before this returns, after every change queued before it.
    async fn changed(&self, destination: Option<&str>, phase: Option<Phase>, job: Option<&str>) {
        let (sent, heard) = tokio::sync::oneshot::channel();
        let running = self.slot().as_ref().map(|s| s.running.clone());
        self.queue_change(destination, phase, job, running, Some(sent));
        // A sender gone (the core stopping) tells nothing more: nothing to wait for.
        let _ = heard.await;
    }

    /// Queues a `backup_changed` for the task that sends them, in the order queued, with
    /// `running`, the run out now (module docs, "Sending the changes"). Never waits.
    fn queue_change(
        &self,
        destination: Option<&str>,
        phase: Option<Phase>,
        job: Option<&str>,
        running: Option<Running>,
        sent: Option<tokio::sync::oneshot::Sender<()>>,
    ) {
        let queue = self.changes.get_or_init(|| {
            let (queue, mut queued) = tokio::sync::mpsc::unbounded_channel::<Change>();
            let me = self.me.clone();
            tokio::spawn(async move {
                while let Some(c) = queued.recv().await {
                    let Some(backups) = me.upgrade() else {
                        break;
                    };
                    backups
                        .send_changed(
                            c.destination.as_deref(),
                            c.phase,
                            c.job.as_deref(),
                            c.running.as_ref(),
                        )
                        .await;
                    drop(backups);
                    if let Some(sent) = c.sent {
                        let _ = sent.send(());
                    }
                }
            });
            queue
        });
        let _ = queue.send(Change {
            destination: destination.map(str::to_string),
            phase,
            job: job.map(str::to_string),
            running,
            sent,
        });
    }

    /// The run of `token` is the job `job`: `backup_changed` about its first destination
    /// getting ready, once, from whichever comes first, the call that submitted the job or the
    /// job once it has the lock. So a run's first change names its job, and comes before its
    /// others.
    fn announce(&self, token: u64, job: &str) {
        let mut slot = self.slot();
        self.announce_in(&mut slot, token, job);
    }

    /// [`Backups::announce`], with the slot held: a run's changes are queued under it, so in
    /// the order its slot saw them.
    fn announce_in(&self, slot: &mut Option<RunSlot>, token: u64, job: &str) {
        let Some(s) = slot
            .as_mut()
            .filter(|s| s.token == token && s.job.is_none())
        else {
            return;
        };
        s.job = Some(job.to_string());
        let (first, running) = (s.first.clone(), s.running.clone());
        self.queue_change(
            Some(&first),
            Some(Phase::Staging),
            Some(job),
            Some(running),
            None,
        );
    }

    /// Makes and publishes one `backup_changed`: the sending task's.
    async fn send_changed(
        &self,
        destination: Option<&str>,
        phase: Option<Phase>,
        job: Option<&str>,
        running: Option<&Running>,
    ) {
        match self.known("").await {
            Ok(known) => {
                let s = status::status(&known, running, self.now(), false);
                self.events.publish(
                    TOPIC,
                    json!({
                        "kind": "backup_changed",
                        "state": s.state,
                        "line": s.line,
                        "destination": destination,
                        "phase": phase.map(Phase::as_str),
                        "job": job,
                    }),
                );
            }
            Err(e) => {
                tracing::warn!(code = %e.code, "backup_changed couldn't be sent: the status can't be read");
            }
        }
    }

    /// A run that is out holds the lock, or a submitted one waits for its job.
    fn busy_now(&self) -> bool {
        self.slot().is_some() || self.shared.lock.is_held()
    }

    // -----------------------------------------------------------------------------------------
    // backup.destinations
    // -----------------------------------------------------------------------------------------

    /// What a destination must not share, and must have room for: `workspace` (its folder and
    /// local data folder), or with none the local data folder. `needed` is the bytes a backup
    /// would read, when they were measured already; else they are measured (a walk of the
    /// workspace) and given back as well.
    async fn protected(&self, workspace: Option<&WorkspaceRef>, needed: Option<u64>) -> Protected {
        let env = self.env.clone();
        let facts = self.setup.facts.clone();
        let workspace = workspace.map(|ws| {
            let local = env.workspace_local_dir_for(&ws.path, &ws.id).ok();
            (ws.path.clone(), local)
        });
        blocking(move || {
            let folder = workspace
                .as_ref()
                .map_or_else(|| env.local_dir(), |(root, _)| root.clone());
            let (location, disks) = (facts.protected)(&folder);
            let needed_bytes = needed.unwrap_or_else(|| {
                stage::backed_up_bytes(
                    &env,
                    workspace
                        .as_ref()
                        .map(|(root, local)| (root.as_path(), local.as_deref())),
                )
            });
            Protected {
                location,
                disks,
                needed_bytes,
            }
        })
        .await
    }

    /// The bytes measured for the add `call`, if any.
    fn needed_for(&self, call: Option<&CallKey>, take: bool) -> Option<u64> {
        let call = call?;
        let mut kept = self.needed.lock().unwrap_or_else(PoisonError::into_inner);
        let at = kept.iter().position(|(c, _)| c == call)?;
        let bytes = kept[at].1;
        if take {
            kept.remove(at);
        }
        Some(bytes)
    }

    fn keep_needed(&self, call: Option<&CallKey>, bytes: u64) {
        let Some(call) = call else { return };
        let mut kept = self.needed.lock().unwrap_or_else(PoisonError::into_inner);
        kept.retain(|(c, _)| c != call);
        if kept.len() >= NEEDED_KEPT {
            kept.remove(0);
        }
        kept.push((call.clone(), bytes));
    }

    async fn destinations(
        &self,
        workspace: Option<&WorkspaceRef>,
        trace_id: &str,
    ) -> Result<DestinationsResult, ErrorBody> {
        let records = self.records(trace_id)?;
        let volumes = self.volumes().await;
        let protected = self.protected(workspace, None).await;
        let taken: Vec<_> = records.iter().map(Record::drive).collect();
        let synced_by = self.setup.facts.synced_by.clone();
        let candidates = blocking(move || {
            drive::candidates(&protected, &taken, &volumes, |p: &Path| synced_by(p))
        })
        .await;
        Ok(DestinationsResult {
            destinations: records.iter().map(RecordView::from).collect(),
            candidates: candidates
                .into_iter()
                .map(|c| CandidateView {
                    volume_guid: c.volume.guid.clone(),
                    root: c.volume.root.display().to_string(),
                    label: c.volume.label.clone(),
                    free_bytes: c.volume.free_bytes,
                    why_not: c.why_not.as_ref().map(|w| w.code().to_string()),
                    provider: match &c.why_not {
                        Some(WhyNot::Synced(p)) => Some(p.name().to_string()),
                        _ => None,
                    },
                })
                .collect(),
        })
    }

    // -----------------------------------------------------------------------------------------
    // backup.list
    // -----------------------------------------------------------------------------------------

    async fn list(&self, args: ListArgs, trace_id: &str) -> Result<ListResult, ErrorBody> {
        let skip = offset_of(args.cursor.as_deref(), "backup.list", trace_id)?;
        let Some(record) = self
            .records(trace_id)?
            .into_iter()
            .find(|r| r.id == args.destination)
        else {
            return Err(invalid(
                "destination: no backup destination has this id.",
                trace_id,
            ));
        };
        // A run holds the lock through its retention, prune and check, whose restic lock a list
        // would meet (exit code 11), unlock and meet again: it waits for the run instead.
        if self.busy_now() {
            return Err(busy(trace_id));
        }
        let volumes = self.volumes().await;
        let Found::Here(repo) = drive::find(&record.drive(), &volumes) else {
            return Err(ErrorBody::new(
                &codes::BACKUP_DESTINATION_MISSING,
                run::missing_message(&record.label),
                trace_id,
            ));
        };
        if !matches!(self.shared.secrets.get(&entry(&record.id)), Ok(Some(_))) {
            return Err(ErrorBody::new(
                &codes::BACKUP_WRONG_PASSWORD,
                run::wrong_password_message(&record.label),
                trace_id,
            ));
        }
        let operation = self.shared.operations.open(&record.id, None);
        let restic = self.restic(RepoAddr::Folder(repo), &record.id, &operation);
        let (outcome, found) = blocking(move || {
            let mut found = Vec::new();
            let outcome = restic.run_unlocking(&["snapshots"], |m| {
                if let Message::Snapshots(s) = m {
                    found = s;
                }
            });
            (outcome, found)
        })
        .await;
        drop(operation);
        if let Some(e) = restic_error(outcome, &record.label, trace_id) {
            return Err(e);
        }
        let mut rows: Vec<(i64, BackupRow)> = found
            .into_iter()
            .map(|s| {
                let utc = s.time_utc();
                let row = BackupRow {
                    id: s.id.clone(),
                    time: utc.map_or_else(|| s.time.clone(), lil_schema::time::rfc3339),
                    workspace: s
                        .tags
                        .iter()
                        .find_map(|t| t.strip_prefix("ws-"))
                        .map(str::to_string),
                    tags: s.tags.clone(),
                    files: s.summary.as_ref().map(|x| x.total_files_processed),
                    bytes: s.summary.as_ref().map(|x| x.total_bytes_processed),
                };
                (utc.unwrap_or(i64::MIN), row)
            })
            .collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.0));
        let (backups, next_cursor) = offset_page(
            rows.into_iter().map(|(_, row)| row).collect(),
            skip,
            &["id", "time"],
        );
        Ok(ListResult {
            destination: record.id,
            backups,
            next_cursor,
        })
    }

    fn restic(&self, repo: RepoAddr, id: &str, operation: &secret::Operation) -> Restic {
        Restic::new(
            self.setup.restic_exe.clone(),
            repo,
            self.env.local_dir().join("cache").join("restic"),
            restic::password_command(&self.setup.lil_exe, id),
            self.setup.restic_env.clone(),
            operation,
        )
        .within(self.setup.restic_within)
    }

    // -----------------------------------------------------------------------------------------
    // backup.run
    // -----------------------------------------------------------------------------------------

    /// Takes the lock for a run to `destinations` and holds it in the slot: the token the job
    /// carries. `backup.busy` when a run is out.
    fn reserve(&self, first: &str, trace_id: &str) -> Result<u64, ErrorBody> {
        let mut slot = self.slot();
        if slot.is_some() {
            return Err(busy(trace_id));
        }
        let guard = self.shared.lock.try_take().ok_or_else(|| busy(trace_id))?;
        let token = new_token();
        *slot = Some(RunSlot {
            token,
            guard: Some(guard),
            running: Running {
                destination: first.to_string(),
                phase: Phase::Staging,
                percent: None,
            },
            first: first.to_string(),
            job: None,
        });
        Ok(token)
    }

    /// Lets the slot of `token` go (and the lock with it, unless its job holds it); whether it
    /// was that slot.
    fn release(&self, token: u64) -> bool {
        let mut slot = self.slot();
        if slot.as_ref().is_some_and(|s| s.token == token) {
            *slot = None;
            true
        } else {
            false
        }
    }

    /// The lock for the job of `token`: from its slot, or, for a job no call reserved for
    /// (none is out), taken now. `None`: another run is out.
    fn claim(&self, token: u64, first: &str) -> Option<BackupGuard> {
        let mut slot = self.slot();
        match slot.as_mut() {
            Some(s) if s.token == token => s.guard.take(),
            Some(_) => None,
            None => {
                let guard = self.shared.lock.try_take()?;
                *slot = Some(RunSlot {
                    token,
                    guard: None,
                    running: Running {
                        destination: first.to_string(),
                        phase: Phase::Staging,
                        percent: None,
                    },
                    first: first.to_string(),
                    job: None,
                });
                Some(guard)
            }
        }
    }

    /// The slot of `token` is at `phase` of `destination` now; whether that is a new phase or
    /// destination.
    fn moved_in(
        slot: &mut Option<RunSlot>,
        token: u64,
        destination: &str,
        phase: Phase,
        percent: Option<u8>,
    ) -> bool {
        let Some(s) = slot.as_mut().filter(|s| s.token == token) else {
            return false;
        };
        let moved = s.running.phase != phase || s.running.destination != destination;
        s.running = Running {
            destination: destination.to_string(),
            phase,
            percent,
        };
        moved
    }

    async fn run_tool(
        &self,
        ctx: &CallCtx,
        args: RunArgs,
    ) -> Result<(RunSubmitted, String), ErrorBody> {
        let trace = ctx.trace_id.as_str();
        owner_only(&ctx.session.caller, trace)?;
        let tag = args.tag.unwrap_or_else(|| TAG_MANUAL.to_string());
        if tag != TAG_MANUAL {
            return Err(invalid("tag: only manual can be given.", trace));
        }
        let records = self.records(trace)?;
        if records.is_empty() {
            return Err(ErrorBody::new(
                &codes::BACKUP_NO_DESTINATION,
                NO_DESTINATION,
                trace,
            ));
        }
        let destinations: Vec<String> = match args.destination {
            Some(d) if records.iter().any(|r| r.id == d) => vec![d],
            Some(_) => {
                return Err(invalid(
                    "destination: no backup destination has this id.",
                    trace,
                ));
            }
            None => records.iter().map(|r| r.id.clone()).collect(),
        };
        ctx.workspace()?;
        let token = self.reserve(&destinations[0], trace)?;
        let about = only(&destinations).map(str::to_string);
        let spec = JobSpec {
            kind: RUN_KIND,
            lane: Lane::Cpu,
            priority: Priority::for_caller(&ctx.session.caller, false),
            module: BACKUP_MODULE.to_string(),
            args: serde_json::to_value(JobArgs {
                destinations,
                tag,
                token,
            })
            .expect("the job's arguments serialise"),
            project: None,
            asset_id: None,
            doc_id: None,
            expected_secs: 0,
            expected_output_bytes: 0,
            vram_need_mib: None,
            engine: None,
            group: None,
            external_side_effects: false,
        };
        match ctx.jobs.submit(&ctx.job_caller(), spec).await {
            Ok(job) => {
                // A test may hold the call here, after its job started: it waits while the
                // fail point errs, for at most `SUBMITTED_HOLD`, then goes on (an armed action
                // that always errs never stalls the call).
                let _ = tokio::time::timeout(SUBMITTED_HOLD, async {
                    while self.fp.hit("backup.run_submitted").is_err() {
                        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
                    }
                })
                .await;
                self.announce(token, &job.job_id);
                let summary = format!("backup job {} is {}", job.job_id, job.status.wire());
                Ok((RunSubmitted { job }, summary))
            }
            Err(e) => {
                if self.release(token) {
                    // No job: the run is of none.
                    self.changed(about.as_deref(), None, None).await;
                }
                Err(e)
            }
        }
    }

    /// The job's one attempt (module docs): each destination in turn under one lock, the
    /// cancel checked before each.
    async fn run_job(&self, job: &JobCtx) -> Result<JobDone, JobFailure> {
        let trace = job.trace_id.as_str();
        let args: JobArgs = serde_json::from_value(job.spec.args.clone()).map_err(|e| {
            JobFailure::Final(ErrorBody::new(
                &codes::CORE_BUG,
                format!("backup.run's job arguments can't be read: {e}"),
                trace,
            ))
        })?;
        let Some(workspace) = job.workspace.as_ref().map(|w| w.ws.clone()) else {
            return Err(JobFailure::Final(ErrorBody::new(
                &codes::WORKSPACE_REQUIRED,
                "A backup is of the session's workspace, and the job has none.",
                trace,
            )));
        };
        let first = args.destinations.first().cloned().unwrap_or_default();
        let Some(guard) = self.claim(args.token, &first) else {
            return Err(JobFailure::Final(busy(trace)));
        };
        // Announced here too, so a job whose call's announcement comes late (it ended first)
        // still gives its first change before its others and its end.
        self.announce(args.token, job.id.as_str());
        let ended = self.each_destination(job, &args, &workspace, &guard).await;
        drop(guard);
        self.release(args.token);
        self.changed(only(&args.destinations), None, Some(job.id.as_str()))
            .await;
        let results = match ended {
            Ok(results) => results,
            Err(Cancelled) => return Err(JobFailure::Final(cancelled_error(trace))),
        };
        if results.iter().all(|r| r.backup_id.is_none())
            && let Some(first) = results.first()
        {
            let code = first.code.as_deref().unwrap_or(codes::BACKUP_TOOL.code);
            return Err(JobFailure::Final(ErrorBody::new(
                spec_of(code),
                first.message.clone().unwrap_or_default(),
                trace,
            )));
        }
        let rows: Vec<RunRow> = results.iter().map(RunRow::from).collect();
        Ok(JobDone {
            structured: json!({ "results": rows }),
            artifacts: Vec::new(),
            record: None,
            windows: Vec::new(),
        })
    }

    async fn each_destination(
        &self,
        job: &JobCtx,
        args: &JobArgs,
        workspace: &WorkspaceRef,
        guard: &BackupGuard,
    ) -> Result<Vec<RunResult>, Cancelled> {
        let cancel = CancellationToken::new();
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<(Phase, Option<u8>)>();
        let mut watch = job.cancel.clone();
        let mut results = Vec::new();
        for destination in &args.destinations {
            if cancel.is_cancelled() || *watch.borrow() {
                return Err(Cancelled);
            }
            // What the last destination's run said after it ended is about that one.
            while rx.try_recv().is_ok() {}
            self.progress(job, args.token, destination, Phase::Staging, None);
            let heard = tx.clone();
            let ctx = RunCtx {
                env: self.env.clone(),
                shared: self.shared.clone(),
                states: self.states.clone(),
                workspace: workspace.clone(),
                restic_exe: self.setup.restic_exe.clone(),
                lil_exe: self.setup.lil_exe.clone(),
                clock: self.clock.clone(),
                facts: self.setup.facts.clone(),
                restic_env: self.setup.restic_env.clone(),
                on_progress: Arc::new(move |phase, percent| {
                    let _ = heard.send((phase, percent));
                }),
                cancel: cancel.clone(),
                drain_within: self.setup.drain_within,
                restic_within: self.setup.restic_within,
                while_paused: self.setup.while_paused.clone(),
            };
            let run = run::backup_holding(ctx, guard.clone(), destination, &args.tag);
            tokio::pin!(run);
            let ended = loop {
                tokio::select! {
                    ended = &mut run => break ended,
                    Some((phase, percent)) = rx.recv() => {
                        self.progress(job, args.token, destination, phase, percent);
                    }
                    changed = watch.changed(), if !cancel.is_cancelled() => {
                        if changed.is_err() || *watch.borrow() {
                            cancel.cancel();
                        }
                    }
                }
            };
            results.push(ended?);
        }
        Ok(results)
    }

    /// A phase or percent the run heard: the job's phase and progress, and `backup_changed`
    /// when the phase or destination changed, queued: the run never waits for it (module docs,
    /// "Sending the changes").
    fn progress(
        &self,
        job: &JobCtx,
        token: u64,
        destination: &str,
        phase: Phase,
        percent: Option<u8>,
    ) {
        let moved = {
            let mut slot = self.slot();
            // Announced first, with the run as it was before this report.
            self.announce_in(&mut slot, token, job.id.as_str());
            let moved = Self::moved_in(&mut slot, token, destination, phase, percent);
            if moved {
                let running = slot.as_ref().map(|s| s.running.clone());
                self.queue_change(
                    Some(destination),
                    Some(phase),
                    Some(job.id.as_str()),
                    running,
                    None,
                );
            }
            moved
        };
        if moved {
            job.set_phase(phase.as_str());
        }
        if let Some(p) = percent {
            job.progress(u64::from(p), 100, None);
        }
    }

    // -----------------------------------------------------------------------------------------
    // backup.destination_add
    // -----------------------------------------------------------------------------------------

    /// Every refusal of `backup.destination_add`, before anything is written (Appendix L).
    /// `call` is the call's idempotency scope and key: the bytes a backup would read are
    /// measured once for it, when it asks, and taken (`last`) by its body.
    async fn plan_add(
        &self,
        caller: &CallerKind,
        workspace: Option<&WorkspaceRef>,
        args: &AddArgs,
        call: Option<&CallKey>,
        last: bool,
        trace_id: &str,
    ) -> Result<AddPlan, ErrorBody> {
        owner_only(caller, trace_id)?;
        if args.kind != KIND_DRIVE {
            return Err(invalid("kind: only drive can be given.", trace_id));
        }
        if let Some(label) = &args.label
            && !records::valid_label(label)
        {
            return Err(invalid(
                "label: 1 to 64 characters, with no control character.",
                trace_id,
            ));
        }
        let records = self.records(trace_id)?;
        if records
            .iter()
            .any(|r| r.volume_guid.eq_ignore_ascii_case(&args.volume_guid))
        {
            return Err(invalid(
                "volume_guid: that drive holds a backup destination already.",
                trace_id,
            ));
        }
        let volumes = self.volumes().await;
        let Some(volume) = volumes
            .into_iter()
            .find(|v| v.guid.eq_ignore_ascii_case(&args.volume_guid))
        else {
            return Err(invalid(
                "volume_guid: no connected drive has this volume GUID.",
                trace_id,
            ));
        };
        let protected = self.protected(workspace, self.needed_for(call, last)).await;
        if !last {
            self.keep_needed(call, protected.needed_bytes);
        }
        let synced_by = self.setup.facts.synced_by.clone();
        let checked = volume.clone();
        let why_not = blocking(move || {
            drive::candidates(&protected, &[], &[checked], |p: &Path| synced_by(p))
                .into_iter()
                .next()
                .and_then(|c| c.why_not)
        })
        .await;
        if let Some(why) = why_not {
            return Err(refusal(&why, trace_id));
        }
        let label = args
            .label
            .clone()
            .or_else(|| Some(volume.label.clone()).filter(|l| records::valid_label(l)))
            .unwrap_or_else(|| DEFAULT_LABEL.to_string());
        Ok(AddPlan {
            volume,
            label,
            first: records.into_iter().next(),
        })
    }

    async fn add_facts(
        &self,
        caller: &CallerKind,
        workspace: Option<&WorkspaceRef>,
        args: &Value,
        call: Option<&CallKey>,
        trace_id: &str,
    ) -> Result<Option<ConfirmFacts>, ErrorBody> {
        let args: AddArgs = serde_json::from_value(args.clone())
            .map_err(|e| invalid(format!("invalid arguments: {e}"), trace_id))?;
        let plan = self
            .plan_add(caller, workspace, &args, call, false, trace_id)
            .await?;
        Ok(Some(ConfirmFacts::BackupAdd(BackupAddFacts {
            volume_guid: plan.volume.guid.clone(),
            root: plan.volume.root.display().to_string(),
            volume_label: plan.volume.label.clone(),
            label: plan.label,
            free_bytes: plan.volume.free_bytes,
            new_password: plan.first.is_none(),
            sheet_to: if matches!(caller, CallerKind::Cli) {
                SheetTo::Terminal
            } else {
                SheetTo::Panel
            },
        })))
    }

    async fn add(&self, ctx: &CallCtx, args: AddArgs) -> Result<(AddResult, String), ErrorBody> {
        let trace = ctx.trace_id.as_str();
        // Before anything: the undo of an add that made the password lives with its call, which
        // only a key tells apart (the dispatcher refuses a write without one first).
        let call = add_call(ctx)?;
        let workspace = ctx.workspace.as_ref().map(|w| w.ws.clone());
        // One change of the destinations at a time, and the checks made again under it: an add
        // that waited for another finds that one's destination, and takes its password.
        let changing = self.changing.clone().lock_owned().await;
        let plan = self
            .plan_add(
                &ctx.session.caller,
                workspace.as_ref(),
                &args,
                Some(&call),
                true,
                trace,
            )
            .await?;
        let password = match &plan.first {
            None => secret::new_password(),
            Some(first) => match self.shared.secrets.get(&entry(&first.id)) {
                Ok(Some(password)) => password,
                Ok(None) => {
                    return Err(ErrorBody::new(
                        &codes::BACKUP_WRONG_PASSWORD,
                        run::wrong_password_message(&first.label),
                        trace,
                    ));
                }
                Err(e) => {
                    return Err(ErrorBody::new(
                        &codes::STORE_IO,
                        format!(
                            "The backup password can't be read from Credential Manager: {}",
                            e.0
                        ),
                        trace,
                    ));
                }
            },
        };
        let taken = self.records(trace)?;
        let id = records::new_id(&taken);
        // An existing `LILITH-Backups` folder is left as it is, even when empty.
        let existed = {
            let backups = plan.volume.root.join(BACKUPS_FOLDER);
            blocking(move || lil_platform::fs::long_path(&backups).is_dir()).await
        };
        let record = self
            .make_repository(&plan, &id, &password, existed, trace)
            .await?;
        if let Err(e) = records::add(&self.env, &record, &self.fp).await {
            self.undo(&plan.volume.root, Some(&record.repo_id), &id, existed)
                .await;
            return Err(e.to_error(trace));
        }
        if let Err(e) = self.shared.secrets.set(&entry(&id), &password) {
            if let Err(e) = records::remove(&self.env, &id, &self.fp).await {
                tracing::error!(destination = %id, error = %e, "a backup destination whose password couldn't be saved couldn't be forgotten");
            }
            self.undo(&plan.volume.root, Some(&record.repo_id), &id, existed)
                .await;
            return Err(ErrorBody::new(
                &codes::STORE_IO,
                format!(
                    "The backup password can't be saved in Credential Manager: {}",
                    e.0
                ),
                trace,
            ));
        }
        tracing::info!(destination = %id, new_password = plan.first.is_none(), "a backup drive was added");
        let recovery_sheet = plan.first.is_none().then(|| {
            let grouped = password.grouped();
            RecoverySheet {
                text: sheet_text(&self.made_date(), &grouped),
                password: grouped.to_string(),
            }
        });
        drop(password);
        if recovery_sheet.is_some() {
            // Held until the call's answer is settled ([`Backups::finish_add`]), and undone by
            // its drop if the call ends first.
            ctx.hold.put(UnsavedAdd {
                backups: self
                    .me
                    .upgrade()
                    .expect("the backup tools outlive their calls"),
                undo: Some(AddUndo {
                    id: id.clone(),
                    label: record.label.clone(),
                    root: plan.volume.root.clone(),
                    repo_id: record.repo_id.clone(),
                    existed,
                    _changing: changing,
                }),
            });
        } else {
            drop(changing);
        }
        self.changed(Some(&id), None, None).await;
        let summary = format!("Added {} as a backup drive.", record.label);
        Ok((
            AddResult {
                destination: RecordView::from(&record),
                recovery_sheet,
            },
            summary,
        ))
    }

    /// At the end of every `backup.destination_add` call that reached the dispatcher's stages
    /// ([`ToolMeta::finished`]), with what that call's own add left in its hold: none for
    /// another call's ask or refusal, nor for an add that took an existing password. Its answer
    /// reached its caller with the sheet and was stored: the add stands and the lock goes.
    /// Else (the row couldn't be finished, or the answer was cut) nobody would see the sheet,
    /// and every later drive would inherit a password nobody has: the add is undone as a
    /// failed add is (its record, its entry, its folders), and the caller is told to add the
    /// drive again. `None`: the answer stands.
    async fn finish_add(&self, call: FinishedCall) -> Option<Outcome<ToolOutput>> {
        let undo = call.hold.take::<UnsavedAdd>()?.settle()?;
        let sheet_sent = call.output.as_ref().is_some_and(|o| {
            o.structured
                .get("recovery_sheet")
                .is_some_and(Value::is_object)
        });
        if call.saved && sheet_sent {
            return None;
        }
        tracing::warn!(destination = %undo.id, "a new backup drive's recovery sheet would never be seen: the add is undone");
        if !self.undo_add(&undo).await {
            return None;
        }
        Some(Outcome::Error {
            error: ErrorBody::new(
                &codes::STATE_UNAVAILABLE,
                format!(
                    "Nothing was added. Add {} as a backup drive again.",
                    undo.label
                ),
                call.trace_id.as_str(),
            ),
        })
    }

    /// Undoes an add that made the password: its record, then its entry and folders (a record
    /// that can't be removed keeps its entry too); whether it was undone.
    async fn undo_add(&self, undo: &AddUndo) -> bool {
        let id = undo.id.as_str();
        if let Err(e) = records::remove(&self.env, id, &self.fp).await {
            tracing::error!(destination = %id, error = %e, "the add whose sheet would never be seen couldn't be undone: its record stays");
            return false;
        }
        if let Err(e) = self.shared.secrets.remove(&entry(id)) {
            tracing::error!(destination = %id, error = %e.0, "an undone add's password entry couldn't be removed");
        }
        self.undo(&undo.root, Some(&undo.repo_id), id, undo.existed)
            .await;
        self.changed(Some(id), None, None).await;
        true
    }

    /// "19 December 2026": today's local date.
    fn made_date(&self) -> String {
        let utc = self.clock.utc_now();
        let local = self.now() + i64::from(self.clock.local_offset_secs(utc));
        let date = lil_schema::time::date(local);
        let mut parts = date.split('-');
        let (y, m, d) = (
            parts.next().unwrap_or_default(),
            parts
                .next()
                .and_then(|m| m.parse::<usize>().ok())
                .unwrap_or(1),
            parts
                .next()
                .and_then(|d| d.parse::<u32>().ok())
                .unwrap_or(1),
        );
        const MONTHS: [&str; 12] = [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ];
        format!("{d} {} {y}", MONTHS[m.clamp(1, 12) - 1])
    }

    /// `restic init` in a new folder under `<root>\LILITH-Backups\`, named for the repository id
    /// restic reports, with the marker written: the record to save. A step that fails undoes
    /// the earlier ones.
    async fn make_repository(
        &self,
        plan: &AddPlan,
        id: &str,
        password: &Secret,
        existed: bool,
        trace: &str,
    ) -> Result<Record, ErrorBody> {
        let root = plan.volume.root.clone();
        let backups = root.join(BACKUPS_FOLDER);
        let temp = adding::temp_folder(&backups, id);
        let made = {
            let (backups, temp) = (backups.clone(), temp.clone());
            blocking(move || {
                fsops::ensure_dir(&backups).and_then(|()| fsops::create_dir_new(&temp))
            })
            .await
        };
        if let Err(e) = made {
            self.undo(&root, None, id, existed).await;
            return Err(io_error(
                "The backup folder can't be made on the drive",
                &e,
                trace,
            ));
        }
        let operation = self.shared.operations.open(id, Some(password.clone()));
        let restic = self.restic(RepoAddr::Folder(temp.clone()), id, &operation);
        let (outcome, repo_id) = blocking(move || {
            let mut repo_id = None;
            let outcome = restic.run_unlocking(&["init"], |m| {
                if let Message::Initialized { id } = m {
                    repo_id = Some(id);
                }
            });
            (outcome, repo_id)
        })
        .await;
        drop(operation);
        if let Some(e) = restic_error(outcome, &plan.label, trace) {
            self.undo(&root, None, id, existed).await;
            return Err(e);
        }
        let Some(repo_id) =
            repo_id.filter(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_hexdigit()))
        else {
            self.undo(&root, None, id, existed).await;
            return Err(ErrorBody::new(
                &codes::BACKUP_TOOL,
                run::tool_message("it didn't report the new repository's id"),
                trace,
            ));
        };
        let created = lil_schema::time::rfc3339(self.now());
        let marker = serde_json::to_vec(&Marker {
            id: id.to_string(),
            repo_id: repo_id.clone(),
            created: created.clone(),
        })
        .expect("a marker serialises");
        let repo = backups.join(&repo_id);
        // The rename first, on its own: until it has worked, a folder named `repo_id` isn't this
        // add's (one already there makes it fail), so the undo leaves it alone.
        let moved = {
            let (temp, repo) = (temp.clone(), repo.clone());
            blocking(move || fsops::move_new(&temp, &repo)).await
        };
        if let Err(e) = moved {
            self.undo(&root, None, id, existed).await;
            return Err(io_error(
                "The new backups' folder can't be set up on the drive",
                &e,
                trace,
            ));
        }
        let marked = {
            let fp = self.fp.clone();
            blocking(move || {
                fsops::write_new_file(&repo.join(MARKER_FILE), MARKER_TEMP, &marker, &fp)
            })
            .await
        };
        if let Err(e) = marked {
            self.undo(&root, Some(&repo_id), id, existed).await;
            return Err(io_error(
                "The new backups' folder can't be set up on the drive",
                &e,
                trace,
            ));
        }
        Ok(Record {
            id: id.to_string(),
            label: plan.label.clone(),
            created,
            repo_id: repo_id.clone(),
            volume_guid: plan.volume.guid.clone(),
            marker: id.to_string(),
            path: records::repository_path(&repo_id),
        })
    }

    /// Removes what an add made under `root`: its temp folder, the repository folder `repo_id`
    /// when it got that far, and `LILITH-Backups` when the add made it (`!existed`) and it is
    /// left empty. Never another repository.
    async fn undo(&self, root: &Path, repo_id: Option<&str>, id: &str, existed: bool) {
        let (root, repo_id, owned) = (
            root.to_path_buf(),
            repo_id.map(str::to_string),
            id.to_string(),
        );
        let gone = blocking(move || adding::undo(&root, &owned, repo_id.as_deref(), existed)).await;
        if !gone {
            tracing::warn!(
                destination = id,
                "a failed backup drive add couldn't remove its new folder"
            );
        }
    }

    // -----------------------------------------------------------------------------------------
    // backup.destination_remove
    // -----------------------------------------------------------------------------------------

    fn plan_remove(
        &self,
        caller: &CallerKind,
        id: &str,
        trace_id: &str,
    ) -> Result<Record, ErrorBody> {
        owner_only(caller, trace_id)?;
        if self.busy_now() {
            return Err(busy(trace_id));
        }
        self.records(trace_id)?
            .into_iter()
            .find(|r| r.id == id)
            .ok_or_else(|| invalid("id: no backup destination has this id.", trace_id))
    }

    async fn remove(
        &self,
        ctx: &CallCtx,
        args: RemoveArgs,
    ) -> Result<(RemoveResult, String), ErrorBody> {
        let trace = ctx.trace_id.as_str();
        let record = self.plan_remove(&ctx.session.caller, &args.id, trace)?;
        let _changing = self.changing.lock().await;
        // Held while the record goes, so no run starts meanwhile.
        let guard = {
            let slot = self.slot();
            if slot.is_some() {
                return Err(busy(trace));
            }
            self.shared.lock.try_take().ok_or_else(|| busy(trace))?
        };
        let removed = records::remove(&self.env, &record.id, &self.fp)
            .await
            .map_err(|e| e.to_error(trace))?;
        if !removed {
            return Err(invalid("id: no backup destination has this id.", trace));
        }
        if let Err(e) = self.shared.secrets.remove(&entry(&record.id)) {
            tracing::warn!(destination = %record.id, error = %e.0, "a removed backup destination's password entry couldn't be removed");
        }
        drop(guard);
        tracing::info!(destination = %record.id, "a backup drive was removed; its backups stay on it");
        self.changed(Some(&record.id), None, None).await;
        let summary = format!(
            "{} is no longer a backup drive; its backups stay on it.",
            record.label
        );
        Ok((RemoveResult { id: record.id }, summary))
    }
}

/// The refusal for a drive that can't hold backups (Appendix L `backup.destination_add`).
fn refusal(why: &WhyNot, trace_id: &str) -> ErrorBody {
    match why {
        WhyNot::SameDisk => ErrorBody::new(
            &codes::BACKUP_SAME_DISK,
            "A backup can't live on the disk it protects",
            trace_id,
        ),
        WhyNot::Synced(p) => {
            let mut e = ErrorBody::new(
                &codes::BACKUP_SYNCED_FOLDER,
                format!(
                    "This folder is synced by {}: a backup can't live there",
                    p.name()
                ),
                trace_id,
            );
            e.data = Some(json!({ "provider": p.name() }));
            e
        }
        WhyNot::NoRoom => ErrorBody::new(
            &codes::STORE_DISK_FULL,
            "Not enough free space for a first backup",
            trace_id,
        ),
        WhyNot::NotFixedOrRemovable => invalid(
            "Backups need a drive in or plugged into this PC, not a network or disc drive",
            trace_id,
        ),
    }
}

/// The error a restic call's `outcome` is, if it is one (Appendix L "restic's exit codes").
fn restic_error(outcome: restic::Outcome, label: &str, trace_id: &str) -> Option<ErrorBody> {
    let (spec, message) = match outcome {
        restic::Outcome::Ok => return None,
        restic::Outcome::NoRepo => (
            &codes::BACKUP_DESTINATION_MISSING,
            run::missing_message(label),
        ),
        restic::Outcome::WrongPassword => (
            &codes::BACKUP_WRONG_PASSWORD,
            run::wrong_password_message(label),
        ),
        restic::Outcome::Failed { message } => (&codes::BACKUP_TOOL, run::tool_message(&message)),
        restic::Outcome::Cancelled | restic::Outcome::Partial(_) | restic::Outcome::Locked => (
            &codes::BACKUP_TOOL,
            run::tool_message("it ended with an exit code it shouldn't have here"),
        ),
    };
    Some(ErrorBody::new(spec, message, trace_id))
}

/// `store.io` for a file step on the drive, its error's kind only (no path).
fn io_error(what: &str, e: &std::io::Error, trace_id: &str) -> ErrorBody {
    let spec = if matches!(e.raw_os_error(), Some(112 | 39)) {
        &codes::STORE_DISK_FULL
    } else {
        &codes::STORE_IO
    };
    ErrorBody::new(spec, format!("{what}: {}.", e.kind()), trace_id)
}

/// The recovery sheet's text (Appendix L), made on `made`.
fn sheet_text(made: &str, grouped: &str) -> String {
    [
        "LILITH backup recovery sheet".to_string(),
        format!("Made {made}"),
        format!("Password: {grouped}"),
        "This password opens every backup LILITH made on this PC. Without it no backup can be \
         restored, and nobody can recover it for you, LILITH included."
            .to_string(),
        "Keep this sheet away from this PC: print it, or save it somewhere that is neither this \
         PC nor the backup drive."
            .to_string(),
        "To use your backups on another PC, or after reinstalling: install LILITH, connect the \
         backup drive, run lil backup reconnect and type this password."
            .to_string(),
    ]
    .join("\n")
}

/// What `backup.destination_add`'s idempotency row keeps: the answer with `recovery_sheet:
/// null`, so a retry with its key never gives the words again (Appendix L).
fn without_sheet(out: &ToolOutput) -> ToolOutput {
    let mut kept = out.clone();
    if let Some(map) = kept.structured.as_object_mut()
        && map.contains_key("recovery_sheet")
    {
        map.insert("recovery_sheet".to_string(), Value::Null);
    }
    kept
}

/// `backup.run`'s job, and its completion (module docs).
#[derive(Debug, Clone)]
pub struct RunJob(Arc<Backups>);

impl RunJob {
    pub fn new(backups: &Arc<Backups>) -> Arc<RunJob> {
        Arc::new(RunJob(backups.clone()))
    }
}

impl JobHandler for RunJob {
    fn kind(&self) -> &'static str {
        RUN_KIND
    }

    fn run<'a>(&'a self, job: &'a JobCtx) -> JobFuture<'a, Result<JobDone, JobFailure>> {
        Box::pin(self.0.run_job(job))
    }

    fn cancel_in_engine<'a>(&'a self, _job: &'a JobCtx) -> JobFuture<'a, ()> {
        Box::pin(std::future::ready(()))
    }
}

impl JobCompletion for RunJob {
    /// A `backup.run` job that ended without running (cancelled while it waited) lets its
    /// slot, and the lock, go.
    fn completed<'a>(
        &'a self,
        job: &'a JobCtx,
        _outcome: &'a Outcome<ToolOutput>,
        _done: Option<&'a JobDone>,
    ) -> JobFuture<'a, ()> {
        Box::pin(async move {
            if job.spec.kind != RUN_KIND {
                return;
            }
            let Ok(args) = serde_json::from_value::<JobArgs>(job.spec.args.clone()) else {
                return;
            };
            if self.0.release(args.token) {
                self.0
                    .changed(only(&args.destinations), None, Some(job.id.as_str()))
                    .await;
            }
        })
    }
}

/// Registers the six backup tools on `reg` (module docs).
pub fn register_backup_tools(reg: &mut Registry, backups: &Arc<Backups>) {
    let b = backups.clone();
    reg.register(typed_tool(
        "backup.status",
        "The backup state: its status line, each backup destination (last backup, last run, \
         seen or not) and the run that is out. Paths of unread files only for ui and cli.",
        EffectClass::Read,
        BACKUP_MODULE,
        move |ctx, _args: NoArgs| {
            let b = b.clone();
            Box::pin(async move {
                let s = b
                    .status(is_owner(&ctx.session.caller), &ctx.trace_id)
                    .await?;
                let summary = s.line.clone();
                Ok((s, summary))
            })
        },
    ));

    let b = backups.clone();
    reg.register(typed_tool(
        "backup.destinations",
        "The backup destinations, and the connected drives that could be one (with why not).",
        EffectClass::Read,
        BACKUP_MODULE,
        move |ctx, _args: NoArgs| {
            let b = b.clone();
            Box::pin(async move {
                let workspace = ctx.workspace.as_ref().map(|w| w.ws.clone());
                let r = b.destinations(workspace.as_ref(), &ctx.trace_id).await?;
                let summary = format!(
                    "{} destination(s), {} other drive(s)",
                    r.destinations.len(),
                    r.candidates.len()
                );
                Ok((r, summary))
            })
        },
    ));

    let b = backups.clone();
    reg.register(typed_tool(
        "backup.list",
        "The backups on one destination, newest first, paged. Reads the drive's repository.",
        EffectClass::Read,
        BACKUP_MODULE,
        move |ctx, args: ListArgs| {
            let b = b.clone();
            Box::pin(async move {
                let r = b.list(args, &ctx.trace_id).await?;
                let summary = format!("{} backup(s) listed", r.backups.len());
                Ok((r, summary))
            })
        },
    ));

    let b = backups.clone();
    reg.register(typed_tool(
        "backup.run",
        "Backs up the session's workspace to one destination, or to each in turn: a job. For \
         ui and cli callers only.",
        EffectClass::Write,
        BACKUP_MODULE,
        move |ctx, args: RunArgs| {
            let b = b.clone();
            Box::pin(async move { b.run_tool(ctx, args).await })
        },
    ));

    let b = backups.clone();
    let facts_b = backups.clone();
    let finish_b = backups.clone();
    reg.register_with(
        typed_tool(
            "backup.destination_add",
            "Adds a connected drive as a backup destination: makes the backup password on first \
             use, the repository and its marker. Asks every caller; ui and cli only.",
            EffectClass::Write,
            BACKUP_MODULE,
            move |ctx, args: AddArgs| {
                let b = b.clone();
                Box::pin(async move { b.add(ctx, args).await })
            },
        ),
        ToolMeta {
            confirm_policy: ConfirmPolicy::EveryCaller,
            touches: Vec::new(),
            facts: Some(facts_fn(move |input| {
                let b = facts_b.clone();
                Box::pin(async move {
                    let workspace = input.session.workspace.clone();
                    let call = input.idem.map(|i| (i.scope.to_string(), i.key.to_string()));
                    b.add_facts(
                        &input.session.caller,
                        workspace.as_ref(),
                        input.args,
                        call.as_ref(),
                        "",
                    )
                    .await
                })
            })),
            stored: Some(without_sheet),
            finished: Some(Arc::new(move |call| {
                let b = finish_b.clone();
                Box::pin(async move { b.finish_add(call).await })
            })),
        },
    );

    let b = backups.clone();
    let facts_b = backups.clone();
    reg.register_with(
        typed_tool(
            "backup.destination_remove",
            "Forgets a backup destination and its password entry; its backups stay on the \
             drive. Asks every caller; ui and cli only.",
            EffectClass::Write,
            BACKUP_MODULE,
            move |ctx, args: RemoveArgs| {
                let b = b.clone();
                Box::pin(async move { b.remove(ctx, args).await })
            },
        ),
        ToolMeta {
            confirm_policy: ConfirmPolicy::EveryCaller,
            touches: Vec::new(),
            facts: Some(facts_fn(move |input| {
                let b = facts_b.clone();
                Box::pin(async move {
                    let args: RemoveArgs = serde_json::from_value(input.args.clone())
                        .map_err(|e| invalid(format!("invalid arguments: {e}"), ""))?;
                    let record = b.plan_remove(&input.session.caller, &args.id, "")?;
                    Ok(Some(ConfirmFacts::BackupRemove(BackupRemoveFacts {
                        id: record.id,
                        label: record.label,
                    })))
                })
            })),
            stored: None,
            finished: None,
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sheet's lines are Appendix L's, the password in groups of 4.
    #[test] // spec: OPS-050
    fn the_recovery_sheet_reads_as_the_appendix() {
        let grouped = Secret::new("A".repeat(52)).grouped();
        let text = sheet_text("19 December 2026", &grouped);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 6);
        assert_eq!(lines[0], "LILITH backup recovery sheet");
        assert_eq!(lines[1], "Made 19 December 2026");
        assert_eq!(lines[2], format!("Password: {}", ["AAAA"; 13].join(" ")));
        assert!(lines[3].starts_with("This password opens every backup LILITH made on this PC."));
        assert!(lines[5].ends_with("run lil backup reconnect and type this password."));
    }

    /// `{:?}` of the sheet, or of an answer holding it, never shows the password or the words.
    #[test] // spec: OPS-050
    fn debug_never_shows_the_sheet() {
        let grouped = Secret::new("B".repeat(52)).grouped().to_string();
        let added = AddResult {
            destination: RecordView {
                id: "dst_0123abcd".into(),
                kind: KIND_DRIVE.into(),
                label: "Blue".into(),
                created: "2026-12-19T10:00:00Z".into(),
                repo_id: "5f1e".into(),
                volume_guid: "{g}".into(),
                marker: "dst_0123abcd".into(),
                path: records::repository_path("5f1e"),
            },
            recovery_sheet: Some(RecoverySheet {
                text: sheet_text("19 December 2026", &grouped),
                password: grouped.clone(),
            }),
        };
        let shown = format!("{added:?}");
        assert!(shown.contains("dst_0123abcd"), "{shown}");
        assert!(!shown.contains("BBBB"), "{shown}");
        assert!(!shown.contains("recovery sheet"), "{shown}");
    }

    /// The stored outcome keeps everything but the sheet, which is `null`.
    #[test] // spec: OPS-050
    fn the_stored_outcome_has_no_sheet() {
        let out = ToolOutput {
            structured: json!({"destination": {"id": "dst_0123abcd"}, "recovery_sheet": {"password": "x", "text": "y"}}),
            artifacts: Vec::new(),
            summary_text: "Added".into(),
        };
        let kept = without_sheet(&out);
        assert_eq!(
            kept.structured,
            json!({"destination": {"id": "dst_0123abcd"}, "recovery_sheet": null})
        );
        assert_eq!(kept.summary_text, "Added");
    }
}
