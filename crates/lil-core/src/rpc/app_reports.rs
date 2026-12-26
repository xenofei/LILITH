//! `app/diagnostics.report` on its way in (Appendix M "App reports"): which code, place and
//! operation an app may name ([`app_code`], [`app_place`], [`checked_app_op`]), and the limit of
//! one report per place per second ([`AppReports`]). The router reads the call itself.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, TryLockError, Weak};
use std::time::Duration;

use lil_platform::Clock;
use lil_protocol::{CallerKind, CodeSpec, app, codes_meta};
use serde_json::{Map, Value};

use super::lock;
use crate::events::{DiagnosticsSink, PlaceComponent, app_op};

/// How often an app's reports at one place go on to Diagnostics (Appendix M "Values": one per
/// place per second); the rest are counted ([`AppReports`]).
const APP_REPORT_EVERY: Duration = Duration::from_secs(1);

/// The most places [`AppReports`] keeps (module docs of [`AppReports`]).
const APP_REPORT_PLACES: usize = 1024;

/// The longest the flush of held-back counts sleeps between looks at the core's clock.
const APP_REPORT_FLUSH_LOOK: Duration = Duration::from_millis(250);

/// The most reports [`AppReports`] keeps queued for the route (module docs of [`AppReports`]).
const APP_REPORT_QUEUE: usize = 1024;

/// `app/diagnostics.report`'s limit (Appendix M "App reports"): at each place, by the core's
/// monotonic clock, a report goes on when none went on within [`APP_REPORT_EVERY`] before it,
/// and is held back and counted otherwise. The counts are kept by code (two codes may share a
/// place, as `ui.frozen` and `core.not_answering` do at `process:<app>`): a count goes on in
/// `data` as `limited` with the place's next report of its code that goes on (how many of that
/// code the limit held back); a count no report carries once [`APP_REPORT_EVERY`] has passed
/// since the place's last report that went on is flushed by itself, as the last report of its
/// code held back with `limited` that code's whole count, one occurrence per code, so none is
/// lost or put on another code's finding. All go through the core's one reporting route.
///
/// **Sending.** What goes on is decided under `state` and queued there, in that order, then
/// `state` is let go and the reporter tries `send_order`: the one that gets it drains the
/// queue, sending each report with only `send_order` held, and looks at the queue again after
/// letting `send_order` go, so a report queued as it finished isn't left behind; any other
/// returns at once. So only the drainer waits on the route (which may wait on the disk), the
/// reports reach Diagnostics in the order they were decided (a count before any later report at
/// its place), and no reporter waits on a send. Two that reach Diagnostics within its
/// occurrence window (a send that waited on the disk for a second can bring a report and the
/// count flushed after it together) are one occurrence row, whose `data.limited` adds up
/// theirs, so the count isn't lost there either. At most [`APP_REPORT_QUEUE`] reports are
/// queued: one that would pass that is counted into its place's held-back count instead, which
/// a flush sends once it fits, so none is lost.
///
/// **Places.** At most [`APP_REPORT_PLACES`] are kept: a new place past that first forgets
/// those with nothing held back and out of their second, then the oldest with nothing held
/// back, then the oldest, whose count is queued first. Only when every place kept holds a count
/// and the queue is full does a new place go past the bound, until the queue drains.
pub(super) struct AppReports {
    clock: Arc<dyn Clock>,
    sink: DiagnosticsSink,
    /// The most reports queued ([`APP_REPORT_QUEUE`]; smaller in tests).
    queue_bound: usize,
    /// The places, their counts and the queue. Held only to decide and to queue or take a
    /// report, never while waiting on anything: never while sending, and never while taking
    /// `send_order` (which is only tried, after `state` is let go).
    state: Mutex<AppReportsState>,
    /// Held by the one draining the queue to the route, which may wait on the disk. Taken only
    /// with `try_lock`; its holder takes `state` for an instant to take each report.
    send_order: Mutex<()>,
    /// Itself, for the drain a panicking send hands to the runtime ([`DrainOnPanic`]).
    this: Weak<AppReports>,
    /// Tests: run once when a drain has found the queue empty, before it lets `send_order` go.
    #[cfg(test)]
    at_drained: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

#[derive(Default)]
struct AppReportsState {
    places: HashMap<String, PlaceReports>,
    /// The reports decided on and not yet sent, in the order they were decided.
    queue: VecDeque<AppReportLine>,
    /// A flush task runs (one at most): it ends when nothing is held back.
    flushing: bool,
}

/// One place's reports in [`AppReports`].
struct PlaceReports {
    /// When its last report went on (monotonic).
    last: Duration,
    /// What it holds back, by code, in the order each code was first held back.
    pending: Vec<Pending>,
}

/// One code's reports held back at a place.
struct Pending {
    code: &'static CodeSpec,
    /// How many.
    limited: u64,
    /// The `offline_dropped` counts of those held back before `held`, which `held` carries on.
    dropped: u64,
    /// The last, which a flush sends.
    held: AppReportLine,
}

/// A report on its way to the route.
pub(super) struct AppReportLine {
    pub(super) code: &'static CodeSpec,
    pub(super) component: PlaceComponent,
    pub(super) subject: String,
    /// What the route keys it by ([`app_op_subject`]).
    pub(super) key: String,
    pub(super) message: String,
    pub(super) data: Map<String, Value>,
}

impl AppReportLine {
    /// This report with `limited` in its data, when there is a count to carry, and with
    /// `offline_dropped` (the reports the app dropped while it had no core link) raised by
    /// `dropped`, the count reports held back before it carried, so the limit loses neither.
    fn carrying(mut self, limited: u64, dropped: u64) -> AppReportLine {
        if limited > 0 {
            self.data
                .insert("limited".to_string(), Value::from(limited));
        }
        if dropped > 0 {
            let had = offline_dropped(&self.data);
            self.data.insert(
                "offline_dropped".to_string(),
                Value::from(had.saturating_add(dropped)),
            );
        }
        self
    }
}

/// The `offline_dropped` count an app report's `data` carries (Appendix M "App reports").
fn offline_dropped(data: &Map<String, Value>) -> u64 {
    data.get("offline_dropped")
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

impl PlaceReports {
    fn new(last: Duration) -> PlaceReports {
        PlaceReports {
            last,
            pending: Vec::new(),
        }
    }

    /// Whether it holds anything back.
    fn holds(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Its held-back counts as reports of their own, one per code, in order; they start again.
    fn flush(&mut self) -> Vec<AppReportLine> {
        self.pending
            .drain(..)
            .map(|p| p.held.carrying(p.limited, p.dropped))
            .collect()
    }

    /// Takes `code`'s held-back count, for a report of that code to carry: how many, and the
    /// `offline_dropped` counts the held-back reports carried.
    fn take(&mut self, code: &CodeSpec) -> (u64, u64) {
        match self.pending.iter().position(|p| p.code.code == code.code) {
            Some(i) => {
                let p = self.pending.remove(i);
                (
                    p.limited,
                    p.dropped.saturating_add(offline_dropped(&p.held.data)),
                )
            }
            None => (0, 0),
        }
    }

    /// Holds `report` back and counts it with its code's, with `carried` (a count of its code
    /// it was to carry, and the `offline_dropped` counts that came with it).
    fn hold(&mut self, report: AppReportLine, carried: (u64, u64)) {
        let (limited, dropped) = carried;
        match self
            .pending
            .iter_mut()
            .find(|p| p.code.code == report.code.code)
        {
            Some(p) => {
                p.limited += limited + 1;
                let was = std::mem::replace(&mut p.held, report);
                p.dropped = p
                    .dropped
                    .saturating_add(dropped)
                    .saturating_add(offline_dropped(&was.data));
            }
            None => self.pending.push(Pending {
                code: report.code,
                limited: limited + 1,
                dropped,
                held: report,
            }),
        }
    }

    /// How many it holds back of `code`.
    #[cfg(test)]
    fn limited(&self, code: &CodeSpec) -> u64 {
        self.pending
            .iter()
            .filter(|p| p.code.code == code.code)
            .map(|p| p.limited)
            .sum()
    }
}

impl AppReportsState {
    /// Queues `line`, or, when the queue is full, gives it back.
    fn queue(&mut self, line: AppReportLine, bound: usize) -> Result<(), AppReportLine> {
        if self.queue.len() >= bound {
            return Err(line);
        }
        self.queue.push_back(line);
        Ok(())
    }
}

impl AppReports {
    pub(super) fn new(clock: Arc<dyn Clock>, sink: DiagnosticsSink) -> Arc<AppReports> {
        AppReports::bounded(clock, sink, APP_REPORT_QUEUE)
    }

    fn bounded(
        clock: Arc<dyn Clock>,
        sink: DiagnosticsSink,
        queue_bound: usize,
    ) -> Arc<AppReports> {
        Arc::new_cyclic(|this| AppReports {
            clock,
            sink,
            queue_bound,
            state: Mutex::new(AppReportsState::default()),
            send_order: Mutex::new(()),
            this: this.clone(),
            #[cfg(test)]
            at_drained: Mutex::new(None),
        })
    }

    /// `report` at its place now: queued and sent on, or held back and counted (type docs).
    pub(super) fn report(self: &Arc<Self>, report: AppReportLine) {
        let now = self.clock.monotonic();
        let key = format!("{}:{}", report.component.as_str(), report.subject);
        let bound = self.queue_bound;
        {
            let mut state = lock(&self.state);
            let state = &mut *state;
            // Whether a count is held back now, for the flush to send.
            let mut held = false;
            if let Some(p) = state.places.get_mut(&key) {
                if now.saturating_sub(p.last) < APP_REPORT_EVERY {
                    p.hold(report, (0, 0));
                    held = true;
                } else {
                    p.last = now;
                    let (limited, dropped) = p.take(report.code);
                    if state.queue.len() < bound {
                        state.queue.push_back(report.carrying(limited, dropped));
                    } else {
                        p.hold(report, (limited, dropped));
                        held = true;
                    }
                }
            } else {
                if state.places.len() >= APP_REPORT_PLACES {
                    state
                        .places
                        .retain(|_, p| p.holds() || now.saturating_sub(p.last) < APP_REPORT_EVERY);
                }
                if state.places.len() >= APP_REPORT_PLACES {
                    let idle = state
                        .places
                        .iter()
                        .filter(|(_, p)| !p.holds())
                        .min_by_key(|(_, p)| p.last)
                        .map(|(k, _)| k.clone());
                    // Else the oldest, when its counts fit in the queue.
                    let oldest = idle.or_else(|| {
                        state
                            .places
                            .iter()
                            .min_by_key(|(_, p)| p.last)
                            .filter(|(_, p)| state.queue.len() + p.pending.len() <= bound)
                            .map(|(k, _)| k.clone())
                    });
                    if let Some(mut p) = oldest.and_then(|k| state.places.remove(&k)) {
                        state.queue.extend(p.flush());
                    }
                }
                let mut place = PlaceReports::new(now);
                if let Err(back) = state.queue(report, bound) {
                    place.hold(back, (0, 0));
                    held = true;
                }
                state.places.insert(key, place);
            }
            if held && !std::mem::replace(&mut state.flushing, true) {
                tokio::spawn(flush_app_reports(Arc::downgrade(self)));
            }
        }
        self.drain();
    }

    /// Queues the held-back counts whose second has passed, as many as fit, and drains the
    /// queue (type docs); and how long until the next look, or `None` when nothing is held back
    /// any more (the flush task ends).
    fn flush_due(&self) -> Option<Duration> {
        let now = self.clock.monotonic();
        let bound = self.queue_bound;
        let next = {
            let mut state = lock(&self.state);
            let state = &mut *state;
            let mut next: Option<Duration> = None;
            for p in state.places.values_mut().filter(|p| p.holds()) {
                let passed = now.saturating_sub(p.last);
                let wait = if passed < APP_REPORT_EVERY {
                    APP_REPORT_EVERY - passed
                } else if state.queue.is_empty() || state.queue.len() + p.pending.len() <= bound {
                    state.queue.extend(p.flush());
                    continue;
                } else {
                    // The queue is full: the counts wait for room.
                    Duration::ZERO
                };
                next = Some(next.map_or(wait, |n| n.min(wait)));
            }
            if next.is_none() {
                state.flushing = false;
            }
            next
        };
        self.drain();
        next
    }

    /// Sends the queue to the route, in order, when no one else is: only the one that gets
    /// `send_order` sends, taking each report from the queue under `state` for an instant; it
    /// looks at the queue again once it has let `send_order` go (type docs). A send that panics
    /// leaves the reports behind it queued: a drain on the runtime sends them ([`DrainOnPanic`]).
    fn drain(&self) {
        let _on_panic = DrainOnPanic(self);
        loop {
            let order = match self.send_order.try_lock() {
                Ok(order) => order,
                Err(TryLockError::Poisoned(order)) => order.into_inner(),
                Err(TryLockError::WouldBlock) => return,
            };
            loop {
                let next = lock(&self.state).queue.pop_front();
                let Some(line) = next else { break };
                self.send(line);
            }
            #[cfg(test)]
            if let Some(at_drained) = lock(&self.at_drained).take() {
                at_drained();
            }
            drop(order);
            if lock(&self.state).queue.is_empty() {
                return;
            }
        }
    }

    fn send(&self, r: AppReportLine) {
        self.sink.report(
            r.code,
            r.component,
            &r.subject,
            app_op(&r.key),
            &r.message,
            Value::Object(r.data),
        );
    }
}

/// `code` when an app may report it (`codes_meta`'s `app`), else why not.
pub(super) fn app_code(code: &str) -> Result<&'static CodeSpec, String> {
    codes_meta::app_code(code).ok_or_else(|| {
        let codes: Vec<&str> = codes_meta::app_codes().map(|c| c.code).collect();
        format!(
            "{code:?} is not a code an app may report; those are {}.",
            codes.join(", ")
        )
    })
}

/// The place `caller`, an app, gives for `code`, else why not: `<component>:<subject>` with a
/// component of Appendix M's Places and a subject that isn't blank; for a background code,
/// `file:` or `process:` only; and a `process:` subject the caller's own process
/// ([`own_process`]).
pub(super) fn app_place<'a>(
    caller: &CallerKind,
    code: &CodeSpec,
    place: &'a str,
) -> Result<(PlaceComponent, &'a str), String> {
    let (component, subject) = place
        .split_once(':')
        .and_then(|(component, subject)| Some((PlaceComponent::parse(component)?, subject.trim())))
        .filter(|(_, subject)| !subject.is_empty())
        .ok_or_else(|| {
            format!(
                "{place:?} is not a place: it is <component>:<subject>, the component one of \
                 engine, volume, workspace, process, qml, qt, check or file."
            )
        })?;
    if codes_meta::meta(code.code).is_some_and(|m| m.background)
        && !matches!(component, PlaceComponent::File | PlaceComponent::Process)
    {
        return Err(format!(
            "{} is a background failure of the app: its place is file:<file name> or \
             process:<the app's process name>, not {place:?}.",
            code.code
        ));
    }
    if component == PlaceComponent::Process {
        let own = own_process(caller);
        if own.as_deref() != Some(subject) {
            return Err(format!(
                "{subject:?} is not the app's own process: an app reports at its own, lil-<app> \
                 for ui:<app>{}.",
                own.map(|own| format!(" ({own} here)")).unwrap_or_default()
            ));
        }
    }
    Ok((component, subject))
}

/// The process name of `caller`, an app (Appendix M "App reports"): `lil-<app>` for
/// `ui:<app>`; none for a caller that isn't an app.
fn own_process(caller: &CallerKind) -> Option<String> {
    match caller {
        CallerKind::Ui(app) => Some(format!("lil-{app}")),
        _ => None,
    }
}

/// An app's operation id, when it names one: [`app::is_app_op`], else why not.
pub(super) fn checked_app_op(op: Option<&str>) -> Result<(), String> {
    match op {
        Some(op) if !app::is_app_op(op) => Err(format!(
            "{op:?} is not an operation id: 1 to {} of a-z, 0-9, _ and .",
            app::APP_OP_MAX
        )),
        _ => Ok(()),
    }
}

/// When a send panics, hands the drain of [`AppReports`]' queue to a task on the runtime
/// (`send_order`, poisoned, is taken all the same), so no route code runs in the thread that is
/// unwinding. With no runtime, the queue waits for the next report or flush, which drains it.
struct DrainOnPanic<'a>(&'a AppReports);

impl Drop for DrainOnPanic<'_> {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            return;
        }
        if let (Ok(runtime), Some(reports)) =
            (tokio::runtime::Handle::try_current(), self.0.this.upgrade())
        {
            runtime.spawn(async move { reports.drain() });
        }
    }
}

/// Flushes held-back counts as their second passes, by the core's clock ([`AppReports`]),
/// until none is held back or the router is gone.
async fn flush_app_reports(reports: Weak<AppReports>) {
    let mut task = FlushTask {
        reports: reports.clone(),
        ended: false,
    };
    loop {
        let Some(r) = reports.upgrade() else { return };
        let Some(next) = r.flush_due() else {
            // `flush_due` let `flushing` go.
            task.ended = true;
            return;
        };
        drop(r);
        tokio::time::sleep(next.clamp(Duration::from_millis(10), APP_REPORT_FLUSH_LOOK)).await;
    }
}

/// The flush task, which may stop without letting `flushing` go (a send in its drain panics,
/// or the runtime drops it): then `flushing` is let go, and a new flush task starts when counts
/// are still held back and the runtime is there; else the next report held back starts one.
struct FlushTask {
    reports: Weak<AppReports>,
    /// It ended as it should, `flushing` let go.
    ended: bool,
}

impl Drop for FlushTask {
    fn drop(&mut self) {
        let Some(reports) = self.reports.upgrade() else {
            return;
        };
        if self.ended {
            return;
        }
        let mut state = lock(&reports.state);
        state.flushing = false;
        if state.places.values().any(PlaceReports::holds)
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            state.flushing = true;
            runtime.spawn(flush_app_reports(self.reports.clone()));
        }
    }
}

/// `app/diagnostics.report`'s limit ([`AppReports`]), on the fake clock.
#[cfg(test)]
mod tests {
    use lil_protocol::codes;
    use serde_json::json;

    use super::*;
    use crate::events::EventBus;

    /// What the reporting route heard: `(place, message, data)`.
    #[derive(Default)]
    struct Heard(Mutex<Vec<(String, String, Value)>>);

    impl crate::events::Reporter for Heard {
        fn report(
            &self,
            _code: &CodeSpec,
            component: PlaceComponent,
            subject: &str,
            _op: crate::events::Op<'_>,
            message: &str,
            data: Value,
        ) {
            lock(&self.0).push((
                format!("{}:{subject}", component.as_str()),
                message.to_string(),
                data,
            ));
        }

        fn pass(&self, _: &CodeSpec, _: PlaceComponent, _: &str, _: crate::events::Op<'_>) {}
    }

    /// An [`AppReports`] on `clock` whose route `heard` hears, and the route, which the bus
    /// holds only weakly (keep it for the test).
    fn app_reports(
        clock: &Arc<lil_testkit::FakeClock>,
        heard: &Arc<Heard>,
    ) -> (Arc<AppReports>, Arc<dyn crate::events::Reporter>) {
        let bus = EventBus::new(clock.clone());
        let reporter: Arc<dyn crate::events::Reporter> = heard.clone();
        bus.set_reporter(&reporter);
        (
            AppReports::new(clock.clone(), bus.diagnostics_sink()),
            reporter,
        )
    }

    fn line(subject: &str, n: u64) -> AppReportLine {
        AppReportLine {
            code: &codes::UI_FROZEN,
            component: PlaceComponent::Process,
            subject: subject.to_string(),
            key: "ui:test\ntest".into(),
            message: format!("report {n}"),
            data: json!({"n": n}).as_object().unwrap().clone(),
        }
    }

    /// Appendix M "App reports" (QA-118): within a place's second the reports are held back and
    /// counted; the place's next report that goes on carries the count as `limited`. A
    /// current-thread runtime that never yields keeps the flush task from running, so the
    /// carry is what is seen.
    #[test] // spec: QA-118
    fn the_next_report_carries_the_held_back_count() {
        let clock = lil_testkit::FakeClock::new();
        let heard = Arc::new(Heard::default());
        let (reports, _route) = app_reports(&clock, &heard);
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let _in = rt.enter();
        for n in 0..4 {
            reports.report(line("lil-image", n));
        }
        reports.report(line("lil-video", 9));
        clock.advance(APP_REPORT_EVERY);
        reports.report(line("lil-image", 4));
        assert_eq!(reports.flush_due(), None, "nothing left to flush");
        let heard = lock(&heard.0).clone();
        assert_eq!(
            heard,
            [
                (
                    "process:lil-image".into(),
                    "report 0".into(),
                    json!({"n": 0})
                ),
                (
                    "process:lil-video".into(),
                    "report 9".into(),
                    json!({"n": 9})
                ),
                (
                    "process:lil-image".into(),
                    "report 4".into(),
                    json!({"n": 4, "limited": 3})
                ),
            ]
        );
    }

    /// A count no report carries is flushed once the place's second has passed, by the core's
    /// clock, as the last report held back with `limited` the whole count; before then, it
    /// isn't. Once nothing is held back the flush ends.
    #[test] // spec: QA-118
    fn a_held_back_count_is_flushed_once_its_second_passes() {
        let clock = lil_testkit::FakeClock::new();
        let heard = Arc::new(Heard::default());
        let (reports, _route) = app_reports(&clock, &heard);
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let _in = rt.enter();
        for n in 0..4 {
            reports.report(line("lil-image", n));
        }
        clock.advance(APP_REPORT_EVERY - Duration::from_millis(1));
        assert_eq!(reports.flush_due(), Some(Duration::from_millis(1)));
        assert_eq!(lock(&heard.0).len(), 1, "only the first went on");
        clock.advance(Duration::from_millis(1));
        assert_eq!(reports.flush_due(), None, "nothing held back any more");
        let heard = lock(&heard.0).clone();
        assert_eq!(heard.len(), 2);
        assert_eq!(heard[1].1, "report 3");
        assert_eq!(heard[1].2, json!({"n": 3, "limited": 3}));
        assert!(!lock(&reports.state).flushing);
    }

    /// Appendix M "App reports": the `offline_dropped` counts of the reports the limit holds
    /// back aren't lost with them: the report that carries their `limited` carries their sum
    /// too, and so does a flushed count.
    #[test] // spec: QA-118
    fn the_limit_keeps_the_offline_dropped_counts() {
        let clock = lil_testkit::FakeClock::new();
        let heard = Arc::new(Heard::default());
        let (reports, _route) = app_reports(&clock, &heard);
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let _in = rt.enter();
        let dropped = |subject: &str, n: u64, dropped: u64| {
            let mut l = line(subject, n);
            l.data.insert("offline_dropped".into(), json!(dropped));
            l
        };
        reports.report(line("lil-image", 0));
        reports.report(dropped("lil-image", 1, 5));
        reports.report(dropped("lil-image", 2, 2));
        reports.report(line("lil-image", 3));
        clock.advance(APP_REPORT_EVERY);
        reports.report(dropped("lil-image", 4, 1));
        reports.report(dropped("lil-image", 5, 3));
        clock.advance(APP_REPORT_EVERY);
        assert_eq!(reports.flush_due(), None, "nothing left to flush");
        let heard = lock(&heard.0).clone();
        let data: Vec<Value> = heard.into_iter().map(|(_, _, data)| data).collect();
        assert_eq!(
            data,
            [
                json!({"n": 0}),
                json!({"n": 4, "limited": 3, "offline_dropped": 8}),
                json!({"n": 5, "limited": 1, "offline_dropped": 3}),
            ]
        );
    }

    /// The places kept never pass their bound: a new place past it forgets those with nothing
    /// held back and out of their second, then the oldest with nothing held back; when every
    /// place holds a count, the oldest, whose count is sent first rather than lost.
    #[test] // spec: QA-118
    fn the_places_kept_stay_within_their_bound() {
        let clock = lil_testkit::FakeClock::new();
        let heard = Arc::new(Heard::default());
        let (reports, _route) = app_reports(&clock, &heard);
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let _in = rt.enter();
        let places = |reports: &AppReports| lock(&reports.state).places.len();
        // The oldest place holds two back; the rest hold nothing, all within their second.
        for n in 0..3 {
            reports.report(line("oldest", n));
        }
        clock.advance(Duration::from_millis(1));
        for i in 1..APP_REPORT_PLACES {
            reports.report(line(&format!("p{i}"), 0));
        }
        assert_eq!(places(&reports), APP_REPORT_PLACES);
        reports.report(line("newer", 0));
        assert_eq!(places(&reports), APP_REPORT_PLACES);
        let idle: Vec<String> = {
            let state = lock(&reports.state);
            assert!(
                state.places.contains_key("process:oldest"),
                "its count is kept"
            );
            let kept = (1..APP_REPORT_PLACES)
                .filter(|i| state.places.contains_key(&format!("process:p{i}")))
                .count();
            assert_eq!(kept, APP_REPORT_PLACES - 2, "one idle place went");
            state
                .places
                .iter()
                .filter(|(_, p)| !p.holds())
                .map(|(k, _)| k["process:".len()..].to_string())
                .collect()
        };
        // Every place now holds a count: the oldest goes, its count sent first.
        for subject in idle {
            reports.report(line(&subject, 1));
        }
        reports.report(line("newest", 0));
        assert_eq!(places(&reports), APP_REPORT_PLACES);
        assert!(!lock(&reports.state).places.contains_key("process:oldest"));
        let heard = lock(&heard.0).clone();
        let flushed = &heard[heard.len() - 2];
        assert_eq!(flushed.0, "process:oldest");
        assert_eq!(flushed.2, json!({"n": 2, "limited": 2}));
        assert_eq!(heard[heard.len() - 1].0, "process:newest");
    }

    /// A route whose report at `process:slow` says it began, then waits until let go (a send
    /// that waits on the disk); it hears every report's place, in order.
    struct Slow {
        began: Mutex<std::sync::mpsc::Sender<()>>,
        go: Mutex<std::sync::mpsc::Receiver<()>>,
        heard: Mutex<Vec<String>>,
    }

    impl crate::events::Reporter for Slow {
        fn report(
            &self,
            _: &CodeSpec,
            c: PlaceComponent,
            subject: &str,
            _: crate::events::Op<'_>,
            _: &str,
            data: Value,
        ) {
            lock(&self.heard).push(format!("{}:{subject} {data}", c.as_str()));
            if subject == "slow" {
                lock(&self.began).send(()).unwrap();
                let _ = lock(&self.go).recv();
            }
        }

        fn pass(&self, _: &CodeSpec, _: PlaceComponent, _: &str, _: crate::events::Op<'_>) {}
    }

    /// An [`AppReports`] whose route is a [`Slow`] (its `began` and `go`), queueing at most
    /// `queue_bound`; the route, which the bus holds only weakly.
    #[allow(clippy::type_complexity)]
    fn slow_reports(
        clock: &Arc<lil_testkit::FakeClock>,
        queue_bound: usize,
    ) -> (
        Arc<AppReports>,
        Arc<Slow>,
        std::sync::mpsc::Receiver<()>,
        std::sync::mpsc::Sender<()>,
    ) {
        let (began, began_rx) = std::sync::mpsc::channel();
        let (go, go_rx) = std::sync::mpsc::channel();
        let slow = Arc::new(Slow {
            began: Mutex::new(began),
            go: Mutex::new(go_rx),
            heard: Mutex::new(Vec::new()),
        });
        let route: Arc<dyn crate::events::Reporter> = slow.clone();
        let bus = EventBus::new(clock.clone());
        bus.set_reporter(&route);
        let reports = AppReports::bounded(clock.clone(), bus.diagnostics_sink(), queue_bound);
        (reports, slow, began_rx, go)
    }

    /// `report` of `line(subject, n)` on its own thread, in `rt`'s context.
    fn on_another_thread(
        reports: &Arc<AppReports>,
        rt: &tokio::runtime::Runtime,
        subject: &'static str,
        n: u64,
    ) -> std::thread::JoinHandle<()> {
        let reports = reports.clone();
        let handle = rt.handle().clone();
        std::thread::spawn(move || {
            let _in = handle.enter();
            reports.report(line(subject, n));
        })
    }

    /// Waits up to 5 s for `thread` to end: whether it did.
    fn ends(thread: &std::thread::JoinHandle<()>) -> bool {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !thread.is_finished() {
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        true
    }

    /// No reporter waits on a send: while one send waits on the route, a report that goes on at
    /// another place (queued for the one sending) and a report held back at a third both return
    /// at once; the one sending then sends the queued report, in order.
    #[test] // spec: QA-118
    fn a_report_held_back_never_waits_on_a_send() {
        let clock = lil_testkit::FakeClock::new();
        let (reports, slow, began, go) = slow_reports(&clock, APP_REPORT_QUEUE);
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        on_another_thread(&reports, &rt, "fast", 0).join().unwrap();
        let sending = on_another_thread(&reports, &rt, "slow", 0);
        began
            .recv_timeout(Duration::from_secs(10))
            .expect("the slow send began");
        let goes_on = on_another_thread(&reports, &rt, "other", 0);
        assert!(ends(&goes_on), "a report that goes on waited on the send");
        let held = on_another_thread(&reports, &rt, "fast", 1);
        assert!(ends(&held), "a held-back report waited on the send");
        goes_on.join().unwrap();
        held.join().unwrap();
        assert_eq!(
            lock(&reports.state).places["process:fast"].limited(&codes::UI_FROZEN),
            1
        );
        assert_eq!(
            lock(&reports.state).queue.len(),
            1,
            "queued for the one sending"
        );
        assert!(!sending.is_finished(), "the slow send still waits");
        go.send(()).unwrap();
        sending.join().unwrap();
        assert_eq!(
            *lock(&slow.heard),
            [
                r#"process:fast {"n":0}"#,
                r#"process:slow {"n":0}"#,
                r#"process:other {"n":0}"#,
            ]
        );
        assert!(lock(&reports.state).queue.is_empty());
    }

    /// A report queued just as the one draining found the queue empty, and before it let the
    /// send lock go (so the reporter couldn't take it), is still sent: the drainer looks again.
    #[test] // spec: QA-118
    fn a_report_queued_as_the_drain_ends_is_still_sent() {
        let clock = lil_testkit::FakeClock::new();
        let (reports, slow, _began, _go) = slow_reports(&clock, APP_REPORT_QUEUE);
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let (at_end, at_end_rx) = std::sync::mpsc::channel();
        let (resume, resume_rx) = std::sync::mpsc::channel::<()>();
        *lock(&reports.at_drained) = Some(Box::new(move || {
            at_end.send(()).unwrap();
            resume_rx.recv().unwrap();
        }));
        let draining = on_another_thread(&reports, &rt, "first", 0);
        at_end_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("the drain reached its end");
        // The drainer holds the send lock and has found the queue empty.
        let late = on_another_thread(&reports, &rt, "late", 0);
        assert!(ends(&late), "the late report waited");
        late.join().unwrap();
        assert_eq!(lock(&reports.state).queue.len(), 1, "queued, not sent");
        resume.send(()).unwrap();
        draining.join().unwrap();
        assert_eq!(
            *lock(&slow.heard),
            [r#"process:first {"n":0}"#, r#"process:late {"n":0}"#]
        );
        assert!(lock(&reports.state).queue.is_empty());
    }

    /// A report that would pass the queue's bound is counted into its place's held-back count
    /// (a new place's, or the count it was to carry), which a flush sends once its second has
    /// passed: every report is accounted for, exactly.
    #[test] // spec: QA-118
    fn a_report_past_the_queue_is_counted_not_lost() {
        let clock = lil_testkit::FakeClock::new();
        let (reports, slow, began, go) = slow_reports(&clock, 2);
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let _in = rt.enter();
        on_another_thread(&reports, &rt, "a", 0).join().unwrap();
        on_another_thread(&reports, &rt, "a", 1).join().unwrap(); // held back
        clock.advance(APP_REPORT_EVERY);
        let sending = on_another_thread(&reports, &rt, "slow", 0);
        began
            .recv_timeout(Duration::from_secs(10))
            .expect("the slow send began");
        for subject in ["b", "c"] {
            on_another_thread(&reports, &rt, subject, 0).join().unwrap(); // queued: the queue is full
        }
        on_another_thread(&reports, &rt, "d", 0).join().unwrap(); // a new place, past the queue
        on_another_thread(&reports, &rt, "a", 2).join().unwrap(); // it goes on with its count, past the queue
        {
            let state = lock(&reports.state);
            assert_eq!(state.queue.len(), 2);
            assert_eq!(state.places["process:d"].limited(&codes::UI_FROZEN), 1);
            assert_eq!(
                state.places["process:a"].limited(&codes::UI_FROZEN),
                2,
                "its count and itself"
            );
        }
        go.send(()).unwrap();
        sending.join().unwrap();
        clock.advance(APP_REPORT_EVERY);
        assert_eq!(reports.flush_due(), None, "nothing held back any more");
        let heard = lock(&slow.heard).clone();
        assert_eq!(heard.len(), 6, "{heard:?}");
        assert_eq!(
            heard[..4],
            [
                r#"process:a {"n":0}"#,
                r#"process:slow {"n":0}"#,
                r#"process:b {"n":0}"#,
                r#"process:c {"n":0}"#,
            ]
        );
        // Seven reports: four went on as they were, and the two flushes stand for the other
        // three.
        let mut flushed = heard[4..].to_vec();
        flushed.sort();
        assert_eq!(
            flushed,
            [
                r#"process:a {"n":2,"limited":2}"#,
                r#"process:d {"n":0,"limited":1}"#
            ]
        );
    }

    /// A route that hears each report's code, place and data.
    #[derive(Default)]
    struct HeardCodes(Mutex<Vec<(String, String, Value)>>);

    impl crate::events::Reporter for HeardCodes {
        fn report(
            &self,
            code: &CodeSpec,
            c: PlaceComponent,
            subject: &str,
            _: crate::events::Op<'_>,
            _: &str,
            data: Value,
        ) {
            lock(&self.0).push((
                code.code.to_string(),
                format!("{}:{subject}", c.as_str()),
                data,
            ));
        }

        fn pass(&self, _: &CodeSpec, _: PlaceComponent, _: &str, _: crate::events::Op<'_>) {}
    }

    /// Two codes at one place (`ui.frozen` and `core.not_answering` share `process:<app>`):
    /// the limit is the place's, but each code's held-back reports are counted apart, carried
    /// only by a report of their code and flushed as one occurrence per code, so no count lands
    /// on the other code's finding.
    #[test] // spec: QA-118
    fn held_back_counts_are_kept_by_code() {
        let clock = lil_testkit::FakeClock::new();
        let heard = Arc::new(HeardCodes::default());
        let route: Arc<dyn crate::events::Reporter> = heard.clone();
        let bus = EventBus::new(clock.clone());
        bus.set_reporter(&route);
        let reports = AppReports::new(clock.clone(), bus.diagnostics_sink());
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let _in = rt.enter();
        let of = |code: &'static CodeSpec, n: u64| AppReportLine {
            code,
            ..line("lil-image", n)
        };
        let (a, b) = (&codes::UI_FROZEN, &codes::CORE_NOT_ANSWERING);
        let heard_since = |from: usize| lock(&heard.0)[from..].to_vec();

        // A flush: one occurrence per code, each with its own count.
        reports.report(of(a, 0));
        reports.report(of(a, 1));
        reports.report(of(a, 2));
        reports.report(of(b, 3));
        {
            let state = lock(&reports.state);
            let place = &state.places["process:lil-image"];
            assert_eq!((place.limited(a), place.limited(b)), (2, 1));
        }
        clock.advance(APP_REPORT_EVERY);
        assert_eq!(reports.flush_due(), None);
        assert_eq!(
            heard_since(0),
            [
                (
                    "ui.frozen".into(),
                    "process:lil-image".into(),
                    json!({"n": 0})
                ),
                (
                    "ui.frozen".into(),
                    "process:lil-image".into(),
                    json!({"n": 2, "limited": 2})
                ),
                (
                    "core.not_answering".into(),
                    "process:lil-image".into(),
                    json!({"n": 3, "limited": 1})
                ),
            ]
        );

        // A carry: a report of one code carries only its own code's count; the other's waits
        // for its flush.
        clock.advance(APP_REPORT_EVERY);
        reports.report(of(a, 4));
        reports.report(of(a, 5));
        reports.report(of(a, 6));
        reports.report(of(b, 7));
        clock.advance(APP_REPORT_EVERY);
        reports.report(of(b, 8));
        assert_eq!(
            heard_since(3),
            [
                (
                    "ui.frozen".into(),
                    "process:lil-image".into(),
                    json!({"n": 4})
                ),
                (
                    "core.not_answering".into(),
                    "process:lil-image".into(),
                    json!({"n": 8, "limited": 1})
                ),
            ]
        );
        clock.advance(APP_REPORT_EVERY);
        assert_eq!(reports.flush_due(), None);
        assert_eq!(
            heard_since(5),
            [(
                "ui.frozen".into(),
                "process:lil-image".into(),
                json!({"n": 6, "limited": 2})
            )]
        );
    }

    /// A route that panics on the first report it gets once `armed`, and hears the rest.
    struct Panicky {
        armed: std::sync::atomic::AtomicBool,
        heard: Arc<Heard>,
    }

    impl crate::events::Reporter for Panicky {
        fn report(
            &self,
            code: &CodeSpec,
            c: PlaceComponent,
            subject: &str,
            op: crate::events::Op<'_>,
            m: &str,
            data: Value,
        ) {
            if self.armed.swap(false, std::sync::atomic::Ordering::SeqCst) {
                panic!("the route panicked");
            }
            crate::events::Reporter::report(&*self.heard, code, c, subject, op, m, data);
        }

        fn pass(&self, _: &CodeSpec, _: PlaceComponent, _: &str, _: crate::events::Op<'_>) {}
    }

    /// A send that panics doesn't strand the reports queued behind it: the unwinding thread runs
    /// no route code, and a drain it hands to the runtime sends them; a later report goes on
    /// though `send_order` is poisoned.
    #[test] // spec: QA-118
    fn a_send_that_panics_strands_nothing_behind_it() {
        let clock = lil_testkit::FakeClock::new();
        let heard = Arc::new(Heard::default());
        let panicky = Arc::new(Panicky {
            armed: false.into(),
            heard: heard.clone(),
        });
        let route: Arc<dyn crate::events::Reporter> = panicky.clone();
        let bus = EventBus::new(clock.clone());
        bus.set_reporter(&route);
        let reports = AppReports::new(clock.clone(), bus.diagnostics_sink());
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let _in = rt.enter();
        // Runs the runtime until `done`, up to 5 s (a failure deadline only).
        let drive = |done: &dyn Fn() -> bool| {
            rt.block_on(async {
                let deadline = std::time::Instant::now() + Duration::from_secs(5);
                while !done() && std::time::Instant::now() < deadline {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            });
        };
        // Two places each hold a count, flushed together: two reports queued at once.
        for subject in ["a", "b"] {
            reports.report(line(subject, 0));
            reports.report(line(subject, 1));
        }
        clock.advance(APP_REPORT_EVERY);
        panicky
            .armed
            .store(true, std::sync::atomic::Ordering::SeqCst);
        let flushed =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| reports.flush_due()));
        assert!(flushed.is_err(), "the route's panic goes on up");
        assert_eq!(lock(&heard.0).len(), 2, "no route code ran as it unwound");
        assert_eq!(
            lock(&reports.state).queue.len(),
            1,
            "the one behind it waits"
        );
        // The runtime runs the drain handed to it (and the flush task, which finds nothing).
        drive(&|| lock(&reports.state).queue.is_empty() && lock(&heard.0).len() == 3);
        assert!(lock(&reports.state).queue.is_empty(), "nothing left queued");
        // The two accepted first, then one flushed count; the other was lost in the panic.
        let heard_now = lock(&heard.0).clone();
        assert_eq!(heard_now.len(), 3, "{heard_now:?}");
        assert_eq!(heard_now[2].2, json!({"n": 1, "limited": 1}));
        assert!(reports.send_order.is_poisoned());
        reports.report(line("c", 5));
        assert_eq!(lock(&heard.0).last().unwrap().0, "process:c");

        // A send that panics in the flush task's own drain while another place's count still
        // waits for its second: the task lets `flushing` go and a new one starts, which flushes
        // that count.
        reports.report(line("e", 0));
        reports.report(line("e", 1));
        clock.advance(APP_REPORT_EVERY / 2);
        reports.report(line("f", 0));
        reports.report(line("f", 1));
        clock.advance(APP_REPORT_EVERY / 2);
        panicky
            .armed
            .store(true, std::sync::atomic::Ordering::SeqCst);
        drive(&|| !panicky.armed.load(std::sync::atomic::Ordering::SeqCst));
        assert!(
            !panicky.armed.load(std::sync::atomic::Ordering::SeqCst),
            "the flush task's send panicked"
        );
        clock.advance(APP_REPORT_EVERY);
        drive(&|| {
            lock(&heard.0)
                .last()
                .is_some_and(|h| h.0 == "process:f" && h.2.get("limited").is_some())
        });
        let last = lock(&heard.0).last().unwrap().clone();
        assert_eq!(
            (last.0.as_str(), last.2),
            ("process:f", json!({"n": 1, "limited": 1}))
        );
    }

    /// A route that waits for `go` before each report reaches `to`, after saying it began.
    struct Stalled {
        to: Arc<crate::diagnostics::Diagnostics>,
        began: Mutex<std::sync::mpsc::Sender<()>>,
        go: Mutex<std::sync::mpsc::Receiver<()>>,
    }

    impl crate::events::Reporter for Stalled {
        fn report(
            &self,
            code: &CodeSpec,
            c: PlaceComponent,
            subject: &str,
            op: crate::events::Op<'_>,
            m: &str,
            data: Value,
        ) {
            let _ = lock(&self.began).send(());
            let _ = lock(&self.go).recv();
            crate::events::Reporter::report(&*self.to, code, c, subject, op, m, data);
        }

        fn pass(&self, _: &CodeSpec, _: PlaceComponent, _: &str, _: crate::events::Op<'_>) {}
    }

    /// Appendix M "App reports", "An occurrence" (QA-118, QA-113): a route that stalls for more
    /// than a second brings a report and the count flushed after it to Diagnostics within its
    /// occurrence window, where they are one row; the row keeps the count, so the total is
    /// exact. A real Diagnostics on the fake clock behind a route that waits on the test.
    #[test] // spec: QA-118, QA-113
    fn a_count_that_falls_in_its_reports_row_is_kept() {
        use crate::diagnostics::{Diagnostics, DiagnosticsSources, STORE_FILE, Store};
        let env = lil_testkit::TestEnv::new();
        let clock = lil_testkit::FakeClock::new();
        let bus = Arc::new(EventBus::new(clock.clone()));
        let diagnostics = Diagnostics::new(
            env.env.clone(),
            clock.clone(),
            bus.clone(),
            DiagnosticsSources::default(),
            Store::open(&env.env.local_dir().join(STORE_FILE), clock.clone()),
        );
        let (began, began_rx) = std::sync::mpsc::channel();
        let (go, go_rx) = std::sync::mpsc::channel();
        let route: Arc<dyn crate::events::Reporter> = Arc::new(Stalled {
            to: diagnostics.clone(),
            began: Mutex::new(began),
            go: Mutex::new(go_rx),
        });
        bus.set_reporter(&route);
        let reports = AppReports::new(clock.clone(), bus.diagnostics_sink());
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let _in = rt.enter();

        // The first report goes on, and its send stalls.
        let sending = on_another_thread(&reports, &rt, "lil-image", 0);
        began_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        // Two more are held back; the second passes and their count is flushed, queued behind
        // the stalled send.
        clock.advance(Duration::from_millis(500));
        reports.report(line("lil-image", 1));
        reports.report(line("lil-image", 2));
        clock.advance(Duration::from_millis(500));
        assert_eq!(reports.flush_due(), None, "the count is queued");
        assert_eq!(lock(&reports.state).queue.len(), 1);
        // The route comes back after 1.05 s: both reach Diagnostics at once.
        clock.advance(Duration::from_millis(50));
        go.send(()).unwrap();
        go.send(()).unwrap();
        assert!(ends(&sending), "the stalled send ends");

        let listed = diagnostics.findings(None, None);
        assert_eq!(listed.findings.len(), 1, "{listed:?}");
        assert_eq!(listed.findings[0].occurrences, 2);
        let detail = diagnostics.finding(&listed.findings[0].id).unwrap();
        let rows: Vec<(u64, Option<&Value>)> = detail
            .occurrences
            .iter()
            .map(|o| (o.repeats, o.data.as_ref()))
            .collect();
        // One row: the first report, which went on, and the count of the two held back.
        assert_eq!(rows, [(2, Some(&json!({"n": 0, "limited": 2})))]);
    }
}
