//! The diagnostics checks (QA-108, PDF-R10; Appendix M "Diagnostics checks"): one registry of
//! named checks, each with an id, its code (`check.<id>`), a severity, when it runs, whether it
//! needs a running engine, and how often it may run by itself.
//!
//! - **The checks** ([`registry`]) are `workspace.doctor`'s, by the same ids
//!   ([`CHECK_IDS`]); each runs in the default workspace as `workspace.doctor {fix: false}`
//!   does ([`DoctorChecks`]), so it changes nothing, and every git command it runs carries
//!   `GIT_OPTIONAL_LOCKS=0` and `--no-optional-locks`. The cheap ones run at start and when
//!   idle ([`Runs::Start`]); those that read the whole workspace or its history only when idle
//!   ([`Runs::Idle`]). The backup checks ([`BACKUP_CHECK_IDS`]; Appendix L) open no drive and run
//!   at start and when idle too, but for `backup.drive`: opening a drive's backups wakes it,
//!   writes the tool's lock files there and can take minutes, so that runs only when asked
//!   ([`Runs::DoctorOnly`]). It stands for each drive's, `backup.drive.<destination id>`, by which
//!   one is listed, run and has its finding; the finding of a drive that isn't listed any more is
//!   not checked any more ([`super::findings`]), and its check is `skipped`. Two are the core's
//!   own, both at start and when idle: `git_floor`
//!   (OPS-006; [`git_floor_of`]) reads `git version` and `git lfs version` at each run and
//!   fails below Git [`GIT_FLOOR`] or git-lfs [`GIT_LFS_FLOOR`] (or when either is missing); it
//!   only reports, as every check does, and the upgrade stays OPS-007's offer, made only after
//!   you confirm. On a test channel `LIL_TEST_GIT_VERSIONS` gives it fixed versions instead
//!   ([`CheckSources::git_versions`]), so no test depends on the machine's Git. `torch_build` (IMG-116; [`torch_build_of`]) reads ComfyUI's PyTorch build
//!   from `/system_stats` at each run and fails for a CUDA build below [`CUDA_FLOOR`] and for
//!   a build without CUDA; it needs the engine.
//! - **A run** ([`Diagnostics::run_check`]): one check at a time (a drive's takes a turn of its
//!   own, one drive at a time, as it can take minutes), each inside an `internal`
//!   span (its 10 s budget, so an overrun publishes `slow_operation`). A `problem` opens or
//!   adds to the finding of its code at `check:<id>`, and so does an `info` of a check whose
//!   code doesn't need you ([`Severity::Info`]): an `info` never opens a finding that needs
//!   you. `ok`, `fixed`, and an `info` of a check whose code needs you, pass: an open finding
//!   of the check becomes `verified_fixed` (QA-114). `skipped` (a check that couldn't start, or
//!   couldn't look at what it checks) does neither, nor does a `warning` (you should act, but
//!   nothing fails). A workspace check's finding names the
//!   workspace, as its place, `check:<id>`, doesn't. Each run publishes one
//!   `check_ran {check, state, finding?}` on the `diagnostics` topic; a run that isn't
//!   `skipped` writes the check's heartbeat (`heartbeats`: its last counted run, kept across
//!   restarts). The span ends when the run does, also when a drain drops it mid-run. Once the
//!   checks run by themselves, one not tried (`skipped` counts as tried) for twice its interval
//!   of quiet time (quiet for [`IDLE_AFTER`] with an app connected) is late
//!   ([`super::health`]).
//! - **`workspace.doctor`'s results** (and so `lil doctor`'s): each check it reports that
//!   passes verifies that check's open finding, through `tools`' [`DoctorResults`] slot. It
//!   opens one only for a `problem` of a check that never runs by itself
//!   ([`Runs::DoctorOnly`]): nothing else would. Only a pass in the default workspace counts,
//!   as the findings are about it, but for the backup tool, the list of drives and the drives,
//!   which belong to no workspace. Two results of the backup checks count as another state
//!   than they print, for their finding only, here and in a run of the check: a drive whose
//!   record of its backups can't be read is `skipped`, as `backup.age` tells it (with no default
//!   workspace, which only a run of the check can meet, it can't, so it counts as the `problem`
//!   it is), and a list of drives that could be read is `ok`, empty or not.
//! - **By themselves** ([`run_by_themselves`]): at the core's start and when an app says hello,
//!   the [`Runs::Start`] checks; when the core has been quiet for [`IDLE_AFTER`] with an app
//!   connected (the lifecycle's quiet signal), the [`Runs::Start`] and [`Runs::Idle`] ones. A
//!   check runs by itself at most every [`CHECK_INTERVAL`], counted from its last run that
//!   started. One that couldn't start (no default workspace, one that can't be opened or whose
//!   folder can't be listed, or the engine it needs is stopped) is tried again at a later pass,
//!   at most every [`RETRY_SKIPPED`]; one that did its work and gave `skipped` waits its
//!   interval like any other. The checks of one pass share what they read ([`SharedReads`]):
//!   checks computed together are computed once, unless another run or a `workspace.doctor`
//!   report came in between. A last run later than now (the wall clock went back) makes it due.
//!   Reading the quiet signal is not activity, and a check starts no call and holds no
//!   blocker, so the checks never keep the core running (ARCH-020). `diagnostics.check_run`
//!   and `lil doctor --check` run one whenever asked.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};
use std::time::Duration;

use lil_protocol::{CodeSpec, SpanKind, SpanStatus, codes, codes_meta};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::envrecord::NOT_INSTALLED;
use super::store::{HeartbeatRow, Row, ms};
use super::{Component, DIAGNOSTICS_TOPIC, Diagnostics, Finding, Place, lock};
use crate::engines::comfyui::client::TorchBuild;
use crate::events::EventBus;
use crate::events::span::Span;
use crate::store::git_config::{GIT_FLOOR, GIT_RUN_LIMIT, GitRunError, run_git_whole};
use crate::telemetry::format_ts;
pub use crate::tools::doctor_tools::{BACKUP_CHECK_IDS, CHECK_IDS};
use crate::tools::{DoctorCheck, DoctorChecks, DoctorResults, SharedReads};

/// How often each check runs by itself at most (Appendix M "Values").
pub const CHECK_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
/// How long the core must be quiet, with an app connected, before the idle checks run
/// (Appendix M "Values", idle).
pub const IDLE_AFTER: Duration = Duration::from_secs(5 * 60);

/// When a check runs by itself (Appendix M).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Runs {
    /// At app start and when idle.
    Start,
    /// When idle.
    Idle,
    /// Only from `lil doctor`, `diagnostics.check_run` or a fix.
    DoctorOnly,
}

/// A check's severity: whether its code's findings need you (`codes_meta`'s `needs_you`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Its finding needs you; an `info` of it opens none.
    Problem,
    /// Its only failing state is `info`: a finding that doesn't need you.
    Info,
}

/// A check run's state: `workspace.doctor`'s.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CheckState {
    Ok,
    Fixed,
    Problem,
    /// You should act, but nothing fails.
    Warning,
    /// A neutral fact.
    Info,
    Skipped,
}

impl CheckState {
    /// The wire word.
    pub fn as_str(self) -> &'static str {
        match self {
            CheckState::Ok => "ok",
            CheckState::Fixed => "fixed",
            CheckState::Problem => "problem",
            CheckState::Warning => "warning",
            CheckState::Info => "info",
            CheckState::Skipped => "skipped",
        }
    }

    /// `workspace.doctor`'s state word; an unknown word is `problem`.
    fn of(word: &str) -> CheckState {
        match word {
            "ok" => CheckState::Ok,
            "fixed" => CheckState::Fixed,
            "warning" => CheckState::Warning,
            "info" => CheckState::Info,
            "skipped" => CheckState::Skipped,
            _ => CheckState::Problem,
        }
    }
}

/// One check run's result, `workspace.doctor`'s shape (`{id, state, detail}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CheckResult {
    pub id: String,
    pub state: CheckState,
    pub detail: String,
}

/// What an own check's run returns.
pub type CheckFuture = Pin<Box<dyn Future<Output = (CheckState, String)> + Send>>;
/// An own check's run.
pub type CheckFn = Arc<dyn Fn() -> CheckFuture + Send + Sync>;

/// How a check runs.
#[derive(Clone)]
pub enum CheckRun {
    /// `workspace.doctor`'s check of the same id, in the default workspace.
    Workspace,
    /// `workspace.doctor`'s backup check of the same id ([`DoctorChecks::backup`]).
    Backup,
    /// A run of its own.
    Own(CheckFn),
    /// `git_floor`: the Git and git-lfs versions ([`git_floor_of`]), with the sources' git
    /// environment.
    GitFloor,
    /// `torch_build`: ComfyUI's PyTorch build ([`torch_build_of`]), read through the sources.
    TorchBuild,
}

/// One diagnostics check (Appendix M: `Check {id, code, severity, runs, needs_engine,
/// interval, run}`).
#[derive(Clone)]
pub struct Check {
    /// Its id; [`DRIVES`] is every drive's (module docs).
    pub id: &'static str,
    /// `check.<id>`.
    pub code: &'static CodeSpec,
    pub severity: Severity,
    pub runs: Runs,
    /// Skipped while the engine is stopped.
    pub needs_engine: bool,
    /// How often it runs by itself at most.
    pub interval: Duration,
    pub run: CheckRun,
}

impl std::fmt::Debug for Check {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Check")
            .field("id", &self.id)
            .field("runs", &self.runs)
            .finish_non_exhaustive()
    }
}

impl Check {
    /// Whether check run `id` is one of this check's: its own id, or for [`DRIVES`] a drive's.
    fn covers(&self, id: &str) -> bool {
        match id.strip_prefix(self.id) {
            Some("") => self.id != DRIVES,
            Some(drive) => self.id == DRIVES && drive.len() > 1 && drive.starts_with('.'),
            None => false,
        }
    }

    /// Whether it is about one workspace: every check is, but the backup checks that aren't
    /// `backup.age`, as the tool, the list of drives and the drives belong to none.
    fn of_a_workspace(&self) -> bool {
        !matches!(self.run, CheckRun::Backup) || self.id == "backup.age"
    }

    /// Check `id` with `runs` and `run`, its code `check.<id>`, its severity from the code's
    /// `needs_you`, needing no engine, at most every [`CHECK_INTERVAL`]. `None` when no code
    /// is `check.<id>`.
    pub fn new(id: &'static str, runs: Runs, run: CheckRun) -> Option<Check> {
        let code = code_of(id)?;
        let needs_you = codes_meta::meta(code.code).is_some_and(|m| m.needs_you);
        Some(Check {
            id,
            code,
            severity: if needs_you {
                Severity::Problem
            } else {
                Severity::Info
            },
            runs,
            needs_engine: false,
            interval: CHECK_INTERVAL,
            run,
        })
    }
}

/// The check that stands for every drive's, `backup.drive.<destination id>`.
const DRIVES: &str = "backup.drive";

/// The code of check `id`: `check.<id>`.
pub fn code_of(id: &str) -> Option<&'static CodeSpec> {
    let code = format!("check.{id}");
    codes::ALL.iter().copied().find(|s| s.code == code)
}

/// The checks that read the whole workspace or its history: they run only when idle.
const IDLE_ONLY: [&str; 10] = [
    "git.plain_binaries",
    "sealed.readonly",
    "workspace.orphans",
    "workspace.needs_repair",
    "workspace.missing",
    "legacy.names",
    "legacy.unreadable",
    "legacy.stray_file",
    "legacy.sealed_refs",
    "instruction.files",
];

/// How long a check that couldn't start waits before it is tried again (module docs).
pub const RETRY_SKIPPED: Duration = Duration::from_secs(60);

/// Every check (module docs): `workspace.doctor`'s, in its order, the backup checks last, then
/// `git_floor` and `torch_build`.
pub fn registry() -> Vec<Check> {
    let mut list: Vec<Check> = CHECK_IDS
        .iter()
        .map(|id| {
            let runs = if IDLE_ONLY.contains(id) {
                Runs::Idle
            } else {
                Runs::Start
            };
            Check::new(id, runs, CheckRun::Workspace).expect("every doctor check has its code")
        })
        .collect();
    for id in BACKUP_CHECK_IDS {
        let runs = if id == DRIVES {
            Runs::DoctorOnly
        } else {
            Runs::Start
        };
        let check = Check::new(id, runs, CheckRun::Backup);
        list.push(check.expect("every backup check has its code"));
    }
    list.push(Check::new("git_floor", Runs::Start, CheckRun::GitFloor).expect("its code"));
    let mut torch = Check::new("torch_build", Runs::Start, CheckRun::TorchBuild).expect("its code");
    torch.needs_engine = true;
    list.push(torch);
    list
}

/// Whether the engine is ready now.
pub type EngineReady = Arc<dyn Fn() -> bool + Send + Sync>;

/// What a read of ComfyUI's PyTorch build gives (`Err`: why it couldn't be read).
pub type TorchBuildFuture = Pin<Box<dyn Future<Output = Result<TorchBuild, String>> + Send>>;
/// Reads ComfyUI's PyTorch build now (the server's: [`ComfyClient::torch_build`]).
///
/// [`ComfyClient::torch_build`]: crate::engines::comfyui::client::ComfyClient::torch_build
pub type ReadTorchBuild = Arc<dyn Fn() -> TorchBuildFuture + Send + Sync>;

/// What the checks run with: the doctor's checks (`None`: every workspace check is skipped),
/// whether the engine is ready, the core's git environment (`git_floor`'s, `CoreConfig.git_env`)
/// and how long each of its runs may take, on a test channel the versions `git_floor` takes
/// instead of running git, and how ComfyUI's PyTorch build is read (`torch_build`'s).
#[derive(Clone)]
pub struct CheckSources {
    pub doctor: Option<DoctorChecks>,
    pub engine_ready: EngineReady,
    pub git_env: Vec<(OsString, OsString)>,
    pub git_limit: Duration,
    /// Test channels only (`CoreConfig.git_versions`, `LIL_TEST_GIT_VERSIONS`): `<git>|<lfs>`,
    /// each a version as git prints it or `missing`; `git_floor` then runs no git
    /// ([`fixed_git_floor`]).
    pub git_versions: Option<String>,
    pub torch_build: ReadTorchBuild,
}

impl Default for CheckSources {
    fn default() -> CheckSources {
        CheckSources {
            doctor: None,
            engine_ready: Arc::new(|| false),
            git_env: Vec::new(),
            git_limit: GIT_RUN_LIMIT,
            git_versions: None,
            torch_build: Arc::new(|| Box::pin(async { Err("no engine is set up".to_string()) })),
        }
    }
}

/// The checks a [`Diagnostics`] runs, set once ([`Diagnostics::set_checks`]).
pub(super) struct Checks {
    list: Vec<Check>,
    sources: CheckSources,
}

/// A check's last runs, in Unix ms.
#[derive(Debug, Clone, Copy)]
pub(super) struct LastRun {
    /// Its last run that wasn't `skipped` (its heartbeat).
    counted_ms: Option<i64>,
    /// Its last run, `skipped` included.
    tried_ms: i64,
    /// Whether its last run started (module docs).
    started: bool,
    /// `None` for a run of an earlier core (its heartbeat).
    state: Option<CheckState>,
}

/// One check as `diagnostics.checks` lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct CheckInfo {
    pub id: String,
    pub code: String,
    pub severity: Severity,
    /// The ids of the fixes its finding offers, in order; the first is the default button.
    pub fixes: Vec<&'static str>,
    pub runs: Runs,
    pub needs_engine: bool,
    pub interval_s: u64,
    /// Its last run (RFC 3339 UTC), also by an earlier core.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run: Option<String>,
    /// Its last run's state, in this core's run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<CheckState>,
    /// What its last run suggests you set up, with the offer that does it, while that run is
    /// `info` and an offer completes it ([`super::fixes::Suggestion`]); no finding is opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<super::fixes::Suggestion>,
}

/// One check run as `diagnostics.check_run` returns it.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct CheckRan {
    pub check: CheckResult,
    /// The finding it opened, added to or verified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finding: Option<Finding>,
}

/// A check's heartbeat, as Diagnostics' own health reads it ([`super::health`]).
pub(super) struct CheckBeat {
    pub(super) id: &'static str,
    pub(super) runs: Runs,
    pub(super) interval: Duration,
    /// Its last run that wasn't `skipped` (Unix ms), also by an earlier core.
    pub(super) last_run_ms: Option<i64>,
}

/// The checks' state inside [`Diagnostics`].
pub(super) struct CheckBook {
    pub(super) set: std::sync::OnceLock<Checks>,
    pub(super) last: std::sync::Mutex<BTreeMap<String, LastRun>>,
    /// One check runs at a time, but for the drives'.
    pub(super) one: tokio::sync::Mutex<()>,
    /// One drive's check ([`DRIVES`]) runs at a time: it can take minutes, so no other check
    /// waits for it.
    one_drive: tokio::sync::Mutex<()>,
    /// How many check runs ended and `workspace.doctor` reports came, in this core's run
    /// ([`SharedReads`]).
    runs: AtomicU64,
    /// An app said hello: the start checks look again.
    pub(super) app_started: Arc<tokio::sync::Notify>,
}

impl CheckBook {
    /// The last runs the heartbeats of `rows` keep.
    pub(super) fn new(rows: Vec<HeartbeatRow>) -> CheckBook {
        let last = rows
            .into_iter()
            .map(|r| {
                (
                    r.id,
                    LastRun {
                        counted_ms: Some(r.last_run_ms),
                        tried_ms: r.last_run_ms,
                        started: true,
                        state: None,
                    },
                )
            })
            .collect();
        CheckBook {
            set: std::sync::OnceLock::new(),
            last: std::sync::Mutex::new(last),
            one: tokio::sync::Mutex::new(()),
            one_drive: tokio::sync::Mutex::new(()),
            runs: AtomicU64::new(0),
            app_started: Arc::new(tokio::sync::Notify::new()),
        }
    }
}

impl Diagnostics {
    /// Sets the checks it runs and what they run with (the server's [`registry`]), once,
    /// before any check is listed or run. A second call, or one after the checks were used,
    /// is a bug: a debug build panics, a release build keeps the first set.
    pub fn set_checks(&self, list: Vec<Check>, sources: CheckSources) {
        let set = self.checks.set.set(Checks { list, sources }).is_ok();
        debug_assert!(
            set,
            "Diagnostics::set_checks called twice, or after the checks were used"
        );
    }

    /// The checks [`Diagnostics::set_checks`] set. Using them before it is a bug: a debug build
    /// panics, a release build uses [`registry`] with no sources (every workspace check
    /// `skipped`).
    fn check_set(&self) -> &Checks {
        self.checks.set.get_or_init(|| {
            debug_assert!(false, "the checks were used before Diagnostics::set_checks");
            Checks {
                list: registry(),
                sources: CheckSources::default(),
            }
        })
    }

    /// Git's and Git LFS's versions as the checks read them ([`git_versions`]); none before the
    /// checks are set (the environment record, QA-110).
    pub(super) fn git_versions(&self) -> impl Future<Output = GitVersions> + Send + 'static {
        let sources = self.checks.set.get().map(|set| &set.sources);
        let given = sources.map(|s| (s.git_versions.clone(), s.git_env.clone()));
        async move {
            match given {
                Some((fixed, env)) => git_versions(fixed.as_deref(), &env).await,
                None => (None, None),
            }
        }
    }

    /// The doctor's named checks, once the checks are set with them (a fix runs an offer
    /// through them).
    pub(super) fn doctor(&self) -> Option<&DoctorChecks> {
        self.checks.set.get()?.sources.doctor.as_ref()
    }

    /// Check `id`'s last run's state in this core's run (`Some(None)` before it ran); `None` for
    /// a check Diagnostics doesn't hold.
    pub(super) fn check_state(&self, id: &str) -> Option<Option<CheckState>> {
        let set = self.checks.set.get()?;
        set.list
            .iter()
            .any(|c| c.id == id)
            .then(|| lock(&self.checks.last).get(id).and_then(|r| r.state))
    }

    /// `diagnostics.checks`: every check, with its last run; each drive's by its own id.
    pub fn checks(&self) -> Vec<CheckInfo> {
        let drives = self.doctor().and_then(DoctorChecks::backup_drives);
        let last = lock(&self.checks.last);
        self.check_set()
            .list
            .iter()
            .flat_map(|c| match c.id {
                DRIVES => drives.iter().flatten().map(|id| (id.clone(), c)).collect(),
                id => vec![(id.to_string(), c)],
            })
            .map(|(id, c)| {
                let run = last.get(&id);
                let state = run.and_then(|r| r.state);
                CheckInfo {
                    id,
                    code: c.code.code.to_string(),
                    severity: c.severity,
                    fixes: codes_meta::meta(c.code.code)
                        .map_or(&[][..], |m| m.fixes)
                        .iter()
                        .map(|f| f.id())
                        .collect(),
                    runs: c.runs,
                    needs_engine: c.needs_engine,
                    interval_s: c.interval.as_secs(),
                    last_run: run.map(|r| format_ts(r.tried_ms)),
                    state,
                    suggestion: self.suggestion(c.id, state),
                }
            })
            .collect()
    }

    /// Each check set, with its heartbeat; none before the checks are set.
    pub(super) fn check_beats(&self) -> Vec<CheckBeat> {
        let Some(set) = self.checks.set.get() else {
            return Vec::new();
        };
        let last = lock(&self.checks.last);
        set.list
            .iter()
            .map(|c| CheckBeat {
                id: c.id,
                runs: c.runs,
                interval: c.interval,
                last_run_ms: last
                    .iter()
                    .filter(|(id, _)| c.covers(id))
                    .filter_map(|(_, r)| r.counted_ms)
                    .max(),
            })
            .collect()
    }

    /// An app said hello: the start checks that are due run (module docs).
    pub fn app_started(&self) {
        self.checks.app_started.notify_one();
    }

    /// Runs check `id` (module docs); `None` when no check has that id. A drive's check has it
    /// while the drive is listed, or can't be told, or a finding of it is held.
    pub async fn run_check(&self, id: &str) -> Option<CheckRan> {
        let check = self.check_set().list.iter().find(|c| c.covers(id))?.clone();
        if check.id == DRIVES {
            let place = Place::new(Component::Check, id);
            let known = self
                .doctor()
                .and_then(DoctorChecks::backup_drives)
                .is_none_or(|drives| drives.iter().any(|d| d == id))
                || self.change(|f, _, _| f.of(check.code.code, &place).is_some());
            if !known {
                return None;
            }
        }
        Some(self.run_one(&check, id, &mut SharedReads::default()).await)
    }

    /// Runs `check` as `id` (its own, or a drive's), one at a time (a drive's: one drive's at a
    /// time), so no check runs twice at once, inside an `internal` span
    /// (module docs). The span ends when the run does, also when it is dropped mid-run (a drain
    /// stops the loop).
    async fn run_one(&self, check: &Check, id: &str, shared: &mut SharedReads) -> CheckRan {
        let turn = match check.id {
            DRIVES => &self.checks.one_drive,
            _ => &self.checks.one,
        };
        let _one = lil_platform::timing::waited("another check", turn.lock()).await;
        // Another run or a `workspace.doctor` report since this pass's last check read anew: a
        // result of before it could undo what it verified.
        let before = self.checks.runs.load(Ordering::SeqCst);
        if shared.after != before {
            *shared = SharedReads::default();
        }
        let span = SpanGuard {
            events: &self.events,
            span: self.events.open_span(SpanKind::Internal, Vec::new()),
        };
        let ran = span
            .span
            .clone()
            .scope(self.run_in_span(check, id, shared))
            .await;
        span.span.set_status(SpanStatus::Ok);
        // With a report in the meantime, `after` stays behind and the next check reads anew.
        shared.after = before;
        if self.checks.runs.fetch_add(1, Ordering::SeqCst) == before {
            shared.after += 1;
        }
        ran
    }

    async fn run_in_span(&self, check: &Check, id: &str, shared: &mut SharedReads) -> CheckRan {
        let sources = &self.check_set().sources;
        let mut started = true;
        let mut workspace = None;
        // What the finding takes it for, when that isn't the state (a backup check's).
        let mut taken_as = None;
        let (state, detail) = if check.needs_engine && !(sources.engine_ready)() {
            started = false;
            (
                CheckState::Skipped,
                "the engine is stopped; skipped".to_string(),
            )
        } else {
            match &check.run {
                CheckRun::Own(run) => run().await,
                CheckRun::GitFloor => match &sources.git_versions {
                    Some(versions) => fixed_git_floor(versions),
                    None => git_floor(&sources.git_env, sources.git_limit).await,
                },
                CheckRun::TorchBuild => match (sources.torch_build)().await {
                    Ok(build) => torch_build_of(&build),
                    Err(why) => (
                        CheckState::Skipped,
                        format!("ComfyUI's PyTorch build can't be read: {why}; skipped"),
                    ),
                },
                CheckRun::Backup => match &sources.doctor {
                    Some(doctor) => match doctor.backup(id).await {
                        Ok((about, line)) => {
                            workspace = about;
                            taken_as = Some(CheckState::of(line.taken_as));
                            (CheckState::of(line.state), line.detail)
                        }
                        Err(skipped) => {
                            started = false;
                            (CheckState::of(&skipped.state), skipped.detail)
                        }
                    },
                    None => (
                        CheckState::Skipped,
                        "this core runs no backup checks; skipped".to_string(),
                    ),
                },
                CheckRun::Workspace => match &sources.doctor {
                    Some(doctor) => {
                        let ran = match doctor.run(check.id, shared).await {
                            Ok((id, ran)) => {
                                workspace = Some(id);
                                ran
                            }
                            Err(skipped) => {
                                started = false;
                                skipped
                            }
                        };
                        (CheckState::of(&ran.state), ran.detail)
                    }
                    None => (
                        CheckState::Skipped,
                        "this core runs no workspace checks; skipped".to_string(),
                    ),
                },
            }
        };
        let taken_as = taken_as.unwrap_or(state);
        let finding = self.raise_or_pass(check, id, taken_as, &detail, workspace.as_deref());
        // A `skipped` run doesn't count towards the interval (module docs): no heartbeat.
        let at_ms = ms(self.clock.utc_now());
        let counted = state != CheckState::Skipped;
        {
            let mut last = lock(&self.checks.last);
            let before = last.get(id).and_then(|r| r.counted_ms);
            last.insert(
                id.to_string(),
                LastRun {
                    counted_ms: if counted { Some(at_ms) } else { before },
                    tried_ms: at_ms,
                    started,
                    state: Some(state),
                },
            );
        }
        self.check_tried(id);
        if counted {
            self.store.write(vec![Row::Heartbeat(HeartbeatRow {
                id: id.to_string(),
                last_run_ms: at_ms,
                interval_s: check.interval.as_secs(),
            })]);
        }
        let mut data = json!({"kind": "check_ran", "check": id, "state": state.as_str()});
        if let Some(f) = &finding {
            data["finding"] = json!(f.id);
        }
        self.events.publish(DIAGNOSTICS_TOPIC, data);
        CheckRan {
            check: CheckResult {
                id: id.to_string(),
                state,
                detail,
            },
            finding,
        }
    }

    /// What a run of `check` as `id` that gave `state` does to its finding (module docs): a
    /// failing one opens or adds to it, naming the workspace it is about, and a pass verifies
    /// it.
    fn raise_or_pass(
        &self,
        check: &Check,
        id: &str,
        state: CheckState,
        detail: &str,
        workspace: Option<&str>,
    ) -> Option<Finding> {
        let place = Place::new(Component::Check, id);
        let code = check.code.code;
        let raises = state == CheckState::Problem
            || (state == CheckState::Info && check.severity == Severity::Info);
        if raises {
            // On a line of its own: a path in the detail runs to the end of its line.
            let message = match workspace {
                Some(id) => format!("{detail}\nThis is about the workspace {id}."),
                None => detail.to_string(),
            };
            self.report(check.code, place.clone(), &message, Value::Null);
            self.change(|f, _, _| f.of(code, &place))
        } else if passes(check, state) {
            self.change(|f, now_ms, fx| f.pass(code, &place, now_ms, fx))
        } else {
            None
        }
    }

    /// The checks of `runs` that are due as of now: never run, or their last run
    /// [`Check::interval`] or longer ago, or [`RETRY_SKIPPED`] when it couldn't start and the
    /// last counted one is that long ago too. A run "in the future" (the wall clock went back)
    /// is due.
    fn due(&self, runs: &[Runs]) -> Vec<Check> {
        let now_ms = ms(self.clock.utc_now());
        let past = |at_ms: i64, d: Duration| {
            at_ms > now_ms || now_ms - at_ms >= i64::try_from(d.as_millis()).unwrap_or(i64::MAX)
        };
        let last = lock(&self.checks.last);
        self.check_set()
            .list
            .iter()
            .filter(|c| runs.contains(&c.runs))
            .filter(|c| {
                last.get(c.id).is_none_or(|r| {
                    r.counted_ms.is_none_or(|at| past(at, c.interval))
                        && past(
                            r.tried_ms,
                            if r.started { c.interval } else { RETRY_SKIPPED },
                        )
                })
            })
            .cloned()
            .collect()
    }

    /// `workspace.doctor` reported `checks` of the workspace `workspace_id` (module docs): each
    /// that passes verifies its check's open finding, as a run of the check would, and a
    /// `problem` of a check that never runs by itself opens one; one about a workspace
    /// ([`Check::of_a_workspace`]) only when that is the default one. It publishes no
    /// `check_ran`.
    fn doctor_reported(&self, workspace_id: &str, checks: &[DoctorCheck]) {
        let default = self.doctor().and_then(DoctorChecks::default_id);
        let of_default = default.as_deref() == Some(workspace_id);
        self.checks.runs.fetch_add(1, Ordering::SeqCst);
        for c in checks {
            let Some(check) = self.check_set().list.iter().find(|k| k.covers(&c.id)) else {
                continue;
            };
            if check.of_a_workspace() && !of_default {
                continue;
            }
            let state = CheckState::of(&c.state);
            if check.runs == Runs::DoctorOnly || passes(check, state) {
                self.raise_or_pass(check, &c.id, state, &c.detail, None);
            }
        }
    }
}

/// The git-lfs floor (OPS-006): 3.8 or later.
pub const GIT_LFS_FLOOR: (u32, u32) = (3, 8);
/// The CUDA floor of ComfyUI's PyTorch build (IMG-116, IMG-111): 13 or later.
pub const CUDA_FLOOR: u32 = 13;
/// What one `git` run printed: `Ok(stdout)` when it exited 0, `Err(why)` when `git` is missing,
/// can't be started or failed (the first line of what it said). The outer `Err(why)` when it ran
/// past its time limit.
type GitSaid = Result<Result<String, String>, String>;

/// `git_floor` (module docs): `git version`, then `git lfs version` when Git answered, each read
/// now with `--no-optional-locks` and `GIT_OPTIONAL_LOCKS=0` (QA-108) through the store's git
/// runner in the temporary folder, then [`git_floor_of`]. It only reads: nothing is installed
/// or changed. `skipped` when a run passes its time limit, unless the other one shows a version
/// below its floor. Git that is missing or can't be started is this check's to report, for
/// every check that needs git.
async fn git_floor(git_env: &[(OsString, OsString)], limit: Duration) -> (CheckState, String) {
    let mut env = git_env.to_vec();
    env.push(("GIT_OPTIONAL_LOCKS".into(), "0".into()));
    let skipped = |why: String| (CheckState::Skipped, format!("{why}; skipped"));
    let git = match git_says(&["--no-optional-locks", "version"], &env, limit).await {
        Ok(said) => said,
        Err(why) => return skipped(why),
    };
    // git-lfs runs through Git: without an answering Git it isn't read.
    let lfs = match &git {
        Ok(_) => match git_says(&["--no-optional-locks", "lfs", "version"], &env, limit).await {
            Ok(said) => Some(said),
            Err(why) => return lfs_silent(git.as_deref().map_err(String::as_str), &why),
        },
        Err(_) => None,
    };
    git_floor_of(
        git.as_deref().map_err(String::as_str),
        lfs.as_ref().map(|l| l.as_deref().map_err(String::as_str)),
    )
}

/// `git_floor` when Git answered (`git`) and `git lfs version` ran past its limit (`why`): an
/// old Git is a `problem` all the same.
fn lfs_silent(git: Result<&str, &str>, why: &str) -> (CheckState, String) {
    match git_floor_of(git, None) {
        (CheckState::Problem, below) => (CheckState::Problem, format!("{below}\n{why}")),
        _ => (CheckState::Skipped, format!("{why}; skipped")),
    }
}

/// What `git_floor` says when there is no `git` on `PATH`.
const GIT_MISSING: &str = "Git isn't installed (no git on PATH)";

/// `git_floor` on the versions a test channel gives (`LIL_TEST_GIT_VERSIONS`): `<git>|<lfs>`,
/// each a version as git prints it after `git version ` and `git-lfs/`, or `missing`. They are
/// judged as printed ones are ([`git_floor_of`]); no git runs. A value of another shape is
/// `skipped`.
pub fn fixed_git_floor(versions: &str) -> (CheckState, String) {
    let Some((git, lfs)) = versions.split_once('|') else {
        return (
            CheckState::Skipped,
            format!("the test's Git versions {versions:?} aren't <git>|<lfs>; skipped"),
        );
    };
    let said = |version: &str, printed: String| (version.trim() != "missing").then_some(printed);
    let git_said = said(git, format!("git version {}\n", git.trim()));
    let lfs_said = said(
        lfs,
        format!(
            "git-lfs/{} (GitHub; windows amd64; go 1.24.4)\n",
            lfs.trim()
        ),
    );
    let git = git_said.as_deref().ok_or(GIT_MISSING);
    let lfs = lfs_said
        .as_deref()
        .ok_or("`git lfs version` failed (exit code 1): git: 'lfs' is not a git command.");
    git_floor_of(git, git.is_ok().then_some(lfs))
}

/// Runs `git <args>` through the store's runner ([`run_git_whole`]: a `git-lfs` that hangs ends
/// with it) in the temporary folder: no workspace is needed to read a version.
async fn git_says(args: &[&str], env: &[(OsString, OsString)], limit: Duration) -> GitSaid {
    let shown = format!("git {}", args.join(" "));
    let out = match run_git_whole(&std::env::temp_dir(), args, env, limit).await {
        Ok(out) => out,
        Err(GitRunError::Missing) => return Ok(Err(GIT_MISSING.to_string())),
        Err(GitRunError::Start(e)) => return Ok(Err(format!("Git couldn't be started ({e})"))),
        Err(e) => return Err(e.why(&shown)),
    };
    Ok(match out.code {
        Some(0) => Ok(out.stdout),
        code => {
            let said = out.stderr.lines().next().unwrap_or_default().trim();
            let code = code.map_or_else(|| "none".to_string(), |c| c.to_string());
            let shown = args
                .iter()
                .filter(|a| **a != "--no-optional-locks")
                .copied()
                .collect::<Vec<_>>()
                .join(" ");
            Err(if said.is_empty() {
                format!("`git {shown}` failed (exit code {code})")
            } else {
                format!("`git {shown}` failed (exit code {code}): {said}")
            })
        }
    })
}

/// The leading `major.minor` of `version` (`2.47.1.windows.1` → 2.47).
fn major_minor(version: &str) -> Option<(u32, u32)> {
    let mut parts = version.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts
        .next()?
        .chars()
        .take_while(char::is_ascii_digit)
        .collect::<String>()
        .parse()
        .ok()?;
    Some((major, minor))
}

/// Git's and Git LFS's versions, each `None` when it isn't known, or [`NOT_INSTALLED`].
pub(super) type GitVersions = (Option<String>, Option<String>);

/// Git's and Git LFS's versions for the environment record (QA-110): as `git_floor` reads them
/// (`fixed`, a test channel's `<git>|<lfs>`, else `git version` and `git lfs version` run now,
/// without optional locks), each as printed (`2.47.1.windows.1`, `3.6.1`); [`NOT_INSTALLED`]
/// for one that is missing, `None` for one that can't be read. Nothing is installed or changed.
async fn git_versions(fixed: Option<&str>, git_env: &[(OsString, OsString)]) -> GitVersions {
    if let Some(fixed) = fixed {
        let (git, lfs) = fixed.split_once('|').unwrap_or((fixed, "missing"));
        let given = |v: &str| match v.trim() {
            "" => None,
            "missing" => Some(NOT_INSTALLED.to_string()),
            v => Some(v.to_string()),
        };
        return (given(git), given(lfs));
    }
    let mut env = git_env.to_vec();
    env.push(("GIT_OPTIONAL_LOCKS".into(), "0".into()));
    let read = |said: GitSaid, prefix: &str| {
        said.ok()?
            .ok()
            .and_then(|printed| version_after(&printed, prefix).map(str::to_string))
    };
    let git = match git_says(&["--no-optional-locks", "version"], &env, GIT_RUN_LIMIT).await {
        Ok(Err(why)) if why == GIT_MISSING => return (Some(NOT_INSTALLED.to_string()), None),
        said => read(said, "git version "),
    };
    if git.is_none() {
        return (None, None);
    }
    let lfs = match git_says(
        &["--no-optional-locks", "lfs", "version"],
        &env,
        GIT_RUN_LIMIT,
    )
    .await
    {
        Ok(Err(why)) if why.contains("is not a git command") => Some(NOT_INSTALLED.to_string()),
        said => read(said, "git-lfs/"),
    };
    (git, lfs)
}

/// The version word after `prefix` on the first line of `printed`.
fn version_after<'a>(printed: &'a str, prefix: &str) -> Option<&'a str> {
    printed
        .lines()
        .next()?
        .trim()
        .strip_prefix(prefix)?
        .split_whitespace()
        .next()
}

/// `git_floor` on what `git version` and `git lfs version` printed, as Git for Windows prints
/// them (`git version 2.47.1.windows.1`, `git-lfs/3.6.1 (GitHub; windows amd64; go 1.23.3)`);
/// `Err(why)` for one that is missing or failed. `lfs` is `None` when it wasn't read because Git
/// didn't answer: then only Git is named. Below either floor, or either missing, is a
/// `problem`; else a version that can't be read is `skipped`.
pub fn git_floor_of(
    git: Result<&str, &str>,
    lfs: Option<Result<&str, &str>>,
) -> (CheckState, String) {
    let floor = |(major, minor): (u32, u32)| format!("{major}.{minor}");
    // `Err(Some(why))`: below the floor or missing; `Err(None)`: the version can't be read.
    let read = |said: Result<&str, &str>,
                prefix: &str,
                name: &str,
                at_least: (u32, u32)|
     -> Result<String, Option<String>> {
        let printed = match said {
            Ok(printed) => printed,
            Err(why) => {
                return Err(Some(format!(
                    "{}; {name} {} or later is needed",
                    why.trim_end_matches('.'),
                    floor(at_least)
                )));
            }
        };
        let version = version_after(printed, prefix).ok_or(None)?;
        let found = major_minor(version).ok_or(None)?;
        if found < at_least {
            Err(Some(format!(
                "{name} {version} is older than {}",
                floor(at_least)
            )))
        } else {
            Ok(version.to_string())
        }
    };
    let git = read(git, "git version ", "Git", GIT_FLOOR);
    let lfs = lfs.map(|lfs| read(lfs, "git-lfs/", "Git LFS", GIT_LFS_FLOOR));
    let unread = matches!(git, Err(None)) || matches!(lfs, Some(Err(None)));
    let below = matches!(git, Err(Some(_))) || matches!(lfs, Some(Err(Some(_))));
    if unread && !below {
        return (
            CheckState::Skipped,
            "the Git or Git LFS version printed can't be read; skipped".to_string(),
        );
    }
    match (git, lfs) {
        (Ok(git), Some(Ok(lfs))) => (
            CheckState::Ok,
            format!(
                "Git {git} and Git LFS {lfs} meet the floor (Git {}, Git LFS {})",
                floor(GIT_FLOOR),
                floor(GIT_LFS_FLOOR)
            ),
        ),
        (Ok(_), None) => (
            CheckState::Skipped,
            "the Git LFS version wasn't read; skipped".to_string(),
        ),
        (git, lfs) => {
            let below: Vec<String> = [git.err().flatten(), lfs.and_then(|l| l.err().flatten())]
                .into_iter()
                .flatten()
                .collect();
            (
                CheckState::Problem,
                format!(
                    "{}. The check installs nothing: update Git for Windows, which includes \
                     Git LFS",
                    below.join("; ")
                ),
            )
        }
    }
}

/// `torch_build` on the build ComfyUI's `/system_stats` names (module docs): a CUDA build
/// below [`CUDA_FLOOR`] or a build without CUDA (`+cpu`, or none named) is a `problem`; no
/// version named is `skipped`.
pub fn torch_build_of(build: &TorchBuild) -> (CheckState, String) {
    match build {
        TorchBuild::Cuda {
            version,
            major,
            minor,
        } if *major >= CUDA_FLOOR => (
            CheckState::Ok,
            format!("ComfyUI's PyTorch {version} is built for CUDA {major}.{minor}"),
        ),
        TorchBuild::Cuda {
            version,
            major,
            minor,
        } => (
            CheckState::Problem,
            format!(
                "ComfyUI's PyTorch {version} is built for CUDA {major}.{minor}, below \
                 {CUDA_FLOOR}"
            ),
        ),
        TorchBuild::Cpu { version } => (
            CheckState::Problem,
            format!("ComfyUI's PyTorch {version} is a CPU-only build, without CUDA"),
        ),
        TorchBuild::NoCuda { version } => (
            CheckState::Problem,
            format!("ComfyUI's PyTorch {version} names no CUDA build"),
        ),
        TorchBuild::Missing => (
            CheckState::Skipped,
            "ComfyUI's /system_stats names no PyTorch version; skipped".to_string(),
        ),
    }
}

/// Whether `state` is a pass of `check`: `ok`, `fixed`, or an `info` of a check whose finding
/// needs you (module docs), never a `warning`.
fn passes(check: &Check, state: CheckState) -> bool {
    match state {
        CheckState::Ok | CheckState::Fixed => true,
        CheckState::Info => check.severity == Severity::Problem,
        CheckState::Problem | CheckState::Warning | CheckState::Skipped => false,
    }
}

impl DoctorResults for Diagnostics {
    fn reported(&self, workspace_id: &str, checks: &[DoctorCheck]) {
        self.doctor_reported(workspace_id, checks);
    }
}

/// Ends its span when dropped ([`Diagnostics::run_one`]; a detector's run too).
pub(super) struct SpanGuard<'a> {
    pub(super) events: &'a EventBus,
    pub(super) span: Arc<Span>,
}

impl Drop for SpanGuard<'_> {
    fn drop(&mut self) {
        self.events.end_span(&self.span);
    }
}

/// How long the core has been quiet with an app connected (`None`: not quiet); the server
/// gives the lifecycle's quiet signal.
pub type Quiet = Arc<dyn Fn() -> Option<Duration> + Send + Sync>;

/// Runs the checks by themselves (module docs) until `stop`: the due start checks now and at
/// each app's hello, and every `every` while `quiet` says [`IDLE_AFTER`] or longer, the due
/// start and idle checks, looking at `quiet` again before each. From now their heartbeats are
/// watched ([`Diagnostics::watch_checks`]).
pub async fn run_by_themselves(
    diagnostics: Weak<Diagnostics>,
    quiet: Quiet,
    every: Duration,
    stop: CancellationToken,
) {
    const START: &[Runs] = &[Runs::Start];
    const IDLE: &[Runs] = &[Runs::Start, Runs::Idle];
    if let Some(d) = diagnostics.upgrade() {
        d.watch_checks(quiet.clone());
    }
    let is_idle = || quiet().is_some_and(|q| q >= IDLE_AFTER);
    let mut runs = START;
    loop {
        let Some(d) = diagnostics.upgrade() else {
            return;
        };
        let mut shared = SharedReads::default();
        for check in d.due(runs) {
            if runs == IDLE && !is_idle() {
                break;
            }
            tokio::select! {
                () = stop.cancelled() => return,
                _ = d.run_one(&check, check.id, &mut shared) => {}
            }
        }
        let kick = d.checks.app_started.clone();
        drop(d);
        runs = tokio::select! {
            () = stop.cancelled() => return,
            () = kick.notified() => START,
            () = tokio::time::sleep(every) => if is_idle() { IDLE } else { &[] },
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A slow git-lfs doesn't hide an old Git.
    #[test] // spec: OPS-006, QA-108
    fn an_old_git_is_a_problem_also_when_git_lfs_does_not_answer() {
        let why = "`git lfs version` didn't answer in time";
        let (state, detail) = lfs_silent(Ok("git version 2.37.3.windows.1\n"), why);
        assert_eq!(state, CheckState::Problem, "{detail}");
        assert!(
            detail.contains("2.37.3") && detail.contains(why),
            "{detail}"
        );
        let (state, detail) = lfs_silent(Ok("git version 2.47.1.windows.1\n"), why);
        assert_eq!(state, CheckState::Skipped, "{detail}");
    }
}
