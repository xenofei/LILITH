//! Diagnostics (ARCH-117–122, QA-082–085; P4a-R19, P4a-R24; Appendix G "Diagnostics"):
//! infrastructure inside `lil-core`, like `desktop`, with the always-available module
//! `diagnostics`.
//!
//! | Tool | Effect | Arguments | `structured` |
//! |---|---|---|---|
//! | `diagnostics.recent` | read | `{limit?}` (1–200, default 50) | `{errors: [ErrorGroup]}` |
//! | `diagnostics.bundle` | write | `{job_id?, finding?, preview?, form?}` | [`BundleResult`], or a [`Preview`] |
//! | `diagnostics.bundle_save` | write | `{preview, form?, to?}` | [`BundleResult`] |
//! | `diagnostics.bundle_destination` | read | `{to?}` | [`Destination`] |
//! | `diagnostics.bundle_discard` | write | `{preview}` | `{}` |
//! | `diagnostics.health` | read | `{}` | [`Health`] |
//! | `diagnostics.findings` | read | `{state?, needs_you?}` | [`Listed`] |
//! | `diagnostics.finding` | read | `{id}` | [`Detail`], with its known issue and its [`FixOffer`]s |
//! | `diagnostics.seen` | write | `{ids}` | `{findings: [Finding]}` |
//! | `diagnostics.snooze` | write | `{id, until}` | `{findings: [Finding]}` |
//! | `diagnostics.dismiss` | write | `{id}` | `{findings: [Finding]}` |
//! | `diagnostics.checks` | read | `{}` | `{checks: [CheckInfo]}`, each with its `suggestion` while one is offered |
//! | `diagnostics.check_run` | write | `{id}` | [`CheckRan`] |
//! | `diagnostics.events` | read | `{before?, topics?, limit}` (1–1,000) | [`EventHistory`] |
//! | `diagnostics.fix` | write | `{finding, fix}` or `{check, fix}` | [`FixAnswer`] |
//! | `diagnostics.undo` | write | `{fix_run}` | [`FixRun`] |
//! | `diagnostics.mark_fixed` | write | `{id}` | `{findings: [Finding]}` |
//!
//! [`tools`] registers them.
//!
//! - **The store** ([`store`], QA-105, PDF-R6): `diagnostics.db` in the local folder, opened by
//!   the server at start and handed to [`Diagnostics::new`], closed at the end of its shutdown.
//!   When it can't be opened or written it keeps the run's rows in memory, and the first
//!   failure is reported once as `diagnostics.store_unavailable`, a finding at
//!   `process:lil-core`.
//! - **Findings** ([`findings`], [`place`]; QA-113, QA-114, PDF-R7): every coded problem is
//!   reported through one call, [`Diagnostics::report`] (code, [`Place`], message, data), or
//!   from any other module through the core's reporting route (`crate::events::report`), which
//!   the server points here. Each report is one occurrence of the
//!   finding of its code and place; the findings are held in memory and written to the store,
//!   and each occurrence row and change of state is published on the `diagnostics` topic
//!   (`failure`, `finding_changed`). A thread of its own, the snooze timer, ends each snooze
//!   at the time picked ([`Diagnostics::snooze`]). A report never waits on the store; it reads
//!   `suite.toml` (for the redaction) only when it opens an occurrence row, at most once per
//!   100 ms per finding, and before it takes the findings' lock. A detector or check that
//!   passes again verifies its open finding ([`findings::Findings::pass`], QA-114).
//! - **Fixes** ([`fixes`], QA-003, QA-112, QA-114; PDF-R11, PDF-R12): a finding's fixes as
//!   buttons (`diagnostics.fix`, `diagnostics.undo`), asking first through the confirmations
//!   when they must; the claims of a fix ("Mark as fixed", a fix button, a build's
//!   `Fixes: F-<id>` commits) that make a finding `verifying` until its detector or check
//!   passes, or [`GOOD_RUNS`] good runs of what failed, verify it.
//! - **The environment record and runs** ([`envrecord`], QA-110): a record of the environment
//!   (the suite's build, the apps, Windows, the driver, ComfyUI and its PyTorch, Git, the
//!   models' hashes and the settings' hashes) at each core start and each job's run, stored
//!   once per distinct record; each occurrence names the record it happened under, and each
//!   run is a `runs` row with the findings that occurred in it. Known issues match on the
//!   records ([`known`]), and so do claims from commits ([`fixes`]).
//! - **Notifications** ([`notify`], QA-115): a finding whose code needs you notifies when it
//!   becomes `new` or `came_back`, unless an open finding caused it, at most one in
//!   [`notify::RATE_CAP`] but for work about to be lost, through the notifier the server hands
//!   over ([`Diagnostics::set_toasts`]), whose rules hold for these toasts as for every other.
//! - **The checks** ([`checks`], QA-108, PDF-R10): the named diagnostics checks, run on request
//!   (`diagnostics.check_run`) and by themselves at start and when the core is quiet; each
//!   failing one opens its finding at `check:<id>`, and the same check passing verifies it.
//! - **The detectors** ([`detectors`], QA-109): the core's named detectors, each run by itself
//!   every minute inside an `internal` span; each fault opens its finding through the reporting
//!   route, and each healthy run passes through it. They only read: none calls a tool.
//! - **Recent errors** ([`recent`]): the dispatcher tells [`Diagnostics::record_error`] of
//!   every error outcome of a `tools/call` (through `tools`' `ErrorSink`, so `tools` names no
//!   type of this module); each is written to the store's `errors` table, `diagnostics.recent`
//!   groups the last [`RECENT_CAPACITY`] by code, and each is published on the `diagnostics`
//!   topic as `{kind: "error", code, tool?, at}`.
//!   A job's final failure is one too: as a [`JobCompletion`] it records the error with the job's
//!   kind as the tool and the job's id; a cancel, a job that never started and a resolved unknown
//!   job are not failures. The error that stopped a job which is done with a part of its work
//!   ([`JobDone::stopped`]) is one like a failed job's, unless it is a cancel, and its run counts
//!   as one that didn't work; so is the error of a Record step that failed, which ends a job
//!   whose handler worked as failed ([`JobCompletion::record_failed`]). Every message is kept redacted as a bundle's entries are, then with its
//!   paths cut by the rule the core and the apps share (Appendix M "App reports"), as all free text
//!   the store keeps: an occurrence's message and an event's free-text fields ([`EVENT_TEXT_KEYS`];
//!   [`store::Store::set_event_scrub`]) too. Structured data, an occurrence's or an event's, is
//!   redacted, and only the values under [`PATH_KEYS`] are cut: the rest, such as an id the core
//!   reads back, is kept as it is.
//! - **The event log** (APP-134, QA-106; Appendix M "The event log"): the server hands every
//!   event the bus publishes to the store's sink from the bus's start, and the store keeps
//!   them all but APP-134's leave-outs. [`Diagnostics::event_history`] reads the newest of them
//!   back by the store's row id (`diagnostics.events`), so the log shows the events from before
//!   the app or the core started. A first page (no `before`) reads every topic's
//!   seq first ([`EventBus::seqs`]), then waits for the store to commit every event published
//!   before, and leaves out this run's events published after: with those `seqs`, an app tells
//!   which live events the page already holds (at or below its topic's seq) from those that
//!   follow it, so its log has no gap and no repeat.
//! - **The bundle** ([`bundle`]): one zip in `<local dir>\diagnostics\`, written through the
//!   store's cache writer, never holding a workspace file, every entry redacted
//!   ([`crate::redact`]); shareable by default, without a job's arguments, or full by name;
//!   from a finding, with its occurrences and the logs of their time; previewed first in a
//!   folder under the diagnostics folder when asked. Nothing is sent anywhere (ARCH-122): the
//!   bundle leaves the machine only when you hand it on.
//! - **Versions**: the apps whose `core/hello` this core answered, by app, with the
//!   `build_id` each gave (a [`ConnObserver`]).
//! - **Its own health** ([`health`], QA-117; Appendix M "Diagnostics watches itself"): the
//!   events the bus dropped, by reason, and those of a kind the event registry doesn't declare,
//!   the store's failed writes, size and state, each detector's and check's heartbeat and
//!   whether it is late (a late one raises `diagnostics.heartbeat_missed`), and the clock jumps,
//!   each a marker in the event log ([`Diagnostics::health`], [`Diagnostics::watch_itself`]).
//!   The test kit reads it at the end of every core test (build check 5).
//!
//! The server builds it with the telemetry and the engines' slot, registers its tools, sets
//! it as the dispatcher's error sink and adds it to the router's observers. No other module
//! names it.

pub mod bundle;
pub mod checks;
pub mod detectors;
pub mod envrecord;
pub mod findings;
pub mod fixes;
pub mod health;
pub mod kept_logs;
pub mod known;
pub mod log_files;
pub mod notify;
pub mod place;
pub mod recent;
pub mod store;
pub mod tools;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::ops::ControlFlow;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use lil_platform::{Clock, Env};
use lil_protocol::app::AppSessionRun;
use lil_protocol::{
    CallerKind, CodeSpec, ErrorBody, EventParams, LIST_ROWS_BYTES, Outcome, ToolOutput, codes,
};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Value, json};

pub use crate::redact::Redactor;
pub use bundle::{
    BundleResult, Destination, FULL_WARNING, Form, LOG_TAIL_BYTES, PREVIEW_KEEP, Preview,
    PreviewFile,
};
pub use checks::{
    Check, CheckInfo, CheckRan, CheckResult, CheckRun, CheckSources, CheckState, Runs, Severity,
};
pub use detectors::{Detector, DetectorBeat, DetectorSources};
pub use findings::{
    Detail, Finding, GOOD_RUNS, Listed, MAX_LISTED, MAX_OPEN_ROWS, MAX_SHOWN_OCCURRENCES,
    OCCURRENCE_WINDOW, Occurrence, Refused, State, finding_id, finding_key,
};
use findings::{Effects, Findings, Kept, claimed_entry};
pub use fixes::{
    CoreRestart, Fix, FixAnswer, FixFailure, FixOffer, FixResult, FixRun, FixWork, Fixes, NotBuilt,
    Ran, Undo, fixes_at,
};
pub use health::{CLOCK_JUMP, Health, Heartbeat, LATE_AFTER, StoreState, watch_by_itself};
pub use log_files::INCIDENT_MARGIN;
pub use notify::{DiagnosticsToast, PostToast};
pub use place::{Component, Place};
use recent::STORED_MESSAGE_CHARS;
pub use recent::{
    DEFAULT_RECENT, ErrorGroup, MAX_MESSAGE_CHARS, MAX_RECENT, RECENT_CAPACITY, cut_message,
};
use store::{ErrorRow, Row};
pub use store::{STORE_FILE, Store};
pub use tools::register_diagnostics_tools;

use crate::engines::comfyui::INVENTORY_KIND;
use crate::engines::tools::EnginesSlot;
use crate::events::EventBus;
use crate::events::{Op, PlaceComponent, Reporter, app_op, app_op_subject};
use crate::jobs::{
    COMPLETION_GRACE, JOB_CANCELLED, JobCompletion, JobCtx, JobDone, JobFuture, is_cancelled,
    never_started, resolved_unknown,
};
use crate::session::Session;
use crate::store::FailPoints;
use crate::telemetry::{Telemetry, format_ts};
use crate::tools::ErrorSink;
use crate::transport::ConnObserver;

/// The module of the diagnostics tools (always available, P4a-R24); `tools` defines it.
pub use crate::tools::DIAGNOSTICS_MODULE;
/// The topic each recorded error, and each finding's occurrence and change, is published on.
pub const DIAGNOSTICS_TOPIC: &str = "diagnostics";
/// The process at whose place `diagnostics.store_unavailable` is a finding: the core.
pub const STORE_PROCESS: &str = "lil-core";
/// The most events one `diagnostics.events` call returns.
pub const MAX_EVENT_PAGE: u32 = 1000;
/// The longest the snooze timer waits while a snooze is pending before it reads the clock
/// again, so a wall clock that jumped (the PC slept) is caught up with.
pub const SNOOZE_RECHECK: Duration = Duration::from_secs(60);
/// The most bytes of an occurrence's data kept (as JSON, redacted); larger data is kept as
/// `{cut: true, bytes}`.
pub const MAX_DATA_BYTES: usize = 8 * 1024;

/// The event log's history (`diagnostics.events`; module docs).
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct EventHistory {
    /// At most `limit` events, oldest first.
    pub events: Vec<LoggedEvent>,
    /// The page stopped before `limit` so as to fit one line ([`LIST_ROWS_BYTES`]): older
    /// events may follow, read with `before` its oldest one's id.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub more: bool,
    /// For a first page (no `before`): each topic's seq when the history was read, for every
    /// live topic asked for and every topic of this run's events in the page (one the bus has
    /// forgotten since included). Every event of the topic at or below it is in the history,
    /// unless it is left out or older than the page; every later one isn't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seqs: Option<BTreeMap<String, u64>>,
}

/// One event of the event log's history.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct LoggedEvent {
    /// The store's row id: a later event has a higher one; `before` takes it.
    pub id: i64,
    /// When it was published (RFC 3339 UTC).
    pub at: String,
    /// The event alone would fill an answer's line ([`LIST_ROWS_BYTES`]), so its data is left
    /// out (`data` is null): the bytes of the event.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_left_out: Option<usize>,
    /// Its `lil/event` params as it was published: topic, seq, kind, data, `v` and `span`.
    #[serde(flatten)]
    pub event: EventParams,
}

/// Where the bundle reads the hardware and the engines; either may be missing (tests). And
/// what tells whether a folder is synced (`diagnostics.bundle_destination`): the core's probe,
/// or with none the system's. And the workspaces the core looks at ([`LookedAt`]), and the fail
/// points of a bundle's save (tests).
#[derive(Clone, Default)]
pub struct DiagnosticsSources {
    pub telemetry: Option<Arc<Telemetry>>,
    pub engines: Option<EnginesSlot>,
    pub probe: Option<Arc<dyn lil_platform::fs::Probe>>,
    pub workspaces: Option<LookedAt>,
    pub failpoints: Option<Arc<FailPoints>>,
}

/// The ids of the workspaces the core looks at now, the open ones and the default (`None`: it
/// can't be told): a finding at another is not checked any more ([`findings`] module docs).
pub type LookedAt = Arc<dyn Fn() -> Option<BTreeSet<String>> + Send + Sync>;

/// The core's diagnostics (module docs).
pub struct Diagnostics {
    env: Env,
    clock: Arc<dyn Clock>,
    events: Arc<EventBus>,
    sources: DiagnosticsSources,
    /// `diagnostics.db` (module docs); shared with the bundle's blocking read.
    store: Arc<Store>,
    /// Each app that said hello, with its `build_id`.
    apps: Mutex<BTreeMap<String, String>>,
    /// Every bundle path handed out (lower-cased): never handed out again.
    handed: Arc<Mutex<HashSet<PathBuf>>>,
    /// When the incidents' log lines were last kept ([`kept_logs`]), by the monotonic clock.
    logs_kept: Mutex<Option<Duration>>,
    /// Every finding (module docs). Its rows are written, and its events published, under
    /// this lock, so the store and the topic see its changes in order.
    findings: Mutex<Findings>,
    /// The open findings that carry a claim, as their code, a line feed and their place (the
    /// text their key hashes), each with the operation keys its claim holds, kept by every
    /// change's rows ([`Diagnostics::apply`]). A background failure's pass looks here first,
    /// without the findings' lock: unless its place has a claimed finding whose claim holds its
    /// operation's key, it does nothing at all.
    claimed: Mutex<HashMap<String, HashSet<String>>>,
    /// The snooze timer's wake-ups ([`snooze_timer`]).
    timer: Arc<Timer>,
    /// The checks, their last runs and their one-at-a-time lock ([`checks`]).
    checks: checks::CheckBook,
    /// The detectors, their heartbeats and what they remember between runs ([`detectors`]).
    detectors: detectors::DetectorBook,
    /// The fixes, their runs and the confirmations they wait on ([`fixes`]).
    fixes: fixes::FixBook,
    /// The environment records and the open runs ([`envrecord`]).
    envs: envrecord::EnvBook,
    /// The findings that may notify, in order, until the notifications' task takes them
    /// ([`notify`]).
    toasts: notify::Toasts,
    /// Its watch of itself: the heartbeats' lateness, the apps connected, the clock jumps
    /// ([`health`]).
    watch: health::Watch,
}

impl Drop for Diagnostics {
    fn drop(&mut self) {
        self.timer.stop();
    }
}

/// What the snooze timer's thread waits on: a change of the snoozes, the clock moving, or the
/// end of its `Diagnostics`.
#[derive(Default)]
struct Timer {
    state: Mutex<TimerState>,
    woken: Condvar,
}

#[derive(Default)]
struct TimerState {
    kicked: bool,
    stopped: bool,
}

impl Timer {
    fn kick(&self) {
        lock(&self.state).kicked = true;
        self.woken.notify_all();
    }

    fn stop(&self) {
        lock(&self.state).stopped = true;
        self.woken.notify_all();
    }
}

/// The snooze timer: it ends every snooze whose time has come, then waits until the earliest
/// pending one ends (at most [`SNOOZE_RECHECK`]), or until it is kicked; it stops with its
/// `Diagnostics`, holding it only while it works.
fn snooze_timer(diagnostics: &Weak<Diagnostics>, timer: &Timer) {
    loop {
        let Some(d) = diagnostics.upgrade() else {
            return;
        };
        let next = d.change(|f, _, _| f.next_wake());
        let wait = next.map(|until| {
            let left = until.saturating_sub(store::ms(d.clock.utc_now()));
            Duration::from_millis(u64::try_from(left).unwrap_or(0)).min(SNOOZE_RECHECK)
        });
        drop(d);
        let state = lock(&timer.state);
        let idle = |s: &mut TimerState| !s.kicked && !s.stopped;
        let mut state = match wait {
            Some(wait) => {
                timer
                    .woken
                    .wait_timeout_while(state, wait, idle)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0
            }
            None => timer
                .woken
                .wait_while(state, idle)
                .unwrap_or_else(PoisonError::into_inner),
        };
        if state.stopped {
            return;
        }
        state.kicked = false;
    }
}

impl std::fmt::Debug for Diagnostics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Diagnostics").finish_non_exhaustive()
    }
}

/// `m`, also when a holder panicked: every update is one statement.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Diagnostics {
    /// Diagnostics over `store` (module docs), with the findings it holds; a store that is
    /// already in memory reports `diagnostics.store_unavailable` at once, one that goes to
    /// memory later when it does.
    pub fn new(
        env: Env,
        clock: Arc<dyn Clock>,
        events: Arc<EventBus>,
        sources: DiagnosticsSources,
        store: Store,
    ) -> Arc<Diagnostics> {
        let findings = Findings::load(store.findings(), store.finding_keys());
        let claimed = Mutex::new(findings.claimed());
        let findings = Mutex::new(findings);
        let heartbeats = store.heartbeats();
        let detectors = detectors::DetectorBook::new(heartbeats.clone());
        let checks = checks::CheckBook::new(heartbeats);
        let fixes = fixes::FixBook::new(store.take_fix_runs());
        let watch = health::Watch::new(&*clock);
        let diagnostics = Arc::new(Diagnostics {
            env,
            clock,
            events,
            sources,
            store: Arc::new(store),
            apps: Mutex::new(BTreeMap::new()),
            handed: Arc::new(Mutex::new(HashSet::new())),
            logs_kept: Mutex::new(None),
            findings,
            claimed,
            timer: Arc::new(Timer::default()),
            checks,
            detectors,
            fixes,
            envs: envrecord::EnvBook::default(),
            toasts: notify::Toasts::default(),
            watch,
        });
        {
            let weak = Arc::downgrade(&diagnostics);
            let timer = diagnostics.timer.clone();
            std::thread::Builder::new()
                .name("diagnostics-snooze".into())
                .spawn(move || snooze_timer(&weak, &timer))
                .expect("the diagnostics snooze timer starts");
        }
        diagnostics.change(|f, _, fx| f.unsettled(fx));
        // The server sets it before the bus has the store's sink; set again here for a store
        // opened elsewhere.
        diagnostics
            .store
            .set_event_scrub(event_scrub(diagnostics.env.clone()));
        let weak = Arc::downgrade(&diagnostics);
        diagnostics
            .store
            .set_unavailable_hook(Box::new(move |why: &str| {
                if let Some(d) = weak.upgrade() {
                    let place = Place::new(Component::Process, STORE_PROCESS);
                    d.report(
                        &codes::DIAGNOSTICS_STORE_UNAVAILABLE,
                        place,
                        why,
                        Value::Null,
                    );
                }
            }));
        diagnostics
    }

    /// The pass of `code` at `place` by something that tested again only part of what its
    /// occurrences named: its open finding is verified at once, with or without a claim,
    /// unless a key its episode met is in `untested` ([`Findings::pass_tested`]). A bundle
    /// passes `diagnostics.bundle_incomplete` so ([`bundle`] module docs).
    pub(crate) fn pass_tested(&self, code: &CodeSpec, place: &Place, untested: &HashSet<String>) {
        self.change(|f, now_ms, fx| f.pass_tested(code.code, place, untested, now_ms, fx));
    }

    /// The store (module docs).
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Writes an error outcome to the store and publishes it on the `diagnostics` topic as
    /// `{kind: "error", code, tool?, at}`.
    pub fn record_error(&self, code: &str, tool: Option<&str>, message: &str, at_ms: i64) {
        self.record(code, tool, None, message, at_ms);
    }

    /// [`Diagnostics::record_error`], for a job's final failure too (`job_id`; its event
    /// carries it). The message is kept redacted as a bundle's entries are, its paths cut
    /// ([`paths_cut`]), whichever path it came by, so every row of `diagnostics.recent` reads
    /// the same way.
    fn record(
        &self,
        code: &str,
        tool: Option<&str>,
        job_id: Option<&str>,
        message: &str,
        at_ms: i64,
    ) {
        // The redaction reads suite.toml and asks Windows for the long and short names of the
        // profile folder (its drive isn't checked) and of each config_dir on a local drive, for
        // every error kept (a tool call's or a job's), as the caps read suite.toml at each use:
        // brief, and only on an error path.
        let suite_toml = self.env.read_suite_toml().ok();
        let (message, _) =
            crate::redact::redactor_for(&self.env, suite_toml.as_deref()).text(message);
        let message = paths_cut(&message);
        self.store.write(vec![Row::Error(ErrorRow {
            at_ms,
            code: code.to_string(),
            tool: tool.map(str::to_string),
            job_id: job_id.map(str::to_string),
            message: cut_message(&message, STORED_MESSAGE_CHARS),
        })]);
        let mut data = json!({"kind": "error", "code": code});
        if let Some(tool) = tool {
            data["tool"] = json!(tool);
        }
        if let Some(job_id) = job_id {
            data["job_id"] = json!(job_id);
        }
        data["at"] = json!(format_ts(at_ms));
        self.events.publish(DIAGNOSTICS_TOPIC, data);
    }

    /// Records job `job`'s final failure `error` (module docs).
    fn record_job_error(&self, job: &JobCtx, error: &ErrorBody) {
        let at_ms = store::ms(self.clock.utc_now());
        self.record(
            &error.code,
            Some(job.spec.kind),
            Some(job.id.as_str()),
            &error.message,
            at_ms,
        );
    }

    /// The kept errors, one group per code, the one whose last error is newest first; at most
    /// `limit` groups, each `last_message` cut at [`MAX_MESSAGE_CHARS`]. It waits for the
    /// store's writer ([`recent_uncut`]): on the runtime, call it with `spawn_blocking`.
    pub fn recent(&self, limit: u32) -> Vec<ErrorGroup> {
        let mut groups = recent_uncut(&self.store, limit);
        for g in &mut groups {
            g.last_message = cut_message(&g.last_message, MAX_MESSAGE_CHARS);
        }
        groups
    }

    /// The event log's history (module docs): the newest `limit` events kept, below the row id
    /// `before` when given, of `topics` when given, oldest first; a first page (no `before`)
    /// says each topic's seq it stands for. It waits for the store's writer: on the runtime,
    /// call it with `spawn_blocking`.
    pub fn event_history(
        &self,
        before: Option<i64>,
        topics: Option<&[String]>,
        limit: usize,
    ) -> EventHistory {
        // The seqs before the flush: every event at or below them is then committed.
        let seqs = before.is_none().then(|| self.events.seqs());
        self.event_history_as_of(seqs, before, topics, limit)
    }

    /// [`Diagnostics::event_history`] with a first page's cut `seqs` taken by the caller from
    /// the same bus ([`EventBus::seqs`]; `None` for a later page). It waits for the store's
    /// writer too.
    #[doc(hidden)]
    pub fn event_history_as_of(
        &self,
        seqs: Option<crate::events::Seqs>,
        before: Option<i64>,
        topics: Option<&[String]>,
        limit: usize,
    ) -> EventHistory {
        self.store.flush();
        let run_from = self.store.run_from();
        // This run's topics in the page: their seqs are said even once the bus forgot them.
        let mut paged: BTreeSet<String> = BTreeSet::new();
        // What the page's events take, and whether that ended it.
        let (mut bytes, mut more) = (0, false);
        // Kept, and parsed, as the rows are read, so a row past the cut or that doesn't parse
        // doesn't make the page short.
        let events = self.store.events(before, topics, limit, |row| {
            let this_run = row.id >= run_from;
            if this_run && seqs.as_ref().is_some_and(|s| row.seq > s.of(&row.topic)) {
                return ControlFlow::Continue(None);
            }
            let event = serde_json::from_str(&row.line)
                .ok()
                .and_then(|mut message: Value| Some(message.get_mut("params")?.take()))
                .and_then(|params| serde_json::from_value(params).ok());
            let Some(mut event): Option<EventParams> = event else {
                return ControlFlow::Continue(None);
            };
            // The stored line's envelope is about as long as the page's `id` and `at`.
            let mut size = row.line.len();
            let data_left_out = (size > LIST_ROWS_BYTES).then_some(size);
            if data_left_out.is_some() {
                event.data = Value::Null;
                size = serde_json::to_string(&event).map_or(0, |left| left.len());
            }
            bytes += size;
            if bytes > LIST_ROWS_BYTES {
                more = true;
                return ControlFlow::Break(());
            }
            if this_run {
                paged.insert(row.topic);
            }
            ControlFlow::Continue(Some(LoggedEvent {
                id: row.id,
                at: format_ts(row.at_ms),
                data_left_out,
                event,
            }))
        });
        let seqs = seqs.map(|s| {
            s.live()
                .keys()
                .filter(|topic| topics.is_none_or(|t| t.contains(topic)))
                .chain(paged.iter())
                .map(|topic| (topic.clone(), s.of(topic)))
                .collect()
        });
        EventHistory { events, more, seqs }
    }

    /// One occurrence of `code` at `place` (module docs), with `message` and `data` (`null`
    /// for none), both redacted as a bundle's entries are, and their paths cut, before they are
    /// kept. It never
    /// waits on the store.
    pub fn report(&self, code: &CodeSpec, place: Place, message: &str, data: Value) {
        self.occur(code, &place, None, message, &data, true);
    }

    /// [`Diagnostics::report`] of a finding that is claimed at once, by what reports it: the
    /// change it makes never needed you, so it doesn't notify ([`notify`]).
    pub(crate) fn report_claimed_at_once(
        &self,
        code: &CodeSpec,
        place: Place,
        message: &str,
        data: Value,
    ) {
        self.occur(code, &place, None, message, &data, false);
    }

    /// [`Diagnostics::report`], met by the operation of key `op_key` (the route's reports);
    /// `notify`: the change it makes may notify.
    fn occur(
        &self,
        code: &CodeSpec,
        place: &Place,
        op_key: Option<&str>,
        message: &str,
        data: &Value,
        notify: bool,
    ) {
        let now_ms = store::ms(self.clock.utc_now());
        let now = self.clock.monotonic();
        let current = crate::events::span::current();
        let (env_record, run) =
            self.occurred_in(current.as_deref(), || finding_id(code.code, place));
        let span = current.as_ref().map(|s| s.id().to_string());
        // The redaction reads suite.toml and asks Windows for the long and short names of the
        // profile folder (its drive isn't checked) and of each config_dir on a local drive: done
        // before the findings' lock is taken, and only when this report opens a row. Should another
        // report change the finding in between so that this one opens a row after all, it is
        // done under the lock instead.
        let named = findings::named(data);
        let opens = self
            .kept_findings()
            .opens_row(code.code, place, now, &named);
        let kept = opens.then(|| self.kept(message, data, span.clone(), env_record.clone(), run));
        let limited = data.get("limited").and_then(Value::as_u64).unwrap_or(0);
        let unrecorded = env_record.is_none();
        let mut findings = self.kept_findings();
        let mut fx = Effects::default();
        findings.occur(
            code.code,
            place,
            op_key,
            now_ms,
            now,
            || kept.unwrap_or_else(|| self.kept(message, data, span, env_record, run)),
            &named,
            limited,
            &mut fx,
        );
        if !notify {
            fx.toasts.clear();
        }
        self.apply(&findings, fx);
        // Its row is queued: a run's record taken since can't miss it.
        if let Some(current) = current.filter(|_| unrecorded) {
            self.unrecorded_written(&current);
        }
    }

    /// `message` and `data` as an occurrence row keeps them: redacted, and cut; with the
    /// id of the span it was reported in, the hash of the environment record it happened
    /// under and the id of the run it happened in ([`envrecord`]).
    fn kept(
        &self,
        message: &str,
        data: &Value,
        span: Option<String>,
        env_record: Option<String>,
        run: Option<i64>,
    ) -> Kept {
        let suite_toml = self.env.read_suite_toml().ok();
        let redactor = crate::redact::redactor_for(&self.env, suite_toml.as_deref()).compile();
        let message = cut_message(&paths_cut(&redactor.text(message).0), STORED_MESSAGE_CHARS);
        let data = (!data.is_null()).then(|| {
            json_paths_cut(&redactor, data, &path_key).map_or_else(
                || unkept(data.to_string().len(), data).to_string(),
                |kept| cut_data(kept.to_string(), data),
            )
        });
        Kept {
            message,
            data,
            span,
            env_record,
            run,
        }
    }

    /// Writes `fx`'s rows and publishes its events, in order, and queues its notifications with
    /// those a closed cause released ([`Findings::release`]); called under the findings' lock.
    fn apply(&self, findings: &Findings, mut fx: Effects) {
        findings.release(&mut fx);
        if !fx.claims.is_empty() {
            let mut claimed = lock(&self.claimed);
            for (entry, keys) in fx.claims {
                match keys {
                    Some(keys) => {
                        claimed.insert(entry, keys);
                    }
                    None => {
                        claimed.remove(&entry);
                    }
                }
            }
        }
        self.store.write(fx.rows);
        for event in fx.events {
            self.events.publish(DIAGNOSTICS_TOPIC, event);
        }
        self.toasts.queue(fx.toasts);
    }

    /// The findings, without the closed ones the store's pruning removed since
    /// ([`Store::take_forgotten`]), whose fix runs went with them.
    fn kept_findings(&self) -> MutexGuard<'_, Findings> {
        let mut findings = lock(&self.findings);
        let gone = self.store.take_forgotten();
        if !gone.is_empty() {
            findings.forget(&gone);
            self.fixes.forget(&gone);
        }
        findings
    }

    /// Runs `change` on the findings, told which workspaces and backup drives the core looks at
    /// now, after the snoozes whose time has come end, and applies what it did.
    fn change<T>(&self, change: impl FnOnce(&mut Findings, i64, &mut Effects) -> T) -> T {
        let now_ms = store::ms(self.clock.utc_now());
        let workspaces = self.sources.workspaces.as_ref().and_then(|ids| ids());
        // The drives' list is read from `suite.toml` each time, so only while it can matter.
        let drives = lock(&self.findings).at_a_backup_drive();
        let drives = drives.then(|| self.doctor()?.backup_drives()).flatten();
        let mut findings = self.kept_findings();
        let mut fx = Effects::default();
        findings.workspaces(workspaces, &mut fx);
        findings.backup_drives(drives.map(BTreeSet::from_iter), &mut fx);
        findings.wake(now_ms, &mut fx);
        let out = change(&mut findings, now_ms, &mut fx);
        self.apply(&findings, fx);
        out
    }

    /// `diagnostics.findings` (module docs of [`findings`]).
    pub fn findings(&self, state: Option<State>, needs_you: Option<bool>) -> Listed {
        self.change(|f, now_ms, _| f.list(state, needs_you, now_ms))
    }

    /// How many things need you (QA-116's count; [`findings`] module docs, "Inhibition"): a
    /// finding an open one caused counts with its cause, so one problem counts once.
    pub fn needs_you(&self) -> u64 {
        self.change(|f, _, _| f.needs_you())
    }

    /// `diagnostics.finding`: the finding `id` with its newest occurrence rows, its fix runs
    /// and what changed since the last run that worked ([`envrecord`]); `None` for no such
    /// finding. It waits for the store's writer: on the runtime, call it with
    /// `spawn_blocking`.
    pub fn finding(&self, id: &str) -> Option<Detail> {
        let (finding, key) = self.change(|f, _, _| f.get(id))?;
        self.store.flush();
        let (rows, all) = self.store.occurrences(&key, MAX_SHOWN_OCCURRENCES);
        let shown = u64::try_from(rows.len()).unwrap_or(u64::MAX);
        let what_changed = self.what_changed(&key, &finding.id);
        Some(Detail {
            finding,
            occurrences: rows.into_iter().map(Occurrence::of).collect(),
            left_out: all.saturating_sub(shown),
            fix_runs: self.fix_runs_of(&key),
            what_changed,
        })
    }

    /// `diagnostics.seen`: each `new` or `came_back` one of `ids` becomes `ongoing`; refused,
    /// with nothing changed, when one of them is no finding's id.
    pub fn seen(&self, ids: &[String]) -> Result<Vec<Finding>, Refused> {
        self.change(|f, _, fx| f.seen(ids, fx))
    }

    /// `diagnostics.snooze`: `snoozed` until `until_ms` (Unix ms), when the snooze timer makes
    /// it `ongoing` (`verifying` when it carries a claim); refused when `until_ms` is not in the future, or the finding is closed.
    pub fn snooze(&self, id: &str, until_ms: i64) -> Result<Vec<Finding>, Refused> {
        let snoozed = self.change(|f, now_ms, fx| f.snooze(id, until_ms, now_ms, fx));
        self.timer.kick();
        snoozed
    }

    /// Tells the snooze timer the clock moved: it reads it again now. For a jump of the wall
    /// clock, and for a test's fake clock, which moves without time passing.
    pub fn clock_moved(&self) {
        self.timer.kick();
    }

    /// `diagnostics.dismiss`: `dismissed`.
    pub fn dismiss(&self, id: &str) -> Result<Vec<Finding>, Refused> {
        self.change(|f, now_ms, fx| f.dismiss(id, now_ms, fx))
    }

    /// The apps that said hello, by app, with their `build_id`.
    pub(crate) fn apps(&self) -> BTreeMap<String, String> {
        lock(&self.apps).clone()
    }
}

/// A job's run kind (`job:<kind>`, [`envrecord`]).
fn job_run(job: &JobCtx) -> String {
    format!("job:{}", job.spec.kind)
}

impl JobCompletion for Diagnostics {
    /// A job's run starts ([`envrecord`]): opened in its span, with the record taken now,
    /// its models those its arguments name.
    fn started<'a>(&'a self, job: &'a JobCtx) -> JobFuture<'a, ()> {
        Box::pin(async move {
            let kind = job_run(job);
            self.run_opened(&kind, job.id.as_str());
            self.run_recorded(&kind, job.id.as_str(), Some(&job.spec.args))
                .await;
        })
    }

    fn completed<'a>(
        &'a self,
        job: &'a JobCtx,
        outcome: &'a Outcome<ToolOutput>,
        done: Option<&'a JobDone>,
    ) -> JobFuture<'a, ()> {
        Box::pin(async move {
            // Not failures: a cancel, a job that never started, an unknown one you resolved.
            if let Outcome::Error { error } = outcome
                && !(is_cancelled(outcome) || never_started(outcome) || resolved_unknown(outcome))
            {
                self.record_job_error(job, error);
            }
            let stopped = done.and_then(|done| done.stopped.as_ref());
            if let Some(error) = stopped.filter(|e| e.code != JOB_CANCELLED) {
                self.record_job_error(job, error);
            }
            // Its run ends ([`envrecord`]), its error among its findings; a job that never
            // started in this core has none. One that still has its Record step to come worked
            // only once that has.
            let ok = matches!(outcome, Outcome::Ok(_)) && stopped.is_none();
            if !(ok && done.is_some_and(|done| done.record.is_some())) {
                self.run_closed(&job_run(job), job.id.as_str(), ok);
            }
            // An inventory read ComfyUI's version and nodes again: from now on they are the
            // environment ([`envrecord`]), without waiting past what a shutdown gives a completion.
            if job.spec.kind == INVENTORY_KIND && matches!(outcome, Outcome::Ok(_)) {
                let record = self.environment_within(COMPLETION_GRACE / 2, None).await;
                self.keep_record(&record);
            }
        })
    }

    fn succeeded<'a>(&'a self, job: &'a JobCtx) -> JobFuture<'a, ()> {
        self.run_closed(&job_run(job), job.id.as_str(), true);
        Box::pin(std::future::ready(()))
    }

    fn record_failed<'a>(&'a self, job: &'a JobCtx, error: &'a ErrorBody) -> JobFuture<'a, ()> {
        self.record_job_error(job, error);
        self.run_closed(&job_run(job), job.id.as_str(), false);
        Box::pin(std::future::ready(()))
    }
}

impl ErrorSink for Diagnostics {
    fn record_error(&self, code: &str, tool: Option<&str>, message: &str, at_ms: i64) {
        Diagnostics::record_error(self, code, tool, message, at_ms);
    }
}

/// The codes whose pass through the route verifies at once, claimed or not: a cap back below
/// its alert level, a hardware alert's clear, a walk of a workspace that looked at everything
/// and lists no orphan, an open that takes a workspace's locks, so serves it read-write, a
/// workspace whose folder is watched, a cycle of the integrity pass that ended with nothing
/// left that doesn't match, and an inventory of ComfyUI's models that read everything there is.
pub const VERIFIED_AT_ONCE: &[&CodeSpec] = &[
    &codes::CAP_ALERT,
    &codes::HARDWARE_ALERT,
    &codes::INTEGRITY_MISMATCH,
    &codes::MODEL_UNREADABLE,
    &codes::STORE_ORPHAN,
    &codes::WATCH_LOST,
    &codes::WORKSPACE_READ_ONLY,
];

/// The place of what the route reports or passes of `code`: a `core.bug`'s names its operation
/// too, for any fault of the core's own code has that code, so two of them are two findings.
fn route_place(code: &CodeSpec, component: PlaceComponent, subject: &str, op: Op<'_>) -> Place {
    if code.code == codes::CORE_BUG.code {
        Place::met_by(component, subject, op.id())
    } else {
        Place::new(component, subject)
    }
}

/// The core's reporting route ends here (`EventBus::set_reporter`): a background failure of
/// any module becomes a `failure` event and opens or updates its finding.
impl Reporter for Diagnostics {
    fn report(
        &self,
        code: &CodeSpec,
        component: PlaceComponent,
        subject: &str,
        op: Op<'_>,
        message: &str,
        data: Value,
    ) {
        let place = route_place(code, component, subject, op);
        self.occur(code, &place, Some(&op.key(subject)), message, &data, true);
    }

    /// A module's `passed` (QA-114). Which it is comes from the detector registry
    /// ([`detectors::raises`]) and [`VERIFIED_AT_ONCE`]:
    /// - a code a detector raises is verified only by that detector's healthy run, at once and
    ///   with or without a claim ([`detectors`], as a check's pass is): any other pass of it
    ///   does nothing, also when the code is a background one (`engine.exited`, `log.capped`,
    ///   `telemetry.memory_only`);
    /// - a code of [`VERIFIED_AT_ONCE`] is passed only by something that tests the whole
    ///   condition its place names again, so its pass verifies at once ([`Findings::pass`]);
    /// - any other code is a module's own operation that failed, a background failure's or not
    ///   (`core.bug`, `manifest.needs_repair`), so its pass is a good run of that operation
    ///   ([`Findings::good_run`]): it counts only for a claimed finding whose claim holds
    ///   `op`'s key, or whatever the subject for a `core.bug`, verified once each key its claim
    ///   holds has [`GOOD_RUNS`]; an unclaimed one is left as it is.
    ///
    /// Every site that reports a code passes it with the same operation each time
    /// that operation succeeds (Appendix M), so the pass is cheap when its operation's key isn't
    /// claimed there: it checks the claimed keys and returns, with no event, no store write, no
    /// log line and no findings' lock.
    fn pass(&self, code: &CodeSpec, component: PlaceComponent, subject: &str, op: Op<'_>) {
        self.route_pass(code, component, subject, op, false);
    }

    /// [`Reporter::pass`] of an operation that runs once for good on its subject: its key has
    /// all [`GOOD_RUNS`] at once ([`Findings::good_run`]).
    fn settle(&self, code: &CodeSpec, component: PlaceComponent, subject: &str, op: Op<'_>) {
        self.route_pass(code, component, subject, op, true);
    }
}

impl Diagnostics {
    /// The route's pass ([`Reporter::pass`]), `settled` or not.
    fn route_pass(
        &self,
        code: &CodeSpec,
        component: PlaceComponent,
        subject: &str,
        op: Op<'_>,
        settled: bool,
    ) {
        if VERIFIED_AT_ONCE.iter().any(|c| c.code == code.code) {
            let place = Place::new(component, subject);
            self.change(|f, now_ms, fx| f.pass(code.code, &place, now_ms, fx));
        } else {
            // Nothing claimed anywhere, the usual case: nothing to build.
            if lock(&self.claimed).is_empty() {
                return;
            }
            // Its detector's healthy run alone verifies it (`Reporter::pass`).
            if detectors::raises(code.code) {
                return;
            }
            // The place and its entry are made before the claimed findings' lock is taken
            // again, so a pass holds that lock only to look.
            let place = route_place(code, component, subject, op);
            let entry = claimed_entry(code.code, &place.to_string());
            let key = {
                let claimed = lock(&self.claimed);
                let Some(keys) = claimed.get(&entry) else {
                    return;
                };
                let key = op.key(subject);
                // A `core.bug`'s good run counts on any subject ([`Findings::good_run`]).
                if code.code != codes::CORE_BUG.code && !keys.contains(&key) {
                    return;
                }
                key
            };
            self.change(|f, now_ms, fx| f.good_run(code.code, &place, &key, settled, now_ms, fx));
        }
    }
}

impl ConnObserver for Diagnostics {
    fn said_hello(&self, conn_id: u64, session: &Session, build_id: &str) {
        if let CallerKind::Ui(app) = &session.caller {
            lock(&self.apps).insert(app.clone(), build_id.to_string());
            self.app_connected(conn_id, session.caller.to_string());
            self.app_started();
        }
    }

    /// A finished session of an app of this build is a good run of what it ran and didn't meet
    /// (Appendix M "App sessions", QA-114). Another build's app may not hold the fix.
    fn app_session(&self, app: &CallerKind, run: &AppSessionRun) {
        if run.build != lil_protocol::BUILD_ID || lock(&self.claimed).is_empty() {
            return;
        }
        let ran = |code: &str, place: &str| -> Option<String> {
            let (_, subject) = place.split_once(':')?;
            let ran = if code == codes::UI_FROZEN.code {
                true
            } else if code == codes::CORE_NOT_ANSWERING.code {
                run.core_answered
            } else if code == codes::UI_QT_WARNING.code {
                let (file, _) = place::qml_category(place.strip_prefix("qml:")?);
                let file = match file.rsplit_once(':') {
                    Some((file, line)) if line.parse::<u32>().is_ok() => file,
                    _ => file,
                };
                run.files.iter().any(|f| f == file)
            } else {
                false
            };
            let met = run.met.iter().any(|m| m.code == code && m.place == place);
            let subject = app_op_subject(app, None, subject);
            (ran && !met).then(|| app_op(&subject).key(""))
        };
        self.change(|f, now_ms, fx| {
            f.app_session(&app.to_string(), run.began_ms, ran, now_ms, fx);
        });
    }

    /// An app's connection ends: its heartbeats are no longer watched ([`health`]).
    fn closed(&self, conn_id: u64) {
        self.connection_closed(conn_id);
    }
}

/// `text` (redacted) with each path cut by the rule the core and the apps share
/// ([`lil_platform::path_text::without_paths`]; the profile folder is already its placeholder),
/// line by line: how the store keeps every message (module docs).
pub(crate) fn paths_cut(text: &str) -> String {
    let none = lil_platform::path_text::Profile::default();
    text.split_inclusive('\n')
        .map(|line| {
            let (body, end) = line
                .strip_suffix("\r\n")
                .map(|b| (b, "\r\n"))
                .or_else(|| line.strip_suffix('\n').map(|b| (b, "\n")))
                .unwrap_or((line, ""));
            lil_platform::path_text::without_paths(body, &none) + end
        })
        .collect()
}

/// The keys of an occurrence's or an event's data whose values may hold a user's or a
/// project's path, the one list of them: a file or folder the core names by its path (`path`,
/// `file`, `files`, `folder`, `folders`; a workspace path names a project), the two ends of a
/// move (`from`, `to`: a moved asset's event), the orphans a `store.orphan` lists
/// (`orphans`) and what a panic said (`panic`). The core reads none of them back from the store.
/// The store cuts the paths in each string under one of them, at any depth (Appendix M "App
/// reports"). Every other value is kept as redacted: the core reads some back (a heartbeat's id, an
/// operation key, a lock file a fix acts on), and a place (a `place` key) is kept whole, so a
/// file's place keeps its exact file name.
pub(crate) const PATH_KEYS: &[&str] = &[
    "file", "files", "folder", "folders", "from", "orphans", "panic", "path", "to",
];

/// An event's free-text fields, at any depth of its data: cut as a message is.
pub(crate) const EVENT_TEXT_KEYS: &[&str] = &["message", "text"];

/// Each string under a key `cut_key` names, at any depth of `value`, with its paths cut
/// ([`paths_cut`]); a `place` key's value is never cut.
fn cut_under(value: &mut Value, cut_key: &dyn Fn(&str) -> bool) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(|v| cut_under(v, cut_key)),
        Value::Object(map) => {
            for (key, v) in map.iter_mut() {
                if key == "place" {
                    continue;
                }
                if cut_key(key) {
                    cut_all(v);
                } else {
                    cut_under(v, cut_key);
                }
            }
        }
        _ => {}
    }
}

/// Every string of `value` (keys aside) with its paths cut, but a `place` key's.
fn cut_all(value: &mut Value) {
    match value {
        Value::String(s) => {
            let cut = paths_cut(s);
            if cut != *s {
                *s = cut;
            }
        }
        Value::Array(items) => items.iter_mut().for_each(cut_all),
        Value::Object(map) => {
            for (key, v) in map.iter_mut() {
                if key != "place" {
                    cut_all(v);
                }
            }
        }
        _ => {}
    }
}

/// `data` as the store keeps it: redacted by `redactor`, then the strings under the keys
/// `cut_key` names cut ([`cut_under`]). `None`, logged, when the redaction no longer parses as
/// JSON: the store then keeps that it was cut ([`unkept`]), never text that isn't JSON.
fn json_paths_cut(
    redactor: &crate::redact::Compiled,
    data: &Value,
    cut_key: &dyn Fn(&str) -> bool,
) -> Option<Value> {
    let redacted = redactor.text(&data.to_string()).0;
    match serde_json::from_str::<Value>(&redacted) {
        Ok(mut value) => {
            cut_under(&mut value, cut_key);
            Some(value)
        }
        Err(e) => {
            // Not a warning of its own: the kept record says it was cut and why (`not_json`),
            // and a report from here would go through this same cut.
            tracing::info!(error = %e, "redacted data isn't JSON any more; the store keeps only that it was cut");
            None
        }
    }
}

/// An occurrence's data key the store cuts paths under ([`PATH_KEYS`]).
fn path_key(key: &str) -> bool {
    PATH_KEYS.contains(&key)
}

/// An event's data key the store cuts paths under: a path's ([`PATH_KEYS`]) or free text's
/// ([`EVENT_TEXT_KEYS`]).
fn event_key(key: &str) -> bool {
    PATH_KEYS.contains(&key) || EVENT_TEXT_KEYS.contains(&key)
}

/// What the store's writer makes of each batch of events' lines ([`store::Store::set_event_scrub`]):
/// each kept by [`event_kept`], with `env`'s redaction read once per batch. The server sets it
/// on the store before the bus has the store's sink, so no event is kept before it.
pub(crate) fn event_scrub(env: Env) -> store::EventScrub {
    Box::new(move |lines| {
        let suite_toml = env.read_suite_toml().ok();
        let redactor = crate::redact::redactor_for(&env, suite_toml.as_deref()).compile();
        lines.iter().map(|l| event_kept(&redactor, l)).collect()
    })
}

/// An event's `lil/event` line as the store keeps it: its `params.data` redacted and cut by
/// [`json_paths_cut`] under [`event_key`]'s keys, the rest as published; a line that isn't
/// such JSON is redacted and cut as text.
fn event_kept(redactor: &crate::redact::Compiled, line: &str) -> String {
    let Ok(mut message) = serde_json::from_str::<Value>(line) else {
        return paths_cut(&redactor.text(line).0);
    };
    if let Some(data) = message.get_mut("params").and_then(|p| p.get_mut("data")) {
        let bytes = data.to_string().len();
        *data = json_paths_cut(redactor, data, &event_key).unwrap_or_else(|| unkept(bytes, data));
    }
    message.to_string()
}

/// `text`, the redacted `data`, as an occurrence row keeps it: whole, or past
/// [`MAX_DATA_BYTES`] cut to its size, with `data`'s `limited` (an app report's held-back count)
/// kept, so a repeat's adds to it exactly (findings module docs), and its `offline_dropped`
/// (the reports the app dropped with no core link; Appendix M "App reports").
fn cut_data(text: String, data: &Value) -> String {
    if text.len() <= MAX_DATA_BYTES {
        return text;
    }
    cut_away(text.len(), data).to_string()
}

/// What the store keeps of `data`, `bytes` of JSON, when it keeps none of its values: that it
/// was cut, its size, and its `limited` and `offline_dropped` counts ([`cut_data`]).
fn cut_away(bytes: usize, data: &Value) -> Value {
    let mut cut = json!({"cut": true, "bytes": bytes});
    for count in ["limited", "offline_dropped"] {
        if let Some(n) = data.get(count).and_then(Value::as_u64) {
            cut[count] = Value::from(n);
        }
    }
    cut
}

/// [`cut_away`] for data whose redaction no longer parses as JSON ([`json_paths_cut`]), marked
/// `not_json` so the store shows why.
fn unkept(bytes: usize, data: &Value) -> Value {
    let mut cut = cut_away(bytes, data);
    cut["not_json"] = json!(true);
    cut
}

/// [`Diagnostics::recent`] with each `last_message` as kept, for the bundle to redact before
/// it cuts. It waits for the store's writer to commit every error queued before it, so it reads
/// them all (a just-recorded error too); it blocks, so the tool and the bundle run it with
/// `spawn_blocking`.
pub(crate) fn recent_uncut(store: &Store, limit: u32) -> Vec<ErrorGroup> {
    store.flush();
    recent::groups(&store.recent_errors(RECENT_CAPACITY), limit)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The store cuts paths under the path keys only, and, in an event, in its free text too:
    /// a heartbeat's id, a lock file a fix acts on and a place stay as recorded, and a message
    /// that gives its path last keeps its words (Appendix M "App reports").
    #[test] // spec: QA-117, QA-118
    fn only_free_text_and_path_keys_are_cut() {
        let redactor = crate::redact::Redactor::default().compile_with(|_| None, |_| None);
        let data = json!({
            "heartbeats": ["ui:image/frozen_interface"],
            "lock": ".git\\index.lock",
            "place": "file:C:\\x\\Sample Title\\a.png",
            "path": "projects/Sample Title/a.png",
            "orphans": ["projects/Sample Title/b"],
            "nested": {"folders": ["projects/Sample Title"], "kind": "a/b"},
            "moved": {"from": "projects/Sample Title/a", "to": "projects/Sample Title/b"},
            "message": "opened: projects/Sample Title/a.png",
        });
        let kept = json_paths_cut(&redactor, &data, &path_key).unwrap();
        assert_eq!(
            kept,
            json!({
                "heartbeats": ["ui:image/frozen_interface"],
                "lock": ".git\\index.lock",
                "place": "file:C:\\x\\Sample Title\\a.png",
                "path": "<path>",
                "orphans": ["<path>"],
                "nested": {"folders": ["<path>"], "kind": "a/b"},
                "moved": {"from": "<path>", "to": "<path>"},
                "message": "opened: projects/Sample Title/a.png",
            })
        );
        let line = json!({"method": "lil/event", "params": {"topic": "t", "data": data}});
        let event: Value = serde_json::from_str(&event_kept(&redactor, &line.to_string())).unwrap();
        assert_eq!(event["params"]["data"]["message"], "opened: <path>");
        assert_eq!(
            event["params"]["data"]["heartbeats"],
            json!(["ui:image/frozen_interface"])
        );
        assert_eq!(event["params"]["topic"], "t");
        assert_eq!(
            paths_cut("Git's lock file hasn't changed, so remove it: .git\\index.lock"),
            "Git's lock file hasn't changed, so remove it: <path>"
        );
        // Two reasons, each on its own line with its path last, keep both reasons' words.
        assert_eq!(
            paths_cut(
                "nothing was put back:\na link, which is never followed: projects/Sample Title/a\n\
                 not an orphan the workspace lists: projects/Sample Title/b"
            ),
            "nothing was put back:\na link, which is never followed: <path>\n\
             not an orphan the workspace lists: <path>"
        );
        // The advice comes before the path list, so it is kept.
        assert_eq!(
            paths_cut(
                "2 sealed file(s) lost their read-only attribute — run lil doctor to set it \
                 again: projects/Sample Title/a.png, projects/Sample Title/b.png"
            ),
            "2 sealed file(s) lost their read-only attribute — run lil doctor to set it again: \
             <path>"
        );
    }

    /// Data past its bound is cut to its size, keeping an app report's held-back count, so the
    /// count a repeat adds to stays exact, and the count of reports it dropped offline.
    #[test] // spec: QA-113, QA-118
    fn cut_data_keeps_its_limited_count() {
        let small = json!({"ms": 6000, "limited": 2});
        assert_eq!(cut_data(small.to_string(), &small), small.to_string());

        let big = json!({"text": "x".repeat(MAX_DATA_BYTES), "limited": 2});
        let text = big.to_string();
        let bytes = text.len();
        let cut: Value = serde_json::from_str(&cut_data(text, &big)).unwrap();
        assert_eq!(cut, json!({"cut": true, "bytes": bytes, "limited": 2}));

        let big = json!({"text": "x".repeat(MAX_DATA_BYTES), "offline_dropped": 4});
        let text = big.to_string();
        let bytes = text.len();
        let cut: Value = serde_json::from_str(&cut_data(text, &big)).unwrap();
        assert_eq!(
            cut,
            json!({"cut": true, "bytes": bytes, "offline_dropped": 4})
        );

        let big = json!({"text": "x".repeat(MAX_DATA_BYTES)});
        let text = big.to_string();
        let bytes = text.len();
        let cut: Value = serde_json::from_str(&cut_data(text, &big)).unwrap();
        assert_eq!(cut, json!({"cut": true, "bytes": bytes}));
    }
}
