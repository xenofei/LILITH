//! The production [`Router`] (ARCH-029, ARCH-031, QA-010): per connection a small state
//! machine around `core/hello`. Infrastructure, not a CORE-014 module.
//!
//! - [`ConnState::AwaitingHello`]: only `core/hello` and `core/prove` are served; anything else
//!   is -32001. A hello that fails with an error result (an unknown workspace, a token with the
//!   wrong caller kind) leaves the connection here, so the client may try again until the hello
//!   timeout. `core/prove` (Appendix G "Connections") sets the event a client names, whatever
//!   its version, and leaves the connection here too, with its hello timeout running. After a
//!   good hello or a `protocol.incompatible` refusal it is -32600.
//! - An invalid engine token is terminal (ARCH-050: the connection "is refused", never
//!   downgraded): the `caller.engine_token_invalid` reply is queued, then the connection is
//!   closed. The writer still sends that reply (its flush grace); nothing read after that
//!   hello is served.
//! - [`ConnState::Refused`]: the hello named another major version and got the frozen
//!   `protocol.incompatible` refusal. `core/drain` drains the core only when the client's
//!   major is greater than the core's (a newer client may replace an older core, ARCH-023);
//!   otherwise it gets the same frozen refusal and the core keeps running (an older client
//!   never stops a newer core, ARCH-014). A second hello and `core/prove` are -32600; everything
//!   else is -32001.
//! - [`ConnState::Ready`]: the session exists. A second hello is -32600. `core/drain` replies
//!   `{"status":"ok","draining":true}` and begins a requested drain, at once for a verified
//!   `ui:*` caller or a core with no work; when the core has work, any
//!   other caller gets a `pending_confirmation` and the core drains once you approve it, or
//!   `confirm.unavailable` when no one can be asked (ARCH-023, APP-051). `tools/list` and
//!   `tools/call` go to the [`Dispatcher`] (the `tools` module; a draining core answers new
//!   calls with `core.draining`); `lil/subscribe` and `lil/unsubscribe` go to the [`EventBus`];
//!   `app/*` is refused with `caller.not_allowed` for anyone but a verified `ui:*` caller
//!   (ARCH-031, APP-040), except `app/confirmations.list` and `app/confirmation.get`, which
//!   `cli` may call too; protocol 1.1's `app/confirmations.list` (a page bounded in bytes,
//!   its long `arguments` cut, with an offset `next_cursor`; ARCH-025), `app/confirmation.get`
//!   (one confirmation with its whole arguments, its `files` and `facts.versions` paged within
//!   the line cap, [`confirmation_get_page`]) and `app/confirmation.answer` go to the
//!   [`Confirm`]
//!   (they need `confirmations.v1` or `caps.v1` in the shared capabilities, else
//!   `caller.not_allowed`), `app/caps.set` goes to the [`Caps`] (it needs `caps.v1`, else
//!   `caller.not_allowed`; CORE-008), protocol 1.2's `app/queue.pause` and `app/queue.resume`
//!   go to the jobs (they need `queue.v1`, else `caller.not_allowed`; CORE-160),
//!   `app/desktop.set` goes to the [`DesktopSettingsStore`] (it needs `desktop.v1`, else
//!   `caller.not_allowed`; a category `desktop.get` doesn't list is -32602; APP-146), as does
//!   `app/confirmation.answer`'s `toast_token` (a deny from a toast, P4a-R9),
//!   `app/set_context` goes to the dispatcher, which keeps the sessions' projects (it needs
//!   `context.v1`, else `caller.not_allowed`; ARCH-088), protocol 1.4's `app/thumbs.request`,
//!   `app/asset.trust` and `app/asset.ai_edit` need `assets.v1` (else `caller.not_allowed`);
//!   `app/thumbs.request` goes to the [`Thumbnails`] (a request that isn't one, or a path that
//!   isn't workspace-relative, is `params.invalid`; APP-038), `app/asset.ai_edit` (P4b-R17)
//!   and `app/asset.trust` (ARCH-060, P4b-R28) go to the dispatcher, protocol 1.5's
//!   `app/diagnostics.report` needs `diagnostics.v1` (else `caller.not_allowed`) and goes,
//!   at most once per place per second ([`AppReports`]), through the core's reporting route to
//!   Diagnostics (a code an app may not raise, or a place that isn't one, is `params.invalid`;
//!   Appendix M "App reports", PDF-R15), and so do an app's passes, and any other `app/*`
//!   method is -32601 for an app. `tools/list`
//!   carries the per-connection `requiresUserInteraction` marker ([`Confirm::annotate`]).
//!   `app/*` methods are admitted as `tools/call` is (APP-041): a draining core answers them
//!   `core.draining`, each counts as a call in flight until it is answered, and each error
//!   outcome goes to the dispatcher's error sink (the recent errors) with the method as its
//!   tool. A verified `ui:*` session that can answer confirmations counts in the
//!   [`crate::confirm::UiPresence`] while its connection is open.
//!   Protocol 1.5's `backup/password` (Appendix L "The password") is not a tool and not an
//!   `app/*` method: it goes to the backup module's guard ([`Operations::answer`]) for a `cli`
//!   session that shares `backups.v1`, and every other session gets `caller.not_allowed` with
//!   [`NOT_ALLOWED`]. It is outside the dispatcher, so outside the call journal, idempotency
//!   and the recent errors; a refusal is logged with the destination id and the client's
//!   process id, and the answer, which holds the password, never is.
//!   `backup/reconnectable` and `backup/reconnect` (Appendix L "`lil backup`") are not tools
//!   either: they go to the backup services for a `cli` session whose hello said
//!   `non_interactive: false` and that shares `backups.v1` (else `caller.not_allowed`), each
//!   with an in-flight permit, outside the call journal and idempotency; the password is never
//!   logged. `backup/sheet_shown` (Appendix L "The recovery sheet") goes to the backup services
//!   for a `ui:*` session that shares `backups.v1` (else `caller.not_allowed`: only the app
//!   adds a drive), with an in-flight permit, outside the call journal and idempotency: they
//!   answer it only for the session that got the add's answer. `backup/add_state` goes to them
//!   the same way, for any `ui:*` or `cli` session that shares `backups.v1`, and changes
//!   nothing.
//!   Protocol 1.6's `core/ping` answers `{"status":"ok"}` for every caller kind (Appendix M
//!   "`core/ping`", PDF-R16): the app's cheap read of "Not answering" (APP-034).
//!   `core/drain`, `core/ping` and `lil/*` run on the connection's reader
//!   ([`Router::runs_inline`]): they are cheap and take no in-flight permit, so they are not
//!   refused or delayed for want of one. Reading stays in order, though: one read after a request that waits for a permit
//!   (the connection has [`crate::MAX_IN_FLIGHT_PER_CONN`] requests running) waits with it. A
//!   request handler that panics in its own task is answered with `core.bug`
//!   ([`Router::panicked`]).
//!
//! **An app's cap prompts** (APP-029; Appendix G "Connections"). A `ui:*` session's pending
//! cap confirmations, and the `asset.trash` confirmations its own calls made (CORE-157; Task 10
//! review M5), end with its app's process, not with one of its connections, so a
//! reconnect keeps them: the process is opened at the hello, and when the connection closes
//! the confirmations are cancelled once the process exits. They are cancelled at once instead
//! when there is no process to wait for (it could not be opened), and on a switch: the same
//! process (client pid and caller kind) has a session in another workspace and none in this
//! one when the connection closes, or says hello in another workspace afterwards. Either way,
//! once no app that can answer is connected, the toasts held back while it was in front go out.
//! A process is assumed to keep one session at a time: a second live one of the same pid and
//! caller in another workspace counts as a switch, but one with no workspace doesn't, since a
//! toast's Deny from the app connects so. So a real move to no workspace leaves the prompts
//! answerable until they expire, the process exits, or it opens another workspace; the app's call
//! that asked has already ended on such a move, so answering runs nothing, though a raise still
//! changes the cap. The waits live in one core instance: after
//! a core restart, prompts reloaded from `state.db` end at their expiry (Appendix G).
//!
//! **Lifecycle** (ARCH-020, ruling P23). [`Router::opened`] and [`Router::closed`] feed the
//! [`Lifecycle`]'s connection count. A refused connection stops counting when it is refused
//! (an incompatible client cannot keep an otherwise idle core alive) and is closed once the
//! core drains; `AwaitingHello` and `Ready` connections count until they close. A `Ready`
//! connection's session forgets its active project when it closes (ARCH-088).
//!
//! **Events** (ARCH-032). A connection is attached to the event bus (its forwarder started on
//! the connection's outbound channel) when its session is established, and dropped from it in
//! [`Router::closed`]. `closed` drops the client under the connection-map lock; a
//! `lil/subscribe` awaits the bus (its snapshots read the workspace) with no lock held, then
//! checks the map under the lock and drops the client again if its connection closed
//! meanwhile, so it cannot leave a forgotten client in the bus. A topic that is not a valid name, or a
//! `since_seq` cursor for a topic not in `topics`, is -32602; the results are
//! `Outcome<SubscribeResult>` and `Outcome<UnsubscribeResult>`.
//!
//! **Delivery.** A `tools/call` of a tool with a `finished` hook (`backup.destination_add`) is
//! written here, not by the transport: the router waits until the connection's writer has
//! written the answer ([`ConnCtx::deliver_response`]) and tells the call's
//! [`Delivery`](crate::tools::Delivery) whether it did. A connection that closed before the
//! answer, a writer that stopped, a write that failed, an answer over the line cap, and an
//! answer that hasn't reached the pipe within `CoreConfig::deliver_within` (30 s; the wait
//! counts from the answer, so lines queued before it, events included, use it up) all count
//! as not delivered; past that deadline the connection closes and the answer is never
//! written. The deadline is on the answer reaching the pipe, not on the client reading it: a
//! client that never reads is caught only once the pipe's buffer is full, and an answer the
//! pipe takes counts as delivered. Bytes in the pipe may still go unread if the client dies
//! before it reads them; the core can't tell. Other calls are answered as before.
//!
//! Hello handling follows a fixed order. `protocol` is read first and alone
//! ([`peek_protocol`]), so a client of any version gets the frozen refusal before any other
//! field is checked; only then are the params parsed strictly (-32602 on an unknown field).
//! Next, a draining core answers the hello `core.draining` and starts no session (the
//! connection stays `AwaitingHello`). Then the caller is
//! verified and the workspace resolved, on a blocking thread (they inspect processes and read
//! `suite.toml`); the reader awaits that, so a request pipelined right behind the hello still
//! sees its session (I4). Then the session is minted.
//!
//! [`Router::opened`] starts the hello timeout: a connection that has neither a session nor a
//! refusal when it runs out is closed.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, TryLockError, Weak};
use std::time::Duration;

use lil_platform::pipe::set_proof_event;
use lil_platform::process::{ProcessHandle, ProcessInfo, ProcessInspector};
use lil_platform::{Clock, Env, IdSource};
use lil_protocol::app;
use lil_protocol::{
    BUILD_ID, CAPABILITIES, CallerKind, CodeSpec, CoreInfo, Cover, DrainParams, DrainResult,
    ErrorBody, HelloParams, HelloResult, Id, NO_WORKSPACE, Negotiation, Outcome, PROTOCOL,
    PingParams, PingResult, ProtocolVersion, ProveParams, ProveResult, Request, Response, RpcError,
    SubscribeParams, SubscribeResult, ToolCallParams, ToolOutput, ToolsListParams, ToolsListResult,
    UnsubscribeParams, UnsubscribeResult, WorkspaceInfo, codes, codes_meta, incompatible_refusal,
    is_subscribable_topic, method, negotiate, peek_protocol, rpc_code, schema_hash,
    shared_capabilities,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize as _, Serialize};
use serde_json::{Map, Value};
use tokio_util::sync::CancellationToken;

use crate::backup::secret::{
    NOT_ALLOWED, Operations, RECONNECT_NEEDS_TERMINAL, Refusal, Store, is_destination_id,
};
use crate::config::CoreConfig;
use crate::confirm::{
    ConfState, Confirm, ConfirmRequest, ConfirmationRow, ListState, can_answer,
    has_confirmation_capability,
};
use crate::desktop::{DesktopSettingsStore, unknown_category};
use crate::events::{DiagnosticsSink, EventBus, PlaceComponent, app_op, app_op_subject};
use crate::identity::{EngineSession, EngineTokens, TrustedDirs, resolve_caller};
use crate::jobs::{Lane, PauseReason};
use crate::lifecycle::{DrainReason, Lifecycle};
use crate::meter::Caps;
use crate::session::Session;
use crate::store::WsPath;
use crate::tools::backup_tools::{ADD_STATE_NOT_ALLOWED, Backups, SHEET_NOT_YOURS, SheetAnswer};
use crate::tools::{Dispatcher, ThumbState, Thumbnails, thumbs_request_px};
use crate::transport::{ConnCtx, ConnObserver, Router};
use crate::workspace::{WorkspaceRef, resolve_workspace};

/// The idempotency key of a `core/drain` confirmation: one pending per caller kind. Its
/// `core:` prefix keeps it apart from the keys clients give their own tool calls.
const DRAIN_KEY: &str = "core:drain";

/// Where a connection stands in the handshake.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnState {
    AwaitingHello,
    /// The hello's major version differed from the core's.
    Refused {
        client_major: u16,
    },
    Ready(Arc<Session>),
}

/// One open connection.
struct Conn {
    state: ConnState,
    /// Counted in the lifecycle's connections (until it is refused or closes).
    counted: bool,
    /// Cancelled once the hello succeeded or was refused, or the connection closed: ends the
    /// hello timeout.
    hello_settled: CancellationToken,
    /// Cancelled in [`Router::closed`]: ends the tasks watching this connection.
    ended: CancellationToken,
    /// A `ui:*` session's app process, opened at the hello: its cap prompts end when it
    /// exits (module docs, "An app's cap prompts"). `None` for any other caller, or a process
    /// that could not be opened.
    app: Option<ProcessHandle>,
}

/// How often an app's reports at one place go on to Diagnostics (Appendix M "Values": one per
/// place per second); the rest are counted ([`AppReports`]).
pub const APP_REPORT_EVERY: Duration = Duration::from_secs(1);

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
struct AppReports {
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
struct AppReportLine {
    code: &'static CodeSpec,
    component: PlaceComponent,
    subject: String,
    /// What the route keys it by ([`app_op_subject`]).
    key: String,
    message: String,
    data: Map<String, Value>,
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
    fn new(clock: Arc<dyn Clock>, sink: DiagnosticsSink) -> Arc<AppReports> {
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
    fn report(self: &Arc<Self>, report: AppReportLine) {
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
fn app_code(code: &str) -> Result<&'static CodeSpec, String> {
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
fn app_place<'a>(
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
fn checked_app_op(op: Option<&str>) -> Result<(), String> {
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

/// An app process some of whose `ui:*` sessions lost their connection while it still ran:
/// their pending cap confirmations wait for it to exit, or for a switch (module docs). One task
/// waits per process.
struct LeftApp {
    /// Each such session's id and workspace id.
    sessions: Vec<(String, String)>,
}

/// The core's router.
pub struct RpcRouter {
    env: Env,
    ids: Arc<dyn IdSource>,
    inspector: Arc<dyn ProcessInspector>,
    trusted: TrustedDirs,
    engine_tokens: Arc<dyn EngineTokens>,
    hello_timeout: Duration,
    /// `CoreConfig::deliver_within` (module docs, "Delivery").
    deliver_within: Duration,
    /// `c_<16 hex>`, minted once per core.
    instance_id: String,
    core: CoreInfo,
    conns: Mutex<HashMap<u64, Conn>>,
    /// By client pid: the app processes whose sessions' cap prompts wait for them
    /// ([`LeftApp`]). Locked after `conns` when both are held.
    left: Arc<Mutex<HashMap<u32, LeftApp>>>,
    dispatcher: Dispatcher,
    /// The dispatcher's bus.
    events: Arc<EventBus>,
    /// The dispatcher's lifecycle.
    lifecycle: Arc<Lifecycle>,
    /// The confirmations: the `app/*` methods, the apps that can answer, and the
    /// `tools/list` marker (`mcp_confirmation`).
    confirm: Arc<Confirm>,
    /// The caps `app/caps.set` changes; `None`: the method is -32601.
    caps: Option<Arc<Caps>>,
    /// The desktop settings `app/desktop.set` changes; `None`: the method is -32601.
    desktop: Option<Arc<DesktopSettingsStore>>,
    /// The thumbnail cache `app/thumbs.request` asks; `None`: the method is -32601.
    thumbs: Option<Arc<dyn Thumbnails>>,
    /// The backup operations and the secret store `backup/password` reads; `None`: the method
    /// is -32601.
    backup: Option<(Arc<Operations>, Arc<dyn Store>)>,
    /// The backup services `backup/reconnectable`, `backup/reconnect` and `backup/sheet_shown`
    /// ask; `None`: the methods are -32601.
    backups: Option<Arc<Backups>>,
    /// `app/diagnostics.report`'s limit, one per place per second.
    app_reports: Arc<AppReports>,
    /// The core's clock: when an app's heartbeat came.
    clock: Arc<dyn Clock>,
    /// Told when a session is established and when its connection ends.
    observers: Vec<Arc<dyn ConnObserver>>,
    /// Unit tests only: requests with this method panic (`CoreConfig::panic_on_method`).
    #[cfg(test)]
    panic_on_method: Option<&'static str>,
}

/// Why `backup/password` gave no password: the guard's refusal, with the destination's label
/// when there is no password for it and its record can be read.
struct Unanswered(Refusal, Option<String>);

impl RpcRouter {
    /// A router for the core configured by `cfg`, serving the pipe `pipe`, whose tool calls go
    /// to `dispatcher`, whose subscriptions to the dispatcher's event bus, and whose
    /// confirmation methods to `confirm`.
    pub fn new(
        cfg: &CoreConfig,
        pipe: &str,
        dispatcher: Dispatcher,
        confirm: Arc<Confirm>,
    ) -> RpcRouter {
        let events = dispatcher.events().clone();
        let lifecycle = dispatcher.lifecycle().clone();
        let app_reports = AppReports::new(cfg.clock.clone(), events.diagnostics_sink());
        RpcRouter {
            env: cfg.env.clone(),
            ids: cfg.ids.clone(),
            inspector: cfg.inspector.clone(),
            trusted: cfg.trusted.clone(),
            engine_tokens: cfg.engine_tokens.clone(),
            hello_timeout: cfg.hello_timeout,
            deliver_within: cfg.deliver_within,
            instance_id: cfg.ids.id("c"),
            core: CoreInfo {
                pid: std::process::id(),
                channel: cfg.env.channel().to_string(),
                pipe: pipe.to_string(),
            },
            conns: Mutex::new(HashMap::new()),
            left: Arc::new(Mutex::new(HashMap::new())),
            dispatcher,
            events,
            lifecycle,
            confirm,
            caps: None,
            desktop: None,
            thumbs: None,
            backup: None,
            backups: None,
            app_reports,
            clock: cfg.clock.clone(),
            observers: Vec::new(),
            #[cfg(test)]
            panic_on_method: cfg.panic_on_method,
        }
    }

    /// Serves `app/caps.set` with `caps`.
    #[must_use]
    pub fn with_caps(mut self, caps: Arc<Caps>) -> RpcRouter {
        self.caps = Some(caps);
        self
    }

    /// Serves `app/desktop.set` with `store`.
    #[must_use]
    pub fn with_desktop(mut self, store: Arc<DesktopSettingsStore>) -> RpcRouter {
        self.desktop = Some(store);
        self
    }

    /// Serves `app/thumbs.request` with `thumbs` (APP-038; P4b-R32).
    #[must_use]
    pub fn with_thumbs(mut self, thumbs: Arc<dyn Thumbnails>) -> RpcRouter {
        self.thumbs = Some(thumbs);
        self
    }

    /// Serves `backup/password` from `operations` and `secrets` (Appendix L "The password").
    #[must_use]
    pub fn with_backup(
        mut self,
        operations: Arc<Operations>,
        secrets: Arc<dyn Store>,
    ) -> RpcRouter {
        self.backup = Some((operations, secrets));
        self
    }

    /// Serves `backup/reconnectable`, `backup/reconnect` and `backup/sheet_shown` with
    /// `backups`.
    #[must_use]
    pub fn with_backups(mut self, backups: Arc<Backups>) -> RpcRouter {
        self.backups = Some(backups);
        self
    }

    /// Also tells `observer` about each session and each connection's end.
    #[must_use]
    pub fn with_observer(mut self, observer: Arc<dyn ConnObserver>) -> RpcRouter {
        self.observers.push(observer);
        self
    }

    /// The state of connection `conn_id`; `None` once it has closed.
    pub fn state(&self, conn_id: u64) -> Option<ConnState> {
        self.conns().get(&conn_id).map(|c| c.state.clone())
    }

    /// Cancelled once the connection `conn_id` has ended (its `closed`), however it ends; one
    /// already cancelled when it has ended already.
    fn ended(&self, conn_id: u64) -> CancellationToken {
        self.conns()
            .get(&conn_id)
            .map(|c| c.ended.clone())
            .unwrap_or_else(|| {
                let ended = CancellationToken::new();
                ended.cancel();
                ended
            })
    }

    fn conns(&self) -> MutexGuard<'_, HashMap<u64, Conn>> {
        // The map stays consistent even if a holder panicked: every update is one statement.
        self.conns.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Moves `conn_id` out of `AwaitingHello` into `Ready` with its session (and `app`, its app
    /// process) and stops its hello timeout. An app that can answer confirmations makes them
    /// answerable (APP-051) from now until [`Router::closed`], and the observers are told of the
    /// session: all under the map lock, so a connection that closes meanwhile is never counted.
    /// An app's session in another workspace than one it left ends that one's cap prompts (a
    /// switch; module docs). A session with no workspace isn't a switch.
    fn settle_ready(
        &self,
        conn_id: u64,
        session: Arc<Session>,
        build_id: &str,
        app: Option<ProcessHandle>,
    ) {
        let mut conns = self.conns();
        if let Some(conn) = conns.get_mut(&conn_id) {
            if can_answer(&session) {
                self.confirm.presence().opened();
            }
            // Under the map lock too: a connection that closed meanwhile is never registered
            // as running or holding.
            for observer in &self.observers {
                observer.ready(conn_id, &session);
                observer.said_hello(conn_id, &session, build_id);
            }
            if matches!(session.caller, CallerKind::Ui(_))
                && session.workspace_id() != lil_protocol::NO_WORKSPACE
            {
                let switched: Vec<(String, String)> =
                    match lock(&self.left).get_mut(&session.client_pid) {
                        Some(left) => {
                            let (gone, kept) = std::mem::take(&mut left.sessions)
                                .into_iter()
                                .partition(|(_, ws)| ws != session.workspace_id());
                            left.sessions = kept;
                            gone
                        }
                        None => Vec::new(),
                    };
                for (id, _) in switched {
                    self.cancel_app_prompts(id);
                }
            }
            // An app counts for the diagnostics checks' quiet signal (QA-108).
            if matches!(session.caller, CallerKind::Ui(_)) {
                self.lifecycle.app_opened();
            }
            conn.state = ConnState::Ready(session);
            conn.app = app;
            conn.hello_settled.cancel();
        }
    }

    /// A `ui:*` session's connection closed; `conns` are the connections still open and `app`
    /// its app process. Its cap prompts are cancelled at once when that process has a session
    /// in another workspace and none in this one (a switch), or when there is no process to
    /// wait for; otherwise when the process exits (module docs). Either way, the toasts held
    /// back while an app was in front go out if no app that can answer is left.
    fn app_connection_closed(
        &self,
        conns: &HashMap<u64, Conn>,
        session: &Session,
        app: Option<ProcessHandle>,
    ) {
        let (mut here, mut elsewhere) = (false, false);
        for conn in conns.values() {
            if let ConnState::Ready(other) = &conn.state
                && other.client_pid == session.client_pid
                && other.caller == session.caller
            {
                if other.workspace_id() == session.workspace_id() {
                    here = true;
                } else if other.workspace_id() != lil_protocol::NO_WORKSPACE {
                    elsewhere = true;
                }
            }
        }
        let app = match app {
            Some(app) if here || !elsewhere => app,
            _ => return self.cancel_app_prompts(session.id.clone()),
        };
        self.confirm.after_app_closed();
        let (pid, entry) = (
            session.client_pid,
            (session.id.clone(), session.workspace_id().to_string()),
        );
        let mut left = lock(&self.left);
        if let Some(waiting) = left.get_mut(&pid) {
            // A task waits for this process already.
            waiting.sessions.push(entry);
            return;
        }
        left.insert(
            pid,
            LeftApp {
                sessions: vec![entry],
            },
        );
        let (confirm, left) = (self.confirm.clone(), self.left.clone());
        tokio::spawn(async move {
            // Not a finding: its prompts are cancelled at once, as when it exits.
            if let Err(e) = app.wait().await {
                tracing::info!(pid, error = %e, "cannot wait for an app to exit; its cap prompts are cancelled now");
            }
            let sessions = lock(&left).remove(&pid).map(|l| l.sessions);
            for (id, _) in sessions.unwrap_or_default() {
                confirm.cancel_for_session(&id).await;
            }
            confirm.after_app_closed();
        });
    }

    /// Cancels the pending cap confirmations of the `ui:*` session `session_id` now
    /// (Appendix G "Connections"); then, with no app left that can answer, the toasts held back
    /// while it was in front go out (the notifier's reconcile).
    fn cancel_app_prompts(&self, session_id: String) {
        let confirm = self.confirm.clone();
        tokio::spawn(async move {
            confirm.cancel_for_session(&session_id).await;
            confirm.after_app_closed();
        });
    }

    /// Settles `conn` as refused: it stops counting towards idle and is closed once the core
    /// drains (ruling P23).
    fn refuse(&self, conn: &ConnCtx, client_major: u16) {
        let (uncount, ended) = match self.conns().get_mut(&conn.conn_id) {
            Some(c) => {
                c.state = ConnState::Refused { client_major };
                c.hello_settled.cancel();
                (std::mem::replace(&mut c.counted, false), c.ended.clone())
            }
            // Closed meanwhile: nothing to count or watch.
            None => return,
        };
        if uncount {
            self.lifecycle.connection_closed();
        }
        if self.lifecycle.is_draining() {
            // Closing now could beat the refusal to the client; the pipe's close ends it.
            return;
        }
        // Ends with the connection however it ends (an older client polling the core must
        // not leave a task behind per connection).
        let (draining, close) = (self.lifecycle.drain_token(), conn.close.clone());
        tokio::spawn(async move {
            tokio::select! {
                () = draining.cancelled() => close.cancel(),
                () = close.cancelled() => {}
                () = ended.cancelled() => {}
            }
        });
    }

    async fn route(&self, conn: &ConnCtx, req: Request) -> Option<Response> {
        #[cfg(test)]
        if self.panic_on_method == Some(req.method.as_str()) {
            panic!("the test hook panics on {}", req.method);
        }
        let id = req.id?;
        let state = self.state(conn.conn_id).unwrap_or(ConnState::AwaitingHello);
        let response = match (state, req.method.as_str()) {
            (ConnState::AwaitingHello, method::HELLO) => {
                return self.hello(conn, id, req.params).await;
            }
            (ConnState::AwaitingHello, method::PROVE) => prove(id, req.params),
            (ConnState::AwaitingHello, _) => fault(
                id,
                rpc_code::HANDSHAKE_REQUIRED,
                "call core/hello first on this connection",
            ),
            (_, method::PROVE) => fault(
                id,
                rpc_code::INVALID_REQUEST,
                "core/prove comes before core/hello on a connection",
            ),
            (_, method::HELLO) => fault(
                id,
                rpc_code::INVALID_REQUEST,
                "core/hello was already called on this connection",
            ),
            // The drain direction (ARCH-023, ARCH-014).
            (ConnState::Refused { client_major }, method::DRAIN) => {
                if client_major > PROTOCOL.major {
                    return self.drain(conn, id, req.params, None).await;
                }
                let trace_id = self.ids.id("t");
                tracing::info!(
                    conn_id = conn.conn_id,
                    client_major,
                    trace_id,
                    "core/drain refused: an older client does not stop a newer core"
                );
                let refusal = incompatible_refusal(PROTOCOL, &trace_id);
                outcome::<DrainResult>(id, Outcome::Error { error: refusal })
            }
            (ConnState::Refused { .. }, _) => fault(
                id,
                rpc_code::HANDSHAKE_REQUIRED,
                "this connection's core/hello was refused (protocol.incompatible)",
            ),
            (ConnState::Ready(session), method::TOOLS_LIST) => {
                match parse_params::<ToolsListParams>(req.params) {
                    Ok(ToolsListParams {}) => {
                        let reg = self.dispatcher.registry();
                        let listed = reg.list_for(&session.caller);
                        let tools = self.confirm.annotate(&session.caller, listed, reg);
                        outcome(id, Outcome::Ok(ToolsListResult { tools }))
                    }
                    Err(error) => Response::Error {
                        id: Some(id),
                        error,
                    },
                }
            }
            (ConnState::Ready(session), method::TOOLS_CALL) => {
                match parse_params::<ToolCallParams>(req.params) {
                    // A tool whose `finished` hook settles each call learns whether the answer
                    // was written to this connection (module docs, "Delivery").
                    Ok(params)
                        if self
                            .dispatcher
                            .registry()
                            .meta(&params.name)
                            .finished
                            .is_some() =>
                    {
                        let (tell, delivery) =
                            crate::tools::Delivery::told(self.ended(conn.conn_id));
                        let answered = self
                            .dispatcher
                            .call_answered(session, params, delivery)
                            .await;
                        let response = outcome(id, answered);
                        let delivered = tokio::time::timeout(
                            self.deliver_within,
                            conn.deliver_response(&response),
                        )
                        .await;
                        if delivered.is_err() {
                            tracing::warn!(
                                conn_id = conn.conn_id,
                                "an answer didn't reach the pipe in time; the connection closes"
                            );
                            conn.close.cancel();
                        }
                        let _ = tell.send(delivered.unwrap_or(false));
                        return None;
                    }
                    Ok(params) => outcome(id, self.dispatcher.call(session, params).await),
                    Err(error) => Response::Error {
                        id: Some(id),
                        error,
                    },
                }
            }
            (ConnState::Ready(session), method::DRAIN) => {
                return self.drain(conn, id, req.params, Some(&session)).await;
            }
            (ConnState::Ready(_), method::PING) => ping(id, req.params),
            (ConnState::Ready(_), method::SUBSCRIBE) => self.subscribe(conn, id, req.params).await,
            (ConnState::Ready(_), method::UNSUBSCRIBE) => self.unsubscribe(conn, id, req.params),
            (ConnState::Ready(session), m) if m.starts_with(method::APP_PREFIX) => {
                self.admitted_app(conn, id, &session, m, req.params).await
            }
            (ConnState::Ready(session), lil_protocol::backup::PASSWORD) => {
                self.backup_password(conn, id, &session, req.params).await
            }
            (
                ConnState::Ready(session),
                m @ (lil_protocol::backup::RECONNECTABLE | lil_protocol::backup::RECONNECT),
            ) => {
                self.backup_reconnect(conn, id, &session, m, req.params)
                    .await
            }
            (ConnState::Ready(session), lil_protocol::backup::SHEET_SHOWN) => {
                return self
                    .backup_sheet_shown(conn, id, &session, req.params)
                    .await;
            }
            (ConnState::Ready(session), lil_protocol::backup::ADD_STATE) => {
                self.backup_add_state(conn, id, &session, req.params).await
            }
            (ConnState::Ready(_), _) => not_found(id),
        };
        Some(response)
    }

    /// An `app/*` method, admitted as `tools/call` is (APP-041; Appendix G "Connections"): a
    /// draining core answers it `core.draining`, it counts as a call in flight until it is
    /// answered, and its error outcome goes to the dispatcher's error sink with the method as
    /// its tool.
    async fn admitted_app(
        &self,
        conn: &ConnCtx,
        id: Id,
        session: &Session,
        m: &str,
        params: Option<Value>,
    ) -> Response {
        let Some(_in_flight) = self.lifecycle.try_call_started() else {
            let trace_id = self.ids.id("t");
            tracing::info!(conn_id = conn.conn_id, method = m, caller = %session.caller, trace_id, "app/* refused: the core is draining");
            let error = ErrorBody::new(
                &codes::CORE_DRAINING,
                "The core is shutting down, so this was not done. Call it again once a core runs.",
                trace_id,
            );
            self.dispatcher.record_error(m, &error);
            return outcome::<ToolOutput>(id, Outcome::Error { error });
        };
        let response = self.app(conn, id, session, m, params).await;
        if let Response::Result { result, .. } = &response
            && result.get("status").and_then(Value::as_str) == Some("error")
            && let Some(error) = result
                .get("error")
                .and_then(|e| ErrorBody::deserialize(e).ok())
        {
            self.dispatcher.record_error(m, &error);
        }
        response
    }

    /// An `app/*` method (module docs). A verified `ui:*` caller may call each; `cli` only
    /// `app/confirmations.list` and `app/confirmation.get`; anyone else gets `caller.not_allowed`. Each needs
    /// `confirmations.v1` or `caps.v1` in the session's shared capabilities (`app/caps.set`:
    /// `caps.v1`), else `caller.not_allowed`. One this core does not define is -32601 for an
    /// app.
    async fn app(
        &self,
        conn: &ConnCtx,
        id: Id,
        session: &Session,
        m: &str,
        params: Option<Value>,
    ) -> Response {
        let refuse = |message: String| {
            let trace_id = self.ids.id("t");
            tracing::info!(
                conn_id = conn.conn_id,
                method = m,
                caller = %session.caller,
                trace_id,
                "app/* refused: {message}"
            );
            let error = ErrorBody::new(&codes::CALLER_NOT_ALLOWED, message, trace_id);
            outcome::<ToolOutput>(id.clone(), Outcome::Error { error })
        };
        let is_app = matches!(session.caller, CallerKind::Ui(_));
        let may_call = is_app
            || (matches!(m, app::CONFIRMATIONS_LIST | app::CONFIRMATION_GET)
                && session.caller == CallerKind::Cli);
        if !may_call {
            return refuse(format!("{m} is for LILITH apps only."));
        }
        if m == app::DIAGNOSTICS_REPORT {
            if !session
                .capabilities
                .iter()
                .any(|c| c == app::DIAGNOSTICS_CAPABILITY)
            {
                return refuse(format!(
                    "{m} needs the diagnostics.v1 capability, and this session's core/hello did not offer it."
                ));
            }
            let p: app::DiagnosticsReportParams = match parse_params(params) {
                Ok(p) => p,
                Err(error) => {
                    return Response::Error {
                        id: Some(id),
                        error,
                    };
                }
            };
            let reported = self.app_report(session, p);
            return outcome(id, into_outcome(reported));
        }
        if m == app::CAPS_SET {
            let Some(caps) = &self.caps else {
                return not_found(id);
            };
            if !session
                .capabilities
                .iter()
                .any(|c| c == app::CAPS_CAPABILITY)
            {
                return refuse(format!(
                    "{m} needs the caps.v1 capability, and this session's core/hello did not offer it."
                ));
            }
            let p: app::CapsSetParams = match parse_params(params) {
                Ok(p) => p,
                Err(error) => {
                    return Response::Error {
                        id: Some(id),
                        error,
                    };
                }
            };
            return outcome(id, into_outcome(caps.set(session, p).await));
        }
        if matches!(m, app::QUEUE_PAUSE | app::QUEUE_RESUME) {
            return self.queue(id.clone(), session, m, params, refuse).await;
        }
        if m == app::SET_CONTEXT {
            if !session
                .capabilities
                .iter()
                .any(|c| c == app::CONTEXT_CAPABILITY)
            {
                return refuse(format!(
                    "{m} needs the context.v1 capability, and this session's core/hello did not offer it."
                ));
            }
            let p: app::SetContextParams = match parse_params(params) {
                Ok(p) => p,
                Err(error) => {
                    return Response::Error {
                        id: Some(id),
                        error,
                    };
                }
            };
            let trace_id = self.ids.id("t");
            let set = self
                .dispatcher
                .set_context(session, p.project.as_ref().map(Option::as_deref), &trace_id)
                .await;
            return outcome(id, into_outcome(set));
        }
        if m == app::DESKTOP_SET {
            let Some(store) = &self.desktop else {
                return not_found(id);
            };
            if !session
                .capabilities
                .iter()
                .any(|c| c == app::DESKTOP_CAPABILITY)
            {
                return refuse(format!(
                    "{m} needs the desktop.v1 capability, and this session's core/hello did not offer it."
                ));
            }
            let p: app::DesktopSetParams = match parse_params(params) {
                Ok(p) => p,
                Err(error) => {
                    return Response::Error {
                        id: Some(id),
                        error,
                    };
                }
            };
            if let Some(category) = unknown_category(&p) {
                return fault(
                    id,
                    rpc_code::INVALID_PARAMS,
                    &format!("invalid params: {category:?} is not a notification category"),
                );
            }
            return outcome(id, into_outcome(store.set(p).await));
        }
        // Protocol 1.4's three (APP-039; Appendix D): each needs `assets.v1`;
        // `app/thumbs.request` goes to the thumbnail cache, the other two to the dispatcher.
        if matches!(
            m,
            app::THUMBS_REQUEST | app::ASSET_TRUST | app::ASSET_AI_EDIT
        ) {
            if !session
                .capabilities
                .iter()
                .any(|c| c == app::ASSETS_CAPABILITY)
            {
                return refuse(format!(
                    "{m} needs the assets.v1 capability, and this session's core/hello did not offer it."
                ));
            }
            if m == app::THUMBS_REQUEST
                && let Some(thumbs) = &self.thumbs
            {
                let p: app::ThumbsRequestParams = match parse_params(params) {
                    Ok(p) => p,
                    Err(error) => {
                        return Response::Error {
                            id: Some(id),
                            error,
                        };
                    }
                };
                let trace_id = self.ids.id("t");
                let answered = thumbs_request(thumbs.as_ref(), &p, &trace_id).await;
                return outcome(id, into_outcome(answered));
            }
            if m == app::ASSET_AI_EDIT {
                // Task 15 (P4b-R17): the dispatcher relabels the entry in the session's
                // workspace.
                let p: app::AiEditParams = match parse_params(params) {
                    Ok(p) => p,
                    Err(error) => {
                        return Response::Error {
                            id: Some(id),
                            error,
                        };
                    }
                };
                let trace_id = self.ids.id("t");
                let relabelled = self.dispatcher.ai_edit(session, p, &trace_id).await;
                return outcome(id, into_outcome(relabelled));
            }
            if m == app::ASSET_TRUST {
                // Task 16 (ARCH-060, P4b-R28): your own Mark as trusted, in the session's
                // workspace.
                let p: app::AssetTrustParams = match parse_params(params) {
                    Ok(p) => p,
                    Err(error) => {
                        return Response::Error {
                            id: Some(id),
                            error,
                        };
                    }
                };
                let trace_id = self.ids.id("t");
                let marked = self.dispatcher.asset_trust(session, p, &trace_id).await;
                return outcome(id, into_outcome(marked));
            }
            return not_found(id);
        }
        if !matches!(
            m,
            app::CONFIRMATIONS_LIST | app::CONFIRMATION_GET | app::CONFIRMATION_ANSWER
        ) {
            return not_found(id);
        }
        if !has_confirmation_capability(session) {
            return refuse(format!(
                "{m} needs the confirmations.v1 or caps.v1 capability, and this session's \
                 core/hello did not offer either."
            ));
        }
        let invalid = |error: RpcError| Response::Error {
            id: Some(id.clone()),
            error,
        };
        if m == app::CONFIRMATIONS_LIST {
            let p: app::ConfirmationsListParams = match parse_params(params) {
                Ok(p) => p,
                Err(error) => return invalid(error),
            };
            let limit = match p.limit() {
                Ok(limit) => limit,
                Err(why) => {
                    return invalid(RpcError::new(
                        rpc_code::INVALID_PARAMS,
                        format!("invalid params: {why}"),
                    ));
                }
            };
            // The cursor is the number of rows the earlier pages listed.
            let skip = match p.cursor.as_deref().map(str::parse::<u32>) {
                None => 0,
                Some(Ok(n)) => n,
                Some(Err(_)) => {
                    return invalid(RpcError::new(
                        rpc_code::INVALID_PARAMS,
                        "invalid params: cursor is a next_cursor app/confirmations.list gave",
                    ));
                }
            };
            let which = match p.state {
                app::ListWhich::Pending => ListState::Pending,
                app::ListWhich::History => ListState::History,
            };
            // One row past the page says whether rows are left after it.
            let listed = self
                .confirm
                .list(which, skip.saturating_add(limit).saturating_add(1))
                .await
                .map(|rows| confirmations_page(&rows, skip, limit));
            return outcome(id, into_outcome(listed));
        }
        if m == app::CONFIRMATION_GET {
            let p: app::ConfirmationGetParams = match parse_params(params) {
                Ok(p) => p,
                Err(error) => return invalid(error),
            };
            return match self.confirm.get(&p.confirmation_id).await {
                Ok(row) => match confirmation_get_page(&id, row.view(), p.cursor.as_deref(), || {
                    self.ids.id("t")
                }) {
                    Ok(page) | Err(page) => page,
                },
                Err(error) => outcome(id, Outcome::<app::ConfirmationGetResult>::Error { error }),
            };
        }
        let p: app::ConfirmationAnswerParams = match parse_params(params) {
            Ok(p) => p,
            Err(error) => return invalid(error),
        };
        if p.toast_token.is_some()
            && !session
                .capabilities
                .iter()
                .any(|c| c == app::DESKTOP_CAPABILITY)
        {
            return refuse(format!(
                "{m}'s toast_token needs the desktop.v1 capability, and this session's core/hello did not offer it."
            ));
        }
        let answered =
            self.confirm
                .answer(session, p)
                .await
                .map(|row| app::ConfirmationAnswerResult {
                    confirmation: row.view(),
                });
        outcome(id, into_outcome(answered))
    }

    /// `app/diagnostics.report` (Appendix D, Appendix M "App reports"; QA-106, QA-117, QA-118,
    /// PDF-R15), for a verified app whose session shares `diagnostics.v1`. A report
    /// `{code, place, op?, message, data}`: a code an app may raise (`codes_meta`'s `app`,
    /// [`codes_meta::app_code`]) at a place of a known component, a background code's with its
    /// operation ([`app::is_app_op`]), with no `limited` of its own in `data`, else
    /// `params.invalid`; [`AppReports`] sends it on through the core's one reporting route to
    /// Diagnostics, which makes it an occurrence of its finding, or holds it back and counts
    /// it. A pass `{pass, place, op, settled?}`: a background code an app may raise, at such a
    /// place, goes through the route's `passed` (`settled`: its `settled`) at once, never held
    /// back, a good run of that operation toward a claimed finding there (QA-114). A background
    /// code's place is `file:` or `process:`, and a `process:` place names the app's own process.
    /// A finished session `{session}` goes to the observers, Diagnostics among them, which counts
    /// it ([`ConnObserver::app_session`]). A heartbeat `{heartbeat}`: one of
    /// [`app::APP_HEARTBEATS`], else `params.invalid`, recorded for the caller in the bus's
    /// [`crate::events::AppHeartbeats`], which Diagnostics reads to tell a late one. Each is
    /// answered `{}`.
    fn app_report(
        &self,
        session: &Session,
        p: app::DiagnosticsReportParams,
    ) -> Result<app::DiagnosticsReportResult, ErrorBody> {
        let invalid =
            |message: String| ErrorBody::new(&codes::PARAMS_INVALID, message, self.ids.id("t"));
        let p = match p {
            app::DiagnosticsReportParams::Report(p) => p,
            app::DiagnosticsReportParams::Pass(p) => {
                let code = app_code(&p.pass).map_err(invalid)?;
                if !codes_meta::meta(code.code).is_some_and(|m| m.background) {
                    return Err(invalid(format!(
                        "{:?} is no background failure, so there is no operation of it to pass.",
                        p.pass
                    )));
                }
                let (component, subject) =
                    app_place(&session.caller, code, &p.place).map_err(invalid)?;
                checked_app_op(Some(&p.op)).map_err(invalid)?;
                let key = app_op_subject(&session.caller, Some(&p.op), subject);
                let sink = self.events.diagnostics_sink();
                if p.settled {
                    sink.settled(code, component, subject, app_op(&key));
                } else {
                    sink.passed(code, component, subject, app_op(&key));
                }
                return Ok(app::DiagnosticsReportResult {});
            }
            app::DiagnosticsReportParams::Session(s) => {
                for observer in &self.observers {
                    observer.app_session(&session.caller, &s.session);
                }
                return Ok(app::DiagnosticsReportResult {});
            }
            app::DiagnosticsReportParams::Heartbeat(h) => {
                let Some((name, every)) = app::APP_HEARTBEATS
                    .iter()
                    .copied()
                    .find(|(name, _)| *name == h.heartbeat)
                else {
                    let names: Vec<&str> = app::APP_HEARTBEATS.iter().map(|(n, _)| *n).collect();
                    return Err(invalid(format!(
                        "{:?} is not a heartbeat an app may report; those are {}.",
                        h.heartbeat,
                        names.join(", ")
                    )));
                };
                self.events.app_heartbeats().beat(
                    &session.caller.to_string(),
                    name,
                    every,
                    self.clock.monotonic(),
                    self.clock.utc_now(),
                );
                return Ok(app::DiagnosticsReportResult {});
            }
        };
        let code = app_code(&p.code).map_err(invalid)?;
        let (component, subject) = app_place(&session.caller, code, &p.place).map_err(invalid)?;
        if codes_meta::meta(code.code).is_some_and(|m| m.background) && p.op.is_none() {
            return Err(invalid(format!(
                "{} is a background failure: its report names the operation that met it, op.",
                code.code
            )));
        }
        checked_app_op(p.op.as_deref()).map_err(invalid)?;
        if p.data.contains_key("limited") {
            return Err(invalid(
                "data.limited is the core's count of the reports its limit held back; a report \
                 doesn't send its own."
                    .to_string(),
            ));
        }
        let key = app_op_subject(&session.caller, p.op.as_deref(), subject);
        self.app_reports.report(AppReportLine {
            code,
            component,
            subject: subject.to_string(),
            key,
            message: p.message,
            data: p.data,
        });
        Ok(app::DiagnosticsReportResult {})
    }

    /// `app/queue.pause {lane?}` and `app/queue.resume {lane?, held_only?}` (CORE-160;
    /// Appendix G "Pause GPU work"), for a verified app whose session shares `queue.v1`
    /// (`refuse` answers anyone else). Your pause is the reason `manual`; a resume removes only
    /// it and releases the lane's jobs a restart holds, `held_only: true` releases those jobs
    /// only (P4a-R41). `held_only` on a pause is -32602.
    async fn queue(
        &self,
        id: Id,
        session: &Session,
        m: &str,
        params: Option<Value>,
        refuse: impl Fn(String) -> Response,
    ) -> Response {
        if !session
            .capabilities
            .iter()
            .any(|c| c == app::QUEUE_CAPABILITY)
        {
            return refuse(format!(
                "{m} needs the queue.v1 capability, and this session's core/hello did not offer it."
            ));
        }
        let p: app::QueueParams = match parse_params(params) {
            Ok(p) => p,
            Err(error) => {
                return Response::Error {
                    id: Some(id),
                    error,
                };
            }
        };
        let lane = match p.lane.unwrap_or_default() {
            app::QueueLane::GpuHeavy => Lane::GpuHeavy,
            app::QueueLane::Cpu => Lane::Cpu,
        };
        let jobs = self.dispatcher.jobs();
        let state = match (m, p.held_only) {
            (app::QUEUE_PAUSE, Some(_)) => {
                return fault(
                    id,
                    rpc_code::INVALID_PARAMS,
                    "invalid params: held_only is for app/queue.resume",
                );
            }
            (app::QUEUE_PAUSE, None) => jobs.pause(lane, PauseReason::Manual).await,
            (_, Some(true)) => jobs.release_restart_held(lane).await,
            _ => jobs.resume(lane, PauseReason::Manual).await,
        };
        outcome(id, Outcome::Ok(state))
    }

    /// `backup/sheet_shown` (Appendix D; Appendix L "The recovery sheet"): the app that asked
    /// for an add that made the password shows its recovery sheet. For a `ui:*` session (only
    /// the app adds a drive) that shares `backups.v1`, else `caller.not_allowed` with
    /// [`SHEET_NOT_YOURS`]; the backup services answer it only for the session that got the
    /// add's answer. It counts as a call in flight until it is answered, and a draining core
    /// answers `core.draining`.
    /// Outside the call journal and idempotency.
    async fn backup_sheet_shown(
        &self,
        conn: &ConnCtx,
        id: Id,
        session: &Session,
        params: Option<Value>,
    ) -> Option<Response> {
        use lil_protocol::backup::{
            BACKUPS_CAPABILITY, BackupSheetShownParams, BackupSheetShownResult,
        };
        let Some(backups) = self.backups.clone() else {
            return Some(not_found(id));
        };
        let p: BackupSheetShownParams = match parse_params(params) {
            Ok(p) => p,
            Err(error) => {
                return Some(Response::Error {
                    id: Some(id),
                    error,
                });
            }
        };
        let trace_id = self.ids.id("t");
        let refused = |error: ErrorBody| {
            outcome::<BackupSheetShownResult>(id.clone(), Outcome::Error { error })
        };
        // Only the app adds a drive, so only an app's session can have a sheet to confirm.
        let app = matches!(session.caller, CallerKind::Ui(_));
        if !app || !session.capabilities.iter().any(|c| c == BACKUPS_CAPABILITY) {
            tracing::warn!(answered = true, conn_id = conn.conn_id, caller = %session.caller, destination = %p.destination, trace_id, "backup/sheet_shown refused: the caller can't have a sheet");
            let error = ErrorBody::new(&codes::CALLER_NOT_ALLOWED, SHEET_NOT_YOURS, trace_id);
            return Some(refused(error));
        }
        let Some(_in_flight) = self.lifecycle.try_call_started() else {
            tracing::info!(
                conn_id = conn.conn_id,
                trace_id,
                "backup/sheet_shown refused: the core is draining"
            );
            return Some(refused(ErrorBody::new(
                &codes::CORE_DRAINING,
                "The core is shutting down, so this was not done. Call it again once a core runs.",
                trace_id,
            )));
        };
        // A test may lose the acknowledgement itself: the connection closes before the core
        // weighs it, so the add's wait ends as for a caller that left.
        if backups.sheet_request_lost() {
            tracing::warn!(conn_id = conn.conn_id, destination = %p.destination, "the fail point closes the connection instead of taking backup/sheet_shown");
            conn.close.cancel();
            return None;
        }
        match backups
            .sheet_shown(&session.id, &p.destination, &trace_id)
            .await
        {
            // A test may lose the answer of an acknowledgement taken: the connection closes
            // instead, so the app can't tell whether it was heard.
            Ok(SheetAnswer::Answered) if backups.sheet_answer_lost() => {
                tracing::warn!(conn_id = conn.conn_id, destination = %p.destination, "the fail point closes the connection instead of answering backup/sheet_shown");
                conn.close.cancel();
                None
            }
            Ok(SheetAnswer::Answered) => Some(outcome(id, Outcome::Ok(BackupSheetShownResult {}))),
            // Whether the add stands isn't known: closed, as an answer lost is, so the app reads
            // `backup/add_state` instead of taking a refusal as "not added".
            Ok(SheetAnswer::Unanswered) => {
                conn.close.cancel();
                None
            }
            Err(error) => Some(refused(error)),
        }
    }

    /// `backup/add_state` (Appendix D; Appendix L "The recovery sheet"): where the add that made
    /// a destination is, read only. For a `ui:*` or `cli` session that shares `backups.v1`, any
    /// such session (the app reads it on a new connection), else `caller.not_allowed` with
    /// [`ADD_STATE_NOT_ALLOWED`]. It counts as a call in flight until it is answered, and a
    /// draining core answers `core.draining`. Outside the call journal and idempotency.
    async fn backup_add_state(
        &self,
        conn: &ConnCtx,
        id: Id,
        session: &Session,
        params: Option<Value>,
    ) -> Response {
        use lil_protocol::backup::{
            BACKUPS_CAPABILITY, BackupAddStateParams, BackupAddStateResult,
        };
        let Some(backups) = self.backups.clone() else {
            return not_found(id);
        };
        let p: BackupAddStateParams = match parse_params(params) {
            Ok(p) => p,
            Err(error) => {
                return Response::Error {
                    id: Some(id),
                    error,
                };
            }
        };
        let trace_id = self.ids.id("t");
        let refused = |error: ErrorBody| {
            outcome::<BackupAddStateResult>(id.clone(), Outcome::Error { error })
        };
        let owner = matches!(session.caller, CallerKind::Ui(_) | CallerKind::Cli);
        if !owner || !session.capabilities.iter().any(|c| c == BACKUPS_CAPABILITY) {
            tracing::warn!(answered = true, conn_id = conn.conn_id, caller = %session.caller, destination = %p.destination, trace_id, "backup/add_state refused: the caller can't read it");
            let error = ErrorBody::new(&codes::CALLER_NOT_ALLOWED, ADD_STATE_NOT_ALLOWED, trace_id);
            return refused(error);
        }
        let Some(_in_flight) = self.lifecycle.try_call_started() else {
            tracing::info!(
                conn_id = conn.conn_id,
                trace_id,
                "backup/add_state refused: the core is draining"
            );
            return refused(ErrorBody::new(
                &codes::CORE_DRAINING,
                "The core is shutting down, so this was not done. Call it again once a core runs.",
                trace_id,
            ));
        };
        match backups.add_state(&p.destination, &trace_id).await {
            Ok(read) => outcome(id, Outcome::Ok(read)),
            Err(error) => refused(error),
        }
    }

    /// `backup/reconnectable` and `backup/reconnect` (Appendix D; Appendix L "`lil backup`"),
    /// for `lil backup reconnect` alone: a `cli` session whose hello said
    /// `non_interactive: false` and that shares `backups.v1`, else `caller.not_allowed` with
    /// [`RECONNECT_NEEDS_TERMINAL`]. Each counts as a call in flight until it is answered, and a
    /// draining core answers `core.draining`. Outside the call journal and idempotency; the
    /// password is never logged.
    async fn backup_reconnect(
        &self,
        conn: &ConnCtx,
        id: Id,
        session: &Session,
        m: &str,
        params: Option<Value>,
    ) -> Response {
        use lil_protocol::backup::{
            BACKUPS_CAPABILITY, BackupReconnectParams, BackupReconnectResult,
            BackupReconnectableParams, BackupReconnectableResult, RECONNECT,
        };
        let Some(backups) = self.backups.clone() else {
            return not_found(id);
        };
        let trace_id = self.ids.id("t");
        let refused = |error: ErrorBody| {
            if m == RECONNECT {
                outcome::<BackupReconnectResult>(id.clone(), Outcome::Error { error })
            } else {
                outcome::<BackupReconnectableResult>(id.clone(), Outcome::Error { error })
            }
        };
        let why = if session.caller != CallerKind::Cli {
            Some("the caller isn't cli")
        } else if session.non_interactive {
            Some("the session is non-interactive")
        } else if !session.capabilities.iter().any(|c| c == BACKUPS_CAPABILITY) {
            Some("the session doesn't share backups.v1")
        } else {
            None
        };
        if let Some(why) = why {
            tracing::warn!(answered = true, conn_id = conn.conn_id, caller = %session.caller, method = m, why, trace_id, "backup reconnect refused");
            let error = ErrorBody::new(
                &codes::CALLER_NOT_ALLOWED,
                RECONNECT_NEEDS_TERMINAL,
                trace_id,
            );
            return refused(error);
        }
        let Some(_in_flight) = self.lifecycle.try_call_started() else {
            tracing::info!(
                conn_id = conn.conn_id,
                method = m,
                trace_id,
                "backup reconnect refused: the core is draining"
            );
            return refused(ErrorBody::new(
                &codes::CORE_DRAINING,
                "The core is shutting down, so this was not done. Call it again once a core runs.",
                trace_id,
            ));
        };
        if m == RECONNECT {
            let mut p: BackupReconnectParams = match parse_params(params) {
                Ok(p) => p,
                Err(error) => {
                    return Response::Error {
                        id: Some(id),
                        error,
                    };
                }
            };
            let answer = backups
                .reconnect(&p.volume_guid, &p.repo_id, &p.password, &trace_id)
                .await;
            zeroize::Zeroize::zeroize(&mut p.password);
            match answer {
                Ok(result) => outcome(id, Outcome::Ok(result)),
                Err(error) => refused(error),
            }
        } else {
            if let Err(error) = parse_params::<BackupReconnectableParams>(params) {
                return Response::Error {
                    id: Some(id),
                    error,
                };
            }
            match backups.reconnectable(&trace_id).await {
                Ok(result) => outcome(id, Outcome::Ok(result)),
                Err(error) => refused(error),
            }
        }
    }

    /// `backup/password` (module docs; Appendix L "The password"): the guard's answer for a
    /// `cli` session sharing `backups.v1`. A refusal is `caller.not_allowed` with
    /// [`NOT_ALLOWED`], logged with the destination id (when the params hold one) and the
    /// client's process id; a destination that isn't an id is `params.invalid`. The guard comes
    /// before any lookup of the destination, so a well-formed id that no destination has gets the
    /// guard's refusal too (no operation can be open for it), and no caller it refuses learns
    /// which ids exist. The right restic with no password on this PC is
    /// `backup.wrong_password`, naming the destination's label (its id when its record can't
    /// be read); a store that fails is `store.io`. The answer is never logged.
    async fn backup_password(
        &self,
        conn: &ConnCtx,
        id: Id,
        session: &Session,
        params: Option<Value>,
    ) -> Response {
        use lil_protocol::backup::{
            BACKUPS_CAPABILITY, BackupPasswordParams, BackupPasswordResult,
        };
        let Some((operations, secrets)) = self.backup.clone() else {
            return not_found(id);
        };
        let trace_id = self.ids.id("t");
        // An early refusal still names the destination asked for, when it is an id.
        let asked = params
            .as_ref()
            .and_then(|p| p.get("destination"))
            .and_then(Value::as_str)
            .filter(|d| is_destination_id(d))
            .unwrap_or("-")
            .to_string();
        let refuse = |why: &str, destination: &str| {
            tracing::warn!(answered = true,
                conn_id = conn.conn_id,
                client_pid = session.client_pid,
                caller = %session.caller,
                destination,
                why,
                trace_id,
                "backup/password refused"
            );
            let error = ErrorBody::new(&codes::CALLER_NOT_ALLOWED, NOT_ALLOWED, trace_id.clone());
            outcome::<BackupPasswordResult>(id.clone(), Outcome::Error { error })
        };
        if session.caller != CallerKind::Cli {
            return refuse("the caller isn't cli", &asked);
        }
        if !session.capabilities.iter().any(|c| c == BACKUPS_CAPABILITY) {
            return refuse("the session doesn't share backups.v1", &asked);
        }
        let p: BackupPasswordParams = match parse_params(params) {
            Ok(p) => p,
            Err(error) => {
                return Response::Error {
                    id: Some(id),
                    error,
                };
            }
        };
        if !is_destination_id(&p.destination) {
            let error = ErrorBody::new(
                &codes::PARAMS_INVALID,
                "That isn't a backup drive's id.",
                trace_id,
            );
            return outcome::<BackupPasswordResult>(id, Outcome::Error { error });
        }
        let destination = p.destination.clone();
        let inspector = self.inspector.clone();
        let client_pid = session.client_pid;
        let env = self.env.clone();
        // The guard first: `suite.toml` is read only for a caller it lets through, and only for
        // the label of a destination with no password on this PC.
        let answered = tokio::task::spawn_blocking(move || {
            operations
                .answer(&destination, client_pid, &*inspector, &*secrets)
                .map_err(|refusal| {
                    let label = matches!(refusal, Refusal::NoPassword)
                        .then(|| crate::backup::records::find(&env, &destination))
                        .and_then(|found| found.ok().flatten())
                        .map(|record| record.label);
                    Unanswered(refusal, label)
                })
        })
        .await;
        let answered = match answered {
            Ok(answered) => answered,
            // A panic there is this handler's panic (see `transport::conn`).
            Err(e) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
            Err(e) => {
                let error = hello_stopped(&e, trace_id);
                return outcome::<BackupPasswordResult>(id, Outcome::Error { error });
            }
        };
        let error = match answered {
            Ok(password) => {
                tracing::info!(
                    conn_id = conn.conn_id,
                    client_pid,
                    destination = p.destination,
                    trace_id,
                    "backup/password answered"
                );
                let result = BackupPasswordResult {
                    password: password.expose().to_string(),
                };
                return outcome(id, Outcome::Ok(result));
            }
            Err(Unanswered(Refusal::NotAllowed(why), _)) => {
                return refuse(why, &p.destination);
            }
            Err(Unanswered(Refusal::NoPassword, label)) => {
                tracing::warn!(
                    answered = true,
                    conn_id = conn.conn_id,
                    client_pid,
                    destination = p.destination,
                    trace_id,
                    "backup/password: no password for the destination on this PC"
                );
                ErrorBody::new(
                    &codes::BACKUP_WRONG_PASSWORD,
                    format!(
                        "The backup password on this PC doesn't open the backups on {}. Reconnect them with your recovery sheet: lil backup reconnect.",
                        label.as_deref().unwrap_or(&p.destination)
                    ),
                    trace_id,
                )
            }
            Err(Unanswered(Refusal::Store(e), _)) => {
                tracing::warn!(answered = true,
                    conn_id = conn.conn_id,
                    client_pid,
                    destination = p.destination,
                    error = %e,
                    trace_id,
                    "backup/password: the secret store failed"
                );
                ErrorBody::new(
                    &codes::STORE_IO,
                    "The backup password could not be read from Credential Manager.",
                    trace_id,
                )
            }
        };
        outcome::<BackupPasswordResult>(id, Outcome::Error { error })
    }

    /// `core/hello`, in the order of the module docs. `None`: the reply is already queued
    /// and the connection is closing (an invalid engine token).
    async fn hello(&self, conn: &ConnCtx, id: Id, params: Option<Value>) -> Option<Response> {
        let raw = params.unwrap_or(Value::Null);
        // 1. The protocol, alone.
        let client_version = match peek_protocol(&raw) {
            Ok(v) => v,
            Err(error) => {
                return Some(Response::Error {
                    id: Some(id),
                    error,
                });
            }
        };
        // 2. A major mismatch gets the frozen refusal; no other field is looked at.
        let minor = match negotiate(client_version, PROTOCOL) {
            Negotiation::Compatible { minor } => minor,
            Negotiation::Incompatible => {
                let trace_id = self.ids.id("t");
                tracing::info!(
                    conn_id = conn.conn_id,
                    client_protocol = %client_version,
                    trace_id,
                    "core/hello refused: another major protocol version"
                );
                self.refuse(conn, client_version.major);
                let refusal = incompatible_refusal(PROTOCOL, &trace_id);
                return Some(outcome::<HelloResult>(
                    id,
                    Outcome::Error { error: refusal },
                ));
            }
        };
        // 3. Strict parse; 4. the declared caller kind.
        let p: HelloParams = match parse_params(Some(raw)) {
            Ok(p) => p,
            Err(error) => {
                return Some(Response::Error {
                    id: Some(id),
                    error,
                });
            }
        };
        let declared: CallerKind = match p.caller_kind.parse() {
            Ok(kind) => kind,
            Err(e) => {
                let error = RpcError::new(rpc_code::INVALID_PARAMS, format!("caller_kind: {e}"));
                return Some(Response::Error {
                    id: Some(id),
                    error,
                });
            }
        };
        let trace_id = self.ids.id("t");
        if p.schema_hash != schema_hash() {
            tracing::info!(
                conn_id = conn.conn_id,
                client_schema_hash = %p.schema_hash,
                core_schema_hash = %schema_hash(),
                client_build_id = %p.build_id,
                trace_id,
                "the client's schema hash differs from the core's"
            );
        }
        // A core that no longer admits calls starts no session (Appendix G "Connections").
        if self.lifecycle.is_draining() {
            let error = ErrorBody::new(
                &codes::CORE_DRAINING,
                "The core is shutting down. Connect again once a core runs.",
                trace_id,
            );
            return Some(self.hello_error(conn, id, error));
        }
        // 5. Who is calling; 6. the workspace. On a blocking thread (module docs).
        let identify = Identify {
            inspector: self.inspector.clone(),
            trusted: self.trusted.clone(),
            engine_tokens: self.engine_tokens.clone(),
            env: self.env.clone(),
            conn_id: conn.conn_id,
            client_pid: conn.client_pid,
            declared: declared.clone(),
            engine_token: p.engine_token.clone(),
            workspace: p.workspace.clone(),
            trace_id: trace_id.clone(),
        };
        let identified = match tokio::task::spawn_blocking(move || identify.run()).await {
            Ok(identified) => identified,
            // A panic there is this handler's panic (see `transport::conn`).
            Err(e) if e.is_panic() => std::panic::resume_unwind(e.into_panic()),
            Err(e) => {
                tracing::warn!(answered = true, conn_id = conn.conn_id, error = %e, trace_id, "core/hello stopped");
                let error: ErrorBody = hello_stopped(&e, trace_id);
                return Some(self.hello_error(conn, id, error));
            }
        };
        let (caller, engine, workspace) = match identified {
            Ok(identified) => identified,
            Err(error) if error.code == codes::CALLER_ENGINE_TOKEN_INVALID.code => {
                self.refuse_engine_token(conn, id, error).await;
                return None;
            }
            Err(error) => return Some(self.hello_error(conn, id, error)),
        };
        // 7. Capabilities; 8. the session.
        let capabilities = shared_capabilities(&p.capabilities, CAPABILITIES);
        let session = Arc::new(Session {
            id: self.ids.id("s"),
            caller,
            non_interactive: p.non_interactive,
            workspace,
            capabilities,
            client_pid: conn.client_pid,
            profile_id: match engine {
                Some(e) => e.profile_id,
                None => p.profile_id,
            },
        });
        tracing::info!(
            conn_id = conn.conn_id,
            session_id = %session.id,
            declared = %declared,
            caller = %session.caller,
            workspace = session.workspace_id(),
            client_pid = conn.client_pid,
            trace_id,
            "session started"
        );
        let result = HelloResult {
            session_id: session.id.clone(),
            instance_id: self.instance_id.clone(),
            protocol: ProtocolVersion {
                major: PROTOCOL.major,
                minor,
            }
            .to_string(),
            build_id: BUILD_ID.to_string(),
            schema_hash: schema_hash(),
            capabilities: session.capabilities.clone(),
            caller_kind: session.caller.to_string(),
            workspace: session.workspace.as_ref().map(|w| WorkspaceInfo {
                id: w.id.clone(),
                path: w.path.to_string_lossy().into_owned(),
            }),
            core: self.core.clone(),
        };
        // An app's process, so its cap prompts can wait for it (module docs).
        let app = match session.caller {
            CallerKind::Ui(_) => lil_platform::process::open(session.client_pid).ok(),
            _ => None,
        };
        // A caller that may not see paths gets a 6c job's error as its plain line, with no
        // detail (Appendix L "Paths"), in events as in the job tools.
        let shape: Option<crate::events::LineShape> =
            (!matches!(session.caller, CallerKind::Ui(_) | CallerKind::Cli)).then(|| {
                Arc::new(crate::backup::run::path_blind_event) as crate::events::LineShape
            });
        self.settle_ready(conn.conn_id, session, &p.build_id, app);
        // Events can reach the connection from now on.
        self.events
            .attach_shaped(conn.conn_id, conn.outbound.clone(), shape);
        // 9. The reply.
        Some(outcome(id, Outcome::Ok(result)))
    }

    /// `core/drain` (ARCH-023) from `session` (`None`: a refused client of a greater major).
    /// When the core has work ([`Lifecycle::has_work`]) and the caller is
    /// neither a verified `ui:*` session nor that greater major, it asks for your confirmation
    /// (`ask_to_drain`) and the core keeps serving. Otherwise it replies
    /// `{"status":"ok","draining":true}`, then begins a requested drain. The reply is queued
    /// before the drain begins, so it is written before the connection closes.
    async fn drain(
        &self,
        conn: &ConnCtx,
        id: Id,
        params: Option<Value>,
        session: Option<&Session>,
    ) -> Option<Response> {
        if let Err(error) = parse_params::<DrainParams>(params) {
            return Some(Response::Error {
                id: Some(id),
                error,
            });
        }
        tracing::info!(
            conn_id = conn.conn_id,
            client_pid = conn.client_pid,
            "core/drain"
        );
        if let Some(session) = session
            && !matches!(session.caller, CallerKind::Ui(_))
            && self.lifecycle.has_work()
        {
            return Some(self.ask_to_drain(id, session).await);
        }
        let reply = outcome(id, Outcome::Ok(DrainResult { draining: true }));
        conn.send_response(&reply).await;
        self.lifecycle.begin_drain(DrainReason::Requested);
        None
    }

    /// A `core/drain` of a core that has work, from `session` (ARCH-023): a
    /// `pending_confirmation` (one per caller kind, under the key [`DRAIN_KEY`]), and the core
    /// drains once you approve it; `confirm.unavailable` when no one can be asked (APP-051).
    async fn ask_to_drain(&self, id: Id, session: &Session) -> Response {
        let trace_id = self.ids.id("t");
        if session.non_interactive || !self.confirm.answerable().await {
            tracing::info!(caller = %session.caller, trace_id, "core/drain while the core has work, and no one can confirm it; refused");
            let error = ErrorBody::new(
                &codes::CONFIRM_UNAVAILABLE,
                "The core has work, so stopping it needs your confirmation, and this session has no way to ask you. Stop it from the LILITH app, or once its work is done.",
                trace_id,
            );
            return outcome::<DrainResult>(id, Outcome::Error { error });
        }
        let request = ConfirmRequest {
            scope: format!("{}|{NO_WORKSPACE}", session.caller),
            idem_key: DRAIN_KEY.to_string(),
            tool: method::DRAIN.to_string(),
            args_hash: lil_protocol::args_hash(&serde_json::json!({})),
            arguments: serde_json::json!({}),
            caller_kind: session.caller.to_string(),
            session_id: session.id.clone(),
            project: None,
            covers: vec![Cover::Confirm],
            cap: None,
            files: None,
            facts: None,
            facts_sha256: None,
        };
        let pending = match self.confirm.request(request).await {
            Ok(pending) => pending,
            Err(e) => {
                tracing::error!(answered = true, error = %e, trace_id, "core/drain's confirmation could not be stored");
                let error = ErrorBody::new(
                    &codes::STATE_UNAVAILABLE,
                    "The core's state database is not available, so stopping it can't be confirmed; try again.",
                    trace_id,
                );
                return outcome::<DrainResult>(id, Outcome::Error { error });
            }
        };
        let (confirm, lifecycle) = (self.confirm.clone(), self.lifecycle.clone());
        let confirmation = pending.confirmation_id.clone();
        tokio::spawn(async move {
            if confirm.wait_end(&confirmation).await == Some(ConfState::Approved) {
                tracing::info!(confirmation = %confirmation, "core/drain was approved");
                lifecycle.begin_drain(DrainReason::Requested);
            }
        });
        outcome::<DrainResult>(id, Outcome::PendingConfirmation(pending))
    }

    /// `lil/subscribe` (ARCH-032). The bus is awaited with no connection lock held (its
    /// snapshots read the workspace); a connection that closed meanwhile is dropped from the
    /// bus again under the map lock, so no forgotten client stays behind.
    async fn subscribe(&self, conn: &ConnCtx, id: Id, params: Option<Value>) -> Response {
        let p: SubscribeParams = match parse_params(params).and_then(|p: SubscribeParams| {
            check_topics(&p.topics)?;
            match p.since_seq.keys().find(|t| !p.topics.contains(t)) {
                Some(t) => Err(RpcError::new(
                    rpc_code::INVALID_PARAMS,
                    format!("since_seq names {t:?}, which is not in topics"),
                )),
                None => Ok(p),
            }
        }) {
            Ok(p) => p,
            Err(error) => {
                return Response::Error {
                    id: Some(id),
                    error,
                };
            }
        };
        let open = self.conns().contains_key(&conn.conn_id);
        let topics = if open {
            let topics = self
                .events
                .subscribe(conn.conn_id, &p.topics, &p.since_seq)
                .await;
            let conns = self.conns();
            if !conns.contains_key(&conn.conn_id) {
                // Closed while the bus worked: `closed` may have dropped the client before the
                // subscription re-created it.
                self.events.drop_client(conn.conn_id);
            }
            topics
        } else {
            // Closed meanwhile: nothing to subscribe, and nobody reads the reply.
            Vec::new()
        };
        outcome(id, Outcome::Ok(SubscribeResult { topics }))
    }

    /// `lil/unsubscribe` (ARCH-032).
    fn unsubscribe(&self, conn: &ConnCtx, id: Id, params: Option<Value>) -> Response {
        let p: UnsubscribeParams = match parse_params(params).and_then(|p: UnsubscribeParams| {
            check_topics(&p.topics)?;
            Ok(p)
        }) {
            Ok(p) => p,
            Err(error) => {
                return Response::Error {
                    id: Some(id),
                    error,
                };
            }
        };
        let topics = self.events.unsubscribe(conn.conn_id, &p.topics);
        outcome(id, Outcome::Ok(UnsubscribeResult { topics }))
    }

    /// A hello that failed with an error result; the connection stays `AwaitingHello`.
    fn hello_error(&self, conn: &ConnCtx, id: Id, error: lil_protocol::ErrorBody) -> Response {
        tracing::info!(
            conn_id = conn.conn_id,
            code = %error.code,
            trace_id = %error.trace_id,
            "core/hello failed"
        );
        outcome::<HelloResult>(id, Outcome::Error { error })
    }

    /// An invalid engine token (ARCH-050): the refusal is queued, then the connection is
    /// closed. The writer still sends what was queued before the close.
    async fn refuse_engine_token(&self, conn: &ConnCtx, id: Id, error: ErrorBody) {
        tracing::info!(
            conn_id = conn.conn_id,
            client_pid = conn.client_pid,
            trace_id = %error.trace_id,
            "core/hello refused: the engine token is invalid; the connection is closed"
        );
        let reply = outcome::<HelloResult>(id, Outcome::Error { error });
        conn.send_response(&reply).await;
        conn.close.cancel();
    }
}

/// Steps 5 and 6 of a hello, which may block: they inspect the client process and its
/// parents, check an engine token and read `suite.toml`.
struct Identify {
    inspector: Arc<dyn ProcessInspector>,
    trusted: TrustedDirs,
    engine_tokens: Arc<dyn EngineTokens>,
    env: Env,
    conn_id: u64,
    client_pid: u32,
    declared: CallerKind,
    engine_token: Option<String>,
    workspace: String,
    trace_id: String,
}

/// The caller kind, the engine session behind an `assistant`, and the workspace.
type Identified = (CallerKind, Option<EngineSession>, Option<WorkspaceRef>);

impl Identify {
    fn run(self) -> Result<Identified, ErrorBody> {
        let Identify {
            inspector,
            trusted,
            engine_tokens,
            env,
            conn_id,
            client_pid,
            declared,
            engine_token,
            workspace,
            trace_id,
        } = self;
        // 5. Who is calling. A declared `mcp` whose parent is not `claude.exe` is `cli`.
        let client = client_process(inspector.as_ref(), conn_id, client_pid);
        let (caller, engine) = resolve_caller(
            &declared,
            engine_token.as_deref(),
            &client,
            inspector.as_ref(),
            &trusted,
            engine_tokens.as_ref(),
            &trace_id,
        )?;
        // 6. The workspace: an engine session's own, else the requested one.
        let requested = engine
            .as_ref()
            .map_or(workspace.as_str(), |e| e.workspace.as_str());
        let workspace = resolve_workspace(&env, requested, &trace_id)?;
        Ok((caller, engine, workspace))
    }
}

/// The client process. One that cannot be inspected is verified as nothing (an empty image),
/// so every claim it makes resolves to `cli`.
fn client_process(inspector: &dyn ProcessInspector, conn_id: u64, client_pid: u32) -> ProcessInfo {
    // Not a finding: an unverified client is a `cli` caller, as the hello's answer says.
    inspector.inspect(client_pid).unwrap_or_else(|e| {
        tracing::info!(
            conn_id,
            client_pid,
            error = %e,
            "cannot inspect the client process; it is treated as unverified"
        );
        ProcessInfo {
            pid: client_pid,
            image: PathBuf::new(),
            user_sid: String::new(),
            parent_pid: None,
        }
    })
}

impl Router for RpcRouter {
    fn opened(&self, conn: &ConnCtx) {
        let hello_settled = CancellationToken::new();
        self.lifecycle.connection_opened();
        self.conns().insert(
            conn.conn_id,
            Conn {
                state: ConnState::AwaitingHello,
                counted: true,
                hello_settled: hello_settled.clone(),
                ended: CancellationToken::new(),
                app: None,
            },
        );
        let close = conn.close.clone();
        let timeout = self.hello_timeout;
        let conn_id = conn.conn_id;
        tokio::spawn(async move {
            tokio::select! {
                () = hello_settled.cancelled() => {}
                () = close.cancelled() => {}
                () = tokio::time::sleep(timeout) => {
                    tracing::info!(conn_id, ?timeout, "no core/hello in time; closing the connection");
                    close.cancel();
                }
            }
        });
    }

    fn handshake_done(&self, conn: &ConnCtx) -> bool {
        matches!(self.state(conn.conn_id), Some(ConnState::Ready(_)))
    }

    fn runs_inline(&self, req: &Request) -> bool {
        req.method == method::DRAIN
            || req.method == method::PING
            || req.method.starts_with(method::PREFIX)
    }

    fn handle<'a>(
        &'a self,
        conn: &'a ConnCtx,
        req: Request,
    ) -> Pin<Box<dyn Future<Output = Option<Response>> + Send + 'a>> {
        Box::pin(self.route(conn, req))
    }

    fn diagnostics_sink(&self) -> DiagnosticsSink {
        self.events.diagnostics_sink()
    }

    fn panicked(&self, conn: &ConnCtx, id: Id) -> Response {
        let trace_id = self.ids.id("t");
        tracing::error!(
            answered = true,
            conn_id = conn.conn_id,
            trace_id,
            "a request handler panicked; answered with core.bug"
        );
        let error = ErrorBody::new(
            &codes::CORE_BUG,
            "The core failed with an internal error. This is a bug in LILITH.",
            trace_id,
        );
        outcome::<ToolOutput>(id, Outcome::Error { error })
    }

    fn closed(&self, conn: &ConnCtx) {
        let counted = {
            let mut conns = self.conns();
            let counted = conns.remove(&conn.conn_id).is_some_and(|gone| {
                gone.hello_settled.cancel();
                gone.ended.cancel();
                // The session's active project lives as long as its connection (ARCH-088).
                if let ConnState::Ready(session) = &gone.state {
                    self.dispatcher.active_projects().forget(&session.id);
                    if can_answer(session) {
                        self.confirm.presence().closed();
                    }
                    // An app's pending cap confirmations end with its process, or at once
                    // when it has switched workspace (module docs).
                    if matches!(session.caller, CallerKind::Ui(_)) {
                        self.lifecycle.app_closed();
                        self.app_connection_closed(&conns, session, gone.app);
                    }
                }
                gone.counted
            });
            // Under the map lock: see the module docs on events.
            self.events.drop_client(conn.conn_id);
            counted
        };
        if counted {
            self.lifecycle.connection_closed();
        }
        for observer in &self.observers {
            observer.closed(conn.conn_id);
        }
    }
}

/// Every update is a single step, so the data stays consistent after a panic.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Parses a method's params strictly; omitted params are `{}`. Any failure is -32602
/// (QA-010), with serde's reason in the message.
pub fn parse_params<T: DeserializeOwned>(params: Option<Value>) -> Result<T, RpcError> {
    let params = params.unwrap_or_else(|| Value::Object(serde_json::Map::new()));
    serde_json::from_value(params)
        .map_err(|e| RpcError::new(rpc_code::INVALID_PARAMS, format!("invalid params: {e}")))
}

/// -32602 unless every topic is a valid name (`^[a-z][a-z0-9_]*(:.+)?$`, ARCH-032) or `*`, every
/// topic (since `lil_protocol::ALL_TOPICS_SINCE`).
fn check_topics(topics: &[String]) -> Result<(), RpcError> {
    match topics.iter().find(|t| !is_subscribable_topic(t)) {
        Some(t) => Err(RpcError::new(
            rpc_code::INVALID_PARAMS,
            format!("{t:?} is not a valid topic name"),
        )),
        None => Ok(()),
    }
}

/// `core/prove` (Appendix G "Connections"): sets the proof event the params name, and does nothing
/// else. A name that isn't of a proof's shape, or that can't be opened and set, is -32602.
fn prove(id: Id, params: Option<Value>) -> Response {
    let set = parse_params::<ProveParams>(params).and_then(|p| {
        set_proof_event(&p.name).map_err(|e| {
            RpcError::new(
                rpc_code::INVALID_PARAMS,
                format!("invalid params: the proof: {e}"),
            )
        })
    });
    match set {
        Ok(()) => outcome(id, Outcome::Ok(ProveResult { proved: true })),
        Err(error) => Response::Error {
            id: Some(id),
            error,
        },
    }
}

/// `core/ping` (APP-034, PDF-R16): `{"status":"ok"}`, from the connection's reader, never the
/// dispatcher, so a stuck dispatcher still answers it (the app's oldest call's age catches that).
fn ping(id: Id, params: Option<Value>) -> Response {
    match parse_params::<PingParams>(params) {
        Ok(PingParams {}) => outcome(id, Outcome::Ok(PingResult {})),
        Err(error) => Response::Error {
            id: Some(id),
            error,
        },
    }
}

/// The answer to a hello whose identify step was stopped without a panic: the core's runtime is
/// shutting down, so the hello gets what a draining core's does. A panic is resumed instead.
fn hello_stopped(e: &tokio::task::JoinError, trace_id: String) -> ErrorBody {
    debug_assert!(!e.is_panic(), "a panic is resumed, not answered");
    ErrorBody::new(
        &codes::CORE_DRAINING,
        "The core is shutting down. Connect again once a core runs.",
        trace_id,
    )
}

/// `app/thumbs.request` (Appendix H "Thumbnails"): the request's size ([`thumbs_request_px`])
/// and each item's workspace-relative path are checked, then the cache answers each item.
///
/// # Errors
/// `params.invalid` for a request that isn't one or a path outside the workspace;
/// `core.bug` for a state the wire doesn't have.
async fn thumbs_request(
    thumbs: &dyn Thumbnails,
    p: &app::ThumbsRequestParams,
    trace_id: &str,
) -> Result<app::ThumbsRequestResult, ErrorBody> {
    let invalid = |why: String| ErrorBody::new(&codes::PARAMS_INVALID, why, trace_id);
    let px = thumbs_request_px(p).map_err(invalid)?;
    for item in &p.items {
        if let Err(e) = WsPath::parse(&item.path) {
            return Err(invalid(format!(
                "{:?} is not a workspace-relative path: {e}",
                item.path
            )));
        }
    }
    let states = thumbs.request(&p.items, px).await;
    let thumbs = states
        .into_iter()
        .map(|s| thumb_view(s, trace_id))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(app::ThumbsRequestResult { thumbs })
}

/// One item on the wire (ruling 3): `state` must be `ready`, `pending` or `icon`; any other is
/// the core's bug, never sent as it is.
///
/// # Errors
/// `core.bug` for another state.
fn thumb_view(s: ThumbState, trace_id: &str) -> Result<app::ThumbView, ErrorBody> {
    let state = match s.state.as_str() {
        "ready" => app::ThumbStateWire::Ready,
        "pending" => app::ThumbStateWire::Pending,
        "icon" => app::ThumbStateWire::Icon,
        other => {
            tracing::error!(answered = true, state = other, path = %s.path, "a thumbnail state the wire doesn't have");
            return Err(ErrorBody::new(
                &codes::CORE_BUG,
                format!("The thumbnail cache answered the state {other:?}, which isn't one."),
                trace_id,
            ));
        }
    };
    Ok(app::ThumbView {
        path: s.path,
        sha256: s.sha256,
        media_kind: s.media_kind,
        renderer: s.renderer,
        state,
        file: s.file.map(|f| f.to_string_lossy().into_owned()),
        px: s.px,
        original: s.original.map(|(w, h)| app::ThumbOriginal { w, h }),
    })
}

fn fault(id: Id, code: i64, message: &str) -> Response {
    Response::Error {
        id: Some(id),
        error: RpcError::new(code, message),
    }
}

fn not_found(id: Id) -> Response {
    fault(id, rpc_code::METHOD_NOT_FOUND, "method not found")
}

/// What a confirmation too large to list keeps ([`lil_protocol::RowStub`], ARCH-025).
const CONFIRMATION_IDS: &[&str] = &["id", "state"];

/// One `app/confirmations.list` page of `rows` (newest first, `skip` + `limit` + 1 of them at
/// most): the rows after the first `skip`, at most `limit`, their `arguments` cut
/// ([`app::ConfirmationView::listed`]) and a row still past `ROW_LISTED_BYTES` a stub, ending before their JSON passes `LIST_ROWS_BYTES`
/// (ARCH-025, "bounded in bytes"); `next_cursor` is the count listed so far when rows are
/// left. The cursor is an offset: a confirmation made, or answered, between two pages shifts
/// the rows after it by one.
pub(crate) fn confirmations_page(
    rows: &[ConfirmationRow],
    skip: u32,
    limit: u32,
) -> app::ConfirmationsListResult {
    let rest = rows.get(skip as usize..).unwrap_or_default();
    let views: Vec<lil_protocol::Listed<app::ConfirmationView>> = rest
        .iter()
        .take(limit as usize)
        .map(|row| lil_protocol::listed_row(row.view().listed(), CONFIRMATION_IDS))
        .collect();
    let take = lil_protocol::rows_within(&views, lil_protocol::LIST_ROWS_BYTES);
    let mut confirmations = views;
    confirmations.truncate(take);
    let next_cursor = (rest.len() > take).then(|| (skip as usize + take).to_string());
    app::ConfirmationsListResult {
        confirmations,
        next_cursor,
    }
}

/// One page of `app/confirmation.get` for `view`, the response to request `id` (ARCH-025,
/// "bounded in bytes"; `lil_protocol::app` module docs): the whole view, its arguments whole,
/// with `files` from the offset `cursor` names, then `facts.versions`, as many as keep the
/// encoded response line within `MAX_LINE_BYTES`, and `next_cursor` while any are left. The
/// budget is measured on the response itself, its envelope and `id` included.
///
/// The arguments came in one request line, but the view's other fields may take them past a
/// line, or leave no room for the next entry: then this page holds them cut ([`app::json_cut`],
/// `arguments_truncated`), so the line is always sent and the pages always move on. An entry
/// that can't fit a line even then is `core.bug`, with the trace id `trace` gives.
///
/// # Errors
/// -32602 (as `Err`, the response to send) for a `cursor` no page gave.
fn confirmation_get_page(
    id: &Id,
    mut view: app::ConfirmationView,
    cursor: Option<&str>,
    trace: impl FnOnce() -> String,
) -> Result<Response, Response> {
    let files = view.files.as_mut().map(std::mem::take).unwrap_or_default();
    let versions = view
        .facts
        .as_mut()
        .and_then(app::ConfirmFacts::trash_mut)
        .map(|f| std::mem::take(&mut f.versions))
        .unwrap_or_default();
    let total = files.len() + versions.len();
    let skip = match cursor.map(str::parse::<usize>) {
        None => 0,
        Some(Ok(n)) if n > 0 && n < total => n,
        Some(_) => {
            return Err(Response::Error {
                id: Some(id.clone()),
                error: RpcError::new(
                    rpc_code::INVALID_PARAMS,
                    "invalid params: cursor is a next_cursor app/confirmation.get gave",
                ),
            });
        }
    };
    // Entry `i` across the two lists, as JSON: its bytes in its array.
    let entry = |i: usize| -> usize {
        if i < files.len() {
            serde_json::to_string(&files[i]).map_or(usize::MAX, |t| t.len())
        } else {
            serde_json::to_string(&versions[i - files.len()]).map_or(usize::MAX, |t| t.len())
        }
    };
    // The page without entries, with the longest cursor it may carry.
    let base = |view: &app::ConfirmationView| {
        let page = app::ConfirmationGetResult {
            confirmation: view.clone(),
            next_cursor: Some(total.to_string()),
        };
        lil_protocol::encode_response(&outcome(id.clone(), Outcome::Ok(page))).len()
    };
    let room = |used: usize| lil_protocol::MAX_LINE_BYTES.saturating_sub(used);
    let mut used = base(&view);
    let first = if skip < total { entry(skip) } else { 0 };
    if (used > lil_protocol::MAX_LINE_BYTES || first > room(used))
        && let Some(cut) = app::json_cut(&view.arguments)
    {
        view.arguments = cut;
        view.arguments_truncated = true;
        used = base(&view);
    }
    if used > lil_protocol::MAX_LINE_BYTES || first > room(used) {
        let error = ErrorBody::new(
            &codes::CORE_BUG,
            "The confirmation can't be sent: one of its entries is longer than a line.",
            trace(),
        );
        return Ok(outcome(
            id.clone(),
            Outcome::<app::ConfirmationGetResult>::Error { error },
        ));
    }
    let mut end = skip;
    while end < total {
        // A comma before each entry but the first of its list.
        let comma = usize::from(end != skip && end != files.len());
        let cost = entry(end).saturating_add(comma);
        if cost > room(used) {
            break;
        }
        used += cost;
        end += 1;
    }
    let split = files.len();
    if let Some(page) = view.files.as_mut() {
        *page = files[skip.min(split)..end.min(split)].to_vec();
    }
    if let Some(facts) = view.facts.as_mut().and_then(app::ConfirmFacts::trash_mut) {
        facts.versions = versions[skip.max(split) - split..end.max(split) - split].to_vec();
    }
    let page = app::ConfirmationGetResult {
        confirmation: view,
        next_cursor: (end < total).then(|| end.to_string()),
    };
    Ok(outcome(id.clone(), Outcome::Ok(page)))
}

fn into_outcome<T>(result: Result<T, ErrorBody>) -> Outcome<T> {
    match result {
        Ok(value) => Outcome::Ok(value),
        Err(error) => Outcome::Error { error },
    }
}

fn outcome<T: Serialize>(id: Id, outcome: Outcome<T>) -> Response {
    let result = serde_json::to_value(&outcome).expect("an Outcome serialises");
    Response::Result { id, result }
}

#[cfg(test)]
mod tests {
    use lil_protocol::{DrainParams, ToolsListParams};
    use serde_json::json;

    use super::*;

    fn thumb(state: &str) -> ThumbState {
        ThumbState {
            path: "work/a.png".into(),
            sha256: Some("ab".repeat(32)),
            media_kind: "image".into(),
            renderer: "image@1".into(),
            state: state.into(),
            file: (state == "ready").then(|| PathBuf::from(r"C:\local\thumbs\ab\x.png")),
            px: 96,
            original: None,
        }
    }

    /// A pending confirmation `n` whose arguments are a `bytes`-long string.
    fn confirmation(n: usize, bytes: usize) -> ConfirmationRow {
        ConfirmationRow {
            id: format!("cf_{n:016x}"),
            scope: "agent:test|none".into(),
            idem_key: format!("k{n}"),
            tool: "x.exec".into(),
            args_hash: "ab".repeat(32),
            arguments: json!({"text": "t".repeat(bytes)}),
            caller_kind: "agent:test".into(),
            covers: vec![Cover::Confirm],
            cap: None,
            state: ConfState::Pending,
            confirmed_via: None,
            created_utc: 1_000_000 - i64::try_from(n).unwrap(),
            expires_utc: 2_000_000,
            answered_utc: None,
            cap_action: None,
            session_id: "s1".into(),
            project: None,
            files: None,
            facts: None,
            facts_sha256: None,
        }
    }

    /// ARCH-025 ("bounded in bytes"; Appendix H `app/confirmations.list`): arguments over 4 KiB
    /// are cut with `arguments_truncated`, and a page of large rows ends under the budget with
    /// a cursor that reaches every row once; the line limit is never what fails.
    #[test] // spec: ARCH-025
    fn a_confirmation_page_is_bounded_in_bytes() {
        // 500 rows of 40 KiB arguments: 20 MB whole, a few hundred KiB listed.
        let rows: Vec<ConfirmationRow> = (0..500).map(|n| confirmation(n, 40 * 1024)).collect();
        let page = confirmations_page(&rows, 0, 500);
        assert_eq!(page.confirmations.len(), 500, "cut arguments fit");
        assert!(page.next_cursor.is_none());
        let first = page.confirmations[0].row().expect("a row, not a stub");
        assert!(first.arguments_truncated);
        let shown = first.arguments.as_str().expect("the cut text");
        assert!(shown.len() <= app::JSON_LISTED_BYTES, "{}", shown.len());
        assert!(shown.starts_with(r#"{"text":"ttt"#), "{shown}");
        let line = serde_json::to_string(&page).unwrap().len();
        assert!(line < lil_protocol::MAX_LINE_BYTES, "{line}");

        // Small arguments are shown whole.
        let small = confirmations_page(&[confirmation(0, 10)], 0, 100);
        let shown = small.confirmations[0].row().unwrap();
        assert!(!shown.arguments_truncated);
        assert_eq!(shown.arguments, json!({"text": "t".repeat(10)}));

        // Rows past the byte budget: each page ends under it, and the cursors reach each row
        // once, in order. (Here a `cap` of 60 KiB, a field the list doesn't cut: each row is
        // under the backstop, 100 of them pass the budget.)
        let big: Vec<ConfirmationRow> = (0..100)
            .map(|n| ConfirmationRow {
                cap: Some(json!({"note": "c".repeat(60 * 1024)})),
                ..confirmation(n, 10)
            })
            .collect();
        let mut seen = Vec::new();
        let mut skip = 0u32;
        loop {
            let page = confirmations_page(&big, skip, 100);
            let line = serde_json::to_string(&page).unwrap().len();
            assert!(line < lil_protocol::MAX_LINE_BYTES, "{line}");
            assert!(
                page.confirmations.len() < big.len(),
                "the budget cut the page"
            );
            seen.extend(
                page.confirmations
                    .iter()
                    .map(|c| c.row().unwrap().id.clone()),
            );
            match page.next_cursor {
                Some(cursor) => skip = cursor.parse().unwrap(),
                None => break,
            }
        }
        let all: Vec<String> = big.iter().map(|r| r.id.clone()).collect();
        assert_eq!(seen, all);

        // A row still past `ROW_LISTED_BYTES` after the cuts (a 1 MiB `cap`) is a stub of its
        // `id` and `state`, with `row_cut`.
        let huge = ConfirmationRow {
            cap: Some(json!({"note": "c".repeat(1024 * 1024)})),
            ..confirmation(7, 10)
        };
        let page = confirmations_page(std::slice::from_ref(&huge), 0, 100);
        let wire = serde_json::to_value(&page.confirmations[0]).unwrap();
        assert_eq!(
            wire,
            json!({"id": huge.id, "state": huge.view().state, "row_cut": true})
        );

        // The limit ends a page too, with a cursor when rows are left.
        let rows: Vec<ConfirmationRow> = (0..3).map(|n| confirmation(n, 10)).collect();
        let page = confirmations_page(&rows, 0, 2);
        assert_eq!(page.confirmations.len(), 2);
        assert_eq!(page.next_cursor.as_deref(), Some("2"));
        let page = confirmations_page(&rows, 2, 2);
        assert_eq!((page.confirmations.len(), page.next_cursor), (1, None));
    }

    /// ARCH-025 ("bounded in bytes": no one row breaks the budget): a confirmation whose `files`
    /// (and facts' `versions`) are huge lists under the line cap with its first 100 of each and
    /// `files_truncated` / `versions_truncated`. By its id (`app/confirmation.get`), each
    /// encoded response line stays under the cap too: every page has the whole view, its
    /// arguments whole and no flag, with a slice of `files`, then of `facts.versions`, and the
    /// pages, followed by `next_cursor`, hold all 200,000 of each in order.
    #[test] // spec: ARCH-025
    fn a_huge_files_list_is_cut_in_the_list_and_whole_by_its_id() {
        let huge = ConfirmationRow {
            files: Some(
                (0..200_000)
                    .map(|i| lil_protocol::app::Touch {
                        path: format!("projects/p/assets/a{i:06}/"),
                        access: lil_protocol::app::TouchAccess::Delete,
                    })
                    .collect(),
            ),
            facts: Some(lil_protocol::app::ConfirmFacts::Trash(
                lil_protocol::app::TrashFacts {
                    versions: (0..200_000).map(|i| format!("1.0.{i}")).collect(),
                    ..lil_protocol::app::TrashFacts::default()
                },
            )),
            ..confirmation(0, 10)
        };
        let whole = serde_json::to_string(&huge.view()).unwrap().len();
        assert!(whole > lil_protocol::MAX_LINE_BYTES, "{whole}");

        let page = confirmations_page(std::slice::from_ref(&huge), 0, 100);
        let line = serde_json::to_string(&page).unwrap().len();
        assert!(line < lil_protocol::MAX_LINE_BYTES, "{line}");
        let listed = page.confirmations[0].row().expect("cut under the backstop");
        assert!(listed.files_truncated);
        let files = listed.files.as_ref().unwrap();
        assert_eq!(files.len(), app::ITEMS_LISTED);
        assert_eq!(
            files[0].path, "projects/p/assets/a000000/",
            "the first ones"
        );
        let facts = listed
            .facts
            .as_ref()
            .and_then(app::ConfirmFacts::trash)
            .unwrap();
        assert!(facts.versions_truncated);
        assert_eq!(facts.versions.len(), app::ITEMS_LISTED);
        let wire = serde_json::to_value(listed).unwrap();
        assert_eq!(wire["files_truncated"], true);
        assert_eq!(wire["facts"]["versions_truncated"], true);

        // By its id: page after page, each encoded line under the cap, all of both lists.
        let id = Id::Str("a request id".to_string());
        let (mut files, mut versions, mut cursor, mut pages) = (Vec::new(), Vec::new(), None, 0);
        loop {
            let response =
                confirmation_get_page(&id, huge.view(), cursor.as_deref(), || "t_1".into())
                    .expect("a cursor the pages gave");
            let line = lil_protocol::encode_response(&response);
            assert!(line.len() <= lil_protocol::MAX_LINE_BYTES, "{}", line.len());
            let Response::Result { result, .. } = response else {
                panic!("not a result");
            };
            assert_eq!(result["status"], "ok");
            let view = &result["confirmation"];
            assert_eq!(view["id"], huge.id.as_str());
            assert_eq!(view["arguments"], huge.arguments, "whole on every page");
            assert!(view.get("files_truncated").is_none(), "{pages}");
            assert!(view.get("arguments_truncated").is_none(), "{pages}");
            assert!(view["facts"].get("versions_truncated").is_none(), "{pages}");
            files.extend(
                view["files"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|f| f["path"].clone()),
            );
            versions.extend(
                view["facts"]["versions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .cloned(),
            );
            pages += 1;
            match result.get("next_cursor").and_then(Value::as_str) {
                Some(next) => cursor = Some(next.to_string()),
                None => break,
            }
        }
        assert!(pages >= 2, "{pages}");
        let want_files: Vec<Value> = huge
            .files
            .as_ref()
            .unwrap()
            .iter()
            .map(|f| json!(f.path))
            .collect();
        assert_eq!(files, want_files);
        let want_versions: Vec<Value> = huge
            .facts
            .as_ref()
            .and_then(app::ConfirmFacts::trash)
            .unwrap()
            .versions
            .iter()
            .map(|v| json!(v))
            .collect();
        assert_eq!(versions, want_versions);
        // A cursor no page gave is refused.
        for bad in ["nope", "400001"] {
            let Err(Response::Error { error, .. }) =
                confirmation_get_page(&id, huge.view(), Some(bad), || "t_1".into())
            else {
                panic!("{bad} accepted");
            };
            assert_eq!(error.code, rpc_code::INVALID_PARAMS, "{bad}");
        }

        // A list at the count is shown whole.
        let at = ConfirmationRow {
            files: Some(huge.files.as_ref().unwrap()[..app::ITEMS_LISTED].to_vec()),
            facts: None,
            ..confirmation(1, 10)
        };
        let page = confirmations_page(&[at], 0, 100);
        assert!(!page.confirmations[0].row().unwrap().files_truncated);
    }

    /// The arguments came within a request line, so they fit a line, but the view's other
    /// fields may take them past it: the one page that can't hold them whole holds them cut, with
    /// `arguments_truncated`, never a line the transport refuses; and a page always lists at
    /// least one path, so the pages end.
    #[test] // spec: ARCH-025
    fn a_get_whose_arguments_fill_the_line_still_fits() {
        let row = ConfirmationRow {
            files: Some(vec![
                lil_protocol::app::Touch {
                    path: "projects/p/assets/a/".to_string(),
                    access: lil_protocol::app::TouchAccess::Delete,
                };
                3
            ]),
            ..confirmation(2, lil_protocol::MAX_LINE_BYTES - 200)
        };
        let id = Id::Num(7);
        let (mut cursor, mut listed) = (None, 0);
        loop {
            let response =
                confirmation_get_page(&id, row.view(), cursor.as_deref(), || "t_1".into()).unwrap();
            assert!(lil_protocol::encode_response(&response).len() <= lil_protocol::MAX_LINE_BYTES);
            let Response::Result { result, .. } = response else {
                panic!("not a result");
            };
            assert_eq!(result["confirmation"]["arguments_truncated"], true);
            let n = result["confirmation"]["files"].as_array().unwrap().len();
            assert!(n > 0);
            listed += n;
            match result.get("next_cursor").and_then(Value::as_str) {
                Some(next) => cursor = Some(next.to_string()),
                None => break,
            }
        }
        assert_eq!(listed, 3);
    }

    /// Ruling 3 (Task 12): each of the three states maps to its wire value; any other string is
    /// `core.bug`, never sent as it is.
    #[test] // spec: APP-038
    fn thumb_states_map_to_the_wire_and_others_are_a_bug() {
        for (state, wire) in [
            ("ready", app::ThumbStateWire::Ready),
            ("pending", app::ThumbStateWire::Pending),
            ("icon", app::ThumbStateWire::Icon),
        ] {
            let view = thumb_view(thumb(state), "t_test").unwrap();
            assert_eq!(view.state, wire);
            assert_eq!(view.file.is_some(), state == "ready", "{view:?}");
        }
        for other in ["queued", "Ready", ""] {
            let error = thumb_view(thumb(other), "t_test").unwrap_err();
            assert_eq!(error.code, "core.bug", "{other:?}");
            assert_eq!(error.trace_id, "t_test");
        }
    }

    #[test] // spec: QA-010, ARCH-029
    fn params_failures_are_invalid_params() {
        // `arguments` is required on the wire.
        let err = parse_params::<ToolCallParams>(Some(json!({"name": "test.echo"}))).unwrap_err();
        assert_eq!(err.code, rpc_code::INVALID_PARAMS);
        assert!(err.message.contains("arguments"), "{}", err.message);
        let err = parse_params::<ToolCallParams>(Some(json!({"name": "x", "arguments": []})))
            .unwrap_err();
        assert_eq!(err.code, rpc_code::INVALID_PARAMS);
        let ok = parse_params::<ToolCallParams>(Some(json!({"name": "x", "arguments": {}})));
        assert!(ok.unwrap().arguments.is_empty());

        let err = parse_params::<DrainParams>(Some(json!({"now": true}))).unwrap_err();
        assert_eq!(err.code, rpc_code::INVALID_PARAMS);
        // Omitted params are `{}`.
        parse_params::<DrainParams>(None).unwrap();
        parse_params::<ToolsListParams>(None).unwrap();
        let err = parse_params::<HelloParams>(None).unwrap_err();
        assert_eq!(err.code, rpc_code::INVALID_PARAMS);
    }

    /// A hello whose identify step is stopped by a runtime that is shutting down (a core stopping
    /// just as an app says hello) is `core.draining`, which the session retries by itself, not
    /// `core.bug`, which a banner offers no Try again for.
    #[tokio::test] // spec: ARCH-029, APP-034
    async fn a_hello_stopped_by_the_runtime_is_core_draining() {
        let task = tokio::spawn(std::future::pending::<()>());
        task.abort();
        let stopped = task.await.expect_err("an aborted task");
        assert!(stopped.is_cancelled(), "{stopped}");
        let error = hello_stopped(&stopped, "t_1".to_string());
        assert_eq!(error.code, codes::CORE_DRAINING.code, "{error:?}");
        assert_eq!(error.retry, codes::CORE_DRAINING.retry, "{error:?}");
        assert_eq!(error.trace_id, "t_1");
    }
}

/// A panicking handler, through the `CoreConfig::panic_on_method` test hook (compiled into
/// this crate's unit tests only).
#[cfg(test)]
mod panic_tests {
    use std::time::{Duration, Instant};

    use lil_testkit::{FakeClock, RawPipe, SeqIds, TestEnv};
    use serde_json::json;

    use super::*;
    use crate::{CoreThread, start_in_thread};

    /// Failure deadline for anything the test waits on.
    const DEADLINE: Duration = Duration::from_secs(30);

    fn core_panicking_on(env: &TestEnv, method: &'static str) -> CoreThread {
        start_in_thread(CoreConfig {
            clock: FakeClock::new(),
            ids: Arc::new(SeqIds::new()),
            test_parent_pid: None,
            panic_on_method: Some(method),
            ..CoreConfig::for_env(env.env.clone()).expect("core config")
        })
    }

    fn wait_until(what: &str, cond: impl Fn() -> bool) {
        let deadline = Instant::now() + DEADLINE;
        while !cond() {
            assert!(Instant::now() < deadline, "{what}: not within {DEADLINE:?}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test] // spec: ARCH-025, ARCH-020
    fn inline_handler_panic_still_runs_closed() {
        let env = TestEnv::new();
        let core = core_panicking_on(&env, method::SUBSCRIBE);
        let lifecycle = core.core().lifecycle().clone();
        let events = core.core().events().clone();
        // The bus's in-process clients (the notifier) aren't connections.
        let in_process = events.clients();
        let mut pipe = RawPipe::connect(&env);
        let hello = pipe.hello(json!({}));
        assert_eq!(hello["result"]["status"], "ok", "{hello}");
        assert_eq!(lifecycle.connections(), 1);
        assert_eq!(events.clients(), in_process + 1);

        // `lil/subscribe` runs on the reader; its panic ends the connection, and `closed` still
        // runs: the connection stops counting and leaves the event bus.
        pipe.send_line(
            &json!({
                "jsonrpc": "2.0", "id": 2, "method": method::SUBSCRIBE,
                "params": {"topics": ["test:a"]},
            })
            .to_string(),
        );
        assert!(pipe.wait_closed(DEADLINE), "the connection stays open");
        wait_until("closed to run", || {
            lifecycle.connections() == 0 && events.clients() == in_process
        });

        // The core still serves.
        let mut fresh = RawPipe::connect(&env);
        let again = fresh.hello(json!({}));
        assert_eq!(again["result"]["status"], "ok", "{again}");
    }

    /// APP-034, PDF-R16: `core/ping` is answered on the connection's reader, never waiting for
    /// the dispatcher: with every one of the connection's in-flight permits held by a call that
    /// waits, it is still answered `{"status":"ok"}` (a ping that took a permit would wait for one
    /// of them). Before a hello it is -32001, and unknown params are -32602.
    #[test] // spec: APP-034
    fn core_ping_is_answered_while_every_permit_is_taken() {
        let env = TestEnv::new();
        let core = start_in_thread(CoreConfig {
            clock: FakeClock::new(),
            ids: Arc::new(SeqIds::new()),
            test_parent_pid: None,
            ..CoreConfig::for_env(env.env.clone()).expect("core config")
        });
        let mut pipe = RawPipe::connect(&env);
        let early = pipe.call(method::PING, json!({}));
        assert_eq!(
            early["error"]["code"],
            rpc_code::HANDSHAKE_REQUIRED,
            "{early}"
        );
        let hello = pipe.hello(json!({}));
        assert_eq!(hello["result"]["status"], "ok", "{hello}");

        let calls = u64::try_from(crate::MAX_IN_FLIGHT_PER_CONN).unwrap();
        for n in 0..calls {
            let request = json!({
                "jsonrpc": "2.0", "id": 100 + n, "method": method::TOOLS_CALL,
                "params": {"name": "test.block", "arguments": {"gate": "held"},
                           "idempotency_key": format!("k{n}")},
            });
            pipe.send_line(&request.to_string());
        }
        let pong = pipe.call(method::PING, json!({}));
        assert_eq!(pong["result"], json!({"status": "ok"}), "{pong}");
        let bad = pipe.call(method::PING, json!({"extra": 1}));
        assert_eq!(bad["error"]["code"], rpc_code::INVALID_PARAMS, "{bad}");

        // The calls still answer once their gate opens.
        core.core().test_gates().open("held");
        let mut answered = 0;
        let deadline = Instant::now() + DEADLINE;
        while answered < calls {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = pipe.read_line(left).expect("every held call answers");
            let reply: Value = serde_json::from_str(&line).unwrap();
            if reply["result"]["status"] == "ok" {
                answered += 1;
            }
        }
    }

    #[test] // spec: QA-010, QA-012
    fn spawned_handler_panic_answers_core_bug() {
        let env = TestEnv::new();
        let _core = core_panicking_on(&env, method::TOOLS_LIST);
        let mut pipe = RawPipe::connect(&env);
        let hello = pipe.hello(json!({}));
        assert_eq!(hello["result"]["status"], "ok", "{hello}");

        let listed = pipe.call(method::TOOLS_LIST, json!({}));
        let result = &listed["result"];
        assert_eq!(result["status"], "error", "{listed}");
        assert_eq!(result["error"]["code"], "core.bug", "{listed}");
        assert_eq!(result["error"]["category"], "bug", "{listed}");
        assert_eq!(result["error"]["retry"], "never", "{listed}");

        // The connection still serves.
        let echo = pipe.tool("test.echo", json!({"text": "after"}), None);
        assert_eq!(echo["status"], "ok", "{echo}");
    }
}

/// `app/diagnostics.report`'s limit ([`AppReports`]), on the fake clock.
#[cfg(test)]
mod app_report_tests {
    use serde_json::json;

    use super::*;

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
