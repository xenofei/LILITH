//! A task the core runs on its own, with nobody waiting for it: its panic would end it and be
//! told to nobody, so it is watched and reported as `core.bug` (QA-106, QA-113).

use std::future::Future;

use lil_protocol::codes::CORE_BUG;
use serde_json::Value;
use tokio::runtime::Handle;

use super::{CORE_PROCESS, DiagnosticsSink, Op, PlaceComponent, panics};

/// Runs `task`, the operation `op`, on `rt`. A panic that ends it is a `core.bug` at the core,
/// met by `op`; its end is a good run of `op`. A task the runtime drops as it stops is neither.
pub fn spawn_watched(
    rt: &Handle,
    sink: DiagnosticsSink,
    op: &'static str,
    task: impl Future<Output = ()> + Send + 'static,
) {
    let running = rt.spawn(task);
    rt.spawn(async move {
        match running.await {
            Ok(()) => sink.passed(&CORE_BUG, PlaceComponent::Process, CORE_PROCESS, Op::of(op)),
            Err(e) if e.is_panic() => {
                tracing::error!(op, error = %e, "a task of the core's own panicked");
                sink.report(
                    &CORE_BUG,
                    PlaceComponent::Process,
                    CORE_PROCESS,
                    Op::of(op),
                    "Something the core does on its own met a fault in the core's own code.",
                    panics::joined(&e, Value::Null),
                );
            }
            Err(_) => {}
        }
    });
}
