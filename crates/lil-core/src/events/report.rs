//! The reporting route (QA-106, QA-113; Appendix M "What raises each plan-DF code"): how any
//! module of the core reports a coded problem to Diagnostics without naming `diagnostics`.
//! Part of the event bus, which the server builds first, so `store`, `state`, `tools` and the
//! rest reach it through one handle and only the server names `diagnostics` (CORE-014).
//!
//! - **The handle** is a [`DiagnosticsSink`] ([`EventBus::diagnostics_sink`]): one route per
//!   core, shared by every clone. [`DiagnosticsSink::report`] takes a code, a place's
//!   [`PlaceComponent`] and subject, a message and data (`null` for none);
//!   [`DiagnosticsSink::at`] gives a [`PlacedSink`] that keeps the place, for a module whose
//!   every report has one (a workspace's store reports at `workspace:<workspace id>`).
//! - **The route** is installed once, by the server, when it has built Diagnostics
//!   ([`EventBus::set_reporter`]); the bus holds it weakly, so Diagnostics still goes when the
//!   core does. A report runs on the caller's thread, within the caller's current span, so that
//!   span reaches the `failure` event (QA-107); a report from a task spawned without a span
//!   carries none.
//! - **Before the route** (early start, a test without a core): a report is logged as a
//!   warning, never lost silently, and the first [`HELD_REPORTS`] are held and handed to
//!   Diagnostics when the route is installed, in the order they were made and with no span
//!   (the span they were made in has ended), so a problem met while the core starts is a
//!   finding too. A report after Diagnostics has gone (the core stopping) is logged only.
//! - **A loop that fails on every pass** (a 1 s tick) reports only its first failure after a
//!   success, through a [`FailureLatch`], so a lasting fault is one occurrence, not one a
//!   second.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};

use lil_protocol::CodeSpec;
use serde_json::Value;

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
        }
    }

    /// The component a place writes as `name` ([`PlaceComponent::as_str`]); `None` for a name
    /// that isn't one (an app's report names its place's component as text).
    pub fn parse(name: &str) -> Option<PlaceComponent> {
        [
            PlaceComponent::Engine,
            PlaceComponent::Volume,
            PlaceComponent::Workspace,
            PlaceComponent::Process,
            PlaceComponent::Qml,
            PlaceComponent::Qt,
            PlaceComponent::Check,
        ]
        .into_iter()
        .find(|c| c.as_str() == name)
    }
}

/// What the route hands each report to: Diagnostics, which the server installs.
pub trait Reporter: Send + Sync + 'static {
    /// `code` happened at the place `component`:`subject`: one occurrence of its finding, with
    /// `message` and `data` (`null` for none).
    fn report(
        &self,
        code: &CodeSpec,
        component: PlaceComponent,
        subject: &str,
        message: &str,
        data: Value,
    );
}

/// A report made before the route was installed, held for it.
struct Held {
    code: &'static CodeSpec,
    component: PlaceComponent,
    subject: String,
    message: String,
    data: Value,
}

#[derive(Default)]
struct Route {
    reporter: Option<Weak<dyn Reporter>>,
    /// The held reports are being handed over: a report still joins `held`, so it can't
    /// overtake an older one.
    installing: bool,
    held: VecDeque<Held>,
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

    fn lock(&self) -> MutexGuard<'_, Route> {
        self.route.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Reports `code` at `component`:`subject` (module docs). Never waits on a disk.
    pub fn report(
        &self,
        code: &'static CodeSpec,
        component: PlaceComponent,
        subject: &str,
        message: &str,
        data: Value,
    ) {
        let routed = {
            let mut route = self.lock();
            match &route.reporter {
                Some(reporter) => reporter.upgrade(),
                None => {
                    if route.held.len() < HELD_REPORTS {
                        route.held.push_back(Held {
                            code,
                            component,
                            subject: subject.to_string(),
                            message: message.to_string(),
                            data: data.clone(),
                        });
                    }
                    None
                }
            }
        };
        match routed {
            Some(diagnostics) => diagnostics.report(code, component, subject, message, data),
            None => tracing::warn!(
                code = code.code,
                place = %format!("{}:{subject}", component.as_str()),
                %data,
                "{message} (no route to Diagnostics yet, or any more: kept in this log)"
            ),
        }
    }

    /// This route with the place `component`:`subject` kept for every report.
    pub fn at(&self, component: PlaceComponent, subject: &str) -> PlacedSink {
        PlacedSink {
            sink: self.clone(),
            component,
            subject: Arc::from(subject),
        }
    }

    /// Installs `reporter` as the route, once: a later call changes nothing. The reports held
    /// so far are handed to it in order, with no span, outside the lock; a report made while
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
                    reporter.report(h.code, h.component, &h.subject, &h.message, h.data);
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
}

impl Default for PlacedSink {
    /// An unrouted sink at `process:lil-core`.
    fn default() -> PlacedSink {
        DiagnosticsSink::unrouted().at(PlaceComponent::Process, CORE_PROCESS)
    }
}

impl PlacedSink {
    /// Reports `code` at this sink's place ([`DiagnosticsSink::report`]).
    pub fn report(&self, code: &'static CodeSpec, message: &str, data: Value) {
        self.sink
            .report(code, self.component, &self.subject, message, data);
    }

    /// The route, for a report at another place.
    pub fn route(&self) -> &DiagnosticsSink {
        &self.sink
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

    #[derive(Default)]
    struct Heard(Mutex<Vec<(String, String, String)>>);

    impl Reporter for Heard {
        fn report(
            &self,
            code: &CodeSpec,
            component: PlaceComponent,
            subject: &str,
            message: &str,
            _data: Value,
        ) {
            self.0.lock().unwrap().push((
                code.code.to_string(),
                format!("{}:{subject}", component.as_str()),
                message.to_string(),
            ));
        }
    }

    #[test] // spec: QA-106
    fn reports_before_the_route_are_held_then_handed_over_in_order() {
        let sink = DiagnosticsSink::unrouted();
        let placed = sink.at(PlaceComponent::Workspace, "0123456789abcdef");
        for i in 0..HELD_REPORTS + 3 {
            placed.report(&codes::CORE_BUG, &format!("early {i}"), Value::Null);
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
        placed.report(&codes::CORE_BUG, "late", Value::Null);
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
            "after",
            Value::Null,
        );
        assert!(sink.lock().held.is_empty(), "nothing is held once routed");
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
            message: &str,
            data: Value,
        ) {
            if message == "held 0" {
                self.sink
                    .report(&codes::CORE_BUG, component, subject, "during", Value::Null);
            }
            self.heard.report(code, component, subject, message, data);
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
}
