//! The diagnostics checks (QA-108, PDF-R10; Appendix M "Diagnostics checks"): one registry of
//! named checks, each with an id, its code (`check.<id>`), a severity, when it runs, whether it
//! needs a running engine, and how often it may run by itself.
//!
//! - **The checks** ([`registry`]) are `workspace.doctor`'s, by the same ids
//!   ([`CHECK_IDS`]); each runs in the default workspace as `workspace.doctor {fix: false}`
//!   does ([`DoctorChecks`]), so it changes nothing, and every git command it runs carries
//!   `GIT_OPTIONAL_LOCKS=0` and `--no-optional-locks`. The cheap ones run at start and when
//!   idle ([`Runs::Start`]); those that read the whole workspace or its history only when idle
//!   ([`Runs::Idle`]).
//! - **A run** ([`Diagnostics::run_check`]): one check at a time, each inside an `internal`
//!   span (its 10 s budget, so an overrun publishes `slow_operation`). A `problem` opens or
//!   adds to the finding of its code at `check:<id>`, and so does an `info` of a check whose
//!   code doesn't need you ([`Severity::Info`]): an `info` never opens a finding that needs
//!   you. `ok`, `fixed`, and an `info` of a check whose code needs you, pass: an open finding
//!   of the check becomes `verified_fixed` (QA-114). `skipped` (no default workspace, or a
//!   check that needs the engine while it is stopped) does neither. Each run publishes one
//!   `check_ran {check, state, finding?}` on the `diagnostics` topic; a run that isn't
//!   `skipped` writes the check's heartbeat (`heartbeats`: its last counted run, kept across
//!   restarts). The span ends when the run does, also when a drain drops it mid-run.
//! - **`workspace.doctor`'s results** (and so `lil doctor`'s): each check it reports that
//!   passes verifies that check's open finding, through `tools`' [`DoctorResults`] slot; it
//!   opens none.
//! - **By themselves** ([`run_by_themselves`]): at the core's start and when an app says hello,
//!   the [`Runs::Start`] checks; when the core has been quiet for [`IDLE_AFTER`] with an app
//!   connected (the lifecycle's quiet signal), the [`Runs::Start`] and [`Runs::Idle`] ones. A
//!   check runs by itself at most every [`CHECK_INTERVAL`], counted from its last run that
//!   wasn't `skipped`; a `skipped` one is tried again at a later pass, at most every
//!   [`RETRY_SKIPPED`]. A last run later than now (the wall clock went back) makes it due.
//!   Reading the quiet signal is not activity, and a check starts no call and holds no
//!   blocker, so the checks never keep the core running (ARCH-020). `diagnostics.check_run`
//!   and `lil doctor --check` run one whenever asked.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Weak};
use std::time::Duration;

use lil_protocol::{CodeSpec, SpanKind, SpanStatus, codes, codes_meta};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::store::{HeartbeatRow, Row, ms};
use super::{Component, DIAGNOSTICS_TOPIC, Diagnostics, Finding, Place, lock};
use crate::events::EventBus;
use crate::events::span::Span;
use crate::telemetry::format_ts;
pub use crate::tools::doctor_tools::CHECK_IDS;
use crate::tools::{DoctorCheck, DoctorChecks, DoctorResults};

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
            CheckState::Info => "info",
            CheckState::Skipped => "skipped",
        }
    }

    /// `workspace.doctor`'s state word; an unknown word is `problem`.
    fn of(word: &str) -> CheckState {
        match word {
            "ok" => CheckState::Ok,
            "fixed" => CheckState::Fixed,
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
    /// A run of its own.
    Own(CheckFn),
}

/// One diagnostics check (Appendix M: `Check {id, code, severity, runs, needs_engine,
/// interval, run}`).
#[derive(Clone)]
pub struct Check {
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

/// How long a `skipped` check waits before it is tried again (module docs).
pub const RETRY_SKIPPED: Duration = Duration::from_secs(60);

/// Every check (module docs), in `workspace.doctor`'s order.
pub fn registry() -> Vec<Check> {
    CHECK_IDS
        .iter()
        .map(|id| {
            let runs = if IDLE_ONLY.contains(id) {
                Runs::Idle
            } else {
                Runs::Start
            };
            Check::new(id, runs, CheckRun::Workspace).expect("every doctor check has its code")
        })
        .collect()
}

/// Whether the engine is ready now.
pub type EngineReady = Arc<dyn Fn() -> bool + Send + Sync>;

/// What the checks run with: the doctor's checks (`None`: every workspace check is skipped)
/// and whether the engine is ready.
#[derive(Clone)]
pub struct CheckSources {
    pub doctor: Option<DoctorChecks>,
    pub engine_ready: EngineReady,
}

impl Default for CheckSources {
    fn default() -> CheckSources {
        CheckSources {
            doctor: None,
            engine_ready: Arc::new(|| false),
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
    /// Its last run that wasn't `skipped` (its heartbeat): what its interval counts from.
    counted_ms: Option<i64>,
    /// Its last run, `skipped` included.
    tried_ms: i64,
    /// `None` for a run of an earlier core (its heartbeat).
    state: Option<CheckState>,
}

/// One check as `diagnostics.checks` lists it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct CheckInfo {
    pub id: String,
    pub code: String,
    pub runs: Runs,
    pub needs_engine: bool,
    pub interval_s: u64,
    /// Its last run (RFC 3339 UTC), also by an earlier core.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_run: Option<String>,
    /// Its last run's state, in this core's run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<CheckState>,
}

/// One check run as `diagnostics.check_run` returns it.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct CheckRan {
    pub check: CheckResult,
    /// The finding it opened, added to or verified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finding: Option<Finding>,
}

/// The checks' state inside [`Diagnostics`].
pub(super) struct CheckBook {
    pub(super) set: std::sync::OnceLock<Checks>,
    pub(super) last: std::sync::Mutex<BTreeMap<String, LastRun>>,
    /// One check runs at a time.
    pub(super) one: tokio::sync::Mutex<()>,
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
                        state: None,
                    },
                )
            })
            .collect();
        CheckBook {
            set: std::sync::OnceLock::new(),
            last: std::sync::Mutex::new(last),
            one: tokio::sync::Mutex::new(()),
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

    /// `diagnostics.checks`: every check, with its last run.
    pub fn checks(&self) -> Vec<CheckInfo> {
        let last = lock(&self.checks.last);
        self.check_set()
            .list
            .iter()
            .map(|c| {
                let run = last.get(c.id);
                CheckInfo {
                    id: c.id.to_string(),
                    code: c.code.code.to_string(),
                    runs: c.runs,
                    needs_engine: c.needs_engine,
                    interval_s: c.interval.as_secs(),
                    last_run: run.map(|r| format_ts(r.tried_ms)),
                    state: run.and_then(|r| r.state),
                }
            })
            .collect()
    }

    /// An app said hello: the start checks that are due run (module docs).
    pub fn app_started(&self) {
        self.checks.app_started.notify_one();
    }

    /// Runs check `id` (module docs); `None` when no check has that id.
    pub async fn run_check(&self, id: &str) -> Option<CheckRan> {
        let check = self.check_set().list.iter().find(|c| c.id == id)?.clone();
        Some(self.run_one(&check).await)
    }

    /// Runs `check`, one at a time, inside an `internal` span (module docs). The span ends
    /// when the run does, also when it is dropped mid-run (a drain stops the loop).
    async fn run_one(&self, check: &Check) -> CheckRan {
        let _one = self.checks.one.lock().await;
        let span = SpanGuard {
            events: &self.events,
            span: self.events.open_span(SpanKind::Internal, Vec::new()),
        };
        let ran = span.span.clone().scope(self.run_in_span(check)).await;
        span.span.set_status(SpanStatus::Ok);
        ran
    }

    async fn run_in_span(&self, check: &Check) -> CheckRan {
        let sources = &self.check_set().sources;
        let (state, detail) = if check.needs_engine && !(sources.engine_ready)() {
            (
                CheckState::Skipped,
                "the engine is stopped; skipped".to_string(),
            )
        } else {
            match &check.run {
                CheckRun::Own(run) => run().await,
                CheckRun::Workspace => match &sources.doctor {
                    Some(doctor) => {
                        let DoctorCheck { state, detail, .. } = doctor.run(check.id).await;
                        (CheckState::of(&state), detail)
                    }
                    None => (
                        CheckState::Skipped,
                        "this core runs no workspace checks; skipped".to_string(),
                    ),
                },
            }
        };
        let place = Place::new(Component::Check, check.id);
        let code = check.code.code;
        let raises = state == CheckState::Problem
            || (state == CheckState::Info && check.severity == Severity::Info);
        let finding = if raises {
            self.report(check.code, place.clone(), &detail, Value::Null);
            self.change(|f, _, _| f.of(code, &place))
        } else if passes(check, state) {
            self.change(|f, now_ms, fx| f.pass(code, &place, now_ms, fx))
        } else {
            None
        };
        // A `skipped` run doesn't count towards the interval (module docs): no heartbeat.
        let at_ms = ms(self.clock.utc_now());
        let counted = state != CheckState::Skipped;
        {
            let mut last = lock(&self.checks.last);
            let before = last.get(check.id).and_then(|r| r.counted_ms);
            last.insert(
                check.id.to_string(),
                LastRun {
                    counted_ms: if counted { Some(at_ms) } else { before },
                    tried_ms: at_ms,
                    state: Some(state),
                },
            );
        }
        if counted {
            self.store.write(vec![Row::Heartbeat(HeartbeatRow {
                id: check.id.to_string(),
                last_run_ms: at_ms,
                interval_s: check.interval.as_secs(),
            })]);
        }
        let mut data = json!({"kind": "check_ran", "check": check.id, "state": state.as_str()});
        if let Some(f) = &finding {
            data["finding"] = json!(f.id);
        }
        self.events.publish(DIAGNOSTICS_TOPIC, data);
        CheckRan {
            check: CheckResult {
                id: check.id.to_string(),
                state,
                detail,
            },
            finding,
        }
    }

    /// The checks of `runs` that are due as of now: never run, or their last counted run
    /// [`Check::interval`] or longer ago, and their last try (a `skipped` one) at least
    /// [`RETRY_SKIPPED`] ago. A run "in the future" (the wall clock went back) is due.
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
                        && past(r.tried_ms, RETRY_SKIPPED)
                })
            })
            .cloned()
            .collect()
    }

    /// `workspace.doctor` reported `checks` (module docs): each that passes verifies its
    /// check's open finding, as a run of the check would. It opens none and publishes no
    /// `check_ran`.
    fn doctor_reported(&self, checks: &[DoctorCheck]) {
        for c in checks {
            let Some(check) = self.check_set().list.iter().find(|k| k.id == c.id) else {
                continue;
            };
            if passes(check, CheckState::of(&c.state)) {
                let place = Place::new(Component::Check, check.id);
                self.change(|f, now_ms, fx| f.pass(check.code.code, &place, now_ms, fx));
            }
        }
    }
}

/// Whether `state` is a pass of `check`: `ok`, `fixed`, or an `info` of a check whose finding
/// needs you (module docs).
fn passes(check: &Check, state: CheckState) -> bool {
    match state {
        CheckState::Ok | CheckState::Fixed => true,
        CheckState::Info => check.severity == Severity::Problem,
        CheckState::Problem | CheckState::Skipped => false,
    }
}

impl DoctorResults for Diagnostics {
    fn reported(&self, checks: &[DoctorCheck]) {
        self.doctor_reported(checks);
    }
}

/// Ends its span when dropped ([`Diagnostics::run_one`]).
struct SpanGuard<'a> {
    events: &'a EventBus,
    span: Arc<Span>,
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
/// start and idle checks, looking at `quiet` again before each.
pub async fn run_by_themselves(
    diagnostics: Weak<Diagnostics>,
    quiet: Quiet,
    every: Duration,
    stop: CancellationToken,
) {
    const START: &[Runs] = &[Runs::Start];
    const IDLE: &[Runs] = &[Runs::Start, Runs::Idle];
    let is_idle = || quiet().is_some_and(|q| q >= IDLE_AFTER);
    let mut runs = START;
    loop {
        let Some(d) = diagnostics.upgrade() else {
            return;
        };
        for check in d.due(runs) {
            if runs == IDLE && !is_idle() {
                break;
            }
            tokio::select! {
                () = stop.cancelled() => return,
                _ = d.run_one(&check) => {}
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
