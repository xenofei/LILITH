//! Spans (QA-107, PDF-R5; Appendix M "Spans"), in OpenTelemetry's words and none of its code.
//! Part of the event bus, so that `tools` and `jobs`, which open spans, name no `diagnostics`
//! item (CORE-014).
//!
//! - **A span** has an id (16 lowercase hex digits), its parent's id (the span current where
//!   it was opened) and the ids of all its ancestors ([`Span::ancestors`]), links (the spans
//!   that caused it without containing it: a job links to the tool call that queued it), a
//!   kind and a status (`unset` until it ends).
//! - **The current span** is a task-local ([`Span::scope`], [`current`]).
//!   [`EventBus::publish`] writes it on each event, with the registry version (module docs of
//!   [`crate::events`]). A task spawned inside a span doesn't inherit it: wrap its future in
//!   [`in_current`].
//! - **Who opens one** ([`EventBus::open_span`]): the dispatcher for each tool call (`server`)
//!   and the job runner for each run of a job (`consumer`, linked to the call that queued it).
//!   Detector and check runs and the core's start open `internal` spans the same way. A tool
//!   that waits by design (`job.wait`, the test channel's gates) gets a span with no budget
//!   ([`EventBus::open_unbudgeted_span`]). A job's link lasts one run of the core: a job
//!   resumed after a restart has none.
//! - **Slow operations.** A span whose kind has a slow-operation budget
//!   (`lil_protocol::events_registry::SPAN_BUDGETS`) is kept in the bus's list of open
//!   budgeted spans until it ends ([`EventBus::end_span`]). One watchdog task per core
//!   ([`watch_span_budgets`], started by the server) looks at that list every [`SPAN_TICK`]
//!   ([`EventBus::check_span_budgets`]): the first time an open span has run past its budget,
//!   it publishes one `diagnostics` event `{kind: "slow_operation", span, span_kind,
//!   budget_ms, took_ms}`, in the span, while the span is still open, so a hung span reports
//!   too. `took_ms` is the span's time at that look, so at most one tick past the budget. An
//!   end looks once more, so a span that overran and ended between two ticks still reports
//!   (once). A span that ends within its budget publishes nothing. The time is the bus
//!   clock's monotonic time, less the time this PC slept. While no budgeted span is open the watchdog sleeps until one
//!   opens.

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use lil_platform::{IdSource, RandomIds};
use lil_protocol::events_registry::span_budget;
use lil_protocol::{SpanFields, SpanKind, SpanStatus};
use serde_json::json;

use super::EventBus;

/// The topic `slow_operation` is published on (Appendix M "The `diagnostics` topic").
const SLOW_TOPIC: &str = "diagnostics";

/// How often the watchdog looks at the open budgeted spans (module docs).
pub const SPAN_TICK: Duration = Duration::from_millis(250);

tokio::task_local! {
    /// The span the running task is in.
    static CURRENT: Arc<Span>;
}

/// One span (module docs).
#[derive(Debug)]
pub struct Span {
    id: String,
    /// The ids of its ancestors, its parent first.
    ancestors: Vec<String>,
    links: Vec<String>,
    kind: SpanKind,
    /// When it opened, by the bus clock's monotonic time.
    opened: Duration,
    /// How long this PC had slept by then ([`lil_platform::Clock::slept`]), when it has a
    /// budget.
    slept: Option<Duration>,
    /// Its kind's slow-operation budget, in milliseconds.
    budget_ms: Option<u64>,
    status: Mutex<SpanStatus>,
    /// Whether it has ended.
    ended: AtomicBool,
    /// Whether its `slow_operation` has been published.
    reported: AtomicBool,
}

/// The bus's open spans that have a budget (module docs), held weakly: a span dropped
/// without an end is forgotten at the next look.
#[derive(Debug, Default)]
pub(super) struct Budgeted {
    open: Mutex<Vec<Weak<Span>>>,
    /// Wakes the watchdog when a budgeted span opens.
    wake: tokio::sync::Notify,
}

impl Span {
    /// Its id: 16 lowercase hex digits.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The ids of its ancestors, nearest first: its parent, its parent's parent, and so on to
    /// the span opened outside any other.
    pub fn ancestors(&self) -> &[String] {
        &self.ancestors
    }

    /// Its kind.
    pub fn kind(&self) -> SpanKind {
        self.kind
    }

    /// Sets its status (`ok` or `error` once it is known); the events published after carry it.
    pub fn set_status(&self, status: SpanStatus) {
        *self.status.lock().unwrap_or_else(PoisonError::into_inner) = status;
    }

    /// Its fields as an event carries them.
    pub fn fields(&self) -> SpanFields {
        SpanFields {
            id: self.id.clone(),
            parent: self.ancestors.first().cloned(),
            links: self.links.clone(),
            kind: self.kind,
            status: *self.status.lock().unwrap_or_else(PoisonError::into_inner),
        }
    }

    /// Runs `f` with this span as the current one.
    pub async fn scope<F: Future>(self: Arc<Self>, f: F) -> F::Output {
        CURRENT.scope(self, f).await
    }

    /// Runs the synchronous `f` with this span as the current one: an event published from a
    /// task that isn't the span's own (a periodic check) still carries it.
    pub fn enter<R>(self: &Arc<Self>, f: impl FnOnce() -> R) -> R {
        CURRENT.sync_scope(self.clone(), f)
    }
}

/// The current span, if the running task is in one.
pub fn current() -> Option<Arc<Span>> {
    CURRENT.try_with(Arc::clone).ok()
}

/// `f` in the span current where this is called (not where `f` is first polled), for a task
/// spawned inside it; `f` as it is outside any span.
pub fn in_current<F: Future>(f: F) -> impl Future<Output = F::Output> {
    in_span(current(), f)
}

/// `f` in `span` when there is one, as it is otherwise.
pub async fn in_span<F: Future>(span: Option<Arc<Span>>, f: F) -> F::Output {
    match span {
        Some(span) => span.scope(f).await,
        None => f.await,
    }
}

/// A new span id: 16 lowercase hex digits, from the operating system's generator (the core's
/// id source is left alone, so a test's sequential ids stay as they were).
fn new_span_id() -> String {
    RandomIds.id("s")["s_".len()..].to_string()
}

impl EventBus {
    /// Opens a span of `kind` that `links` caused (module docs); its parent is the current
    /// span. It becomes current only inside [`Span::scope`].
    pub fn open_span(&self, kind: SpanKind, links: Vec<String>) -> Arc<Span> {
        self.open(kind, links, span_budget(kind))
    }

    /// [`EventBus::open_span`] with no slow-operation budget, whatever its kind's: the span of
    /// a tool that waits by design (module docs).
    pub fn open_unbudgeted_span(&self, kind: SpanKind, links: Vec<String>) -> Arc<Span> {
        self.open(kind, links, None)
    }

    fn open(&self, kind: SpanKind, links: Vec<String>, budget_ms: Option<u64>) -> Arc<Span> {
        let span = Arc::new(Span {
            id: new_span_id(),
            ancestors: current().map_or_else(Vec::new, |p| {
                std::iter::once(p.id.clone())
                    .chain(p.ancestors.iter().cloned())
                    .collect()
            }),
            links,
            kind,
            opened: self.clock.monotonic(),
            slept: budget_ms.and_then(|_| self.clock.slept()),
            budget_ms,
            status: Mutex::new(SpanStatus::Unset),
            ended: AtomicBool::new(false),
            reported: AtomicBool::new(false),
        });
        if span.budget_ms.is_some() {
            self.budgeted.lock().push(Arc::downgrade(&span));
            self.budgeted.wake.notify_one();
        }
        span
    }

    /// Ends `span` (module docs): it leaves the watchdog's list after one last look at its
    /// budget. A later end does nothing.
    pub fn end_span(&self, span: &Arc<Span>) {
        if span.ended.swap(true, Ordering::SeqCst) {
            return;
        }
        self.report_overrun(span);
        self.budgeted
            .lock()
            .retain(|w| w.upgrade().is_some_and(|s| !Arc::ptr_eq(&s, span)));
    }

    /// The watchdog's look (module docs): publishes one `slow_operation` for each open span
    /// that has run past its budget and hasn't reported yet, and forgets the spans that have
    /// ended, reported or been dropped.
    pub fn check_span_budgets(&self) {
        let open: Vec<Arc<Span>> = {
            let mut list = self.budgeted.lock();
            list.retain(|w| {
                w.upgrade().is_some_and(|s| {
                    !s.ended.load(Ordering::SeqCst) && !s.reported.load(Ordering::SeqCst)
                })
            });
            list.iter().filter_map(Weak::upgrade).collect()
        };
        for span in &open {
            self.report_overrun(span);
        }
    }

    /// Publishes `span`'s `slow_operation`, in the span, when it has run past its budget by now
    /// and hasn't reported yet.
    fn report_overrun(&self, span: &Arc<Span>) {
        let Some(budget_ms) = span.budget_ms else {
            return;
        };
        // A sleep that can't be read counts as none.
        let asleep = (self.clock.slept().zip(span.slept))
            .map_or(Duration::ZERO, |(now, then)| now.saturating_sub(then));
        let took = (self.clock.monotonic())
            .saturating_sub(span.opened)
            .saturating_sub(asleep);
        let took_ms = u64::try_from(took.as_millis()).unwrap_or(u64::MAX);
        if took_ms <= budget_ms || span.reported.swap(true, Ordering::SeqCst) {
            return;
        }
        let event = json!({
            "kind": "slow_operation",
            "span": span.id,
            "span_kind": span.kind.as_str(),
            "budget_ms": budget_ms,
            "took_ms": took_ms,
        });
        span.enter(|| self.publish(SLOW_TOPIC, event));
    }
}

impl Budgeted {
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Weak<Span>>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The watchdog (module docs): looks at `bus`'s open budgeted spans every [`SPAN_TICK`] while
/// there are any, and sleeps until one opens otherwise, until its task is aborted (the
/// server's helpers are, at the end of its shutdown).
pub async fn watch_span_budgets(bus: Arc<EventBus>) {
    loop {
        if bus.budgeted.lock().is_empty() {
            bus.budgeted.wake.notified().await;
        }
        tokio::time::sleep(SPAN_TICK).await;
        bus.check_span_budgets();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lil_protocol::events_registry::SPAN_BUDGETS;
    use lil_testkit::FakeClock;

    fn is_span_id(id: &str) -> bool {
        id.len() == 16 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    }

    #[tokio::test] // spec: QA-107
    async fn a_span_opened_inside_another_is_its_child() {
        let bus = EventBus::new(FakeClock::new());
        let outer = bus.open_span(SpanKind::Server, Vec::new());
        assert!(is_span_id(outer.id()), "{}", outer.id());
        assert!(current().is_none());
        let inner = outer
            .clone()
            .scope(async {
                assert_eq!(
                    current().map(|s| s.id().to_string()),
                    Some(outer.id().into())
                );
                // A spawned task is in it only through `in_current`.
                let lost = tokio::spawn(async { current().is_none() }).await.unwrap();
                assert!(lost, "a spawned task doesn't inherit the span");
                let kept = tokio::spawn(in_current(async { current().map(|s| s.id.clone()) }))
                    .await
                    .unwrap();
                assert_eq!(kept.as_deref(), Some(outer.id()));
                bus.open_span(SpanKind::Internal, vec!["00000000000000aa".into()])
            })
            .await;
        let fields = inner.fields();
        assert_eq!(fields.parent.as_deref(), Some(outer.id()));
        assert_eq!(inner.ancestors(), [outer.id()]);
        let deeper = inner
            .clone()
            .scope(async { bus.open_span(SpanKind::Internal, Vec::new()) })
            .await;
        assert_eq!(
            deeper.ancestors(),
            [inner.id(), outer.id()],
            "nearest first"
        );
        assert!(outer.ancestors().is_empty());
        assert_eq!(fields.links, ["00000000000000aa"]);
        assert_eq!(fields.kind, SpanKind::Internal);
        assert_eq!(fields.status, SpanStatus::Unset);
        inner.set_status(SpanStatus::Ok);
        assert_eq!(inner.fields().status, SpanStatus::Ok);
        assert_ne!(inner.id(), outer.id());
        assert!(current().is_none(), "the scope ended");
        // Only `server` and `internal` declare a budget; a job's `consumer` span has none.
        let kinds: Vec<SpanKind> = SPAN_BUDGETS.iter().map(|b| b.kind).collect();
        assert_eq!(kinds, [SpanKind::Server, SpanKind::Internal]);
        assert_eq!(span_budget(SpanKind::Consumer), None);
    }

    /// The time this PC slept is no part of a span's: a night asleep under an open span is no
    /// slow operation, and the time it then takes awake is all it reports.
    #[tokio::test] // spec: QA-107
    async fn time_asleep_is_no_part_of_a_spans_budget() {
        let clock = FakeClock::new();
        let bus = EventBus::new(clock.clone());
        bus.subscribe(1, &[SLOW_TOPIC.to_string()], &Default::default())
            .await;
        let budget = span_budget(SpanKind::Server).expect("a tool call's budget");
        let slept = bus.open_span(SpanKind::Server, Vec::new());
        let slow = bus.open_span(SpanKind::Server, Vec::new());
        clock.sleep(Duration::from_secs(8 * 3600));
        clock.advance(Duration::from_millis(10));
        bus.check_span_budgets();
        bus.end_span(&slept);
        assert!(bus.queued_events(1).is_empty(), "nothing ran past a budget");
        clock.advance(Duration::from_millis(budget));
        bus.check_span_budgets();
        let events = bus.queued_events(1);
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0].data["took_ms"], budget + 10, "{events:?}");
        bus.end_span(&slow);
    }

    #[tokio::test(start_paused = true)] // spec: QA-107
    async fn span_past_its_budget_publishes_one_slow_operation() {
        let clock = FakeClock::new();
        let bus = Arc::new(EventBus::new(clock.clone()));
        bus.subscribe(1, &[SLOW_TOPIC.to_string()], &Default::default())
            .await;
        let watchdog = tokio::spawn(watch_span_budgets(bus.clone()));
        // Lets the watchdog look (tokio's paused time runs the ticks at once).
        let ticks = || tokio::time::sleep(SPAN_TICK * 2);
        let budget = span_budget(SpanKind::Server).expect("a tool call's budget");

        // Still open and past its budget: one `slow_operation`, in the span, while it runs.
        let hung = bus.open_span(SpanKind::Server, Vec::new());
        clock.advance(Duration::from_millis(budget + 250));
        ticks().await;
        let events = bus.queued_events(1);
        assert_eq!(events.len(), 1, "{events:?}");
        assert!(!hung.ended.load(Ordering::SeqCst), "it is still open");
        let event = &events[0];
        assert_eq!(
            event.data,
            json!({"kind": "slow_operation", "span": hung.id(), "span_kind": "server",
                   "budget_ms": budget, "took_ms": budget + 250})
        );
        assert_eq!(event.span, Some(hung.fields()));
        assert_eq!(
            event.span.as_ref().map(|s| s.status),
            Some(SpanStatus::Unset)
        );
        assert_eq!(
            event.v,
            Some(lil_protocol::events_registry::REGISTRY_VERSION)
        );
        // Once per span: more ticks and its end, later still, publish nothing more.
        clock.advance(Duration::from_secs(60));
        ticks().await;
        hung.set_status(SpanStatus::Error);
        bus.end_span(&hung);
        bus.end_span(&hung);
        assert_eq!(bus.queued(1), 1);

        // A span that ends within its budget (to the millisecond) publishes none, then or
        // later.
        let quick = bus.open_span(SpanKind::Server, Vec::new());
        clock.advance(Duration::from_millis(budget));
        bus.end_span(&quick);
        clock.advance(Duration::from_secs(60));
        ticks().await;
        assert_eq!(bus.queued(1), 1, "{:?}", bus.queued_events(1));

        // A span that overran and ended between two looks still reports, once, at its end.
        let between = bus.open_span(SpanKind::Internal, Vec::new());
        let internal = span_budget(SpanKind::Internal).expect("an internal budget");
        clock.advance(Duration::from_millis(internal + 1));
        bus.end_span(&between);
        ticks().await;
        let events = bus.queued_events(1);
        assert_eq!(events.len(), 2, "{events:?}");
        assert_eq!(events[1].data["span"], between.id());
        assert_eq!(events[1].data["took_ms"], internal + 1);

        // A kind with no budget never publishes one, however long it runs.
        let job = bus.open_span(SpanKind::Consumer, Vec::new());
        clock.advance(Duration::from_secs(24 * 3600));
        ticks().await;
        bus.end_span(&job);
        assert_eq!(bus.queued(1), 2);
        // Nor does a span opened with none (a tool that waits by design), whatever its kind.
        let wait = bus.open_unbudgeted_span(SpanKind::Server, Vec::new());
        assert!(bus.budgeted.lock().is_empty(), "the watchdog never sees it");
        clock.advance(Duration::from_secs(600));
        ticks().await;
        bus.end_span(&wait);
        assert_eq!(bus.queued(1), 2);
        assert_eq!(bus.unknown_count(), 0, "slow_operation is declared");
        assert!(bus.budgeted.lock().is_empty(), "ended spans are forgotten");
        watchdog.abort();
    }
}
