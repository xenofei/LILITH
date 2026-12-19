//! Diagnostics (ARCH-117–122, QA-082–085; P4a-R19, P4a-R24; Appendix G "Diagnostics"):
//! infrastructure inside `lil-core`, like `desktop`, with the always-available module
//! `diagnostics`.
//!
//! | Tool | Effect | Arguments | `structured` |
//! |---|---|---|---|
//! | `diagnostics.recent` | read | `{limit?}` (1–200, default 50) | `{errors: [ErrorGroup]}` |
//! | `diagnostics.bundle` | write | `{job_id?}` | [`BundleResult`] |
//! | `diagnostics.health` | read | `{}` | [`Health`] |
//!
//! [`tools`] registers them.
//!
//! - **The store** ([`store`], QA-105, PDF-R6): `diagnostics.db` in the local folder, opened by
//!   the server at start and handed to [`Diagnostics::new`], closed at the end of its shutdown.
//!   When it can't be opened or written it keeps the run's rows in memory, and the first
//!   failure is raised once as `diagnostics.store_unavailable`, a recent error with no tool
//!   (plan DF Task 9 makes it a finding).
//! - **Recent errors** ([`recent`]): the dispatcher tells [`Diagnostics::record_error`] of
//!   every error outcome of a `tools/call` (through `tools`' `ErrorSink`, so `tools` names no
//!   type of this module); each is written to the store's `errors` table, `diagnostics.recent`
//!   groups the last [`RECENT_CAPACITY`] by code, and each is published on the `diagnostics`
//!   topic as `{kind: "error", code, tool?, at}`.
//!   A job's final failure is one too (Checkpoint A ruling): as a [`JobCompletion`] it records
//!   the error with the job's kind as the tool and the job's id; a cancel, a job that never
//!   started and a resolved unknown job are not failures. Every message is kept redacted as a
//!   bundle's entries are (review fix M-6).
//! - **The bundle** ([`bundle`]): one zip in `<local dir>\diagnostics\`, written through the
//!   store's cache writer, never holding a workspace file, every entry redacted
//!   ([`crate::redact`]). Nothing is sent anywhere (ARCH-122): the bundle leaves the machine only
//!   when you hand it on.
//! - **Versions**: the apps whose `core/hello` this core answered, by app, with the
//!   `build_id` each gave (a [`ConnObserver`]).
//! - **Its own health** (QA-117; Appendix M "Diagnostics watches itself"): the events the bus
//!   dropped, by reason, and those of a kind the event registry doesn't declare
//!   ([`Diagnostics::health`]). The test kit reads it at the end of every core test (build
//!   check 5). The rest of Appendix M's health comes with plan DF Task 18.
//!
//! The server builds it with the telemetry and the engines' slot, registers its tools, sets
//! it as the dispatcher's error sink and adds it to the router's observers. No other module
//! names it.

pub mod bundle;
pub mod recent;
pub mod store;
pub mod tools;

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use lil_platform::{Clock, Env};
use lil_protocol::{CallerKind, ErrorBody, Outcome, ToolOutput, codes};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::json;

pub use crate::redact::Redactor;
pub use bundle::{BundleResult, LOG_TAIL_BYTES};
use recent::STORED_MESSAGE_CHARS;
pub use recent::{
    DEFAULT_RECENT, ErrorGroup, MAX_MESSAGE_CHARS, MAX_RECENT, RECENT_CAPACITY, cut_message,
};
use store::{ErrorRow, Row};
pub use store::{STORE_FILE, Store};
pub use tools::register_diagnostics_tools;

use crate::engines::tools::EnginesSlot;
use crate::events::EventBus;
use crate::jobs::{
    JobCompletion, JobCtx, JobDone, JobFuture, is_cancelled, never_started, resolved_unknown,
};
use crate::session::Session;
use crate::telemetry::{Telemetry, format_ts};
use crate::tools::ErrorSink;
use crate::transport::ConnObserver;

/// The module of the diagnostics tools (always available, P4a-R24); `tools` defines it.
pub use crate::tools::DIAGNOSTICS_MODULE;
/// The topic each recorded error is published on.
pub const DIAGNOSTICS_TOPIC: &str = "diagnostics";

/// Diagnostics' own health (QA-117), as `diagnostics.health` returns it: the fields plan DF
/// Task 6 fills. Appendix M's other fields (the store, the heartbeats, the clock jumps) come
/// with Task 18.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Health {
    /// The events the core dropped since it started, by reason: `client_queue_full`,
    /// `payload_too_large` and `store_queue_full`, each listed.
    pub dropped: BTreeMap<String, u64>,
    /// The events the core published of a kind the event registry doesn't declare.
    pub unknown_kinds: u64,
}

/// Where the bundle reads the hardware and the engines; either may be missing (tests).
#[derive(Clone, Default)]
pub struct DiagnosticsSources {
    pub telemetry: Option<Arc<Telemetry>>,
    pub engines: Option<EnginesSlot>,
}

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
    /// Diagnostics over `store` (module docs); a store that is already in memory raises
    /// `diagnostics.store_unavailable` at once, one that goes to memory later when it does.
    pub fn new(
        env: Env,
        clock: Arc<dyn Clock>,
        events: Arc<EventBus>,
        sources: DiagnosticsSources,
        store: Store,
    ) -> Arc<Diagnostics> {
        let diagnostics = Arc::new(Diagnostics {
            env,
            clock,
            events,
            sources,
            store: Arc::new(store),
            apps: Mutex::new(BTreeMap::new()),
            handed: Arc::new(Mutex::new(HashSet::new())),
        });
        let weak = Arc::downgrade(&diagnostics);
        diagnostics
            .store
            .set_unavailable_hook(Box::new(move |why: &str| {
                if let Some(d) = weak.upgrade() {
                    let at_ms = store::ms(d.clock.utc_now());
                    d.record_error(codes::DIAGNOSTICS_STORE_UNAVAILABLE.code, None, why, at_ms);
                }
            }));
        diagnostics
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
    /// carries it). The message is kept redacted as a bundle's entries are, whichever path it
    /// came by (review fix M-6), so every row of `diagnostics.recent` reads the same way.
    fn record(
        &self,
        code: &str,
        tool: Option<&str>,
        job_id: Option<&str>,
        message: &str,
        at_ms: i64,
    ) {
        // The redaction reads suite.toml and asks Windows for one short name, for every error
        // kept (a tool call's or a job's), as the caps read suite.toml at each use: brief, and
        // only on an error path.
        let suite_toml = self.env.read_suite_toml().ok();
        let (message, _) =
            crate::redact::redactor_for(&self.env, suite_toml.as_deref()).text(message);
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

    /// The apps that said hello, by app, with their `build_id`.
    pub(crate) fn apps(&self) -> BTreeMap<String, String> {
        lock(&self.apps).clone()
    }

    /// Diagnostics' own health now (module docs).
    pub fn health(&self) -> Health {
        let dropped = self.events.dropped().by_reason();
        Health {
            dropped: dropped
                .into_iter()
                .map(|(reason, n)| (reason.to_string(), n))
                .collect(),
            unknown_kinds: self.events.unknown_count(),
        }
    }
}

impl JobCompletion for Diagnostics {
    fn completed<'a>(
        &'a self,
        job: &'a JobCtx,
        outcome: &'a Outcome<ToolOutput>,
        _done: Option<&'a JobDone>,
    ) -> JobFuture<'a, ()> {
        Box::pin(async move {
            let Outcome::Error { error } = outcome else {
                return;
            };
            // Not failures: a cancel, a job that never started, an unknown one you resolved.
            if is_cancelled(outcome) || never_started(outcome) || resolved_unknown(outcome) {
                return;
            }
            self.record_job_error(job, error);
        })
    }
}

impl ErrorSink for Diagnostics {
    fn record_error(&self, code: &str, tool: Option<&str>, message: &str, at_ms: i64) {
        Diagnostics::record_error(self, code, tool, message, at_ms);
    }
}

impl ConnObserver for Diagnostics {
    fn said_hello(&self, _conn_id: u64, session: &Session, build_id: &str) {
        if let CallerKind::Ui(app) = &session.caller {
            lock(&self.apps).insert(app.clone(), build_id.to_string());
        }
    }

    fn closed(&self, _conn_id: u64) {}
}

/// [`Diagnostics::recent`] with each `last_message` as kept, for the bundle to redact before
/// it cuts. It waits for the store's writer to commit every error queued before it, so it reads
/// them all (a just-recorded error too); it blocks, so the tool and the bundle run it with
/// `spawn_blocking`.
pub(crate) fn recent_uncut(store: &Store, limit: u32) -> Vec<ErrorGroup> {
    store.flush();
    recent::groups(&store.recent_errors(RECENT_CAPACITY), limit)
}
