//! The bridge's background side (APP-024, APP-026, APP-029): a tokio runtime that owns the
//! [`Session`], runs every call, pumps the events through the throttle and hands what the GUI
//! must apply to the GUI thread. The GUI thread never waits on the core.
//!
//! - **Delivery** ([`Delivery`]). Everything for the GUI goes through one queue, applied in
//!   order on the GUI thread by the `Core` object (`CxxQtThread::queue`); a batch whose object
//!   is gone is dropped (APP-026). One batch is in Qt's queue at a time: what comes meanwhile
//!   waits here, and a frozen GUI makes it grow only up to 1,024 events or 64 MiB of them,
//!   past which the waiting events fold into one `resync_required` per topic (call outcomes are
//!   never dropped).
//! - **Calls.** Each `Core.call` mints its own idempotency key (`ik_…`) and trace id
//!   (`tr_<16 hex>`, ARCH-118) and makes one `tools/call`. The session never resends a call, and
//!   neither does this, with one exception: a call that returned `pending_confirmation` waits on
//!   its confirmation ([`PendingCall`]) and, once it is approved, is sent again **once** with its
//!   key, the retry token (APP-029). That resend is bound to the workspace the call was made in:
//!   after a switch it is not made, and the call ends with `confirm.expired`. A resend that gets
//!   `NotConnected` (nothing sent) or `Closed` (maybe sent) is made again on the next connection
//!   to that workspace, with the same key, at most [`RESEND_ATTEMPTS`] times in all: the core
//!   runs a key once. Once an attempt ended `Closed`, a later attempt that sends nothing ends
//!   the resend `Closed` too: the call may have run. `Core.appCall` and `Core.setWorkspace` are
//!   never sent again.
//! - **Bound calls.** Each `Core.call` and `Core.appCall` is bound to the workspace QML showed
//!   when it made the call (`Core` reads it on the GUI thread,
//!   [`ShownWorkspace`](crate::requests::ShownWorkspace)), and goes out only on a connection
//!   whose hello names that workspace ([`Session::call_tool_in`]). QML can lag the session by an
//!   answer or a batch at a switch, so a call it made for the workspace it still shows is
//!   refused before anything is sent, `core.unreachable`, instead of running in the other one.
//!   The resend is bound to the same workspace as the first send, after the rule above. The
//!   runtime's own calls (the read of a pending call's confirmation) are not bound.
//! - **Confirmations.** The session is always subscribed to `confirmations`, which the pending
//!   calls watch. A `resync_required` on it (a reconnect to another core, an overflow) makes a
//!   pending call read its own confirmation, `app/confirmation.get` by its id, so an answer
//!   given while the app was away is still found (Review Focus 1), wherever it would sit in the
//!   lists' pages. That read-only read is the one `app_call` the bridge makes again: after a
//!   failure, 1 s later at first, doubling to 30 s, until it is read. A protocol fault would
//!   only come again, so the call ends with it instead.
//! - **Events.** Each topic counts its QML subscribers ([`Runtime::subscribe`], [`Topics`]): the
//!   session subscribes it for the first and unsubscribes it after the last (`confirmations`
//!   never), so a panel that stops following a topic never stops another's events. A subscribe the
//!   session refused or timed out is sent again by the topic's next subscriber or on the next
//!   connection. The session's subscribes and unsubscribes go out one at a time, in the order QML
//!   made them, through one task, so an unsubscribe and a subscribe of the same topic in a row end
//!   subscribed. The followed topics' events reach QML through the throttle ([`Coalescer`],
//!   APP-027); a topic no longer followed loses its waiting update. While QML follows `*` (every
//!   topic, since `ALL_TOPICS_SINCE`: the event log), every event the session takes reaches it.
//!   When the session's subscribe of a topic comes back ok, `Core.topicSubscribed(topic)` says so
//!   ([`Delivery::Subscribed`]), and a later subscriber of a topic already answered is told at
//!   once: the event log reads its history only once its live events come. `confirmations` reaches
//!   QML only when QML subscribed to it. Before the throttle, each event goes through the
//!   live-preview feed ([`super::preview_feed`]), which takes a preview's frame out of it for the
//!   image provider.
//! - **App reports** (Appendix M "App reports"; QA-106, QA-118, PDF-R15). The newest runtime
//!   with a session is the link of the app's reporting path ([`crate::diagnostics`]): from any
//!   thread, the stall watchdog's included, a report joins the path's offline queue and the
//!   caller returns at once, never waiting on the session, the core or the GUI thread. One task
//!   on this runtime at a time sends the queue, in order, as `app/diagnostics.report`, while the
//!   connection is ready and shares `diagnostics.v1` ([`kick_reports`]); with no such connection
//!   the reports wait (at most 256, the oldest dropped and counted) and go when the connection
//!   is ready again ([`watch_state`]). The count of dropped reports goes to the app's log when
//!   the runtime reports went out on ends, at the app's shutdown ([`app_reports_dropped`]). A
//!   pass goes at once on a ready connection; otherwise it is kept (at most 64, one of each)
//!   and goes once the connection is ready, after the queued reports. A report or pass the
//!   lost or closed connection didn't take goes back; a report whose call failed otherwise
//!   isn't sent twice and is counted as dropped, in the next report's `offline_dropped` too
//!   ([`crate::diagnostics::lost`]). A frozen interface's report
//!   ([`frozen_report`]) is `ui.frozen` at the app's process, `process:lil-image`; the
//!   frozen-interface detector's heartbeat ([`frozen_heartbeat`]) is queued on this runtime
//!   itself ([`queue_report`]), and one queued before the connection is ready is sent once it
//!   is (one at most waits); with no runtime it is dropped and counted.
//! - **Not answering** (APP-034; Appendix M "Values", "App reports"; [`crate::answering`]). Each
//!   QML call (`Core.call`, its resend, `Core.appCall`, `Core.sheetShown`, `Core.addState`), and
//!   the confirmation read a call waiting for its confirmation makes, counts from when it is sent
//!   until the core answers it ([`Waiting`]); a long call ([`crate::answering::LONG_CALLS`])
//!   doesn't count for the age.
//!   While only long calls wait past [`crate::answering::OLDEST_CALL`], a probe goes every
//!   [`crate::answering::OLDEST_CALL`] (`probe_once`, PDF-R22), counted as a call: `caps.get`
//!   ([`PROBE_TOOL`], lil-protocol's, which the core knows too) through the core's dispatcher,
//!   or `tools/list` on a core without `caps.v1`, which the connection's request task answers
//!   from the registry, outside the dispatcher.
//!   While one waits, and while the core doesn't answer, a task on this runtime
//!   ([`watch_answers`]) pings the core (`core/ping`, only to a core that shares
//!   `diagnostics.v1`) every 5 s, one at a time, each given 3 s. The oldest call waiting 15 s, or
//!   2 pings in a row missed, is "Not answering": the connection reads `not_answering`
//!   ([`NOT_ANSWERING`]) while the session stays ready, so everything that waits for `ready`
//!   (the controls that need the core, the models, the banner and the top bar) acts as on
//!   connection loss, and the calls already sent keep waiting for their answers. Once the core
//!   answers again it reads `ready`, and `core.not_answering` is queued on the reporting path
//!   ([`not_answering_report`]), so it goes to the core that answered. A connection that ends
//!   first (lost, left, or another core's) ends the silence: the app's log has it, no report.
//!   Time in which the app itself didn't run (the PC slept) counts for nothing (`answers_now`).
//! - **Shutdown.** Dropping the runtime (`Core.endSession`) first gives the reports queued, when
//!   it is their link and its connection takes them, at most [`CLOSE_FLUSH`] to go
//!   ([`flush_before_end`]); then its tasks get 100 ms to end, and the session is dropped with
//!   the last of them, which closes its connection. What is still unsent at close is written
//!   for the next start ([`crate::diagnostics::save_unsent`]).
//!
//! [`PROBE_TOOL`]: lil_protocol::PROBE_TOOL

// `ClientError::Refused` carries the core's `ErrorBody` by value, as in lil-client itself.
#![allow(clippy::result_large_err)]

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use lil_client::session::{Session, SessionState, UnavailableCause};
use lil_client::{ClientConfig, ClientError};
use lil_protocol::codes::{APP_CORE_CALL_FAILED, CONFIRM_EXPIRED, PARAMS_INVALID};
use lil_protocol::{
    ALL_TOPICS, CLIENT_QUEUE, ErrorBody, EventKind, EventParams, HelloResult, NO_WORKSPACE,
    Outcome, ToolOutput,
};
use serde_json::{Map, Value, json};
use tokio::sync::{Notify, broadcast, mpsc};
use tokio::task::AbortHandle;

use crate::answering::{Answering, Limits, is_long};
use crate::requests::{client_error, named};
use crate::retry::{CONFIRMATIONS, PendingCall, PendingStep};
use crate::session_run;
use crate::throttle::Coalescer;
use crate::topics::Topics;

mod answers;
mod reports;
#[cfg(test)]
mod tests;

pub use answers::not_answering_report;
pub use reports::{app_reports_dropped, frozen_heartbeat, frozen_report, queue_report};

use answers::{Waiting, log_unanswered, watch_answers};
use reports::{kick_reports, link_reports, report_link, reporting_session, unlink_reports};

/// How many times an approved call is sent with its retry token before it ends
/// `core.unreachable`: each time the connection was lost before an answer.
pub const RESEND_ATTEMPTS: u32 = 3;
/// Events waiting for the GUI before they fold into resyncs, as the session's own backlog.
const GUI_EVENTS_MAX: usize = CLIENT_QUEUE;
const GUI_EVENT_BYTES_MAX: usize = 64 * 1024 * 1024;
/// A pending call whose read of its confirmation failed tries again after this, doubling
/// up to [`SNAPSHOT_RETRY_MAX`].
const SNAPSHOT_RETRY_FIRST: Duration = Duration::from_secs(1);
const SNAPSHOT_RETRY_MAX: Duration = Duration::from_secs(30);
/// How long a dropped runtime waits for its tasks.
const SHUTDOWN_WAIT: Duration = Duration::from_millis(100);
/// How often the pump forgets the throttle's idle streams.
const PRUNE_EVERY: Duration = Duration::from_secs(10);
/// What `confirmations` events a pending call can fall behind by before it reads the list.
const CONFIRMATIONS_BUFFER: usize = 256;

/// Every update is a single step, so the data stays consistent after a panic.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What the GUI thread applies to the `Core` object.
#[derive(Debug, Clone)]
pub enum Delivery {
    /// The connection changed (APP-028's properties).
    State(StateView),
    /// A request finished ok: its result as JSON.
    Finished { id: String, json: String },
    /// A request failed: its error body as JSON.
    Failed { id: String, json: String },
    /// A request got `pending_confirmation`: the pending confirmation as JSON. `open`: the
    /// request stays open for its automatic retry (a tool call); else it has ended.
    Pending {
        id: String,
        json: String,
        open: bool,
    },
    /// An event of a topic QML follows.
    Event(EventParams),
    /// The session's subscribe of a topic QML follows came back ok (`Core.topicSubscribed`):
    /// the core sends its events from now on.
    Subscribed(String),
}

/// The shell's words for a hello refused over its workspace (`refused` with a `workspace.*`
/// code): the top bar's connection label and the banner's lead, which the core's reason follows.
/// `Core.unavailable` carries them as `label` and `lead`.
pub const REFUSED_WORKSPACE_LABEL: &str = "Workspace refused";
pub const REFUSED_WORKSPACE_LEAD: &str = "The core refused this workspace";
/// The same words for every other cause.
pub const UNAVAILABLE_LABEL: &str = "Core unavailable";
pub const UNAVAILABLE_LEAD: &str = "The core isn't available";
/// The connection while it is ready and its core doesn't answer (module docs, "Not answering").
pub const NOT_ANSWERING: &str = "not_answering";

/// The `Core` properties a session state sets; `None` leaves one as it is.
#[derive(Debug, Clone, PartialEq)]
pub struct StateView {
    /// `connecting`, `ready`, `not_answering` (ready, its core not answering: module docs),
    /// `reconnecting`, `incompatible` or `unavailable`.
    pub connection: &'static str,
    pub core_protocol: Option<String>,
    /// The connection is ready and its core takes the topic `*` (`takes_all_topics`).
    pub takes_all_topics: bool,
    /// The `build_id` of the core's hello.
    pub core_build_id: Option<String>,
    /// The `instance_id` of the core's hello: another one is a restarted core, whose calls
    /// still open on the one before ended with it.
    pub core_instance: Option<String>,
    /// The hello's workspace as JSON (`None` inside: no workspace).
    pub workspace: Option<Option<String>>,
    /// While unavailable, why as JSON: `{reason, cause, code?, retry?, label, lead}`.
    pub unavailable: Option<String>,
    /// On `ready`, the connection's warning that its core didn't prove it holds its pipe
    /// (`Session::proof_warning`, ARCH-027), empty when it did.
    pub proof_warning: Option<String>,
}

impl StateView {
    pub fn of(state: &SessionState) -> StateView {
        let only = |connection| StateView {
            connection,
            core_protocol: None,
            takes_all_topics: false,
            core_build_id: None,
            core_instance: None,
            workspace: None,
            unavailable: None,
            proof_warning: None,
        };
        match state {
            SessionState::Connecting => only("connecting"),
            SessionState::Reconnecting { .. } => only("reconnecting"),
            SessionState::Unavailable { reason, cause } => StateView {
                unavailable: Some(unavailable_json(reason, cause)),
                ..only("unavailable")
            },
            SessionState::Incompatible { core_protocol } => StateView {
                connection: "incompatible",
                core_protocol: Some(core_protocol.clone()),
                takes_all_topics: false,
                // No hello: the build of the core before this one is no longer the core's.
                core_build_id: Some(String::new()),
                core_instance: Some(String::new()),
                workspace: None,
                unavailable: None,
                proof_warning: None,
            },
            SessionState::Ready(hello) => StateView {
                connection: "ready",
                core_protocol: Some(hello.protocol.clone()),
                takes_all_topics: lil_protocol::takes_all_topics(&hello.protocol),
                core_build_id: Some(hello.build_id.clone()),
                core_instance: Some(hello.instance_id.clone()),
                workspace: Some(hello.workspace.as_ref().map(to_json)),
                unavailable: None,
                // The session's, set by `watch_state`.
                proof_warning: Some(String::new()),
            },
        }
    }
}

/// Hands a batch to the GUI thread; `Err` once its object is gone.
pub type PostFn = dyn Fn(Vec<Delivery>) -> Result<(), ()> + Send + Sync;

/// The GUI queue (module docs, "Delivery").
struct GuiOut {
    post: Box<PostFn>,
    state: Mutex<GuiState>,
    /// Woken when the GUI applied a batch and more waits.
    more: Notify,
}

#[derive(Default)]
struct GuiState {
    waiting: VecDeque<Delivery>,
    events: usize,
    event_bytes: usize,
    in_flight: bool,
    gone: bool,
}

impl GuiOut {
    fn push(&self, delivery: Delivery) {
        let batch = {
            let mut st = lock(&self.state);
            if st.gone {
                return;
            }
            if let Delivery::Event(ev) = &delivery {
                st.events += 1;
                st.event_bytes += event_bytes(ev);
            }
            st.waiting.push_back(delivery);
            if st.events > GUI_EVENTS_MAX || st.event_bytes > GUI_EVENT_BYTES_MAX {
                fold(&mut st);
            }
            if st.in_flight {
                return;
            }
            st.in_flight = true;
            take(&mut st)
        };
        self.send(batch);
    }

    /// The GUI applied a batch (on the GUI thread): the next one goes from the flusher.
    fn drained(&self) {
        let mut st = lock(&self.state);
        if st.waiting.is_empty() {
            st.in_flight = false;
        } else {
            drop(st);
            self.more.notify_one();
        }
    }

    /// Sends what waits (the flusher, after [`GuiOut::drained`]).
    fn flush(&self) {
        let batch = {
            let mut st = lock(&self.state);
            if st.gone {
                return;
            }
            if st.waiting.is_empty() {
                st.in_flight = false;
                return;
            }
            take(&mut st)
        };
        self.send(batch);
    }

    fn send(&self, batch: Vec<Delivery>) {
        if (self.post)(batch).is_err() {
            // The object is gone (APP-026): nothing is delivered again.
            let mut st = lock(&self.state);
            st.gone = true;
            st.waiting.clear();
        }
    }
}

fn take(st: &mut GuiState) -> Vec<Delivery> {
    st.events = 0;
    st.event_bytes = 0;
    st.waiting.drain(..).collect()
}

/// The waiting events give way to one `resync_required` per topic at its newest seq, after
/// every other delivery (which are never dropped).
fn fold(st: &mut GuiState) {
    let mut newest: BTreeMap<String, u64> = BTreeMap::new();
    st.waiting.retain(|d| match d {
        Delivery::Event(ev) => {
            newest.insert(ev.topic.clone(), ev.seq);
            false
        }
        _ => true,
    });
    st.events = newest.len();
    st.event_bytes = 0;
    for (topic, seq) in newest {
        let ev = EventParams {
            topic,
            seq,
            kind: EventKind::ResyncRequired,
            data: Value::Null,
            v: None,
            span: None,
        };
        st.event_bytes += event_bytes(&ev);
        st.waiting.push_back(Delivery::Event(ev));
    }
}

/// What an event weighs here: its topic and its data as JSON, counted without a copy.
fn event_bytes(ev: &EventParams) -> usize {
    /// Counts what is written, keeping nothing.
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 += buf.len();
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    // Writing a `Value` to a writer that never fails can't fail.
    let _ = serde_json::to_writer(&mut count, &ev.data);
    ev.topic.len() + count.0
}

/// A change to the session's topics, in QML's order.
enum TopicEdit {
    /// With the generation `Topics::subscribe` gave it.
    Subscribe(String, u64),
    Unsubscribe(String),
}

fn to_json<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).expect("protocol values serialise")
}

/// What the runtime's tasks share.
struct Shared {
    session: Option<Session>,
    gui: GuiOut,
    /// The topics QML follows, with how many subscribers each has.
    qml_topics: Mutex<Topics>,
    /// The session's topic changes, to the one task that makes them in order.
    edits: mpsc::UnboundedSender<TopicEdit>,
    /// Topics no longer followed, for the pump's throttle to forget.
    forgotten: mpsc::UnboundedSender<String>,
    /// The `confirmations` events, for the pending calls.
    confirmations: broadcast::Sender<EventParams>,
    /// Whether the core answers (module docs, "Not answering").
    answers: Answers,
}

/// The calls and pings "Not answering" is told by, and the wake of their watcher.
struct Answers {
    state: Mutex<Answering>,
    /// A call started or a ping ended: [`watch_answers`] looks again.
    wake: Notify,
}

impl Answers {
    fn new(limits: Limits) -> Answers {
        Answers {
            state: Mutex::new(Answering::new(limits)),
            wake: Notify::new(),
        }
    }
}

impl Shared {
    fn session(&self) -> Result<&Session, ClientError> {
        self.session.as_ref().ok_or(ClientError::NotConnected)
    }

    /// Whether QML follows `topic`, by name or through `*`.
    fn follows(&self, topic: &str) -> bool {
        let topics = lock(&self.qml_topics);
        topics.follows(topic) || topics.follows(ALL_TOPICS)
    }
}

/// The background runtime (module docs). Dropping it ends the session and every call.
pub struct Runtime {
    rt: Option<tokio::runtime::Runtime>,
    shared: Option<Arc<Shared>>,
}

impl Runtime {
    /// Starts the runtime, and the session when `cfg` is given (without one, every call fails
    /// `core.unreachable` and the connection stays `unavailable`). `post` hands batches to the
    /// GUI thread.
    ///
    /// # Errors
    /// When the runtime's threads can't be started.
    pub fn start(cfg: Option<ClientConfig>, post: Box<PostFn>) -> std::io::Result<Runtime> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("lil-core-session")
            .enable_all()
            .build()?;
        let session = cfg.map(|cfg| {
            let _entered = rt.enter();
            Session::start(cfg, vec![CONFIRMATIONS.to_string()])
        });
        let (confirmations, _) = broadcast::channel(CONFIRMATIONS_BUFFER);
        let (edits, edits_rx) = mpsc::unbounded_channel();
        let (forgotten, forgotten_rx) = mpsc::unbounded_channel();
        let shared = Arc::new(Shared {
            session,
            gui: GuiOut {
                post,
                state: Mutex::new(GuiState::default()),
                more: Notify::new(),
            },
            qml_topics: Mutex::new(Topics::new()),
            edits,
            forgotten,
            confirmations,
            answers: Answers::new(Limits::SPEC),
        });
        match &shared.session {
            Some(session) => {
                rt.spawn(watch_state(shared.clone(), session.state()));
                rt.spawn(watch_answers(shared.clone()));
                rt.spawn(pump(shared.clone(), session.events(), forgotten_rx));
                rt.spawn(edit_topics(shared.clone(), edits_rx));
                link_reports(rt.handle().clone(), &shared);
            }
            None => shared.gui.push(Delivery::State(StateView {
                connection: "unavailable",
                core_protocol: None,
                takes_all_topics: false,
                core_build_id: None,
                core_instance: None,
                workspace: Some(None),
                unavailable: Some(
                    json!({"reason": "This process has no core session.", "cause": "other",
                           "label": UNAVAILABLE_LABEL, "lead": UNAVAILABLE_LEAD})
                    .to_string(),
                ),
                proof_warning: None,
            })),
        }
        rt.spawn(flusher(shared.clone()));
        Ok(Runtime {
            rt: Some(rt),
            shared: Some(shared),
        })
    }

    fn rt(&self) -> &tokio::runtime::Runtime {
        self.rt.as_ref().expect("the runtime lives until drop")
    }

    fn shared(&self) -> &Arc<Shared> {
        self.shared.as_ref().expect("the runtime lives until drop")
    }

    /// `Core.call`: `tools/call` of `tool` with `args_json` (a JSON object, or empty for
    /// none), its outcome delivered for `id`. It is bound to `workspace`, the workspace QML
    /// showed (`None`: none; module docs, "Bound calls").
    pub fn call(
        &self,
        id: String,
        tool: String,
        args_json: &str,
        workspace: Option<String>,
    ) -> Option<AbortHandle> {
        let args = match parse_object(args_json) {
            Ok(args) => args,
            Err(why) => {
                self.fail(id, &why);
                return None;
            }
        };
        let shared = self.shared().clone();
        Some(
            self.rt()
                .spawn(tool_call(shared, id, tool, args, workspace))
                .abort_handle(),
        )
    }

    /// `Core.appCall`: the `app/*` method `method` with `params_json`, never sent again, bound
    /// to `workspace` as [`Runtime::call`] is.
    pub fn app_call(
        &self,
        id: String,
        method: String,
        params_json: &str,
        workspace: Option<String>,
    ) -> Option<AbortHandle> {
        let params = match parse_object(params_json) {
            Ok(params) => Value::Object(params),
            Err(why) => {
                self.fail(id, &why);
                return None;
            }
        };
        let shared = self.shared().clone();
        Some(
            self.rt()
                .spawn(app_call(shared, id, method, params, workspace))
                .abort_handle(),
        )
    }

    /// `Core.sheetShown`: `backup/sheet_shown` for `destination`, never sent again, bound to
    /// `workspace` as [`Runtime::call`] is, so it goes on the connection that got the add's
    /// answer.
    pub fn sheet_shown(
        &self,
        id: String,
        destination: String,
        workspace: Option<String>,
    ) -> Option<AbortHandle> {
        let shared = self.shared().clone();
        Some(
            self.rt()
                .spawn(sheet_shown(shared, id, destination, workspace))
                .abort_handle(),
        )
    }

    /// `Core.addState`: `backup/add_state` for `destination`, bound to `workspace` as
    /// [`Runtime::call`] is, answered once.
    pub fn add_state(
        &self,
        id: String,
        destination: String,
        workspace: Option<String>,
    ) -> Option<AbortHandle> {
        let shared = self.shared().clone();
        Some(
            self.rt()
                .spawn(add_state(shared, id, destination, workspace))
                .abort_handle(),
        )
    }

    /// `Core.setWorkspace`: a new hello naming the workspace `ws` (P4a-R34); the hello, or
    /// the refusal (`workspace.unsupported`), is delivered for `id`.
    pub fn set_workspace(&self, id: String, ws: String) -> Option<AbortHandle> {
        let shared = self.shared().clone();
        let task = async move {
            let outcome = match shared.session() {
                Ok(session) => session.set_workspace(&ws).await,
                Err(e) => Err(e),
            };
            let delivery = match outcome {
                Ok(hello) => Delivery::Finished {
                    id,
                    json: to_json(&hello),
                },
                Err(e) => Delivery::Failed {
                    id,
                    json: to_json(&client_error(&e, &lil_client::mint_id("t"))),
                },
            };
            shared.gui.push(delivery);
        };
        Some(self.rt().spawn(task).abort_handle())
    }

    /// `Core.useDefaultWorkspace`: a new hello on what `suite.toml` names as the default now, or
    /// on none when there is no usable default. Its outcome is delivered for `id`.
    pub fn use_default_workspace(&self, id: String) -> Option<AbortHandle> {
        let shared = self.shared().clone();
        let task = async move {
            let outcome = match shared.session() {
                Ok(session) => {
                    let env = session.env();
                    let ws = tokio::task::spawn_blocking(move || {
                        lil_client::resolve_default_workspace(&env)
                            .map_or_else(|_| NO_WORKSPACE.to_string(), |ws| ws.id)
                    })
                    .await
                    .unwrap_or_else(|_| NO_WORKSPACE.to_string());
                    session.set_workspace(&ws).await
                }
                Err(e) => Err(e),
            };
            let delivery = match outcome {
                Ok(hello) => Delivery::Finished {
                    id,
                    json: to_json(&hello),
                },
                Err(e) => Delivery::Failed {
                    id,
                    json: to_json(&client_error(&e, &lil_client::mint_id("t"))),
                },
            };
            shared.gui.push(delivery);
        };
        Some(self.rt().spawn(task).abort_handle())
    }

    /// Delivers `params.invalid` for `id`: its arguments weren't a JSON object.
    fn fail(&self, id: String, why: &str) {
        let error = ErrorBody::new(&PARAMS_INVALID, why, lil_client::mint_id("t"));
        self.shared().gui.push(Delivery::Failed {
            id,
            json: to_json(&error),
        });
    }

    /// One more QML subscriber of `topic`; the first makes the session subscribe it (live
    /// events only; module docs, "Events").
    pub fn subscribe(&self, topic: String) {
        let (send, answered) = {
            let mut topics = lock(&self.shared().qml_topics);
            let send = topics.subscribe(&topic);
            if let Some(generation) = send
                && topic == CONFIRMATIONS
            {
                // The session always holds it.
                topics.answered(&topic, generation);
            }
            (send, topics.is_answered(&topic))
        };
        if answered {
            // A later subscriber of a topic the session holds: told at once, as the first was.
            self.shared().gui.push(Delivery::Subscribed(topic));
        } else if let Some(generation) = send {
            // The editor task ends only with the runtime.
            let _ = self
                .shared()
                .edits
                .send(TopicEdit::Subscribe(topic, generation));
        }
    }

    /// One QML subscriber of `topic` fewer; after the last the session unsubscribes it, except
    /// `confirmations`, which the pending calls watch. An unsubscribe of a topic QML doesn't
    /// follow does nothing.
    pub fn unsubscribe(&self, topic: String) {
        let last = lock(&self.shared().qml_topics).unsubscribe(&topic);
        if last {
            let _ = self.shared().forgotten.send(topic.clone());
            if topic != CONFIRMATIONS {
                let _ = self.shared().edits.send(TopicEdit::Unsubscribe(topic));
            }
        }
    }

    /// `Session::retry_now` (the Unavailable banner's "Try again").
    pub fn retry_now(&self) {
        if let Some(session) = &self.shared().session {
            session.retry_now();
        }
    }

    /// The session's last seq of `topic`, if it has one.
    pub fn last_seq(&self, topic: &str) -> Option<u64> {
        self.shared().session.as_ref()?.last_seq(topic)
    }

    /// The GUI thread applied a batch.
    pub fn drained(&self) {
        self.shared().gui.drained();
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        let Some(rt) = self.rt.take() else { return };
        if let Some(shared) = &self.shared {
            flush_before_end(shared, CLOSE_FLUSH);
        }
        {
            // Dropped inside the runtime's context: the tasks hold the rest of `Shared`.
            let _entered = rt.enter();
            if let Some(shared) = self.shared.take() {
                unlink_reports(&shared);
                lock(&shared.gui.state).gone = true;
                drop(shared);
            }
        }
        // The tasks end, and the last one drops the session, closing its connection, within a
        // short bound: the GUI thread never waits on the core itself (APP-024).
        rt.shutdown_timeout(SHUTDOWN_WAIT);
    }
}

/// The longest the session's end waits for the reports queued to go (module docs, "App
/// reports"); what is left is written for the next start at close
/// ([`crate::diagnostics::save_unsent`]).
pub const CLOSE_FLUSH: Duration = Duration::from_millis(250);

/// Before `shared`'s session ends: when it is the reports' link and takes reports, the reports
/// queued, and the one on its way, get at most `within` to go. Returns at once when none
/// waits; never waits on anything else.
fn flush_before_end(shared: &Arc<Shared>, within: Duration) {
    let linked =
        report_link().is_some_and(|(_, linked)| Weak::ptr_eq(&linked, &Arc::downgrade(shared)));
    if !linked || reporting_session(shared).is_none() || !crate::diagnostics::waiting() {
        return;
    }
    kick_reports();
    let deadline = Instant::now() + within;
    while crate::diagnostics::waiting() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// An object of JSON text; empty text is an empty object.
fn parse_object(text: &str) -> Result<Map<String, Value>, String> {
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err("The arguments must be a JSON object.".to_string()),
        Err(e) => Err(format!("The arguments aren't valid JSON: {e}")),
    }
}

/// [`StateView::unavailable`].
fn unavailable_json(reason: &str, cause: &UnavailableCause) -> String {
    let mut out = json!({"reason": reason});
    out["cause"] = json!(match cause {
        UnavailableCause::StartFailed(_) => "start_failed",
        UnavailableCause::CannotStart => "cannot_start",
        UnavailableCause::Untrusted => "untrusted",
        UnavailableCause::Refused(_) => "refused",
        UnavailableCause::Other => "other",
    });
    let (mut label, mut lead) = (UNAVAILABLE_LABEL, UNAVAILABLE_LEAD);
    if let UnavailableCause::Refused(error) = cause {
        // The core's own words name the fix.
        out["reason"] = json!(error.message);
        out["code"] = json!(error.code);
        out["retry"] = serde_json::to_value(error.retry).unwrap_or(Value::Null);
        // As `CoreGate.refusedWorkspace` tells it.
        if error.code.starts_with("workspace.") {
            (label, lead) = (REFUSED_WORKSPACE_LABEL, REFUSED_WORKSPACE_LEAD);
        }
    }
    out["label"] = json!(label);
    out["lead"] = json!(lead);
    out.to_string()
}

/// The workspace id a hello names (`none` for none).
fn workspace_of(hello: &HelloResult) -> String {
    hello
        .workspace
        .as_ref()
        .map_or_else(|| NO_WORKSPACE.to_string(), |w| w.id.clone())
}

/// The workspace of the current connection, if the session is ready.
fn ready_workspace(state: &SessionState) -> Option<String> {
    match state {
        SessionState::Ready(hello) => Some(workspace_of(hello)),
        _ => None,
    }
}

/// Makes QML's topic changes on the session, one at a time, in order (module docs, "Events").
async fn edit_topics(shared: Arc<Shared>, mut edits: mpsc::UnboundedReceiver<TopicEdit>) {
    let Some(session) = shared.session.as_ref() else {
        return;
    };
    while let Some(edit) = edits.recv().await {
        match edit {
            TopicEdit::Subscribe(topic, generation) => {
                let at = crate::diagnostics::At::process("topics.subscribe");
                let result = session.subscribe(vec![topic.clone()]).await;
                if result.is_ok() {
                    crate::diagnostics::passed(&APP_CORE_CALL_FAILED, &at);
                    if lock(&shared.qml_topics).answered(&topic, generation) {
                        shared.gui.push(Delivery::Subscribed(topic.clone()));
                    }
                }
                if let Err(e) = result {
                    // The session dropped it; QML still follows it, so its next subscriber, or
                    // the next connection, sends it again.
                    tracing::warn!(topic, error = %e, "the subscribe failed");
                    crate::diagnostics::report(
                        &APP_CORE_CALL_FAILED,
                        &at,
                        "A panel's subscribe to the core's events failed.",
                        json!({"topic": topic_kind(&topic), "error": error_kind(&e)}),
                    );
                    lock(&shared.qml_topics).failed(&topic, generation);
                }
            }
            TopicEdit::Unsubscribe(topic) => {
                let at = crate::diagnostics::At::process("topics.unsubscribe");
                if let Err(e) = session.unsubscribe(vec![topic.clone()]).await {
                    tracing::warn!(topic, error = %e, "the unsubscribe failed");
                    crate::diagnostics::report(
                        &APP_CORE_CALL_FAILED,
                        &at,
                        "A panel's unsubscribe from the core's events failed.",
                        json!({"topic": topic_kind(&topic), "error": error_kind(&e)}),
                    );
                } else {
                    crate::diagnostics::passed(&APP_CORE_CALL_FAILED, &at);
                }
            }
        }
    }
}

/// A topic's kind for a report: the part before a per-id topic's `:` (`job` of `job:<id>`), so
/// no id is sent.
fn topic_kind(topic: &str) -> &str {
    topic.split(':').next().unwrap_or(topic)
}

/// A client error's kind for a report, never its text: the core's code when it refused.
fn error_kind(e: &ClientError) -> String {
    match e {
        ClientError::Refused(body) => body.code.clone(),
        ClientError::Timeout => "timeout".into(),
        ClientError::Closed => "closed".into(),
        ClientError::NotConnected => "not_connected".into(),
        ClientError::Protocol(_) => "protocol".into(),
        ClientError::Io(e) => format!("io:{:?}", e.kind()),
        _ => "other".into(),
    }
}

async fn flusher(shared: Arc<Shared>) {
    loop {
        shared.gui.more.notified().await;
        shared.gui.flush();
    }
}

async fn watch_state(shared: Arc<Shared>, mut state: tokio::sync::watch::Receiver<SessionState>) {
    /// The most of a reason the log keeps: it can hold a server's words.
    const REASON_LOGGED: usize = 2000;
    // The session of the connection last seen ready: another one is a new connection.
    let mut last_session: Option<String> = None;
    loop {
        let st = {
            let st = state.borrow_and_update();
            // Once per change, so the app's log says why. A session's connection carries no deny
            // token (`single_instance::send_deny` has its own), and the cut holds if that changes.
            if let SessionState::Unavailable { reason, .. } = &*st {
                let reason = crate::args::shown_outside(reason, REASON_LOGGED);
                tracing::warn!(reason, "the core isn't available");
            }
            st.clone()
        };
        let session = match &st {
            SessionState::Ready(hello) => Some(hello.session_id.clone()),
            _ => None,
        };
        // Leaving a ready connection, or one replaced by another: a connection that becomes
        // ready after one that wasn't ended its predecessor when that one left, and the calls
        // QML made on it since must count.
        if last_session.is_some() && session != last_session {
            connection_ended(&shared);
        }
        last_session = session;
        let ready = last_session.is_some();
        if let SessionState::Ready(hello) = &st {
            session_run::run().core_ready(&hello.instance_id, &hello.build_id);
        }
        push_state(&shared, &st);
        if ready {
            // A new connection: the reports that waited for one go (module docs, "App reports").
            kick_reports();
            // A new connection: the subscribes that failed are sent again.
            let unheld = lock(&shared.qml_topics).unheld();
            for (topic, generation) in unheld {
                if topic != CONFIRMATIONS {
                    let _ = shared.edits.send(TopicEdit::Subscribe(topic, generation));
                }
            }
        }
        if state.changed().await.is_err() {
            return;
        }
    }
}

/// Hands the GUI the view of `st`: `not_answering` while it is ready and its core doesn't answer
/// (module docs, "Not answering"). Under the answers' lock, so the views reach the GUI in the
/// order of what they read.
fn push_state(shared: &Shared, st: &SessionState) {
    let answers = lock(&shared.answers.state);
    let mut view = StateView::of(st);
    if matches!(st, SessionState::Ready(_)) {
        // The session holds the connection before it says it is ready.
        view.proof_warning = Some(
            shared
                .session
                .as_ref()
                .and_then(Session::proof_warning)
                .unwrap_or_default(),
        );
        if answers.not_answering() {
            view.connection = NOT_ANSWERING;
        }
    }
    shared.gui.push(Delivery::State(view));
}

/// The session's connection ended (lost, left, or replaced by another): its calls and pings
/// count no more, and a silence its core never answered goes to the app's log, not to the next
/// core (Appendix M "App reports").
fn connection_ended(shared: &Shared) {
    let unanswered = lock(&shared.answers.state).lost(Instant::now());
    if let Some(u) = unanswered {
        log_unanswered(
            u,
            "the core didn't answer before its connection ended; not reported",
        );
    }
}

/// The event pump: every session event to the pending calls (`confirmations`) and, through
/// the throttle, to QML (module docs).
async fn pump(
    shared: Arc<Shared>,
    mut events: mpsc::Receiver<EventParams>,
    mut forgotten: mpsc::UnboundedReceiver<String>,
) {
    let mut throttle = Coalescer::new();
    let mut next_prune = std::time::Instant::now() + PRUNE_EVERY;
    loop {
        let now = std::time::Instant::now();
        if now >= next_prune {
            throttle.prune(now);
            next_prune = now + PRUNE_EVERY;
        }
        let due = throttle.next_due();
        let wake = async {
            match due {
                Some(at) => tokio::time::sleep_until(tokio::time::Instant::from_std(at)).await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            ev = events.recv() => {
                let Some(ev) = ev else { return };
                if ev.topic == CONFIRMATIONS {
                    // No pending call listens: nothing to tell.
                    let _ = shared.confirmations.send(ev.clone());
                }
                if !shared.follows(&ev.topic) {
                    continue;
                }
                let mut ev = ev;
                super::preview_feed::on_event(&mut ev);
                for ev in throttle.push(ev, std::time::Instant::now()) {
                    shared.gui.push(Delivery::Event(ev));
                }
            }
            () = wake => {
                for ev in throttle.due(std::time::Instant::now()) {
                    if shared.follows(&ev.topic) {
                        shared.gui.push(Delivery::Event(ev));
                    }
                }
            }
            Some(topic) = forgotten.recv() => {
                throttle.forget(&topic);
                super::preview_feed::forgotten(&topic);
            }
        }
    }
}

/// One `Core.appCall`, bound to `expected` (module docs, "Bound calls").
async fn app_call(
    shared: Arc<Shared>,
    id: String,
    method: String,
    params: Value,
    expected: Option<String>,
) {
    let trace = lil_client::mint_id("t");
    let outcome = match shared.session() {
        Ok(session) => {
            let waiting = Waiting::start(&shared, false);
            let outcome = session
                .app_call_in(expected.as_deref(), &method, params)
                .await;
            waiting.ended(&outcome);
            outcome
        }
        Err(e) => Err(e),
    };
    shared.gui.push(answered(id, outcome, &trace));
}

/// The delivery of a request answered once, never sent again (`Core.appCall`,
/// `Core.sheetShown`, `Core.addState`): `outcome`, or the client's error under `trace`.
fn answered<T: serde::Serialize>(
    id: String,
    outcome: Result<Outcome<T>, ClientError>,
    trace: &str,
) -> Delivery {
    match outcome {
        Ok(Outcome::Ok(v)) => Delivery::Finished {
            id,
            json: to_json(&v),
        },
        Ok(Outcome::Error { error }) => Delivery::Failed {
            id,
            json: to_json(&named(error)),
        },
        Ok(Outcome::PendingConfirmation(p)) => Delivery::Pending {
            id,
            json: to_json(&p),
            open: false,
        },
        Err(e) => Delivery::Failed {
            id,
            json: to_json(&client_error(&e, trace)),
        },
    }
}

/// One `Core.sheetShown`, bound to `expected` (module docs, "Bound calls").
async fn sheet_shown(
    shared: Arc<Shared>,
    id: String,
    destination: String,
    expected: Option<String>,
) {
    let trace = lil_client::mint_id("t");
    let outcome = match shared.session() {
        Ok(session) => {
            let waiting = Waiting::start(&shared, false);
            let outcome = session
                .backup_sheet_shown_in(expected.as_deref(), &destination)
                .await;
            waiting.ended(&outcome);
            outcome
        }
        Err(e) => Err(e),
    };
    shared.gui.push(answered(id, outcome, &trace));
}

/// One `Core.addState`, bound to `expected` (module docs, "Bound calls").
async fn add_state(shared: Arc<Shared>, id: String, destination: String, expected: Option<String>) {
    let trace = lil_client::mint_id("t");
    let outcome = match shared.session() {
        Ok(session) => {
            let waiting = Waiting::start(&shared, false);
            let outcome = session
                .backup_add_state_in(expected.as_deref(), &destination)
                .await;
            waiting.ended(&outcome);
            outcome
        }
        Err(e) => Err(e),
    };
    shared.gui.push(answered(id, outcome, &trace));
}

/// One `Core.call`, bound to `expected` (module docs, "Bound calls"), its automatic retry
/// included (module docs, "Calls").
async fn tool_call(
    shared: Arc<Shared>,
    id: String,
    tool: String,
    args: Map<String, Value>,
    expected: Option<String>,
) {
    let key = lil_client::mint_id("ik");
    let trace = lil_client::mint_id("tr");
    tracing::debug!(request = %id, tool, trace_id = %trace, "tools/call");
    let Ok(session) = shared.session() else {
        let error = client_error(&ClientError::NotConnected, &trace);
        shared.gui.push(Delivery::Failed {
            id,
            json: to_json(&error),
        });
        return;
    };
    // Subscribed before the call, so no answer to its confirmation can be missed.
    let mut confirmations = shared.confirmations.subscribe();
    let workspace = ready_workspace(&session.state().borrow());
    let waiting = Waiting::start(
        &shared,
        is_long(&tool, args.get("fix").and_then(Value::as_str)),
    );
    let mut outcome = session
        .call_tool_in(
            expected.as_deref(),
            &tool,
            args.clone(),
            Some(key),
            Some(trace.clone()),
        )
        .await;
    waiting.ended(&outcome);
    let mut resent: BTreeSet<String> = BTreeSet::new();
    loop {
        let pending = match outcome {
            Ok(Outcome::PendingConfirmation(pending)) => pending,
            done => {
                shared.gui.push(finished(id, done, &trace));
                return;
            }
        };
        if resent.contains(&pending.confirmation_id) {
            // Approved and sent once already: never a second time.
            let error = ErrorBody::new(
                &CONFIRM_EXPIRED,
                "The core asked for the same confirmation again after it was approved; the \
                 call wasn't sent again.",
                trace.clone(),
            );
            shared.gui.push(Delivery::Failed {
                id,
                json: to_json(&error),
            });
            return;
        }
        shared.gui.push(Delivery::Pending {
            id: id.clone(),
            json: to_json(&pending),
            open: true,
        });
        // The workspace the call was made in: the connection's when it was sent.
        let Some(workspace) = workspace
            .clone()
            .or_else(|| ready_workspace(&session.state().borrow()))
        else {
            shared.gui.push(settled(id, left_workspace(&trace), &trace));
            return;
        };
        let call = PendingCall::new(pending.confirmation_id.clone(), pending.retry_token)
            .traced(trace.clone());
        match wait_for_answer(
            &shared,
            session,
            &mut confirmations,
            call,
            &workspace,
            &trace,
        )
        .await
        {
            PendingStep::Resend { retry_token } => {
                resent.insert(pending.confirmation_id);
                tracing::info!(request = %id, tool, trace_id = %trace, "the confirmation was approved: the call is sent again with its retry token");
                let waiting = Waiting::start(
                    &shared,
                    is_long(&tool, args.get("fix").and_then(Value::as_str)),
                );
                outcome = resend(
                    session,
                    &tool,
                    &args,
                    &retry_token,
                    &trace,
                    &workspace,
                    expected.as_deref(),
                )
                .await;
                waiting.ended(&outcome);
            }
            step @ (PendingStep::Settle(_) | PendingStep::Wait) => {
                shared.gui.push(settled(id, step, &trace));
                return;
            }
        }
    }
}

/// The delivery for a call's final outcome.
fn finished(
    id: String,
    outcome: Result<Outcome<ToolOutput>, ClientError>,
    trace: &str,
) -> Delivery {
    match outcome {
        Ok(Outcome::Ok(out)) => Delivery::Finished {
            id,
            json: to_json(&out),
        },
        Ok(Outcome::Error { error }) => Delivery::Failed {
            id,
            json: to_json(&named(error)),
        },
        Ok(Outcome::PendingConfirmation(p)) => Delivery::Pending {
            id,
            json: to_json(&p),
            open: false,
        },
        Err(e) => Delivery::Failed {
            id,
            json: to_json(&client_error(&e, trace)),
        },
    }
}

/// The delivery for a pending call that ended without a resend.
fn settled(id: String, step: PendingStep, trace: &str) -> Delivery {
    let error = match step {
        PendingStep::Settle(v) => v["error"].clone(),
        // Never returned by `wait_for_answer`; ended all the same, never left open.
        PendingStep::Resend { .. } | PendingStep::Wait => {
            let error = ErrorBody::new(
                &CONFIRM_EXPIRED,
                "The call stopped waiting for its confirmation.",
                trace,
            );
            serde_json::to_value(error).expect("an error body serialises")
        }
    };
    Delivery::Failed {
        id,
        json: error.to_string(),
    }
}

/// The error a pending call ends with when the session left its workspace.
fn left_workspace(trace: &str) -> PendingStep {
    let error = ErrorBody::new(
        &CONFIRM_EXPIRED,
        "The workspace changed while the call waited for its confirmation, so it wasn't sent again.",
        trace,
    );
    let outcome: Outcome<Value> = Outcome::Error { error };
    PendingStep::Settle(serde_json::to_value(outcome).expect("an outcome serialises"))
}

/// Waits until `call`'s confirmation is answered (or the session leaves `workspace`).
async fn wait_for_answer(
    shared: &Shared,
    session: &Session,
    confirmations: &mut broadcast::Receiver<EventParams>,
    mut call: PendingCall,
    workspace: &str,
    trace: &str,
) -> PendingStep {
    let mut state = session.state();
    let mut need_snapshot = false;
    let mut backoff = SNAPSHOT_RETRY_FIRST;
    loop {
        let ready = ready_workspace(&state.borrow_and_update());
        let mut failed = false;
        match ready.as_deref() {
            Some(ws) if ws != workspace => return left_workspace(trace),
            Some(_) if need_snapshot => {
                let id = call.confirmation_id().to_string();
                let read = |method: &'static str, params: Value| session.app_call(method, params);
                // A read inside the user's call: it counts for "Not answering" as QML's do.
                let waiting = Waiting::start(shared, false);
                let state = confirmation_state(read, &id).await;
                waiting.ended(&state);
                match after_snapshot(&mut call, state, trace) {
                    AfterSnapshot::End(step) => return step,
                    AfterSnapshot::Read => {
                        need_snapshot = false;
                        backoff = SNAPSHOT_RETRY_FIRST;
                    }
                    AfterSnapshot::ReadAgain => failed = true,
                }
            }
            _ => {}
        }
        let wait = backoff;
        if failed {
            backoff = (backoff * 2).min(SNAPSHOT_RETRY_MAX);
        }
        let retry = async {
            if need_snapshot {
                tokio::time::sleep(wait).await;
            } else {
                std::future::pending::<()>().await;
            }
        };
        tokio::select! {
            ev = confirmations.recv() => match ev {
                Ok(ev) if PendingCall::wants_snapshot(&ev) => need_snapshot = true,
                Ok(ev) => {
                    let step = call.on_event(&ev);
                    if step != PendingStep::Wait {
                        return step;
                    }
                }
                Err(broadcast::error::RecvError::Lagged(_)) => need_snapshot = true,
                Err(broadcast::error::RecvError::Closed) => return call.on_close(),
            },
            changed = state.changed() => {
                if changed.is_err() {
                    return call.on_close();
                }
            }
            () = retry => {}
        }
    }
}

/// What a read of a pending call's confirmation means for it.
#[derive(Debug, PartialEq)]
enum AfterSnapshot {
    /// The wait is over: an answer was found, or the list can't be read ([`snapshot_failed`]).
    End(PendingStep),
    /// Read, and nothing new: wait on.
    Read,
    /// The read failed: read it again after the backoff.
    ReadAgain,
}

/// `call`'s step after the snapshot read `got` ([`wait_for_answer`]).
fn after_snapshot(
    call: &mut PendingCall,
    got: Result<Option<String>, ClientError>,
    trace: &str,
) -> AfterSnapshot {
    match got {
        Ok(state) => match call.on_read(state.as_deref()) {
            PendingStep::Wait => AfterSnapshot::Read,
            step => AfterSnapshot::End(step),
        },
        Err(e) => {
            if let Some(step) = snapshot_failed(&e, trace) {
                tracing::warn!(error = %e, confirmation = call.confirmation_id(), "the confirmations can't be read; the call stops waiting");
                return AfterSnapshot::End(step);
            }
            tracing::debug!(error = %e, confirmation = call.confirmation_id(), "the confirmations snapshot failed; it is read again");
            AfterSnapshot::ReadAgain
        }
    }
}

/// What a pending call does when the read of its confirmation failed with `e`. A protocol fault
/// (a response the core can't send answers -32603, ARCH-025) would fail the same way at every
/// read, so the call ends with it; anything else (a lost connection, a busy state database) is
/// `None`: read it again later.
fn snapshot_failed(e: &ClientError, trace: &str) -> Option<PendingStep> {
    let ClientError::Protocol(_) = e else {
        return None;
    };
    let mut error = client_error(e, trace);
    error.message = format!(
        "The call stopped waiting for its confirmation: the confirmations couldn't be read. {}",
        error.message
    );
    let outcome: Outcome<Value> = Outcome::Error { error };
    Some(PendingStep::Settle(
        serde_json::to_value(outcome).expect("an outcome serialises"),
    ))
}

/// The state of confirmation `id`, read by its id with `app/confirmation.get` through
/// `app_call` (`Session::app_call`, or a test's fake): never through the lists, whose first
/// page may not hold it. `None` when the core doesn't know it (`confirm.unknown`: pruned, or
/// another workspace's), which the call waits on; any other refusal is an error, read again.
async fn confirmation_state<F, Fut>(app_call: F, id: &str) -> Result<Option<String>, ClientError>
where
    F: Fn(&'static str, Value) -> Fut,
    Fut: std::future::Future<Output = Result<Outcome<Value>, ClientError>>,
{
    match app_call("app/confirmation.get", json!({"confirmation_id": id})).await? {
        Outcome::Ok(v) => Ok(v["confirmation"]["state"].as_str().map(str::to_string)),
        Outcome::Error { error } if error.code == lil_protocol::codes::CONFIRM_UNKNOWN.code => {
            Ok(None)
        }
        Outcome::Error { error } => Err(ClientError::Refused(error)),
        Outcome::PendingConfirmation(_) => Ok(None),
    }
}

/// Sends the approved call again with its retry token, in `workspace` only (module docs,
/// "Calls"), and bound to `expected` as its first send was ("Bound calls").
async fn resend(
    session: &Session,
    tool: &str,
    args: &Map<String, Value>,
    retry_token: &str,
    trace: &str,
    workspace: &str,
    expected: Option<&str>,
) -> Result<Outcome<ToolOutput>, ClientError> {
    let mut state = session.state();
    let mut last = ClientError::NotConnected;
    // Whether an attempt ended `Closed`: it may have been sent, and may have run.
    let mut closed = false;
    for _ in 0..RESEND_ATTEMPTS {
        // The next connection to the call's workspace.
        loop {
            let ready = ready_workspace(&state.borrow_and_update());
            match ready.as_deref() {
                Some(ws) if ws == workspace => break,
                Some(_) => {
                    // An attempt sent it, and it may have run: not "it wasn't sent again".
                    if closed {
                        return Err(ClientError::Closed);
                    }
                    let PendingStep::Settle(v) = left_workspace(trace) else {
                        unreachable!()
                    };
                    let error: ErrorBody = serde_json::from_value(v["error"].clone())
                        .expect("an error body reads back");
                    return Ok(Outcome::Error { error });
                }
                None => {
                    if state.changed().await.is_err() {
                        return Err(ClientError::Closed);
                    }
                }
            }
        }
        match session
            .call_tool_in(
                expected,
                tool,
                args.clone(),
                Some(retry_token.to_string()),
                Some(trace.to_string()),
            )
            .await
        {
            // Nothing sent, or maybe sent: the key makes another send safe.
            Err(e @ (ClientError::NotConnected | ClientError::Closed)) => {
                closed |= matches!(e, ClientError::Closed);
                last = e;
                // Wait for the state to move on before trying again.
                if matches!(*state.borrow(), SessionState::Ready(_))
                    && state.changed().await.is_err()
                {
                    return Err(ClientError::Closed);
                }
            }
            Err(e) => return Err(unanswered(closed, e)),
            other => return other,
        }
    }
    Err(unanswered(closed, last))
}

/// How a resend that got no answer ends: once an attempt ended `Closed` (`closed`), a later
/// `NotConnected` or `WorkspaceChanged` is `Closed` too, for the call may have run; otherwise
/// `error` as it is.
fn unanswered(closed: bool, error: ClientError) -> ClientError {
    match error {
        ClientError::NotConnected | ClientError::WorkspaceChanged if closed => ClientError::Closed,
        other => other,
    }
}
