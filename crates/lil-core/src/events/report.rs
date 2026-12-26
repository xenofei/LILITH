//! The reporting route (QA-106, QA-113; Appendix M "What raises each plan-DF code"): how any
//! module of the core reports a coded problem to Diagnostics without naming `diagnostics`.
//! Part of the event bus, which the server builds first, so `store`, `state`, `tools` and the
//! rest reach it through one handle and only the server names `diagnostics` (CORE-014).
//!
//! - **The handle** is a [`DiagnosticsSink`] ([`EventBus::diagnostics_sink`]): one route per
//!   core, shared by every clone. [`DiagnosticsSink::report`] takes a code, a place's
//!   [`PlaceComponent`] and subject, the [`Op`] that met it, a message and data (`null` for
//!   none); [`DiagnosticsSink::at`] gives a [`PlacedSink`] that keeps the place, for a module
//!   whose every report has one (a workspace's store reports at `workspace:<workspace id>`).
//! - **The operation.** Every report and pass names its [`Op`]: a static id for what ran
//!   (`index.retry_parked`, `settings.read_suite_toml`). Its key ([`Op::key`]) is that id
//!   and a hash of the whole subject it ran on: the place's subject as the module gave it (a
//!   path or an id, before the place cuts it down to a file name or drops an id's digits), or
//!   one the module names ([`Op::new`]). Diagnostics keeps the key on the occurrence: internal,
//!   never shown, and no path kept as text. It is what tells a good run of the operation that
//!   failed from one of another operation, or of the same one on another subject, that reports
//!   the same code at the same place. So a site gives a file place the file's whole path. A
//!   [`PlacedSink`] at a workspace ([`DiagnosticsSink::at`]), and every file sink made from it
//!   ([`PlacedSink::file`]), keys within that workspace: its id and a line feed come before the
//!   subject the key hashes, so `file:lilith.yaml` read in two workspaces is two keys.
//! - **The route** is installed once, by the server, when it has built Diagnostics
//!   ([`EventBus::set_reporter`]); the bus holds it weakly, so Diagnostics still goes when the
//!   core does. A report runs on the caller's thread, within the caller's current span, so that
//!   span reaches the `failure` event (QA-107); a report from a task spawned without a span
//!   carries none.
//! - **Before the route** (early start, a test without a core): a report is logged as a
//!   warning, never lost silently, and the first [`HELD_REPORTS`] are held and handed to
//!   Diagnostics when the route is installed, in the order they were made and with no
//!   tracing span (the one they were made in has ended; their events carry the event span the
//!   route is installed in, the core start's), so a problem met while the core starts is a
//!   finding too.
//! - **As the core stops**, the server says when its databases are about to close
//!   ([`DiagnosticsSink::databases_closing`]). What a step in the background meets after that is
//!   the stop, no problem: its database is gone, and Diagnostics' own store closes last. So from
//!   then on a report is logged only and a pass dropped, as after Diagnostics itself has gone,
//!   except those of `core.bug`: a fault in the core's own code is one at any time. The shutdown
//!   gives its own reports to the [`Reporter`] itself.
//! - **A loop that fails on every pass** (a 1 s tick) reports only its first failure after a
//!   success, through a [`FailureLatch`], so a lasting fault is one occurrence, not one a
//!   second.
//! - **A problem that is over** (a Hardware alert cleared, a cap back below its alert level;
//!   QA-098, QA-114) is told with [`DiagnosticsSink::passed`]: its open finding at that place is
//!   verified fixed. Any other code's pass is a good run of its operation instead, which
//!   counts toward a claimed finding only when its operation's key is one the claim holds (5
//!   for each verify it; Diagnostics decides, from the code). So every site that
//!   reports a code passes it, at the same place and with the same operation, each
//!   time that operation succeeds; Diagnostics makes that cost nothing visible unless a
//!   claimed finding is open there. An operation that runs once for good on its subject, and
//!   whose one success settles it, passes with [`DiagnosticsSink::settled`] instead: that one
//!   run counts as all the good runs its key needs. A pass made before the route is held in
//!   order with the reports (one per run of passes of an operation at a place); one made as
//!   the core stops is dropped as its reports are.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use lil_protocol::codes::CORE_BUG;
use lil_protocol::{CallerKind, CodeSpec};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use super::EventBus;

/// How many reports made before the route is installed are held for it (module docs); later
/// ones are logged only.
pub const HELD_REPORTS: usize = 64;

/// The process at whose place the core reports what is the whole core's: `process:lil-core`
/// (Appendix M "Places and finding ids").
pub const CORE_PROCESS: &str = "lil-core";

/// A finding's place's component (QA-113; Appendix M "Places and finding ids"): Diagnostics
/// builds the place from it and a subject.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PlaceComponent {
    Engine,
    Volume,
    Workspace,
    Process,
    Qml,
    Qt,
    Check,
    /// A spending cap (QA-098): `cap:monthly`, `cap:provider:<id>`.
    Cap,
    /// A Hardware alert, by its id (QA-098): `hardware:gpu_spill`.
    Hardware,
    /// One file the core reads, by its file name alone (`file:suite.toml`), for a finding
    /// about that file (`store.file_unusable`).
    File,
}

impl PlaceComponent {
    /// The component as a place writes it.
    pub const fn as_str(self) -> &'static str {
        match self {
            PlaceComponent::Engine => "engine",
            PlaceComponent::Volume => "volume",
            PlaceComponent::Workspace => "workspace",
            PlaceComponent::Process => "process",
            PlaceComponent::Qml => "qml",
            PlaceComponent::Qt => "qt",
            PlaceComponent::Check => "check",
            PlaceComponent::Cap => "cap",
            PlaceComponent::Hardware => "hardware",
            PlaceComponent::File => "file",
        }
    }

    /// The component a place writes as `name` ([`PlaceComponent::as_str`]); `None` for a name
    /// that isn't one (an app's report names its place's component as text). An app reports
    /// at a file it keeps (`file`) too, never at a cap or a Hardware alert.
    pub fn parse(name: &str) -> Option<PlaceComponent> {
        [
            PlaceComponent::Engine,
            PlaceComponent::Volume,
            PlaceComponent::Workspace,
            PlaceComponent::Process,
            PlaceComponent::Qml,
            PlaceComponent::Qt,
            PlaceComponent::Check,
            PlaceComponent::File,
        ]
        .into_iter()
        .find(|c| c.as_str() == name)
    }
}

/// The operation a report or pass is about (module docs): a static id for what ran and, when
/// it isn't its place's subject, the subject it ran on; and the workspace it ran in, when its
/// sink keeps one. Cheap to make: the subject is hashed only when Diagnostics needs the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Op<'a> {
    id: &'static str,
    subject: Option<&'a str>,
    /// The workspace id the subject is within ([`PlacedSink`]'s key scope).
    scope: Option<&'a str>,
}

impl<'a> Op<'a> {
    /// Operation `id`, run on its place's subject, whole.
    pub const fn of(id: &'static str) -> Op<'static> {
        Op {
            id,
            subject: None,
            scope: None,
        }
    }

    /// Operation `id`, run on `subject`, whole: one of the things its place holds.
    pub const fn new(id: &'static str, subject: &'a str) -> Op<'a> {
        Op {
            id,
            subject: Some(subject),
            scope: None,
        }
    }

    /// Its id.
    pub const fn id(&self) -> &'static str {
        self.id
    }

    /// This operation, run within `scope` (a workspace id) when it names none yet.
    fn within<'b>(self, scope: Option<&'b str>) -> Op<'b>
    where
        'a: 'b,
    {
        Op {
            scope: self.scope.or(scope),
            ..self
        }
    }

    /// Its id, a colon and the first 16 hex digits of the SHA-256 of its subject, or of
    /// `place_subject` (its place's subject, whole) when it names none, after its scope and a
    /// line feed when it has one (`"<workspace id>\n<subject>"`): the same in every run, and
    /// no path as text.
    pub fn key(&self, place_subject: &str) -> String {
        let mut hasher = Sha256::new();
        if let Some(scope) = self.scope {
            hasher.update(scope.as_bytes());
            hasher.update(b"\n");
        }
        hasher.update(self.subject.unwrap_or(place_subject).as_bytes());
        let digest = hasher.finalize();
        let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
        format!("{}:{hex}", self.id)
    }
}

/// The operation of an app's report or pass (Appendix M "App reports"): `app.report`, keyed by
/// `key` ([`app_op_subject`]).
pub(crate) fn app_op(key: &str) -> Op<'_> {
    Op::new("app.report", key)
}

/// The subject the app `caller`'s operation `op` (none for a code that isn't a background
/// failure) at the place's `subject` is keyed by: all three, so a pass of one operation, or a pass
/// or a session of another app, never counts toward another's failure at the same place.
pub(crate) fn app_op_subject(caller: &CallerKind, op: Option<&str>, subject: &str) -> String {
    match op {
        Some(op) => format!("{caller}\n{op}\n{subject}"),
        None => format!("{caller}\n{subject}"),
    }
}

/// What the route hands each report to: Diagnostics, which the server installs.
pub trait Reporter: Send + Sync + 'static {
    /// `code` happened at the place `component`:`subject`, in operation `op`: one occurrence
    /// of its finding, with `message` and `data` (`null` for none).
    fn report(
        &self,
        code: &CodeSpec,
        component: PlaceComponent,
        subject: &str,
        op: Op<'_>,
        message: &str,
        data: Value,
    );

    /// What `code` at `component`:`subject` watches is over: its open finding there is
    /// verified fixed, or for a background failure `op` ran without failing, a good run
    /// (QA-114, module docs); nothing changes when it has none.
    fn pass(&self, code: &CodeSpec, component: PlaceComponent, subject: &str, op: Op<'_>);

    /// [`Reporter::pass`] of an operation whose one success settles its subject for good
    /// ([`DiagnosticsSink::settled`]): for a background failure, all the good runs `op`'s key
    /// needs at once. By default, a pass.
    fn settle(&self, code: &CodeSpec, component: PlaceComponent, subject: &str, op: Op<'_>) {
        self.pass(code, component, subject, op);
    }
}

/// What a held entry is.
enum HeldKind {
    Report(String, Value),
    Pass,
    Settle,
}

/// A report or pass made before the route was installed, held for it.
struct Held {
    code: &'static CodeSpec,
    component: PlaceComponent,
    subject: String,
    op_id: &'static str,
    op_subject: Option<String>,
    op_scope: Option<String>,
    kind: HeldKind,
}

impl Held {
    fn new(
        code: &'static CodeSpec,
        component: PlaceComponent,
        subject: &str,
        op: Op<'_>,
        kind: HeldKind,
    ) -> Held {
        Held {
            code,
            component,
            subject: subject.to_string(),
            op_id: op.id,
            op_subject: op.subject.map(str::to_string),
            op_scope: op.scope.map(str::to_string),
            kind,
        }
    }

    fn op(&self) -> Op<'_> {
        Op {
            id: self.op_id,
            subject: self.op_subject.as_deref(),
            scope: self.op_scope.as_deref(),
        }
    }

    fn hand_to(self, reporter: &Arc<dyn Reporter>) {
        let op = self.op();
        match &self.kind {
            HeldKind::Report(message, data) => {
                let data = data.clone();
                reporter.report(self.code, self.component, &self.subject, op, message, data);
            }
            HeldKind::Pass => reporter.pass(self.code, self.component, &self.subject, op),
            HeldKind::Settle => reporter.settle(self.code, self.component, &self.subject, op),
        }
    }
}

#[derive(Default)]
struct Route {
    reporter: Option<Weak<dyn Reporter>>,
    /// The held reports are being handed over: a report still joins `held`, so it can't
    /// overtake an older one.
    installing: bool,
    held: VecDeque<Held>,
    /// The core's databases are closing ([`DiagnosticsSink::databases_closing`]).
    closing: bool,
}

impl Route {
    /// Whether `code` still goes on: as the databases close, `core.bug` alone (module docs).
    fn takes(&self, code: &CodeSpec) -> bool {
        !self.closing || code.code == CORE_BUG.code
    }
}

/// The core's reporting route (module docs). Cheap to clone; every clone is the same route.
#[derive(Clone, Default)]
pub struct DiagnosticsSink {
    route: Arc<Mutex<Route>>,
}

impl std::fmt::Debug for DiagnosticsSink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiagnosticsSink")
            .field("routed", &self.lock().reporter.is_some())
            .finish_non_exhaustive()
    }
}

impl DiagnosticsSink {
    /// A route no core installs: every report is logged (and the first held). For a module
    /// built outside a core, such as a test's store.
    pub fn unrouted() -> DiagnosticsSink {
        DiagnosticsSink::default()
    }

    /// The core's databases are about to close, for good (module docs, "As the core stops"): from
    /// now on only `core.bug` goes on. The server says it as it shuts down.
    pub fn databases_closing(&self) {
        self.lock().closing = true;
    }

    fn lock(&self) -> MutexGuard<'_, Route> {
        self.route.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reports `code` at `component`:`subject`, met by `op` (module docs). Never waits on a
    /// disk.
    pub fn report(
        &self,
        code: &'static CodeSpec,
        component: PlaceComponent,
        subject: &str,
        op: Op<'_>,
        message: &str,
        data: Value,
    ) {
        match self.routed(code, || {
            Held::new(
                code,
                component,
                subject,
                op,
                HeldKind::Report(message.to_string(), data.clone()),
            )
        }) {
            Some(diagnostics) => diagnostics.report(code, component, subject, op, message, data),
            None => tracing::warn!(
                code = code.code,
                place = %format!("{}:{subject}", component.as_str()),
                // Of the data, only the names, under their own keys: a whole value would hide
                // them from the shareable bundle's numbering.
                project = data["project"].as_str(),
                asset_id = data["asset_id"].as_str(),
                "{message} (no route to Diagnostics yet, or any more: kept in this log)"
            ),
        }
    }

    /// What `code` at `component`:`subject` watches is over (module docs): an alert's open
    /// finding there is verified fixed; for any other code `op` ran without failing, a good
    /// run. Never waits on a disk.
    ///
    /// Modules pass on every success, a loop once a second, so it is cheap: Diagnostics does
    /// nothing visible unless a finding there is open and claimed. Before the route is
    /// installed, a pass is held only when the newest held entry at its place and of its
    /// operation isn't a pass of the same code already, so a loop's passes never crowd out a
    /// report; as the core stops, a pass is dropped without a log line.
    pub fn passed(
        &self,
        code: &'static CodeSpec,
        component: PlaceComponent,
        subject: &str,
        op: Op<'_>,
    ) {
        if let Some(diagnostics) = self.held_pass(code, component, subject, op, false) {
            diagnostics.pass(code, component, subject, op);
        }
    }

    /// [`DiagnosticsSink::passed`] of an operation that runs once for good on its subject
    /// (module docs): its one success settles the subject, so it
    /// counts as all the good runs `op`'s key needs (QA-114). For an operation that runs again
    /// on the same subject, [`DiagnosticsSink::passed`].
    pub fn settled(
        &self,
        code: &'static CodeSpec,
        component: PlaceComponent,
        subject: &str,
        op: Op<'_>,
    ) {
        if let Some(diagnostics) = self.held_pass(code, component, subject, op, true) {
            diagnostics.settle(code, component, subject, op);
        }
    }

    /// The installed reporter for a pass (`settle`: a settled one), or `None`. Then, before the
    /// route is installed, the pass is held when there is room and the newest held entry of its
    /// code, place and operation isn't the same pass already.
    fn held_pass(
        &self,
        code: &'static CodeSpec,
        component: PlaceComponent,
        subject: &str,
        op: Op<'_>,
        settle: bool,
    ) -> Option<Arc<dyn Reporter>> {
        let mut route = self.lock();
        if !route.takes(code) {
            return None;
        }
        if let Some(reporter) = &route.reporter {
            return reporter.upgrade();
        }
        let newest = route.held.iter().rev().find(|h| {
            h.code.code == code.code
                && h.component == component
                && h.subject == subject
                && h.op() == op
        });
        let again = newest.is_some_and(|h| match h.kind {
            HeldKind::Report(..) => false,
            HeldKind::Pass => !settle,
            HeldKind::Settle => settle,
        });
        if !again && route.held.len() < HELD_REPORTS {
            let kind = if settle {
                HeldKind::Settle
            } else {
                HeldKind::Pass
            };
            route
                .held
                .push_back(Held::new(code, component, subject, op, kind));
        }
        None
    }

    /// The installed reporter for a report of `code`, or `None` when there is none, or none any
    /// more: then `held()` is held when there is room and the route isn't installed yet.
    fn routed(&self, code: &CodeSpec, held: impl FnOnce() -> Held) -> Option<Arc<dyn Reporter>> {
        let mut route = self.lock();
        if !route.takes(code) {
            return None;
        }
        match &route.reporter {
            Some(reporter) => reporter.upgrade(),
            None => {
                if route.held.len() < HELD_REPORTS {
                    route.held.push_back(held());
                }
                None
            }
        }
    }

    /// This route with the place `component`:`subject` kept for every report. At a workspace,
    /// its id is also the key scope of every operation reported or passed through it, and
    /// through the file sinks made from it (module docs).
    pub fn at(&self, component: PlaceComponent, subject: &str) -> PlacedSink {
        let subject: Arc<str> = Arc::from(subject);
        PlacedSink {
            sink: self.clone(),
            component,
            scope: (component == PlaceComponent::Workspace).then(|| subject.clone()),
            subject,
        }
    }

    /// Installs `reporter` as the route, once: a later call changes nothing. The reports held
    /// so far are handed to it in order, with no tracing span and in the caller's event span (the
    /// core start's), outside the lock; a report made while
    /// they are handed over is held behind them, and the route is marked installed only once
    /// none is left, so no report overtakes an older one.
    fn install(&self, reporter: &Arc<dyn Reporter>) {
        {
            let mut route = self.lock();
            if route.reporter.is_some() || route.installing {
                return;
            }
            route.installing = true;
        }
        loop {
            let held = {
                let mut route = self.lock();
                if route.held.is_empty() {
                    route.reporter = Some(Arc::downgrade(reporter));
                    route.installing = false;
                    return;
                }
                std::mem::take(&mut route.held)
            };
            tracing::Span::none().in_scope(|| {
                for h in held {
                    h.hand_to(reporter);
                }
            });
        }
    }
}

/// A [`DiagnosticsSink`] with its place kept ([`DiagnosticsSink::at`]).
#[derive(Clone, Debug)]
pub struct PlacedSink {
    sink: DiagnosticsSink,
    component: PlaceComponent,
    subject: Arc<str>,
    /// The workspace id its operations' keys are within, if it is a workspace's (module docs).
    scope: Option<Arc<str>>,
}

impl Default for PlacedSink {
    /// An unrouted sink at `process:lil-core`.
    fn default() -> PlacedSink {
        DiagnosticsSink::unrouted().at(PlaceComponent::Process, CORE_PROCESS)
    }
}

impl PlacedSink {
    /// Reports `code` at this sink's place, met by `op` ([`DiagnosticsSink::report`]).
    pub fn report(&self, code: &'static CodeSpec, op: Op<'_>, message: &str, data: Value) {
        let op = op.within(self.scope.as_deref());
        self.sink
            .report(code, self.component, &self.subject, op, message, data);
    }

    /// What `code` at this sink's place watches is over, `op` ran without failing
    /// ([`DiagnosticsSink::passed`]).
    pub fn passed(&self, code: &'static CodeSpec, op: Op<'_>) {
        let op = op.within(self.scope.as_deref());
        self.sink.passed(code, self.component, &self.subject, op);
    }

    /// `op`, which runs once for good on its subject, succeeded and settled it
    /// ([`DiagnosticsSink::settled`]).
    pub fn settled(&self, code: &'static CodeSpec, op: Op<'_>) {
        let op = op.within(self.scope.as_deref());
        self.sink.settled(code, self.component, &self.subject, op);
    }

    /// The route, for a report at another place.
    pub fn route(&self) -> &DiagnosticsSink {
        &self.sink
    }

    /// A sink on this route at `file:<name>`: the place of a finding about the file `name`
    /// (a file name, or a path, whose file name alone is kept), keying within this sink's
    /// workspace when it has one (module docs).
    pub fn file(&self, name: &str) -> PlacedSink {
        PlacedSink {
            scope: self.scope.clone(),
            ..self.sink.at(PlaceComponent::File, name)
        }
    }
}

/// A loop's report latch (module docs): a loop that fails on every pass reports only the
/// first failure after a success.
#[derive(Debug, Default)]
pub struct FailureLatch(AtomicBool);

impl FailureLatch {
    /// A pass failed: `true` when it is the first since the last success (or ever), the one
    /// to report.
    pub fn failed(&self) -> bool {
        !self.0.swap(true, Ordering::Relaxed)
    }

    /// A pass succeeded: the next failure is reported again.
    pub fn succeeded(&self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

impl EventBus {
    /// The core's reporting route (module docs).
    pub fn diagnostics_sink(&self) -> DiagnosticsSink {
        self.diagnostics.clone()
    }

    /// Installs `reporter` (Diagnostics) as the core's reporting route; only the first call
    /// counts. The server calls it once Diagnostics is built.
    pub fn set_reporter(&self, reporter: &Arc<dyn Reporter>) {
        self.diagnostics.install(reporter);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lil_protocol::codes;

    const OP: Op<'static> = Op::of("test.op");

    #[derive(Default)]
    struct Heard(Mutex<Vec<(String, String, String)>>);

    impl Reporter for Heard {
        fn report(
            &self,
            code: &CodeSpec,
            component: PlaceComponent,
            subject: &str,
            _op: Op<'_>,
            message: &str,
            _data: Value,
        ) {
            self.0.lock().unwrap().push((
                code.code.to_string(),
                format!("{}:{subject}", component.as_str()),
                message.to_string(),
            ));
        }

        fn pass(&self, code: &CodeSpec, component: PlaceComponent, subject: &str, _op: Op<'_>) {
            self.0.lock().unwrap().push((
                code.code.to_string(),
                format!("{}:{subject}", component.as_str()),
                "passed".to_string(),
            ));
        }
    }

    #[test] // spec: QA-106
    fn reports_before_the_route_are_held_then_handed_over_in_order() {
        let sink = DiagnosticsSink::unrouted();
        let placed = sink.at(PlaceComponent::Workspace, "0123456789abcdef");
        for i in 0..HELD_REPORTS + 3 {
            placed.report(&codes::CORE_BUG, OP, &format!("early {i}"), Value::Null);
        }
        let heard = Arc::new(Heard::default());
        let reporter: Arc<dyn Reporter> = heard.clone();
        sink.install(&reporter);
        let got = heard.0.lock().unwrap().clone();
        assert_eq!(got.len(), HELD_REPORTS, "only the first are held");
        assert_eq!(got[0].2, "early 0");
        assert_eq!(got[0].1, "workspace:0123456789abcdef");
        // A second install changes nothing; later reports go straight through.
        let other: Arc<dyn Reporter> = Arc::new(Heard::default());
        sink.install(&other);
        placed.report(&codes::CORE_BUG, OP, "late", Value::Null);
        assert_eq!(heard.0.lock().unwrap().last().unwrap().2, "late");
    }

    #[test] // spec: QA-106
    fn a_report_after_diagnostics_went_is_logged_only() {
        let sink = DiagnosticsSink::unrouted();
        let heard: Arc<dyn Reporter> = Arc::new(Heard::default());
        sink.install(&heard);
        drop(heard);
        sink.report(
            &codes::CORE_BUG,
            PlaceComponent::Process,
            CORE_PROCESS,
            OP,
            "after",
            Value::Null,
        );
        assert!(sink.lock().held.is_empty(), "nothing is held once routed");
    }

    #[test] // spec: QA-106
    fn once_the_databases_close_only_a_fault_of_the_core_goes_on() {
        let sink = DiagnosticsSink::unrouted();
        let heard = Arc::new(Heard::default());
        let reporter: Arc<dyn Reporter> = heard.clone();
        sink.install(&reporter);
        let placed = sink.at(PlaceComponent::Process, CORE_PROCESS);
        let all = |when: &str| {
            for code in [&codes::CORE_UPKEEP_FAILED, &codes::CORE_BUG] {
                placed.report(code, OP, when, Value::Null);
                placed.passed(code, OP);
                placed.settled(code, OP);
            }
            std::mem::take(&mut *heard.0.lock().unwrap())
        };
        assert_eq!(all("before").len(), 6);
        sink.databases_closing();
        let heard: Vec<_> = all("after").into_iter().map(|(c, _, m)| (c, m)).collect();
        let bug = |m: &str| ("core.bug".to_string(), m.to_string());
        assert_eq!(heard, [bug("after"), bug("passed"), bug("passed")]);
    }

    /// Reports again through the same route while its first held report is handed over, as
    /// a report made on another thread during the hand-over would.
    struct Reentrant {
        heard: Heard,
        sink: DiagnosticsSink,
    }

    impl Reporter for Reentrant {
        fn report(
            &self,
            code: &CodeSpec,
            component: PlaceComponent,
            subject: &str,
            op: Op<'_>,
            message: &str,
            data: Value,
        ) {
            if message == "held 0" {
                self.sink.report(
                    &codes::CORE_BUG,
                    component,
                    subject,
                    op,
                    "during",
                    Value::Null,
                );
            }
            self.heard
                .report(code, component, subject, op, message, data);
        }

        fn pass(&self, code: &CodeSpec, component: PlaceComponent, subject: &str, op: Op<'_>) {
            self.heard.pass(code, component, subject, op);
        }
    }

    #[test] // spec: QA-106
    fn a_report_made_during_the_hand_over_comes_after_the_held_ones() {
        let sink = DiagnosticsSink::unrouted();
        for i in 0..3 {
            sink.report(
                &codes::CORE_BUG,
                PlaceComponent::Process,
                CORE_PROCESS,
                OP,
                &format!("held {i}"),
                Value::Null,
            );
        }
        let reentrant = Arc::new(Reentrant {
            heard: Heard::default(),
            sink: sink.clone(),
        });
        let reporter: Arc<dyn Reporter> = reentrant.clone();
        sink.install(&reporter);
        let order: Vec<String> = reentrant
            .heard
            .0
            .lock()
            .unwrap()
            .iter()
            .map(|h| h.2.clone())
            .collect();
        assert_eq!(order, ["held 0", "held 1", "held 2", "during"]);
        assert!(sink.lock().held.is_empty() && !sink.lock().installing);
    }

    #[test] // spec: QA-106
    fn a_loop_failing_every_pass_reports_once_until_it_succeeds() {
        let sink = DiagnosticsSink::unrouted();
        let heard = Arc::new(Heard::default());
        let reporter: Arc<dyn Reporter> = heard.clone();
        sink.install(&reporter);
        let latch = FailureLatch::default();
        let pass = |ok: bool| {
            if ok {
                latch.succeeded();
            } else if latch.failed() {
                sink.report(
                    &codes::CORE_UPKEEP_FAILED,
                    PlaceComponent::Process,
                    CORE_PROCESS,
                    OP,
                    "failed",
                    Value::Null,
                );
            }
        };
        for _ in 0..10 {
            pass(false);
        }
        assert_eq!(
            heard.0.lock().unwrap().len(),
            1,
            "ten failing passes, one report"
        );
        pass(true);
        pass(false);
        pass(false);
        assert_eq!(heard.0.lock().unwrap().len(), 2, "again after a success");
    }

    /// A loop that passes every second before the route is installed holds one pass per run of
    /// passes at a place, so its passes never crowd out a report.
    #[test] // spec: QA-114
    fn passes_before_the_route_are_held_once_per_run() {
        let sink = DiagnosticsSink::unrouted();
        let placed = sink.at(PlaceComponent::Process, CORE_PROCESS);
        for _ in 0..(HELD_REPORTS * 2) {
            placed.passed(&codes::CORE_UPKEEP_FAILED, OP);
        }
        placed.report(&codes::CORE_UPKEEP_FAILED, OP, "failed", Value::Null);
        for _ in 0..(HELD_REPORTS * 2) {
            placed.passed(&codes::CORE_UPKEEP_FAILED, OP);
            placed.passed(&codes::CORE_RECORD_FAILED, OP);
        }
        let heard = Arc::new(Heard::default());
        let reporter: Arc<dyn Reporter> = heard.clone();
        sink.install(&reporter);
        let got: Vec<(String, String)> = heard
            .0
            .lock()
            .unwrap()
            .iter()
            .map(|h| (h.0.clone(), h.2.clone()))
            .collect();
        let want = [
            ("core.upkeep_failed", "passed"),
            ("core.upkeep_failed", "failed"),
            ("core.upkeep_failed", "passed"),
            ("core.record_failed", "passed"),
        ]
        .map(|(c, m)| (c.to_string(), m.to_string()));
        assert_eq!(got, want);
    }

    #[test] // spec: QA-098, QA-114
    fn a_pass_before_the_route_is_held_in_order_with_the_reports() {
        let sink = DiagnosticsSink::unrouted();
        let placed = sink.at(PlaceComponent::Hardware, "gpu_spill");
        placed.report(&codes::HARDWARE_ALERT, OP, "raised", Value::Null);
        placed.passed(&codes::HARDWARE_ALERT, OP);
        placed.report(&codes::HARDWARE_ALERT, OP, "raised again", Value::Null);
        let heard = Arc::new(Heard::default());
        let reporter: Arc<dyn Reporter> = heard.clone();
        sink.install(&reporter);
        let got: Vec<String> = heard
            .0
            .lock()
            .unwrap()
            .iter()
            .map(|h| h.2.clone())
            .collect();
        assert_eq!(got, ["raised", "passed", "raised again"]);
        assert_eq!(heard.0.lock().unwrap()[1].1, "hardware:gpu_spill");
        // After Diagnostics has gone, a pass is dropped.
        drop(heard);
        drop(reporter);
        placed.passed(&codes::HARDWARE_ALERT, OP);
        assert!(sink.lock().held.is_empty());
    }

    /// QA-114: an operation's key is its id and a fixed hash of its whole subject: the same in
    /// every run, different for two subjects one place holds, and no path as text.
    #[test] // spec: QA-114
    fn an_ops_key_is_its_id_and_a_fixed_hash_of_its_whole_subject() {
        // The SHA-256 of "registrations/page2.toml" and of "", worked out outside the suite.
        let read = Op::of("interchange.read_registration");
        assert_eq!(
            read.key("registrations/page2.toml"),
            "interchange.read_registration:1e7fe80e01c167f3"
        );
        assert_ne!(
            read.key("registrations/page2.toml"),
            read.key("registrations/page3.toml")
        );
        let named = Op::new("store.sweep", "");
        assert_eq!(named.key("anything"), "store.sweep:e3b0c44298fc1c14");
    }

    /// The keys a reporter is handed, with how: `pass` or `settle`.
    #[derive(Default)]
    struct Keys(Mutex<Vec<(String, &'static str)>>);

    impl Reporter for Keys {
        fn report(
            &self,
            _code: &CodeSpec,
            _component: PlaceComponent,
            subject: &str,
            op: Op<'_>,
            _message: &str,
            _data: Value,
        ) {
            self.0.lock().unwrap().push((op.key(subject), "report"));
        }

        fn pass(&self, _code: &CodeSpec, _component: PlaceComponent, subject: &str, op: Op<'_>) {
            self.0.lock().unwrap().push((op.key(subject), "pass"));
        }

        fn settle(&self, _code: &CodeSpec, _component: PlaceComponent, subject: &str, op: Op<'_>) {
            self.0.lock().unwrap().push((op.key(subject), "settle"));
        }
    }

    /// QA-114: a workspace's sink keys its operations within the workspace, its files' too, so
    /// two workspaces' reads of one file name are two keys; a settled pass made before the
    /// route is held as one and handed over as one.
    #[test] // spec: QA-114
    fn a_workspaces_keys_are_its_own_and_a_held_settle_stays_one() {
        let sink = DiagnosticsSink::unrouted();
        let file = |ws: &str| sink.at(PlaceComponent::Workspace, ws).file("lilith.yaml");
        let read = Op::of("workspace.read_id");
        let code = &codes::STORE_FILE_UNUSABLE;
        file("0123456789abcdef").passed(code, read);
        file("fedcba9876543210").settled(code, read);
        sink.at(PlaceComponent::Process, CORE_PROCESS)
            .file("lilith.yaml")
            .passed(code, read);
        let keys = Arc::new(Keys::default());
        let reporter: Arc<dyn Reporter> = keys.clone();
        sink.install(&reporter);
        let got = keys.0.lock().unwrap().clone();
        assert_eq!(got.len(), 3);
        assert_eq!(
            got.iter().map(|k| k.1).collect::<Vec<_>>(),
            ["pass", "settle", "pass"]
        );
        assert_ne!(got[0].0, got[1].0, "two workspaces");
        assert_eq!(got[2].0, read.key("lilith.yaml"), "no workspace, no scope");
        assert_ne!(got[0].0, got[2].0);
    }
}
