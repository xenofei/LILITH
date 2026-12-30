//! A core on a runtime of its own, for in-process tests.

use std::collections::BTreeSet;
use std::time::Duration;

use super::{RunningCore, start};
use crate::config::CoreConfig;
use crate::events::Dropped;
use crate::lifecycle::{DrainReason, ShutdownReport};

/// A core on its own multi-thread runtime, for in-process tests. Dropping it stops the core
/// (as a test whose parent is gone: running calls get at most `FATAL_BUDGET`).
///
/// Build check 5 (QA-122, QA-117): when it stops, by drop or [`CoreThread::wait_stopped`], it
/// reads its bus's dropped and unknown-kind counts before the drain, unless the test is
/// already panicking, and once the runtime is shut down fails the test on a drop whose reason
/// the test didn't declare with [`CoreThread::expect_drops`], or on an event of a kind the
/// registry doesn't declare. The test kit's `CoreFixture` does the same for a core process.
#[derive(Debug)]
pub struct CoreThread {
    core: Option<RunningCore>,
    rt: Option<tokio::runtime::Runtime>,
    /// The drop reasons the test forces ([`CoreThread::expect_drops`]).
    expected_drops: BTreeSet<String>,
}

impl CoreThread {
    pub fn core(&self) -> &RunningCore {
        self.core.as_ref().expect("the core runs until drop")
    }

    /// Declares that this test makes the bus drop events for `reason` (`client_queue_full` or
    /// `payload_too_large`, [`crate::events::Dropped`]), so the check when the core stops lets
    /// those drops through (type docs). The drops need not happen.
    pub fn expect_drops(&mut self, reason: &str) {
        self.expected_drops.insert(reason.to_string());
    }

    /// Waits up to `within` for the core to shut down by itself (a drain something else
    /// began) and returns its report; `None` if it still runs then (the core is then stopped
    /// as on drop). `within` is a failure deadline, never a measurement.
    ///
    /// # Panics
    /// If called inside a tokio runtime.
    pub fn wait_stopped(mut self, within: Duration) -> Option<ShutdownReport> {
        let (core, rt) = (self.core.take()?, self.rt.take()?);
        let counts = bus_counts(&core);
        let lifecycle = core.lifecycle().clone();
        let report = rt.block_on(async {
            let mut shutdown = std::pin::pin!(core.wait());
            match tokio::time::timeout(within, &mut shutdown).await {
                Ok(report) => Some(report),
                Err(_) => {
                    lifecycle.begin_drain(DrainReason::TestParentGone);
                    let _ = tokio::time::timeout(STOP_WAIT, shutdown).await;
                    None
                }
            }
        });
        rt.shutdown_timeout(STOP_WAIT);
        check_bus(counts, &self.expected_drops);
        report
    }
}

impl Drop for CoreThread {
    fn drop(&mut self) {
        let (Some(core), Some(rt)) = (self.core.take(), self.rt.take()) else {
            return;
        };
        let counts = bus_counts(&core);
        core.lifecycle().begin_drain(DrainReason::TestParentGone);
        if tokio::runtime::Handle::try_current().is_ok() {
            // Inside another runtime blocking is not allowed; let it wind down by itself.
            rt.shutdown_background();
        } else {
            let _ = rt.block_on(async { tokio::time::timeout(STOP_WAIT, core.wait()).await });
            rt.shutdown_timeout(STOP_WAIT);
        }
        check_bus(counts, &self.expected_drops);
    }
}

/// `core`'s bus counts now, the dropped events and those of an unknown kind; `None` while the
/// test is already panicking, which keeps its own failure (a second panic would abort).
fn bus_counts(core: &RunningCore) -> Option<(Dropped, u64)> {
    (!std::thread::panicking()).then(|| (core.events.dropped(), core.events.unknown_count()))
}

/// Fails the test on what [`bus_counts`] read: a drop whose reason isn't in `expected`, an
/// event of an unknown kind, or an `expected` reason the bus doesn't count ([`CoreThread`]).
fn check_bus(counts: Option<(Dropped, u64)>, expected: &BTreeSet<String>) {
    let Some((dropped, unknown)) = counts else {
        return;
    };
    let by_reason = dropped.by_reason();
    let mut failures = Vec::new();
    for (reason, n) in by_reason {
        if n > 0 && !expected.contains(reason) {
            failures.push(format!("{n} event(s) dropped for {reason}"));
        }
    }
    for reason in expected {
        if !by_reason.iter().any(|(r, _)| r == reason) {
            failures.push(format!(
                "expect_drops({reason:?}) names no reason the bus counts"
            ));
        }
    }
    if unknown > 0 {
        failures.push(format!(
            "{unknown} event(s) published of a kind the event registry doesn't declare"
        ));
    }
    assert!(
        failures.is_empty(),
        "the in-process core's event bus at the end of the test (build check 5, QA-117): {}; \
         declare a drop the test forces with CoreThread::expect_drops",
        failures.join("; ")
    );
}

/// How long dropping a [`CoreThread`] waits for its core to stop: past `FATAL_BUDGET`.
const STOP_WAIT: Duration = Duration::from_secs(10);

/// Starts a core on a new multi-thread runtime owned by the returned [`CoreThread`]. Its
/// threads keep their timing lines, which the test kit's `TestEnv` prints when the test fails.
///
/// # Panics
/// If the runtime cannot be built or the core cannot start; call it outside any runtime.
pub fn start_in_thread(cfg: CoreConfig) -> CoreThread {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .on_thread_start(lil_platform::timing::keep_on_this_thread)
        .enable_all()
        .build()
        .expect("cannot build the core's runtime");
    let core = rt
        .block_on(start(cfg))
        .unwrap_or_else(|e| panic!("the core did not start: {e}"));
    CoreThread {
        core: Some(core),
        rt: Some(rt),
        expected_drops: BTreeSet::new(),
    }
}
