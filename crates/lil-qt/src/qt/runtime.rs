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
//!   [`crate::answering::OLDEST_CALL`] ([`probe_once`], PDF-R22), counted as a call: `caps.get`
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
//!   Time in which the app itself didn't run (the PC slept) counts for nothing ([`answers_now`]).
//! - **Shutdown.** Dropping the runtime (`Core.endSession`) first gives the reports queued, when
//!   it is their link and its connection takes them, at most [`CLOSE_FLUSH`] to go
//!   ([`flush_before_end`]); then its tasks get 100 ms to end, and the session is dropped with
//!   the last of them, which closes its connection. What is still unsent at close is written
//!   for the next start ([`crate::diagnostics::save_unsent`]).

// `ClientError::Refused` carries the core's `ErrorBody` by value, as in lil-client itself.
#![allow(clippy::result_large_err)]

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError, Weak};
use std::time::{Duration, Instant};

use lil_client::session::{Session, SessionState, UnavailableCause};
use lil_client::{ClientConfig, ClientError};
use lil_protocol::app::{
    CAPS_CAPABILITY, DIAGNOSTICS_CAPABILITY, DIAGNOSTICS_REPORT, FROZEN_INTERFACE_HEARTBEAT,
};
use lil_protocol::codes::{
    APP_CORE_CALL_FAILED, CONFIRM_EXPIRED, CORE_NOT_ANSWERING, PARAMS_INVALID, UI_FROZEN,
};
use lil_protocol::{
    ALL_TOPICS, CLIENT_QUEUE, ErrorBody, EventKind, EventParams, HelloResult, NO_WORKSPACE,
    Outcome, PROBE_TOOL, ToolOutput,
};
use serde_json::{Map, Value, json};
use tokio::sync::{Notify, broadcast, mpsc};
use tokio::task::AbortHandle;

use crate::answering::{Answering, By, Change, Limits, Unanswered, is_long};
use crate::requests::{client_error, named};
use crate::retry::{CONFIRMATIONS, PendingCall, PendingStep};
use crate::session_run;
use crate::throttle::Coalescer;
use crate::topics::Topics;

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

/// The runtime an app's reports go out on (module docs, "App reports"): its handle, and its
/// shared state held weakly, so a report never keeps the session alive.
struct ReportLink {
    handle: tokio::runtime::Handle,
    shared: Weak<Shared>,
}

/// The newest runtime with a session; `None` before one starts and after it is dropped.
static REPORT_LINK: Mutex<Option<ReportLink>> = Mutex::new(None);
/// A task sends the offline queue ([`flush_reports`]): at most one at a time.
static FLUSHING: AtomicBool = AtomicBool::new(false);

/// Makes the runtime of `handle` and `shared` the one reports go out on, and the reporting
/// path's link; the reports that waited for one go once its connection is ready.
fn link_reports(handle: tokio::runtime::Handle, shared: &Arc<Shared>) {
    *lock(&REPORT_LINK) = Some(ReportLink {
        handle,
        shared: Arc::downgrade(shared),
    });
    crate::diagnostics::install(crate::diagnostics::Link {
        wake: kick_reports,
        pass: send_pass,
    });
    kick_reports();
}

/// The linked runtime's handle and shared state, without waiting for the link's lock: `None`
/// when there is no link (or it is being linked or unlinked just then).
fn report_link() -> Option<(tokio::runtime::Handle, Weak<Shared>)> {
    match REPORT_LINK.try_lock() {
        Ok(link) => link.as_ref().map(|l| (l.handle.clone(), l.shared.clone())),
        Err(TryLockError::Poisoned(link)) => link
            .into_inner()
            .as_ref()
            .map(|l| (l.handle.clone(), l.shared.clone())),
        Err(TryLockError::WouldBlock) => None,
    }
}

/// The session of `shared` when its connection is ready and shares `diagnostics.v1`: one that
/// takes app reports.
fn reporting_session(shared: &Shared) -> Option<&Session> {
    let session = shared.session().ok()?;
    let takes = matches!(
        &*session.state().borrow(),
        SessionState::Ready(hello) if hello.capabilities.iter().any(|c| c == DIAGNOSTICS_CAPABILITY)
    );
    takes.then_some(session)
}

/// Starts the task that sends the offline queue on the linked runtime, unless one runs (it
/// takes what was just queued) or there is no link (the reports wait for one). Returns at once,
/// from any thread.
fn kick_reports() {
    let Some((handle, shared)) = report_link() else {
        return;
    };
    if FLUSHING.swap(true, Ordering::AcqRel) {
        return;
    }
    // A runtime that has shut down drops the task unrun, and the flag with it.
    let flushing = Flushing;
    handle.spawn(flush_reports(shared, flushing));
}

/// Holds [`FLUSHING`] while a flush task lives, even if it is dropped unrun.
struct Flushing;

impl Drop for Flushing {
    fn drop(&mut self) {
        FLUSHING.store(false, Ordering::Release);
    }
}

/// Sends the offline queue, in order, while the connection takes reports. When it stops, a
/// report queued or a connection made ready meanwhile (whose own kick found this task still
/// running) is taken on here, so none is left waiting. A lost connection ends it: the next
/// ready connection kicks it again ([`watch_state`]).
async fn flush_reports(shared: Weak<Shared>, flushing: Flushing) {
    let mut flushing = Some(flushing);
    loop {
        let Some(strong) = shared.upgrade() else {
            return;
        };
        let lost = flush_once(&strong).await;
        drop(flushing.take());
        if lost {
            return;
        }
        let more = (crate::diagnostics::waiting() || crate::diagnostics::passes_kept())
            && reporting_session(&strong).is_some();
        if !more || FLUSHING.swap(true, Ordering::AcqRel) {
            return;
        }
        flushing = Some(Flushing);
    }
}

/// Sends the queue's reports one at a time until it is empty or the connection doesn't take
/// them, then the passes kept while there was no ready link. A report or pass the lost or
/// closed connection didn't take goes back first, and it returns `true`. A report whose call
/// failed otherwise (it timed out, or the answer wasn't the protocol) may or may not have
/// reached the core: it isn't sent twice, and it is counted with the reports dropped.
async fn flush_once(shared: &Shared) -> bool {
    loop {
        let Some(session) = reporting_session(shared) else {
            return false;
        };
        let Some(params) = crate::diagnostics::next() else {
            break;
        };
        let what = params.get("code").cloned().unwrap_or_default();
        match session.app_call(DIAGNOSTICS_REPORT, params.clone()).await {
            Ok(Outcome::Ok(_)) => crate::diagnostics::sent(),
            Ok(Outcome::Error { error }) => {
                crate::diagnostics::sent();
                tracing::info!(
                    report = %what,
                    refused = %error.code,
                    "the core refused an app report: {}",
                    error.message
                );
            }
            Ok(Outcome::PendingConfirmation(_)) => {
                crate::diagnostics::sent();
                tracing::info!(
                    report = %what,
                    "the core asked to confirm an app report, which nothing answers"
                );
            }
            Err(ClientError::NotConnected | ClientError::Closed) => {
                crate::diagnostics::put_back(params);
                return true;
            }
            Err(e) => {
                crate::diagnostics::lost();
                tracing::info!(
                    report = %what,
                    "an app report may not have reached the core, and is counted as dropped: {e}"
                );
            }
        }
    }
    let mut passes = crate::diagnostics::kept_passes().into_iter();
    while let Some(params) = passes.next() {
        let Some(session) = reporting_session(shared) else {
            keep_passes(params, passes);
            return false;
        };
        if send_one_pass(session, params.clone()).await {
            keep_passes(params, passes);
            return true;
        }
    }
    false
}

/// `first` and `rest` are kept again for the next ready link, in order.
fn keep_passes(first: Value, rest: impl Iterator<Item = Value>) {
    for params in std::iter::once(first).chain(rest) {
        crate::diagnostics::keep_pass(params);
    }
}

/// Sends one pass on `session`; `true` when the connection was lost or closed before it was
/// taken (the caller keeps it). A refusal is logged.
async fn send_one_pass(session: &Session, params: Value) -> bool {
    match session.app_call(DIAGNOSTICS_REPORT, params).await {
        Ok(Outcome::Ok(_)) => false,
        Ok(Outcome::Error { error }) => {
            tracing::info!(
                refused = %error.code,
                "the core refused an app's pass: {}",
                error.message
            );
            false
        }
        Err(ClientError::NotConnected | ClientError::Closed) => true,
        Ok(Outcome::PendingConfirmation(_)) | Err(_) => false,
    }
}

/// Sends an app's pass (`{pass, place, op, settled?}`) on the linked runtime when its
/// connection takes reports; else it is kept for the next ready link
/// ([`crate::diagnostics::keep_pass`]), which sends it after the queued reports. Returns at
/// once.
fn send_pass(params: Value) {
    let Some((handle, shared)) = report_link() else {
        crate::diagnostics::keep_pass(params);
        return;
    };
    handle.spawn(async move {
        let Some(shared) = shared.upgrade() else {
            crate::diagnostics::keep_pass(params);
            return;
        };
        let Some(session) = reporting_session(&shared) else {
            crate::diagnostics::keep_pass(params);
            // Made ready just now: its own kick may have found nothing kept yet.
            kick_reports();
            return;
        };
        if send_one_pass(session, params.clone()).await {
            crate::diagnostics::keep_pass(params);
        }
    });
}

/// Reports no longer go out on `shared`'s runtime, if they did.
/// The app's log is told how many reports were dropped, when there were any (Appendix M "App
/// reports": "counted in the app"): at the end of the runtime reports went out on, which is the
/// app's shutdown.
fn unlink_reports(shared: &Arc<Shared>) {
    let mut link = lock(&REPORT_LINK);
    if link
        .as_ref()
        .is_some_and(|l| std::ptr::eq(l.shared.as_ptr(), Arc::as_ptr(shared)))
    {
        *link = None;
        let dropped = app_reports_dropped();
        if dropped > 0 {
            tracing::info!(
                dropped,
                "app reports dropped for want of a connection that takes them"
            );
        }
    }
}

/// The frozen interface's report (Appendix M "App reports"): `ui.frozen` at the app's process,
/// `process:lil-image`, the GUI thread having not answered for `stalled_ms` ms. Its message
/// names no path, so there is nothing in it for the app to redact.
pub fn frozen_report(stalled_ms: u64) -> Value {
    json!({
        "code": UI_FROZEN.code,
        "place": format!("process:{}", crate::QT_ARGV0),
        "message": format!("The interface didn't answer for {} s.", stalled_ms / 1000),
        "data": {"ms": stalled_ms},
    })
}

/// The frozen-interface detector's heartbeat (Appendix M "App reports"):
/// `{heartbeat: "frozen_interface"}`, with no code.
pub fn frozen_heartbeat() -> Value {
    json!({"heartbeat": FROZEN_INTERFACE_HEARTBEAT})
}

/// Queues `params`, an `app/diagnostics.report`, and returns at once, from any thread (module
/// docs, "App reports"): `true` once it is queued. A report joins the reporting path's offline
/// queue ([`crate::diagnostics::enqueue`]), always. A heartbeat is queued on the newest runtime
/// with a session; `false` when there is no such runtime (or it is being linked or unlinked
/// just then): the heartbeat is dropped and counted. It takes no lock it would wait on and never
/// touches the session itself.
pub fn queue_report(params: Value) -> bool {
    if params.get("heartbeat").is_none() {
        crate::diagnostics::enqueue(params);
        return true;
    }
    let Some((handle, shared)) = report_link() else {
        crate::diagnostics::count_dropped();
        return false;
    };
    // A runtime that has shut down drops the task unrun.
    handle.spawn(send_heartbeat(shared, params));
    true
}

/// How many app reports and heartbeats were dropped for want of a connection that takes them.
pub fn app_reports_dropped() -> u64 {
    crate::diagnostics::dropped()
}

/// A heartbeat waits for the session to be ready ([`heartbeat_when_ready`]): at most one at a
/// time.
static HEARTBEAT_WAITING: AtomicBool = AtomicBool::new(false);

/// Holds [`HEARTBEAT_WAITING`] while a heartbeat waits, even if its task is dropped.
struct HeartbeatWaiting;

impl Drop for HeartbeatWaiting {
    fn drop(&mut self) {
        HEARTBEAT_WAITING.store(false, Ordering::Release);
    }
}

/// Whether a heartbeat goes on now: at once when the session is ready, or once it is when it
/// isn't yet (the watcher's first pass comes before the connection is), so the core hears the
/// detector from its connection on rather than ten minutes later. `false` when another
/// heartbeat already waits, which this one would only repeat. Waits on the session's own
/// state, on this runtime, holding no lock and nothing of the GUI's.
async fn heartbeat_when_ready(shared: &Weak<Shared>) -> bool {
    let state = shared
        .upgrade()
        .and_then(|s| s.session().ok().map(Session::state));
    let Some(mut state) = state else {
        // No session: the report is dropped and counted as any other.
        return true;
    };
    if matches!(*state.borrow(), SessionState::Ready(_)) {
        return true;
    }
    if HEARTBEAT_WAITING.swap(true, Ordering::AcqRel) {
        return false;
    }
    let _waiting = HeartbeatWaiting;
    // A session that ends first leaves the heartbeat to be dropped and counted.
    let _ = state
        .wait_for(|s| matches!(s, SessionState::Ready(_)))
        .await;
    true
}

/// Sends a queued heartbeat: only on a ready connection whose core shares `diagnostics.v1`,
/// never again after a failure; with no such connection it is dropped and counted. One queued
/// before the connection is ready waits for it ([`heartbeat_when_ready`]).
async fn send_heartbeat(shared: Weak<Shared>, params: Value) {
    if !heartbeat_when_ready(&shared).await {
        return;
    }
    let what = params.get("heartbeat").cloned().unwrap_or_default();
    let dropped = |why: &str| {
        crate::diagnostics::count_dropped();
        tracing::info!(heartbeat = %what, "an app heartbeat was dropped: {why}");
    };
    let Some(shared) = shared.upgrade() else {
        return dropped("the app's core session has ended");
    };
    let Some(session) = reporting_session(&shared) else {
        return dropped("no connection to a core that takes app reports");
    };
    match session.app_call(DIAGNOSTICS_REPORT, params.clone()).await {
        Ok(Outcome::Ok(_)) => {}
        Ok(Outcome::Error { error }) => tracing::info!(
            heartbeat = %what,
            refused = %error.code,
            "the core refused an app heartbeat: {}",
            error.message
        ),
        Ok(Outcome::PendingConfirmation(_)) => tracing::info!(
            heartbeat = %what,
            "the core asked to confirm an app heartbeat, which nothing answers"
        ),
        Err(ClientError::NotConnected) => dropped("the connection was lost"),
        Err(e) => tracing::info!(
            heartbeat = %what,
            "an app heartbeat may not have reached the core: {e}"
        ),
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
                    // the next connection, sends it again (re-review R-M1).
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
            // A new connection: the subscribes that failed are sent again (re-review R-M1).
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

/// A silence that ended with no answer from the core: the app's log has it, no report.
fn log_unanswered(u: Unanswered, why: &'static str) {
    tracing::info!(
        ms = u64::try_from(u.silent.as_millis()).unwrap_or(u64::MAX),
        by = u.by.as_str(),
        "{why}"
    );
}

/// One of QML's calls on its way to the core (module docs, "Not answering"), from when it is
/// sent until [`Waiting::ended`]; one dropped first (the call cancelled) had no answer.
struct Waiting<'a> {
    shared: &'a Shared,
    id: Option<u64>,
}

impl<'a> Waiting<'a> {
    /// `long`: a call of one of [`LONG_CALLS`](crate::answering::LONG_CALLS).
    fn start(shared: &'a Shared, long: bool) -> Waiting<'a> {
        let id = {
            let (mut answers, now) = answers_now(shared);
            answers.call_started(now, long)
        };
        shared.answers.wake.notify_one();
        Waiting {
            shared,
            id: Some(id),
        }
    }

    /// The call ended with `outcome`: answered when the core sent a response, an error outcome
    /// or a protocol fault among them; not when nothing was sent or the connection ended.
    fn ended<T>(mut self, outcome: &Result<T, ClientError>) {
        let Some(id) = self.id.take() else { return };
        let answered = matches!(
            outcome,
            Ok(_) | Err(ClientError::Refused(_) | ClientError::Protocol(_))
        );
        let change = {
            let (mut answers, now) = answers_now(self.shared);
            if answered {
                session_run::run().core_answered();
                answers.call_answered(id, now)
            } else {
                answers.call_dropped(id);
                None
            }
        };
        answers_changed(self.shared, change);
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            lock(&self.shared.answers.state).call_dropped(id);
        }
    }
}

/// What the app knows of the core's answers, and the time now: a gap in which the app itself
/// didn't run is found first ([`Answering::ran`]).
fn answers_now(shared: &Shared) -> (MutexGuard<'_, Answering>, Instant) {
    let mut answers = lock(&shared.answers.state);
    let now = Instant::now();
    answers.ran(now);
    (answers, now)
}

/// Watches the calls in flight and pings the core while one waits (module docs, "Not
/// answering"), as often as [`Answering::next_look`] says. Ends with the runtime.
async fn watch_answers(shared: Arc<Shared>) {
    loop {
        let next = lock(&shared.answers.state).next_look(Instant::now());
        let woken = shared.answers.wake.notified();
        match next {
            Some(at) => {
                tokio::select! {
                    () = tokio::time::sleep_until(tokio::time::Instant::from_std(at)) => {}
                    () = woken => {}
                }
            }
            None => woken.await,
        }
        let pings = reporting_session(&shared).is_some();
        let mut unanswered = None;
        let (change, ping, probe) = {
            let (mut answers, now) = answers_now(&shared);
            let change = answers.tick(now);
            let ping = if !answers.ping_due(now) {
                None
            } else if pings {
                Some(answers.ping_sent(now))
            } else {
                // A core without `diagnostics.v1` isn't pinged: its oldest call's age tells.
                unanswered = answers.ping_skipped(now);
                None
            };
            let probe = answers.probe_due(now);
            if probe {
                answers.probe_sent(now);
            }
            (change, ping, probe)
        };
        if let Some(u) = unanswered {
            log_unanswered(u, "the core isn't pinged and no call waits; not reported");
            if let Some(session) = &shared.session {
                let st = session.state().borrow().clone();
                push_state(&shared, &st);
            }
        }
        answers_changed(&shared, change);
        if let Some(epoch) = ping {
            tokio::spawn(ping_once(shared.clone(), epoch));
        }
        if probe {
            tokio::spawn(probe_once(shared.clone()));
        }
    }
}

/// One probe (module docs, "Not answering"; PDF-R22): a cheap read, counted as a call that isn't
/// long. `caps.get` through the dispatcher on a core that shares `caps.v1`, else `tools/list`,
/// which every core answers in the connection's request task, outside the dispatcher.
async fn probe_once(shared: Arc<Shared>) {
    let Ok(session) = shared.session() else {
        return;
    };
    let caps = matches!(
        &*session.state().borrow(),
        SessionState::Ready(hello) if hello.capabilities.iter().any(|c| c == CAPS_CAPABILITY)
    );
    let waiting = Waiting::start(&shared, false);
    if caps {
        let outcome = session.call_tool(PROBE_TOOL, Map::new(), None, None).await;
        waiting.ended(&outcome);
    } else {
        let outcome = session.list_tools().await;
        waiting.ended(&outcome);
    }
}

/// One `core/ping`, given [`Limits::ping_within`] for its answer.
async fn ping_once(shared: Arc<Shared>, epoch: u64) {
    let within = lock(&shared.answers.state).limits().ping_within;
    let got = match shared.session() {
        Ok(session) => tokio::time::timeout(within, session.ping()).await,
        Err(e) => Ok(Err(e)),
    };
    let change = {
        let (mut answers, now) = answers_now(&shared);
        match got {
            Err(_) => answers.ping_missed(epoch, now),
            Ok(Ok(()) | Err(ClientError::Refused(_) | ClientError::Protocol(_))) => {
                answers.ping_answered(epoch, now)
            }
            Ok(Err(_)) => {
                answers.ping_failed(epoch);
                None
            }
        }
    };
    answers_changed(&shared, change);
    shared.answers.wake.notify_one();
}

/// Acts on a change of whether the core answers: the connection's view, and the report once it
/// answers again (module docs, "Not answering").
fn answers_changed(shared: &Shared, change: Option<Change>) {
    let Some(change) = change else { return };
    match change {
        Change::Stopped(by) => {
            tracing::info!(by = by.as_str(), "the core is connected but doesn't answer");
            session_run::run().core_silent();
        }
        Change::Answered { silent, by } => {
            tracing::info!(
                ms = u64::try_from(silent.as_millis()).unwrap_or(u64::MAX),
                by = by.as_str(),
                "the core answers again"
            );
            queue_report(not_answering_report(silent, by));
        }
    }
    if let Some(session) = &shared.session {
        let st = session.state().borrow().clone();
        push_state(shared, &st);
    }
}

/// "Not answering"'s report (Appendix M "App reports"): `core.not_answering` at the app's
/// process, `process:lil-image`, sent once the core answers again; `data` `{ms, by}`, how long
/// it hadn't and which rule told it (`oldest_call` or `ping`). Its message names no path.
pub fn not_answering_report(silent: Duration, by: By) -> Value {
    let ms = u64::try_from(silent.as_millis()).unwrap_or(u64::MAX);
    json!({
        "code": CORE_NOT_ANSWERING.code,
        "place": format!("process:{}", crate::QT_ARGV0),
        "message": format!("The core didn't answer the app for {} s.", ms / 1000),
        "data": {"ms": ms, "by": by.as_str()},
    })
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
                    // An attempt sent it, and it may have run: not "it wasn't sent again"
                    // (review L-3).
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

/// How a resend that got no answer ends (review L-2): once an attempt ended `Closed` (`closed`),
/// a later `NotConnected` or `WorkspaceChanged` is `Closed` too, for the call may have run;
/// otherwise `error` as it is.
fn unanswered(closed: bool, error: ClientError) -> ClientError {
    match error {
        ClientError::NotConnected | ClientError::WorkspaceChanged if closed => ClientError::Closed,
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use lil_protocol::session::{CoreInfo, HelloResult};
    use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
    use tokio::net::windows::named_pipe::NamedPipeServer;

    use super::*;

    /// Review L-2: once an attempt of a resend ended `Closed` (it may have been sent, and may have
    /// run), a later attempt's "nothing was sent" is returned as `Closed`; without one, each
    /// failure stays as it is.
    #[test] // spec: APP-029
    fn a_resend_that_may_have_run_stays_closed() {
        for later in [ClientError::NotConnected, ClientError::WorkspaceChanged] {
            let got = unanswered(true, later);
            assert!(matches!(got, ClientError::Closed), "{got:?}");
        }
        let got = unanswered(false, ClientError::NotConnected);
        assert!(matches!(got, ClientError::NotConnected), "{got:?}");
        let got = unanswered(false, ClientError::WorkspaceChanged);
        assert!(matches!(got, ClientError::WorkspaceChanged), "{got:?}");
        let got = unanswered(false, ClientError::Closed);
        assert!(matches!(got, ClientError::Closed), "{got:?}");
    }

    /// `Core.coreTakesAllTopics`: a ready core of `ALL_TOPICS_SINCE` or later takes `*`; an
    /// older one, or no ready core, doesn't.
    #[test] // spec: APP-134, ARCH-029
    fn the_core_takes_every_topic_from_its_protocol() {
        let ready = |protocol: &str| {
            let hello = HelloResult {
                session_id: "s_0000000000000001".into(),
                instance_id: "i_1".into(),
                protocol: protocol.into(),
                build_id: "b".into(),
                schema_hash: String::new(),
                capabilities: Vec::new(),
                caller_kind: "ui:test".into(),
                workspace: None,
                core: CoreInfo {
                    pid: 1,
                    channel: "test-fake".into(),
                    pipe: "fake".into(),
                },
            };
            StateView::of(&SessionState::Ready(Box::new(hello))).takes_all_topics
        };
        assert!(!ready("1.5"));
        assert!(ready("1.6"));
        assert!(ready("2.0"));
        assert!(!StateView::of(&SessionState::Connecting).takes_all_topics);
        assert!(!StateView::of(&SessionState::Reconnecting { attempt: 1 }).takes_all_topics);
        let incompatible = SessionState::Incompatible {
            core_protocol: "2.0".into(),
        };
        assert!(!StateView::of(&incompatible).takes_all_topics);
    }

    #[test] // spec: ARCH-121, ARCH-027, APP-034
    fn the_core_build_id_is_the_hello_s_and_goes_with_an_incompatible_core() {
        let hello = HelloResult {
            session_id: "s_0000000000000001".into(),
            instance_id: "i_1".into(),
            protocol: "1.2".into(),
            build_id: "9.9.9+another-build".into(),
            schema_hash: String::new(),
            capabilities: Vec::new(),
            caller_kind: "ui:test".into(),
            workspace: None,
            core: CoreInfo {
                pid: 1,
                channel: "test-fake".into(),
                pipe: "fake".into(),
            },
        };
        let ready = StateView::of(&SessionState::Ready(Box::new(hello)));
        assert_eq!(ready.core_build_id.as_deref(), Some("9.9.9+another-build"));
        // The core's instance, which a restart changes (PDF-R23: a restore whose connection was
        // lost is read back by it).
        assert_eq!(ready.core_instance.as_deref(), Some("i_1"));
        // A new connection sets the proof warning (`watch_state` fills it in), so an earlier
        // connection's never stays; no other state touches it (ARCH-027).
        assert_eq!(ready.proof_warning.as_deref(), Some(""));
        let other = StateView::of(&SessionState::Incompatible {
            core_protocol: "2.0".into(),
        });
        assert_eq!(other.core_build_id.as_deref(), Some(""));
        assert_eq!(other.core_instance.as_deref(), Some(""));
        assert_eq!(other.proof_warning, None);
        assert_eq!(StateView::of(&SessionState::Connecting).core_build_id, None);
        assert_eq!(StateView::of(&SessionState::Connecting).core_instance, None);
    }

    fn event(topic: &str, seq: u64, bytes: usize) -> Delivery {
        Delivery::Event(EventParams {
            topic: topic.into(),
            seq,
            kind: EventKind::Event,
            data: json!({"pad": "p".repeat(bytes)}),
            v: None,
            span: None,
        })
    }

    /// A refused hello reaches the banner in the core's words, with what it takes to get out;
    /// any other cause keeps the client's reason. Each carries the shell's words for it: a hello
    /// refused over its workspace is "Workspace refused", anything else "Core unavailable".
    #[test] // spec: ARCH-100
    fn an_unavailable_state_carries_its_cause() {
        let refused = ErrorBody::new(
            &lil_protocol::codes::WORKSPACE_UNSUPPORTED,
            "This core serves only the default workspace, \"B\".",
            "t_1",
        );
        let view = StateView::of(&SessionState::Unavailable {
            reason: "The core refused the hello.".into(),
            cause: UnavailableCause::Refused(Box::new(refused)),
        });
        assert_eq!(view.connection, "unavailable");
        let shown: Value = serde_json::from_str(view.unavailable.as_deref().unwrap()).unwrap();
        assert_eq!(shown["cause"], "refused");
        assert_eq!(shown["code"], "workspace.unsupported");
        assert_eq!(shown["retry"], "after_resolve");
        assert_eq!(
            shown["reason"],
            "This core serves only the default workspace, \"B\"."
        );
        assert_eq!(shown["label"], "Workspace refused");
        assert_eq!(shown["lead"], "The core refused this workspace");

        let view = StateView::of(&SessionState::Unavailable {
            reason: "Cannot start the core.".into(),
            cause: UnavailableCause::CannotStart,
        });
        let shown: Value = serde_json::from_str(view.unavailable.as_deref().unwrap()).unwrap();
        assert_eq!(shown["cause"], "cannot_start");
        assert_eq!(shown["reason"], "Cannot start the core.");
        assert_eq!(shown.get("code"), None);
        assert_eq!(shown["label"], "Core unavailable");
        assert_eq!(shown["lead"], "The core isn't available");

        let other = ErrorBody::new(
            &lil_protocol::codes::CALLER_NOT_ALLOWED,
            "Not for this caller.",
            "t_2",
        );
        let view = StateView::of(&SessionState::Unavailable {
            reason: "The core refused the hello.".into(),
            cause: UnavailableCause::Refused(Box::new(other)),
        });
        let shown: Value = serde_json::from_str(view.unavailable.as_deref().unwrap()).unwrap();
        assert_eq!(shown["label"], "Core unavailable");

        assert_eq!(StateView::of(&SessionState::Connecting).unavailable, None);
    }

    #[test] // spec: APP-026
    fn a_frozen_gui_folds_its_waiting_events_but_keeps_every_outcome() {
        let posted: Arc<Mutex<Vec<Vec<Delivery>>>> = Arc::default();
        let sink = posted.clone();
        let gui = GuiOut {
            post: Box::new(move |batch| {
                lock(&sink).push(batch);
                Ok(())
            }),
            state: Mutex::new(GuiState::default()),
            more: Notify::new(),
        };
        // The first delivery goes at once; the GUI doesn't apply it (frozen).
        gui.push(event("test:a", 1, 10));
        assert_eq!(lock(&posted).len(), 1);
        gui.push(Delivery::Finished {
            id: "rq_1".into(),
            json: "{}".into(),
        });
        for n in 2..=(GUI_EVENTS_MAX as u64 + 5) {
            gui.push(event(if n % 2 == 0 { "test:a" } else { "test:b" }, n, 10));
        }
        assert_eq!(lock(&posted).len(), 1, "one batch in Qt's queue at a time");
        {
            let st = lock(&gui.state);
            assert!(st.events <= GUI_EVENTS_MAX, "{}", st.events);
            let finished = st
                .waiting
                .iter()
                .filter(|d| matches!(d, Delivery::Finished { .. }))
                .count();
            assert_eq!(finished, 1, "an outcome is never dropped");
            assert!(st.waiting.iter().any(|d| matches!(d,
                Delivery::Event(ev) if ev.kind == EventKind::ResyncRequired && ev.topic == "test:b")));
        }
        // The GUI applies its batch: the flusher sends the rest.
        gui.drained();
        gui.flush();
        assert_eq!(lock(&posted).len(), 2);
        gui.drained();
        assert!(!lock(&gui.state).in_flight, "nothing waits");
    }

    /// Few but large events (preview frames) fold at the byte bound, well before the count's.
    #[test] // spec: APP-026
    fn a_frozen_gui_folds_its_waiting_events_past_the_byte_bound() {
        let gui = GuiOut {
            post: Box::new(|_| Ok(())),
            state: Mutex::new(GuiState::default()),
            more: Notify::new(),
        };
        gui.push(event("preview:j1", 1, 10));
        let frame = 1024 * 1024;
        let fits = GUI_EVENT_BYTES_MAX / frame - 1;
        for n in 0..fits as u64 {
            gui.push(event("preview:j1", 2 + n, frame));
        }
        assert_eq!(
            lock(&gui.state).waiting.len(),
            fits,
            "under the bound all wait"
        );
        gui.push(event("preview:j1", 9000, frame));
        gui.push(event("preview:j1", 9001, frame));
        let st = lock(&gui.state);
        let waiting: Vec<(u64, EventKind)> = st
            .waiting
            .iter()
            .map(|d| match d {
                Delivery::Event(ev) => (ev.seq, ev.kind),
                other => panic!("only events wait: {other:?}"),
            })
            .collect();
        assert!(
            waiting.len() <= 3 && waiting.contains(&(9000, EventKind::ResyncRequired)),
            "folded into a resync at the newest seq: {waiting:?}"
        );
        assert!(st.event_bytes <= GUI_EVENT_BYTES_MAX);
    }

    #[test] // spec: APP-026
    fn a_gone_object_gets_nothing_more() {
        let gui = GuiOut {
            post: Box::new(|_| Err(())),
            state: Mutex::new(GuiState::default()),
            more: Notify::new(),
        };
        gui.push(event("test:a", 1, 1));
        gui.push(event("test:a", 2, 1));
        let st = lock(&gui.state);
        assert!(st.gone && st.waiting.is_empty());
    }

    /// PROTO-2: a confirmations list the core can't send (over the line cap, -32603) would fail
    /// the same way at every read, so a pending call whose snapshot gets it ends with the error
    /// instead of reading again forever. A lost connection is still read again.
    #[test] // spec: APP-029, ARCH-025
    fn a_snapshot_the_core_cant_send_ends_the_pending_call() {
        let over = ClientError::Protocol(lil_protocol::RpcError::new(
            lil_protocol::rpc_code::INTERNAL_ERROR,
            "internal error: the response was too large to send",
        ));
        let Some(PendingStep::Settle(outcome)) = snapshot_failed(&over, "tr_1") else {
            panic!("an over-cap list is read again forever");
        };
        assert_eq!(outcome["status"], "error", "{outcome}");
        assert_eq!(
            outcome["error"]["code"],
            lil_protocol::codes::CORE_BUG.code,
            "{outcome}"
        );
        assert_eq!(outcome["error"]["trace_id"], "tr_1", "{outcome}");
        let message = outcome["error"]["message"].as_str().unwrap_or_default();
        assert!(message.contains("couldn't be read"), "{message}");
        assert!(message.contains("too large"), "{message}");
        assert_eq!(snapshot_failed(&ClientError::Closed, "tr_1"), None);
        assert_eq!(snapshot_failed(&ClientError::NotConnected, "tr_1"), None);

        // The step `wait_for_answer` takes with each read (N-2): the over-cap list ends the wait.
        let mut call = PendingCall::new("cf_1".into(), "ik_1".into());
        match after_snapshot(&mut call, Err(over), "tr_1") {
            AfterSnapshot::End(PendingStep::Settle(outcome)) => {
                assert_eq!(outcome["error"]["code"], "core.bug", "{outcome}");
            }
            other => panic!("an over-cap list doesn't end the wait: {other:?}"),
        }
        let mut call = PendingCall::new("cf_1".into(), "ik_1".into());
        assert_eq!(
            after_snapshot(&mut call, Err(ClientError::Closed), "tr_1"),
            AfterSnapshot::ReadAgain
        );
        let still = Ok(Some("pending".to_string()));
        assert_eq!(
            after_snapshot(&mut call, still, "tr_1"),
            AfterSnapshot::Read
        );
        // Not known (pruned, another workspace's): wait, never guess.
        assert_eq!(
            after_snapshot(&mut call, Ok(None), "tr_1"),
            AfterSnapshot::Read
        );
        let approved = Ok(Some("approved".to_string()));
        assert_eq!(
            after_snapshot(&mut call, approved, "tr_1"),
            AfterSnapshot::End(PendingStep::Resend {
                retry_token: "ik_1".into()
            })
        );
    }

    /// APP-029, ARCH-025: a pending call reads its own confirmation by id, not the lists, so an
    /// answer that sits past the lists' first page is still found and the call proceeds. The
    /// fake core's lists hold 500 other confirmations on page 1; only `app/confirmation.get`
    /// knows `cf_1` answered. An id the core doesn't know is waited on; another refusal is read
    /// again.
    #[tokio::test] // spec: APP-029, ARCH-025
    async fn a_pending_call_reads_its_own_confirmation_by_id() {
        let fake = |method: &'static str, params: Value| async move {
            let refused = |code| Outcome::Error {
                error: lil_protocol::ErrorBody::new(code, "refused", "t_1".to_string()),
            };
            Ok(match method {
                "app/confirmations.list" => {
                    let rows: Vec<Value> = (0..500)
                        .map(|i| json!({"id": format!("cf_other{i}"), "state": "denied"}))
                        .collect();
                    Outcome::Ok(json!({"confirmations": rows, "next_cursor": "500"}))
                }
                "app/confirmation.get" => match params["confirmation_id"].as_str() {
                    Some("cf_1") => {
                        Outcome::Ok(json!({"confirmation": {"id": "cf_1", "state": "approved"}}))
                    }
                    Some("cf_busy") => refused(&lil_protocol::codes::STATE_UNAVAILABLE),
                    _ => refused(&lil_protocol::codes::CONFIRM_UNKNOWN),
                },
                other => panic!("not a read a pending call makes: {other}"),
            })
        };
        let mut call = PendingCall::new("cf_1".into(), "ik_1".into());
        let got = confirmation_state(fake, "cf_1").await;
        assert_eq!(
            after_snapshot(&mut call, got, "tr_1"),
            AfterSnapshot::End(PendingStep::Resend {
                retry_token: "ik_1".into()
            })
        );
        assert_eq!(confirmation_state(fake, "cf_gone").await.unwrap(), None);
        assert!(matches!(
            confirmation_state(fake, "cf_busy").await,
            Err(ClientError::Refused(_))
        ));
    }

    #[test] // spec: APP-028
    fn arguments_are_a_json_object() {
        assert!(parse_object("").unwrap().is_empty());
        assert_eq!(parse_object(r#"{"a": 1}"#).unwrap()["a"], 1);
        assert!(parse_object("[1]").is_err());
        assert!(parse_object("{").is_err());
    }

    // -----------------------------------------------------------------------------------------
    // Bound calls, against a session on a fake core (lil-client's session tests' pattern).
    // -----------------------------------------------------------------------------------------

    /// The workspace the session left, and the one it is in.
    const WS_OLD: &str = "00000000000000aa";
    const WS_NEW: &str = "0123456789abcdef";
    /// How long the fake core waits to be sure that nothing was sent.
    const QUIET: Duration = Duration::from_millis(300);
    /// A failure deadline for a step that must not wait for anything.
    const PROMPT: Duration = Duration::from_secs(5);
    /// What a refused call says.
    const REFUSED: &str = "The workspace changed before this was sent, so nothing was sent.";

    /// A fake core on the session's one connection.
    struct FakeCore {
        lines: tokio::io::Lines<BufReader<tokio::io::ReadHalf<NamedPipeServer>>>,
        write: tokio::io::WriteHalf<NamedPipeServer>,
    }

    impl FakeCore {
        /// Accepts the connection: proves itself, answers the hello as a core serving
        /// `workspace`, and the subscribe of `confirmations`.
        async fn accept(server: NamedPipeServer, workspace: &str) -> FakeCore {
            FakeCore::accept_with(server, workspace, FAKE_CAPABILITIES).await
        }

        /// [`FakeCore::accept`], its hello sharing `capabilities`.
        async fn accept_with(
            server: NamedPipeServer,
            workspace: &str,
            capabilities: &[&str],
        ) -> FakeCore {
            server.connect().await.expect("accept");
            let (read, write) = tokio::io::split(server);
            let mut fake = FakeCore {
                lines: BufReader::new(read).lines(),
                write,
            };
            let prove = fake.request("core/prove").await;
            let name = prove["params"]["name"].as_str().expect("the event's name");
            lil_platform::pipe::set_proof_event(name).expect("the proof");
            let proved = lil_protocol::ProveResult { proved: true };
            fake.reply(&prove, &Outcome::Ok(proved)).await;
            let hello = fake.request("core/hello").await;
            let answer = HelloResult {
                capabilities: capabilities.iter().map(|c| (*c).to_string()).collect(),
                ..hello_in(workspace)
            };
            fake.reply(&hello, &Outcome::Ok(answer)).await;
            let subscribe = fake.request("lil/subscribe").await;
            let subscribed = lil_protocol::SubscribeResult {
                topics: vec![lil_protocol::TopicState {
                    topic: CONFIRMATIONS.into(),
                    seq: 0,
                }],
            };
            fake.reply(&subscribe, &Outcome::Ok(subscribed)).await;
            fake
        }

        /// The next request, which must be `method`; fails the test when none comes within
        /// [`PROMPT`] (a call that should have gone out was refused).
        async fn request(&mut self, method: &str) -> Value {
            let line = tokio::time::timeout(PROMPT, self.lines.next_line())
                .await
                .unwrap_or_else(|_| panic!("no {method} reached the core within {PROMPT:?}"))
                .unwrap()
                .expect("a request");
            let request: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(request["method"], method, "{request}");
            request
        }

        async fn reply<T: serde::Serialize>(&mut self, request: &Value, outcome: &Outcome<T>) {
            let line = json!({"jsonrpc": "2.0", "id": request["id"], "result": outcome});
            self.write
                .write_all(format!("{line}\n").as_bytes())
                .await
                .unwrap();
            self.write.flush().await.unwrap();
        }

        /// Answers the next request, which must be `method`, with `result`; the request.
        async fn answer<T: serde::Serialize>(&mut self, method: &str, result: T) -> Value {
            let request = self.request(method).await;
            self.reply(&request, &Outcome::Ok(result)).await;
            request
        }

        /// The next request, if one comes within `within`.
        async fn next_within(&mut self, within: Duration) -> Option<Value> {
            let line = tokio::time::timeout(within, self.lines.next_line())
                .await
                .ok()?
                .unwrap()?;
            Some(serde_json::from_str(&line).unwrap())
        }

        /// Whether the session sends nothing for `within`.
        async fn quiet_for(&mut self, within: Duration) -> bool {
            tokio::time::timeout(within, self.lines.next_line())
                .await
                .is_err()
        }
    }

    /// What the fake core's hello shares unless a test says otherwise: `diagnostics.v1`, since
    /// the app reports' test sends one.
    const FAKE_CAPABILITIES: &[&str] = &["events.v1", "diagnostics.v1"];

    fn hello_in(workspace: &str) -> HelloResult {
        HelloResult {
            session_id: "s_0000000000000001".into(),
            instance_id: "c_0000000000000001".into(),
            protocol: lil_protocol::PROTOCOL.to_string(),
            build_id: "fake".into(),
            schema_hash: lil_protocol::schema_hash(),
            capabilities: FAKE_CAPABILITIES.iter().map(|c| (*c).to_string()).collect(),
            caller_kind: "cli".into(),
            workspace: Some(lil_protocol::WorkspaceInfo {
                id: workspace.into(),
                path: r"C:\ws".into(),
            }),
            core: CoreInfo {
                pid: std::process::id(),
                channel: "test-fake".into(),
                pipe: "fake".into(),
            },
        }
    }

    fn tool_output() -> ToolOutput {
        ToolOutput {
            structured: json!({}),
            artifacts: Vec::new(),
            summary_text: String::new(),
        }
    }

    /// The runtime's shared state over a session ready on a fake core serving `workspace`,
    /// and what reaches the GUI.
    async fn on_fake_core(
        env: &lil_testkit::TestEnv,
        workspace: &str,
    ) -> (Arc<Shared>, FakeCore, Arc<Mutex<Vec<Delivery>>>) {
        on_fake_core_with(env, workspace, Limits::SPEC).await
    }

    /// [`on_fake_core`], "Not answering" told by `limits`.
    async fn on_fake_core_with(
        env: &lil_testkit::TestEnv,
        workspace: &str,
        limits: Limits,
    ) -> (Arc<Shared>, FakeCore, Arc<Mutex<Vec<Delivery>>>) {
        on_fake_core_sharing(env, workspace, limits, FAKE_CAPABILITIES).await
    }

    /// [`on_fake_core_with`], the core's hello sharing `capabilities`.
    async fn on_fake_core_sharing(
        env: &lil_testkit::TestEnv,
        workspace: &str,
        limits: Limits,
        capabilities: &[&str],
    ) -> (Arc<Shared>, FakeCore, Arc<Mutex<Vec<Delivery>>>) {
        let (server, session) = unready_session(env, workspace);
        let mut state = session.state();
        let ready = async {
            tokio::time::timeout(
                PROMPT,
                state.wait_for(|s| matches!(s, SessionState::Ready(_))),
            )
            .await
            .expect("ready in time")
            .map(|_| ())
            .expect("the session ended");
        };
        let (fake, ()) = tokio::join!(
            FakeCore::accept_with(server, workspace, capabilities),
            ready
        );
        let (shared, posted) = shared_with(session, limits);
        (shared, fake, posted)
    }

    /// A session to the fake core's pipe, which nothing has accepted yet, so not ready; and the
    /// pipe.
    fn unready_session(env: &lil_testkit::TestEnv, workspace: &str) -> (NamedPipeServer, Session) {
        let mut cfg = ClientConfig::for_env(env.env.clone(), lil_protocol::CallerKind::Cli)
            .expect("a client configuration");
        cfg.start = lil_client::StartPolicy::NoStart;
        // The fake core is this process.
        cfg.server_dirs = vec![lil_platform::process::current_exe_dir().unwrap()];
        cfg.workspace = workspace.to_string();
        let server =
            lil_platform::pipe::create_instance(&env.env.pipe_name(), true).expect("the pipe");
        let session = Session::start(cfg, vec![CONFIRMATIONS.to_string()]);
        (server, session)
    }

    /// The runtime's shared state around `session`, and what it posts to the GUI.
    fn shared_for(session: Session) -> (Arc<Shared>, Arc<Mutex<Vec<Delivery>>>) {
        shared_with(session, Limits::SPEC)
    }

    /// [`shared_for`], "Not answering" told by `limits`.
    fn shared_with(session: Session, limits: Limits) -> (Arc<Shared>, Arc<Mutex<Vec<Delivery>>>) {
        let posted: Arc<Mutex<Vec<Delivery>>> = Arc::default();
        let sink = posted.clone();
        let (edits, _) = mpsc::unbounded_channel();
        let (forgotten, _) = mpsc::unbounded_channel();
        let (confirmations, _) = broadcast::channel(CONFIRMATIONS_BUFFER);
        let shared = Arc::new(Shared {
            session: Some(session),
            gui: GuiOut {
                post: Box::new(move |batch| {
                    lock(&sink).extend(batch);
                    Ok(())
                }),
                state: Mutex::new(GuiState::default()),
                more: Notify::new(),
            },
            qml_topics: Mutex::new(Topics::new()),
            edits,
            forgotten,
            confirmations,
            answers: Answers::new(limits),
        });
        (shared, posted)
    }

    /// Everything delivered to the GUI so far, the waiting batch included.
    fn delivered(shared: &Shared, posted: &Mutex<Vec<Delivery>>) -> Vec<Delivery> {
        shared.gui.drained();
        shared.gui.flush();
        std::mem::take(&mut *lock(posted))
    }

    /// The code and message of a failure delivered for `id`.
    fn failure(delivery: &Delivery, id: &str) -> (String, String) {
        match delivery {
            Delivery::Failed { id: got, json } if got == id => {
                let error: Value = serde_json::from_str(json).unwrap();
                (
                    error["code"].as_str().unwrap_or_default().to_string(),
                    error["message"].as_str().unwrap_or_default().to_string(),
                )
            }
            other => panic!("expected {id} to fail, got {other:?}"),
        }
    }

    fn current_thread() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    /// Appendix M "App reports" (QA-118, PDF-R15): the stall watchdog's frozen-interface report,
    /// made on another thread, is queued and the caller returns at once, before the runtime has
    /// even run: the runtime's own thread is held while it is made. With no runtime linked (before
    /// one starts, after it is dropped) the report waits in the offline queue and goes, in order,
    /// once a runtime's connection is ready: at once when it is linked ready, or when its session
    /// becomes ready. Each goes out as `app/diagnostics.report`, `ui.frozen` at
    /// `process:lil-image`, and the detector's heartbeat after it; a heartbeat queued before the
    /// session is ready goes once it is, and one with no runtime is dropped and counted.
    #[test] // spec: QA-118, APP-034
    fn a_frozen_report_is_queued_without_waiting_and_sent() {
        let _global = global_reports();
        let env = lil_testkit::TestEnv::new();
        let from_another_thread = |stalled_ms: u64| {
            std::thread::spawn(move || {
                crate::diagnostics::test_route::send_globally();
                queue_report(frozen_report(stalled_ms))
            })
            .join()
            .expect("the reporter returned")
        };
        let heartbeat = || {
            std::thread::spawn(|| queue_report(frozen_heartbeat()))
                .join()
                .expect("the heartbeat returned")
        };
        let frozen = |ms: u64| {
            json!({
                "code": "ui.frozen",
                "place": "process:lil-image",
                "message": format!("The interface didn't answer for {} s.", ms / 1000),
                "data": {"ms": ms},
            })
        };
        let dropped = app_reports_dropped();
        assert!(from_another_thread(6000), "kept with no runtime linked");
        assert!(!heartbeat(), "a heartbeat with no runtime linked");
        assert_eq!(app_reports_dropped(), dropped + 1, "the heartbeat only");

        current_thread().block_on(async {
            let (shared, mut fake, _posted) = on_fake_core(&env, WS_NEW).await;
            link_reports(tokio::runtime::Handle::current(), &shared);
            // The report that waited goes first.
            let request = fake.request("app/diagnostics.report").await;
            assert_eq!(made(&request["params"]), frozen(6000), "{request}");
            fake.reply(&request, &Outcome::Ok(json!({}))).await;
            // This thread, the runtime's only one, waits on the reporter's: the report can only
            // be queued, not sent, while it is made.
            assert!(from_another_thread(6042), "not queued");
            let request = fake.request("app/diagnostics.report").await;
            assert_eq!(made(&request["params"]), frozen(6042), "{request}");
            fake.reply(&request, &Outcome::Ok(json!({}))).await;
            // The detector's heartbeat goes the same way.
            assert!(heartbeat(), "heartbeat not queued");
            let request = fake.request("app/diagnostics.report").await;
            assert_eq!(
                request["params"],
                json!({"heartbeat": "frozen_interface"}),
                "{request}"
            );
            fake.reply(&request, &Outcome::Ok(json!({}))).await;
            unlink_reports(&shared);
        });
        assert!(from_another_thread(7000), "kept after the runtime went");
        assert_eq!(app_reports_dropped(), dropped + 1);

        // Linked before its session is ready (the watcher's first pass comes before the
        // connection): the report that waited and a heartbeat go once it is, not dropped; a
        // second heartbeat queued meanwhile adds nothing.
        let env = lil_testkit::TestEnv::new();
        current_thread().block_on(async {
            let (server, session) = unready_session(&env, WS_NEW);
            let state = session.state();
            let (shared, _posted) = shared_for(session);
            link_reports(tokio::runtime::Handle::current(), &shared);
            tokio::spawn(watch_state(shared.clone(), state));
            assert!(heartbeat(), "first heartbeat not queued");
            assert!(heartbeat(), "second heartbeat not queued");
            // Both run until they wait (or find one waiting).
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert_eq!(app_reports_dropped(), dropped + 1, "none was dropped");
            let mut fake = FakeCore::accept(server, WS_NEW).await;
            let mut sent = Vec::new();
            for _ in 0..2 {
                let request = fake.request("app/diagnostics.report").await;
                fake.reply(&request, &Outcome::Ok(json!({}))).await;
                sent.push(made(&request["params"]));
            }
            assert!(sent.contains(&frozen(7000)), "{sent:?}");
            assert!(
                sent.contains(&json!({"heartbeat": "frozen_interface"})),
                "{sent:?}"
            );
            assert!(
                fake.quiet_for(Duration::from_millis(300)).await,
                "one heartbeat only"
            );
            assert!(
                !HEARTBEAT_WAITING.load(Ordering::Acquire),
                "nothing waits any more"
            );
            assert!(!crate::diagnostics::waiting(), "no report waits");
            unlink_reports(&shared);
        });
        assert_eq!(app_reports_dropped(), dropped + 1);
    }

    /// `params`, a report sent from the queue, without the time it was made, which the queue
    /// adds to its `data` as `made_at_ms`; a heartbeat as it is.
    fn made(params: &Value) -> Value {
        let mut params = params.clone();
        if let Some(data) = params.get_mut("data").and_then(Value::as_object_mut) {
            let made_at_ms = data.remove("made_at_ms");
            assert!(
                made_at_ms.is_some_and(|ms| ms.as_u64().is_some_and(|ms| ms > 0)),
                "{params}"
            );
        }
        params
    }

    // -----------------------------------------------------------------------------------------
    // Not answering (APP-034), on a fake core and short times.
    // -----------------------------------------------------------------------------------------

    /// "Not answering" told by an oldest call of `oldest_call_ms` and pings every 100 ms, each
    /// given `ping_within_ms`.
    fn quick(oldest_call_ms: u64, ping_within_ms: u64) -> Limits {
        Limits {
            oldest_call: Duration::from_millis(oldest_call_ms),
            ping_every: Duration::from_millis(100),
            ping_within: Duration::from_millis(ping_within_ms),
        }
    }

    /// The connections of the views among `got`, in order.
    fn connections(got: &[Delivery]) -> Vec<&'static str> {
        got.iter()
            .filter_map(|d| match d {
                Delivery::State(view) => Some(view.connection),
                _ => None,
            })
            .collect()
    }

    /// APP-034 (Appendix M "Values"): a core that is connected but answers neither the app's
    /// call nor its pings is "Not answering" after 2 pings missed in a row: the connection reads
    /// `not_answering`, which isn't `ready`, so all that waits for `ready` acts as on connection
    /// loss, while the session stays connected and the call already sent keeps waiting. Its
    /// answer brings `ready` back.
    #[test] // spec: APP-034
    fn not_answering_acts_as_connection_loss() {
        let env = lil_testkit::TestEnv::new();
        current_thread().block_on(async {
            let (shared, mut fake, posted) =
                on_fake_core_with(&env, WS_NEW, quick(60_000, 100)).await;
            tokio::spawn(watch_answers(shared.clone()));
            let call = tokio::spawn(tool_call(
                shared.clone(),
                "rq_1".into(),
                "test.echo".into(),
                Map::new(),
                Some(WS_NEW.to_string()),
            ));
            let request = fake.request("tools/call").await;
            let deadline = Instant::now() + PROMPT;
            let (mut pings, mut seen) = (0, Vec::new());
            while !seen.contains(&NOT_ANSWERING) {
                assert!(Instant::now() < deadline, "still answering: {seen:?}");
                if let Some(ping) = fake.next_within(Duration::from_millis(20)).await {
                    assert_eq!(ping["method"], "core/ping", "{ping}");
                    pings += 1;
                }
                seen.extend(connections(&delivered(&shared, &posted)));
            }
            assert!(pings >= 2, "{pings} pings");
            assert_eq!(seen, [NOT_ANSWERING], "nothing else meanwhile");
            assert!(
                matches!(
                    &*shared.session().unwrap().state().borrow(),
                    SessionState::Ready(_)
                ),
                "the session stays connected"
            );
            assert!(!call.is_finished(), "the call keeps waiting");

            fake.reply(&request, &Outcome::Ok(tool_output())).await;
            tokio::time::timeout(PROMPT, call)
                .await
                .expect("the call ends with its answer")
                .unwrap();
            let got = delivered(&shared, &posted);
            assert!(
                got.iter()
                    .any(|d| matches!(d, Delivery::Finished { id, .. } if id == "rq_1")),
                "{got:?}"
            );
            assert_eq!(connections(&got), ["ready"], "{got:?}");
        });
    }

    /// The new backup drive's two requests count as any other call does: while nothing else
    /// waits, one the core doesn't answer is "Not answering".
    #[test] // spec: APP-034, OPS-084
    fn an_unanswered_recovery_sheet_request_is_not_answering() {
        let env = lil_testkit::TestEnv::new();
        current_thread().block_on(async {
            let (shared, mut fake, posted) =
                on_fake_core_with(&env, WS_NEW, quick(300, 2_000)).await;
            tokio::spawn(watch_answers(shared.clone()));
            for (method, result) in [
                ("backup/sheet_shown", json!({})),
                ("backup/add_state", json!({"state": "stood"})),
            ] {
                let (shared_, dst, ws) = (shared.clone(), "dst_1".into(), Some(WS_NEW.into()));
                let id = method.to_string();
                let call = if method == "backup/sheet_shown" {
                    tokio::spawn(sheet_shown(shared_, id, dst, ws))
                } else {
                    tokio::spawn(add_state(shared_, id, dst, ws))
                };
                let deadline = Instant::now() + PROMPT;
                let (mut request, mut seen) = (Value::Null, Vec::new());
                while !seen.contains(&NOT_ANSWERING) {
                    assert!(Instant::now() < deadline, "{method}: still answering");
                    // The pings are answered, the request isn't.
                    match fake.next_within(Duration::from_millis(20)).await {
                        Some(next) if next["method"] == "core/ping" => {
                            fake.reply(&next, &Outcome::Ok(json!({}))).await;
                        }
                        Some(next) => request = next,
                        None => {}
                    }
                    seen.extend(connections(&delivered(&shared, &posted)));
                }
                assert_eq!(request["method"], method, "{request}");
                fake.reply(&request, &Outcome::Ok(result)).await;
                tokio::time::timeout(PROMPT, call).await.unwrap().unwrap();
                let got = delivered(&shared, &posted);
                assert!(
                    got.iter().any(|d| matches!(d, Delivery::Finished { .. })),
                    "{method}: {got:?}"
                );
                assert_eq!(connections(&got), ["ready"], "{method}: {got:?}");
            }
        });
    }

    /// Appendix M "App reports" (APP-034): while the core doesn't answer, here a call that waits
    /// past its limit though the pings are answered (a stuck dispatcher), the app keeps the
    /// report; once the core answers the call it is sent, `core.not_answering` at the app's
    /// process with how long the core was silent and which rule told it.
    #[test] // spec: APP-034, QA-118
    fn report_is_sent_once_the_core_answers() {
        let _global = global_reports();
        let env = lil_testkit::TestEnv::new();
        current_thread().block_on(async {
            // This thread runs the runtime: its reports go on to the process's queue.
            crate::diagnostics::test_route::send_globally();
            let (shared, mut fake, posted) =
                on_fake_core_with(&env, WS_NEW, quick(300, 2_000)).await;
            link_reports(tokio::runtime::Handle::current(), &shared);
            tokio::spawn(watch_answers(shared.clone()));
            let call = tokio::spawn(app_call(
                shared.clone(),
                "rq_1".into(),
                "app/confirmations.list".into(),
                json!({}),
                Some(WS_NEW.to_string()),
            ));
            let request = fake.request("app/confirmations.list").await;
            let pong = || Outcome::Ok(lil_protocol::PingResult {});
            // Every ping answered; nothing but pings reaches the core while it is silent, also for
            // a while after it is told.
            let deadline = Instant::now() + PROMPT;
            let mut seen = Vec::new();
            let mut stopped_at = None;
            while stopped_at.is_none_or(|at: Instant| at.elapsed() < QUIET) {
                assert!(Instant::now() < deadline, "still answering: {seen:?}");
                if let Some(ping) = fake.next_within(Duration::from_millis(20)).await {
                    assert_eq!(ping["method"], "core/ping", "kept while silent: {ping}");
                    fake.reply(&ping, &pong()).await;
                }
                seen.extend(connections(&delivered(&shared, &posted)));
                if stopped_at.is_none() && seen.contains(&NOT_ANSWERING) {
                    stopped_at = Some(Instant::now());
                }
            }
            assert_eq!(seen, [NOT_ANSWERING], "pings answered don't end it");

            fake.reply(&request, &Outcome::Ok(json!({}))).await;
            tokio::time::timeout(PROMPT, call)
                .await
                .expect("the call ends with its answer")
                .unwrap();
            let report = loop {
                let next = fake
                    .next_within(PROMPT)
                    .await
                    .expect("the report reaches the core");
                if next["method"] == "core/ping" {
                    fake.reply(&next, &pong()).await;
                    continue;
                }
                assert_eq!(next["method"], "app/diagnostics.report", "{next}");
                fake.reply(&next, &Outcome::Ok(json!({}))).await;
                break made(&next["params"]);
            };
            assert_eq!(report["code"], "core.not_answering", "{report}");
            assert_eq!(report["place"], "process:lil-image", "{report}");
            assert_eq!(report["data"]["by"], "oldest_call", "{report}");
            let ms = report["data"]["ms"].as_u64().expect("its silence");
            assert!(ms >= 300, "{report}");
            assert_eq!(
                report["message"],
                format!("The core didn't answer the app for {} s.", ms / 1000),
                "{report}"
            );
            assert!(report.get("op").is_none(), "{report}");
            let got = delivered(&shared, &posted);
            assert_eq!(connections(&got), ["ready"], "{got:?}");
            let deadline = Instant::now() + PROMPT;
            while crate::diagnostics::waiting() {
                assert!(Instant::now() < deadline, "a report still waits");
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            unlink_reports(&shared);
        });
    }

    /// PDF-R22 (APP-034): a long call (`LONG_CALLS`), here the thumbnail cache's clear, may
    /// wait past the oldest call's limit: its probes (`caps.get`, on a core that shares
    /// `caps.v1`) and pings answered, the connection stays ready, and nothing offers a restart.
    #[test] // spec: APP-034, PDF-R22
    fn a_long_call_past_the_limit_is_still_answering() {
        let env = lil_testkit::TestEnv::new();
        current_thread().block_on(async {
            let caps = &["events.v1", "caps.v1", "diagnostics.v1"];
            let (shared, mut fake, posted) =
                on_fake_core_sharing(&env, WS_NEW, quick(300, 2_000), caps).await;
            tokio::spawn(watch_answers(shared.clone()));
            let call = tokio::spawn(tool_call(
                shared.clone(),
                "rq_1".into(),
                "diagnostics.clear_thumbs".into(),
                Map::new(),
                Some(WS_NEW.to_string()),
            ));
            let request = fake.request("tools/call").await;
            assert_eq!(request["params"]["name"], "diagnostics.clear_thumbs");
            // Four times the limit, every ping and probe answered.
            let until = Instant::now() + Duration::from_millis(1_200);
            let (mut pings, mut probes, mut seen) = (0, 0, Vec::new());
            while Instant::now() < until {
                if let Some(next) = fake.next_within(Duration::from_millis(20)).await {
                    if next["method"] == "core/ping" {
                        fake.reply(&next, &Outcome::Ok(lil_protocol::PingResult {}))
                            .await;
                        pings += 1;
                    } else {
                        assert_eq!(next["method"], "tools/call", "{next}");
                        assert_eq!(next["params"]["name"], PROBE_TOOL, "{next}");
                        fake.reply(&next, &Outcome::Ok(tool_output())).await;
                        probes += 1;
                    }
                }
                seen.extend(connections(&delivered(&shared, &posted)));
            }
            assert!(pings >= 3, "its pings go as for any call: {pings}");
            assert!((2..=4).contains(&probes), "a probe every 300 ms: {probes}");
            assert!(seen.is_empty(), "still answering: {seen:?}");
            assert!(!lock(&shared.answers.state).not_answering());

            fake.reply(&request, &Outcome::Ok(tool_output())).await;
            tokio::time::timeout(PROMPT, call)
                .await
                .expect("the call ends with its answer")
                .unwrap();
            let got = delivered(&shared, &posted);
            assert!(
                got.iter()
                    .any(|d| matches!(d, Delivery::Finished { id, .. } if id == "rq_1")),
                "{got:?}"
            );
            assert!(connections(&got).is_empty(), "{got:?}");
        });
    }

    /// PDF-R22: a diagnostics check is a long call, by `diagnostics.check_run`
    /// or by `diagnostics.fix` with `run_check_again`, keyed by the call's `fix` argument: with
    /// its probes answered it never shows "Not answering". Any other fix keeps the oldest call's
    /// age: no probe goes, and past the limit the core isn't answering.
    #[test] // spec: APP-034, PDF-R22
    fn a_check_is_long_and_a_quick_fix_is_aged() {
        let env = lil_testkit::TestEnv::new();
        current_thread().block_on(async {
            let caps = &["events.v1", "caps.v1", "diagnostics.v1"];
            let (shared, mut fake, posted) =
                on_fake_core_sharing(&env, WS_NEW, quick(300, 2_000), caps).await;
            tokio::spawn(watch_answers(shared.clone()));
            let checks = [
                ("diagnostics.check_run", json!({"check": "check.example"})),
                (
                    "diagnostics.fix",
                    json!({"finding": "f_1", "fix": "run_check_again"}),
                ),
            ];
            for (n, (tool, args)) in checks.into_iter().enumerate() {
                let id = format!("rq_{n}");
                let call = tokio::spawn(tool_call(
                    shared.clone(),
                    id.clone(),
                    tool.into(),
                    args.as_object().unwrap().clone(),
                    Some(WS_NEW.to_string()),
                ));
                let request = fake.request("tools/call").await;
                assert_eq!(request["params"]["name"], tool);
                let until = Instant::now() + Duration::from_millis(900);
                let (mut probes, mut seen) = (0, Vec::new());
                while Instant::now() < until {
                    if let Some(next) = fake.next_within(Duration::from_millis(20)).await {
                        if next["method"] == "core/ping" {
                            fake.reply(&next, &Outcome::Ok(lil_protocol::PingResult {}))
                                .await;
                        } else {
                            assert_eq!(next["params"]["name"], PROBE_TOOL, "{next}");
                            fake.reply(&next, &Outcome::Ok(tool_output())).await;
                            probes += 1;
                        }
                    }
                    seen.extend(connections(&delivered(&shared, &posted)));
                }
                assert!(probes >= 1, "{tool}: probed");
                assert!(seen.is_empty(), "{tool}: still answering: {seen:?}");
                fake.reply(&request, &Outcome::Ok(tool_output())).await;
                tokio::time::timeout(PROMPT, call)
                    .await
                    .expect("the call ends with its answer")
                    .unwrap();
                // A ping or probe sent just before that answer is answered too, so the next
                // call starts on a quiet connection.
                while let Some(next) = fake.next_within(Duration::from_millis(100)).await {
                    if next["method"] == "core/ping" {
                        fake.reply(&next, &Outcome::Ok(lil_protocol::PingResult {}))
                            .await;
                    } else {
                        assert_eq!(next["params"]["name"], PROBE_TOOL, "{next}");
                        fake.reply(&next, &Outcome::Ok(tool_output())).await;
                    }
                }
            }

            // A quick fix: aged as any call, and never probed.
            let quick_fix = json!({"finding": "f_1", "fix": "restart_core"});
            let call = tokio::spawn(tool_call(
                shared.clone(),
                "rq_quick".into(),
                "diagnostics.fix".into(),
                quick_fix.as_object().unwrap().clone(),
                Some(WS_NEW.to_string()),
            ));
            let request = fake.request("tools/call").await;
            assert_eq!(request["params"]["fix"], json!(null));
            assert_eq!(request["params"]["arguments"]["fix"], "restart_core");
            let deadline = Instant::now() + PROMPT;
            let mut seen = Vec::new();
            while !seen.contains(&NOT_ANSWERING) {
                assert!(Instant::now() < deadline, "still answering: {seen:?}");
                if let Some(next) = fake.next_within(Duration::from_millis(20)).await {
                    assert_eq!(next["method"], "core/ping", "no probe: {next}");
                    fake.reply(&next, &Outcome::Ok(lil_protocol::PingResult {}))
                        .await;
                }
                seen.extend(connections(&delivered(&shared, &posted)));
            }
            fake.reply(&request, &Outcome::Ok(tool_output())).await;
            tokio::time::timeout(PROMPT, call)
                .await
                .expect("the call ends with its answer")
                .unwrap();
        });
    }

    /// PDF-R22 (APP-034): behind a long call, a stuck dispatcher is told by its probe's age. On
    /// a core that shares neither `diagnostics.v1` nor `caps.v1` nothing is pinged, and the probe
    /// is `tools/list`: unanswered past the limit, the connection reads `not_answering`; its
    /// answer brings `ready` back.
    #[test] // spec: APP-034, PDF-R22
    fn a_stuck_dispatcher_behind_a_long_call_is_not_answering() {
        let env = lil_testkit::TestEnv::new();
        current_thread().block_on(async {
            let (shared, mut fake, posted) =
                on_fake_core_sharing(&env, WS_NEW, quick(300, 2_000), &["events.v1"]).await;
            tokio::spawn(watch_answers(shared.clone()));
            let call = tokio::spawn(tool_call(
                shared.clone(),
                "rq_1".into(),
                "trash.restore".into(),
                Map::new(),
                Some(WS_NEW.to_string()),
            ));
            let request = fake.request("tools/call").await;
            let started = Instant::now();
            let probe = fake.request("tools/list").await;
            assert!(
                started.elapsed() >= Duration::from_millis(250),
                "not before the limit: {:?}",
                started.elapsed()
            );
            // Unanswered: the oldest call's rule tells, 300 ms after the probe went.
            let deadline = Instant::now() + PROMPT;
            let mut seen = Vec::new();
            while !seen.contains(&NOT_ANSWERING) {
                assert!(Instant::now() < deadline, "still answering: {seen:?}");
                if let Some(next) = fake.next_within(Duration::from_millis(20)).await {
                    panic!("one probe at a time, and no ping: {next}");
                }
                seen.extend(connections(&delivered(&shared, &posted)));
            }
            assert_eq!(seen, [NOT_ANSWERING]);
            assert!(!call.is_finished(), "the long call keeps waiting");

            let none = lil_protocol::ToolsListResult { tools: Vec::new() };
            fake.reply(&probe, &Outcome::Ok(none)).await;
            let deadline = Instant::now() + PROMPT;
            let mut seen = Vec::new();
            while !seen.contains(&"ready") {
                assert!(Instant::now() < deadline, "not back: {seen:?}");
                tokio::time::sleep(Duration::from_millis(10)).await;
                seen.extend(connections(&delivered(&shared, &posted)));
            }
            assert_eq!(seen, ["ready"]);
            fake.reply(&request, &Outcome::Ok(tool_output())).await;
            tokio::time::timeout(PROMPT, call)
                .await
                .expect("the call ends with its answer")
                .unwrap();
        });
    }

    /// The tests that use the process's one reporting path (its queue, kept passes and link)
    /// run one at a time.
    fn global_reports() -> MutexGuard<'static, ()> {
        static GLOBAL: Mutex<()> = Mutex::new(());
        lock(&GLOBAL)
    }

    /// A report or pass made on another thread that goes on to the process's reporting path,
    /// as an app's do.
    fn globally(f: impl FnOnce() + Send + 'static) {
        std::thread::spawn(move || {
            crate::diagnostics::test_route::send_globally();
            f();
        })
        .join()
        .expect("the reporter returned");
    }

    /// Appendix M "App reports" (QA-114): a pass made before the link's session is ready (the
    /// app's state loads and its instance claim come first) is kept, and goes once the session
    /// is ready, after the report queued before it.
    #[test] // spec: QA-114, QA-118
    fn a_pass_made_before_the_link_is_ready_goes_once_it_is() {
        let _global = global_reports();
        let env = lil_testkit::TestEnv::new();
        let code = &lil_protocol::codes::APP_WORKER_FAILED;
        globally(move || {
            crate::diagnostics::passed(code, &crate::diagnostics::At::process("test.claim"));
            crate::diagnostics::report(
                code,
                &crate::diagnostics::At::process("test.pipe"),
                "A test's report.",
                json!({}),
            );
        });
        assert!(crate::diagnostics::passes_kept(), "kept with no link");
        current_thread().block_on(async {
            let (server, session) = unready_session(&env, WS_NEW);
            let state = session.state();
            let (shared, _posted) = shared_for(session);
            link_reports(tokio::runtime::Handle::current(), &shared);
            tokio::spawn(watch_state(shared.clone(), state));
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert!(crate::diagnostics::passes_kept(), "kept until ready");
            let mut fake = FakeCore::accept(server, WS_NEW).await;
            let report = fake.request("app/diagnostics.report").await;
            assert_eq!(report["params"]["op"], "test.pipe", "{report}");
            fake.reply(&report, &Outcome::Ok(json!({}))).await;
            let pass = fake.request("app/diagnostics.report").await;
            assert_eq!(
                pass["params"],
                json!({"pass": "app.worker_failed", "place": "process:lil-image",
                       "op": "test.claim"}),
                "{pass}"
            );
            fake.reply(&pass, &Outcome::Ok(json!({}))).await;
            assert!(fake.quiet_for(QUIET).await, "once");
            assert!(!crate::diagnostics::passes_kept());
            unlink_reports(&shared);
        });
    }

    /// Appendix M "App reports" (QA-106): the session's end gives the reports queued a short
    /// flush: one made just before it has gone when the end goes on. One the core doesn't take
    /// in time holds the end up no longer than [`CLOSE_FLUSH`], and is written at close for
    /// the next start.
    #[test] // spec: QA-106, QA-118
    fn the_session_s_end_gives_the_queued_reports_a_short_flush() {
        let _global = global_reports();
        let env = lil_testkit::TestEnv::new();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let (shared, mut fake) = rt.block_on(async {
            let (shared, fake, _posted) = on_fake_core(&env, WS_NEW).await;
            (shared, fake)
        });
        link_reports(rt.handle().clone(), &shared);
        let report = |op: &'static str| {
            globally(move || {
                crate::diagnostics::report(
                    &lil_protocol::codes::APP_WORKER_FAILED,
                    &crate::diagnostics::At::process(op),
                    "A test's report.",
                    json!({}),
                );
            });
        };
        // The core takes its time to answer, but within the flush.
        let answered = rt.spawn(async move {
            let request = fake.request("app/diagnostics.report").await;
            tokio::time::sleep(Duration::from_millis(100)).await;
            fake.reply(&request, &Outcome::Ok(json!({}))).await;
            (request, fake)
        });
        report("test.before_end");
        flush_before_end(&shared, CLOSE_FLUSH);
        assert!(
            !crate::diagnostics::waiting(),
            "sent before the end went on"
        );
        let (request, mut fake) = rt.block_on(answered).unwrap();
        assert_eq!(request["params"]["op"], "test.before_end", "{request}");

        // The core doesn't answer: the end waits no longer than its bound, and the report goes
        // to the file the next start sends.
        let held = rt.spawn(async move {
            let request = fake.request("app/diagnostics.report").await;
            tokio::time::sleep(Duration::from_secs(30)).await;
            (request, fake)
        });
        report("test.unanswered");
        let began = Instant::now();
        flush_before_end(&shared, CLOSE_FLUSH);
        let waited = began.elapsed();
        assert!(waited >= CLOSE_FLUSH, "{waited:?}");
        assert!(waited < CLOSE_FLUSH + Duration::from_secs(1), "{waited:?}");
        unlink_reports(&shared);
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(crate::diagnostics::UNSENT_FILE);
        assert_eq!(crate::diagnostics::save_unsent(&file, None).unwrap(), 1);
        let kept: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(kept["reports"][0]["op"], "test.unanswered", "{kept}");
        held.abort();
        drop(shared);
        rt.shutdown_background();
    }

    /// Appendix M "App reports" (QA-106): a subscribe the core refuses is reported once,
    /// `app.core_call_failed` at the app's process in the subscribe's operation, with the
    /// topic's kind and the refusal's code and no id; one it takes passes.
    #[test] // spec: QA-106, QA-118
    fn a_refused_subscribe_is_reported() {
        let env = lil_testkit::TestEnv::new();
        let ((), seen) = crate::diagnostics::test_route::capture(|| {
            current_thread().block_on(async {
                let (shared, mut fake, _posted) = on_fake_core(&env, WS_NEW).await;
                let (edits, rx) = mpsc::unbounded_channel();
                edits
                    .send(TopicEdit::Subscribe("job:j_1".into(), 1))
                    .unwrap();
                edits
                    .send(TopicEdit::Subscribe("job:j_1".into(), 2))
                    .unwrap();
                drop(edits);
                let core = async {
                    let request = fake.request("lil/subscribe").await;
                    let refused: Outcome<Value> = Outcome::Error {
                        error: lil_protocol::ErrorBody::new(&PARAMS_INVALID, "No.", "t_1"),
                    };
                    fake.reply(&request, &refused).await;
                    let request = fake.request("lil/subscribe").await;
                    let taken = lil_protocol::SubscribeResult {
                        topics: vec![lil_protocol::TopicState {
                            topic: "job:j_1".into(),
                            seq: 0,
                        }],
                    };
                    fake.reply(&request, &Outcome::Ok(taken)).await;
                };
                tokio::join!(edit_topics(shared.clone(), rx), core);
            })
        });
        assert_eq!(seen.len(), 2, "{seen:?}");
        crate::diagnostics::test_route::assert_is_report_of(&seen[0], "app_subscribe_refused");
        let (report, pass) = crate::diagnostics::test_route::app_report("app_subscribe_refused");
        assert_eq!(
            seen[0]["data"], report["data"],
            "the topic's kind and the refusal's code"
        );
        assert_eq!(seen[1], pass);
    }

    /// The workspace `Core` captured reaches the session's send: a tool call or an app call made
    /// for a workspace the session has left fails `core.unreachable`, saying nothing was sent,
    /// and the core gets nothing; made for the workspace the session is in, each goes out.
    #[test] // spec: ARCH-030, APP-028
    fn a_call_made_for_a_workspace_the_session_left_sends_nothing() {
        let env = lil_testkit::TestEnv::new();
        current_thread().block_on(async {
            let (shared, mut fake, posted) = on_fake_core(&env, WS_NEW).await;
            let old = || Some(WS_OLD.to_string());
            let call = tool_call(
                shared.clone(),
                "rq_1".into(),
                "test.echo".into(),
                Map::new(),
                old(),
            );
            tokio::time::timeout(PROMPT, call)
                .await
                .expect("the tool call ended at once");
            let call = app_call(
                shared.clone(),
                "rq_2".into(),
                "app/confirmations.list".into(),
                json!({}),
                old(),
            );
            tokio::time::timeout(PROMPT, call)
                .await
                .expect("the app call ended at once");
            assert!(
                fake.quiet_for(QUIET).await,
                "a refused call reached the core"
            );
            let got = delivered(&shared, &posted);
            assert_eq!(got.len(), 2, "{got:?}");
            for (delivery, id) in got.iter().zip(["rq_1", "rq_2"]) {
                let (code, message) = failure(delivery, id);
                assert_eq!(code, "core.unreachable");
                assert_eq!(message, REFUSED);
            }

            let new = || Some(WS_NEW.to_string());
            let call = tool_call(
                shared.clone(),
                "rq_3".into(),
                "test.echo".into(),
                Map::new(),
                new(),
            );
            tokio::join!(call, fake.answer("tools/call", tool_output()));
            let call = app_call(
                shared.clone(),
                "rq_4".into(),
                "app/confirmations.list".into(),
                json!({}),
                new(),
            );
            tokio::join!(call, fake.answer("app/confirmations.list", json!({})));
            let got = delivered(&shared, &posted);
            let finished: Vec<&str> = got
                .iter()
                .map(|d| match d {
                    Delivery::Finished { id, .. } => id.as_str(),
                    other => panic!("expected an answer, got {other:?}"),
                })
                .collect();
            assert_eq!(finished, ["rq_3", "rq_4"]);
        });
    }

    /// The resend after an approval is bound to the workspace of the first send: on a connection
    /// in another workspace it sends nothing (the session's `Ready` state alone would let it
    /// through); in the same workspace it goes out with the retry token.
    #[test] // spec: APP-029, ARCH-030
    fn the_resend_is_bound_to_the_workspace_of_the_first_send() {
        let env = lil_testkit::TestEnv::new();
        current_thread().block_on(async {
            let (shared, mut fake, _posted) = on_fake_core(&env, WS_NEW).await;
            let session = shared.session().expect("a session");
            let args = Map::new();
            let refused = tokio::time::timeout(
                PROMPT,
                resend(
                    session,
                    "test.echo",
                    &args,
                    "ik_1",
                    "tr_1",
                    WS_NEW,
                    Some(WS_OLD),
                ),
            );
            let (refused, quiet) = tokio::join!(refused, fake.quiet_for(QUIET));
            assert!(
                matches!(refused, Ok(Err(ClientError::WorkspaceChanged))),
                "{refused:?}"
            );
            assert!(quiet, "a refused resend reached the core");

            let sent = resend(
                session,
                "test.echo",
                &args,
                "ik_1",
                "tr_1",
                WS_NEW,
                Some(WS_NEW),
            );
            let (sent, request) = tokio::join!(sent, fake.answer("tools/call", tool_output()));
            assert!(matches!(sent, Ok(Outcome::Ok(_))), "{sent:?}");
            assert_eq!(request["params"]["idempotency_key"], "ik_1", "{request}");
        });
    }

    /// Review L-3: a resend whose attempt ended `Closed` (it was sent, and may have run), when the
    /// next connection is in another workspace, ends `Closed`, never "it wasn't sent again".
    #[test] // spec: APP-029, ARCH-030
    fn a_resend_closed_then_out_of_its_workspace_stays_closed() {
        let env = lil_testkit::TestEnv::new();
        current_thread().block_on(async {
            let (shared, mut fake, _posted) = on_fake_core(&env, WS_NEW).await;
            let session = shared.session().expect("a session");
            let next =
                lil_platform::pipe::create_instance(&env.env.pipe_name(), false).expect("the pipe");
            let args = Map::new();
            let sent = resend(
                session,
                "test.echo",
                &args,
                "ik_1",
                "tr_1",
                WS_NEW,
                Some(WS_NEW),
            );
            let core = async move {
                // The resend goes out, and the connection closes before its answer.
                fake.request("tools/call").await;
                drop(fake);
                // The next connection is in another workspace.
                FakeCore::accept(next, WS_OLD).await
            };
            let (sent, _next) = tokio::join!(tokio::time::timeout(PROMPT, sent), core);
            assert!(matches!(sent, Ok(Err(ClientError::Closed))), "{sent:?}");
        });
    }

    /// Through `tool_call`: a call made for the workspace the session is in that waits on its
    /// confirmation is sent again once approved, with its retry token, and its answer closes
    /// the request.
    #[test] // spec: APP-029, ARCH-030
    fn an_approved_call_is_sent_again_in_the_workspace_it_was_made_for() {
        let env = lil_testkit::TestEnv::new();
        current_thread().block_on(async {
            let (shared, mut fake, posted) = on_fake_core(&env, WS_NEW).await;
            let call = tool_call(
                shared.clone(),
                "rq_1".into(),
                "test.destructive".into(),
                Map::new(),
                Some(WS_NEW.to_string()),
            );
            let core = async {
                let first = fake.request("tools/call").await;
                let pending = lil_protocol::PendingConfirmation {
                    confirmation_id: "cf_1".into(),
                    retry_token: "ik_retry".into(),
                    expires_at: "2099-01-01T00:00:00Z".into(),
                    covers: vec![lil_protocol::Cover::Confirm],
                };
                fake.reply(&first, &Outcome::<ToolOutput>::PendingConfirmation(pending))
                    .await;
                // The call subscribed to the confirmations before it was sent.
                let approved = EventParams {
                    topic: CONFIRMATIONS.into(),
                    seq: 1,
                    kind: EventKind::Event,
                    data: json!({"kind": "answered",
                                 "confirmation": {"id": "cf_1", "state": "approved"}}),
                    v: None,
                    span: None,
                };
                shared.confirmations.send(approved).expect("the call listens");
                fake.answer("tools/call", tool_output()).await
            };
            let (done, again) = tokio::join!(tokio::time::timeout(PROMPT, call), core);
            done.expect("the call ended");
            assert_eq!(again["params"]["idempotency_key"], "ik_retry", "{again}");
            let got = delivered(&shared, &posted);
            assert!(
                matches!(&got[..], [Delivery::Pending { open: true, .. }, Delivery::Finished { id, .. }] if id == "rq_1"),
                "{got:?}"
            );
        });
    }
}
