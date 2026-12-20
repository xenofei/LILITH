//! `telemetry_memory_only` (QA-109, CORE-059): `telemetry.db` couldn't be opened, so the
//! readings and the energy history are kept only until the core exits; a fault at
//! `process:lil-core`, keyed by the database. On disk, it is healthy.

use serde_json::Value;

use super::{Component, DetectorFuture, Diagnostics, Observed, Seen};
use crate::events::CORE_PROCESS;

/// The database's file name: the operation's key.
const DATABASE: &str = "telemetry.db";

pub(super) fn run(d: &Diagnostics) -> DetectorFuture<'_> {
    Box::pin(async move {
        let Some(telemetry) = &d.sources.telemetry else {
            return Vec::new();
        };
        let observed = match telemetry.memory_only() {
            Some(why) => Observed::Fault {
                message: format!(
                    "telemetry.db can't be opened, so the readings and the energy history are \
                     kept only until the core exits: {why}"
                ),
                data: Value::Null,
            },
            None => Observed::Healthy,
        };
        vec![Seen {
            component: Component::Process,
            subject: CORE_PROCESS.to_string(),
            key: DATABASE.to_string(),
            observed,
        }]
    })
}
