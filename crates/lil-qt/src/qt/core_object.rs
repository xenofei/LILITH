//! `Core`, the QML singleton of module `Lilith.Core` (APP-028): the app's one connection to the
//! core.
//!
//! - **Properties:** `connection` (`connecting`, `ready`, `not_answering` (ready, but the core
//!   doesn't answer: the runtime's "Not answering", APP-034), `reconnecting`, `incompatible` or
//!   `unavailable`), `coreProtocol`, `coreTakesAllTopics` (the connection is ready and its core
//!   takes the topic `*`, from its hello's protocol and `lil_protocol::ALL_TOPICS_SINCE`; false
//!   otherwise), `workspace` (`{id, path}`, or null), `project` (the
//!   app's project as the last `app/set_context` answered it, empty for none: the project
//!   switcher tells it through `noteProject`, since the session keeps its project per connection),
//!   `unavailable` (while `connection` is `unavailable`: `{reason, cause, code?, retry?, label,
//!   lead}`, `cause` one of `start_failed`, `cannot_start`, `untrusted`, `refused` or `other`,
//!   `code` and `retry` those of a refused hello, and `label` and `lead` the shell's words for it,
//!   "Workspace refused" and "The core refused this workspace" for a hello refused over its
//!   workspace, else "Core unavailable" and "The core isn't available"; else null),
//!   `channelScheme`, `startTimes` (`{firstFrameMs, interactiveMs}` of this start, APP-136, as
//!   they become known), `buildId` (this app's own) and `coreBuildId` (the `build_id` of the core's
//!   hello; empty until one is in), `coreInstance` (its `instance_id`, the same way: another one
//!   is a restarted core), `proofWarning` (ARCH-027: the connection's core didn't prove
//!   it holds its pipe and the session carried on with it, in words; set at each `ready`, empty
//!   when the core proved it), and the build stamp (`build_stamp`, QA-097): `sourceCommit`
//!   (the commit this app was built from, empty when unstamped), `sourceDirty`, `planBranch` (its
//!   `plan-*` branch, else empty) and `sourceStamped`.
//!   A session state is stored whole before any of these signal, so a handler or a binding never
//!   reads a half-updated state; `connection` signals last.
//! - **Requests:** `call(tool, argsJson)`, `appCall(method, paramsJson)`, `setWorkspace(id)` and
//!   `useDefaultWorkspace()` (a new hello on what `suite.toml` says now) return a request id (a string, never an object) at once; the outcome
//!   comes later as `callFinished(id, resultJson)`, `callFailed(id, errorJson)` or
//!   `callPendingConfirmation(id, pendingJson)`, never before the method has returned. A
//!   tool call's pending confirmation keeps the request open: once the confirmation is
//!   answered, the call's `callFinished` or `callFailed` follows for the same id (APP-029,
//!   `runtime`). `cancel(id)` drops the request and its callback (`false` for an id that isn't
//!   open); the core isn't told, since a call has no cancel of its own. A cancelled call waiting
//!   on its confirmation is never sent again: the confirmation stays answerable (the
//!   Confirmations panel, a notification), and approving it runs nothing; a cancel just after
//!   an approval can come after the resend reached the core, which then runs the call once.
//!   `sheetShown(destination)` is `backup/sheet_shown` (Appendix L "The recovery sheet"): the
//!   Backups panel says the recovery sheet of the add that made `destination` is on screen; it
//!   goes on the connection bound as a `call` is, the one that got the add's answer.
//!   `addState(destination)` is `backup/add_state`: when that acknowledgement got no answer,
//!   whether the add stood (`waiting`, `undoing`, `stood` or `undone`), read on the connection
//!   there is now.
//!   A `call` or `appCall` is bound to the workspace `workspace` shows when it is made, and is
//!   sent only to that workspace: `setWorkspace`'s answer can come before `workspace` shows the
//!   new one, and a call made in between fails `core.unreachable` with nothing sent.
//!   QML makes calls through `CoreCall.js`. When a call's owner is destroyed, CoreCall drops its
//!   callbacks; a call waiting on its confirmation is then detached, not cancelled (APP-029):
//!   Core keeps the request, an approval still resends it once, and its outcome, signalled to
//!   nobody, closes the request. Any other open call is cancelled.
//! - **Events:** `subscribe(topic)` and `unsubscribe(topic)`, counted per topic: each subscriber
//!   unsubscribes only itself, so they come in pairs. A panel follows a topic only through
//!   `CoreCall.subscribe(core, topic, owner, onEvent)`, which unsubscribes once, when it is ended
//!   or its owner is destroyed. Each event of a followed topic comes as `coreEvent(topic, kind,
//!   seq, dataJson)`, throttled (APP-027); not `event`, which would hide `QObject::event`. `kind`
//!   is `event`, `snapshot` or `resync_required`. The topic `*` brings every topic's events but
//!   APP-134's leave-outs (since `lil_protocol::ALL_TOPICS_SINCE`; the event log follows it).
//!   `topicSubscribed(topic)` says the session's subscribe of a followed topic came back ok (at
//!   once for a topic already answered).
//! - **What a model does with them** (ARCH-100, APP-033; Checkpoint A):
//!   - it loads its state with the topic's tool, and applies every later event as the state it
//!     carries: events can overtake one another within a topic (`throttle`), so none is a step
//!     after the one before;
//!   - on every `resync_required` (a seq of 0 marks a core restart or a workspace switch) it
//!     loads again; until that load is in, it holds the topic's events and holds back its own
//!     writes from the old state (#50 M3: calls can reach the new connection before the mark);
//!   - after a load, it drops the events at or below the seq the load's answer stands for when
//!     the tool says one, and else applies them all, the held ones included: each carries full
//!     state. A list tool says no seq, so `JsonListModel` applies them through its rows' guard
//!     instead: an event older than the row held (by `updated`) is dropped (Task 17 review I-1).
//!   - `lastSeq(topic)` is the session's receive cursor (-1 for none), ahead of what QML has
//!     applied (events wait in the throttle and the GUI queue): for tests and diagnostics, never
//!     a model's loaded-at seq.
//! - **Others:** `retryNow()` (the Unavailable banner's "Try again"), `endSession()` (the app
//!   closes: the session ends now, and every later request fails `core.unreachable`),
//!   `shownText(text, maxChars)` (`lil_parse::shown_text`, P4a-R8), `shownLinkText(text,
//!   maxChars)` (`args::shown_outside`, P4a-R9), and `explanationPage(code)` (QA-111): an error
//!   code's plain page, `{happened, matters, todo}`, from the pages the suite ships
//!   (`lil_protocol::explanations`, the same compiled text the core reads), so it shows with no
//!   core and while the core doesn't answer; null for a code with no page. The app keeps no
//!   copy of the pages.
//!
//! The session starts only in a process that asked for one ([`super::serve`]): lil-image does,
//! the QML tests don't, and there every request fails `core.unreachable` and the connection is
//! `unavailable`. Everything that reaches the object comes through `CxxQtThread::queue`, on the
//! GUI thread, which this object marks for `lil_client::blocking`'s check (QA-026).

use core::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QMap, QMapPair_QString_QVariant, QString, QVariant};
use lil_protocol::EventKind;
use tokio::task::AbortHandle;

use super::runtime::{Delivery, Runtime};
use crate::requests::{Requests, ShownWorkspace, client_error};

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QString, build_id, READ, CONSTANT)]
        #[qproperty(QString, connection, READ, NOTIFY)]
        #[qproperty(QString, core_protocol, READ, NOTIFY)]
        #[qproperty(bool, core_takes_all_topics, READ, NOTIFY)]
        #[qproperty(QString, core_build_id, READ, NOTIFY)]
        #[qproperty(QString, core_instance, READ, NOTIFY)]
        #[qproperty(QString, proof_warning, READ, NOTIFY)]
        #[qproperty(QVariant, workspace, READ, NOTIFY)]
        #[qproperty(QString, project, READ, NOTIFY)]
        #[qproperty(QVariant, unavailable, READ, NOTIFY)]
        #[qproperty(QString, channel_scheme, READ, NOTIFY)]
        #[qproperty(QVariant, start_times, READ, NOTIFY)]
        #[qproperty(QString, source_commit, READ, CONSTANT)]
        // sourceDirty: dirty when the build script last ran, which edits alone don't rerun: a hint.
        #[qproperty(bool, source_dirty, READ, CONSTANT)]
        #[qproperty(QString, plan_branch, READ, CONSTANT)]
        #[qproperty(bool, source_stamped, READ, CONSTANT)]
        type Core = super::CoreRust;

        /// `tools/call` of `tool` with `args_json` (a JSON object; empty for none).
        #[qinvokable]
        fn call(self: Pin<&mut Core>, tool: &QString, args_json: &QString) -> QString;

        /// The `app/*` method `method` with `params_json`.
        #[qinvokable]
        fn app_call(self: Pin<&mut Core>, method: &QString, params_json: &QString) -> QString;

        /// `backup/sheet_shown` for `destination`: the add's recovery sheet is on screen.
        #[qinvokable]
        fn sheet_shown(self: Pin<&mut Core>, destination: &QString) -> QString;

        /// `backup/add_state` for `destination`: whether the add stood, read only.
        #[qinvokable]
        fn add_state(self: Pin<&mut Core>, destination: &QString) -> QString;

        /// Drops request `request_id` and its outcome; `false` when it isn't open.
        #[qinvokable]
        fn cancel(self: Pin<&mut Core>, request_id: &QString) -> bool;

        #[qinvokable]
        fn subscribe(self: Pin<&mut Core>, topic: &QString);

        #[qinvokable]
        fn unsubscribe(self: Pin<&mut Core>, topic: &QString);

        /// `text` as shown: controls removed, bidi and zero-width marks made visible, at most
        /// `max_chars` characters (P4a-R8).
        #[qinvokable]
        fn shown_text(self: &Core, text: &QString, max_chars: i32) -> QString;

        /// `text` from a link, a `.lilref`, a target or a title as shown: `shownText`, with what
        /// may be a deny token cut first, in every spelling a toast or a URL decoder produces; a
        /// token split by a visible mark or written in fullwidth digits still shows (P4a-R9).
        #[qinvokable]
        fn shown_link_text(self: &Core, text: &QString, max_chars: i32) -> QString;

        /// `code`'s explanation page, `{happened, matters, todo}`, or null for a code with none
        /// (QA-111).
        #[qinvokable]
        fn explanation_page(self: &Core, code: &QString) -> QVariant;

        /// Switches to workspace `id` with a new hello (P4a-R34).
        #[qinvokable]
        fn set_workspace(self: Pin<&mut Core>, id: &QString) -> QString;

        /// A new hello on the workspace `suite.toml` names as the default now (a way out of a
        /// refused hello), or on none when there is no usable default.
        #[qinvokable]
        fn use_default_workspace(self: Pin<&mut Core>) -> QString;

        /// Sets the `project` property: what `app/set_context` answered, empty for none.
        #[qinvokable]
        fn note_project(self: Pin<&mut Core>, project: &QString);

        /// Tries to reach the core now (the Unavailable banner's "Try again").
        #[qinvokable]
        fn retry_now(self: &Core);

        /// Ends the core session now, as dropping the object would: the app's connection
        /// closes, so the core no longer counts the app as running. Every later request fails
        /// `core.unreachable`. `main.cpp` calls it once the event loop has ended.
        #[qinvokable]
        fn end_session(self: Pin<&mut Core>);

        /// The session's last seq of `topic`; -1 when it has none.
        #[qinvokable]
        fn last_seq(self: &Core, topic: &QString) -> f64;

        #[qsignal]
        fn call_finished(self: Pin<&mut Core>, id: QString, result_json: QString);

        #[qsignal]
        fn call_failed(self: Pin<&mut Core>, id: QString, error_json: QString);

        #[qsignal]
        fn call_pending_confirmation(self: Pin<&mut Core>, id: QString, pending_json: QString);

        /// The session's subscribe of `topic` came back ok: its events come from now on.
        #[qsignal]
        fn topic_subscribed(self: Pin<&mut Core>, topic: QString);

        #[qsignal]
        fn core_event(
            self: Pin<&mut Core>,
            topic: QString,
            kind: QString,
            seq: f64,
            data_json: QString,
        );
    }

    impl cxx_qt::Threading for Core {}
    impl cxx_qt::Initialize for Core {}

    unsafe extern "C++" {
        include!("lil_qt/src/qt/core_helpers.h");

        /// JSON text as a QVariant: an object is a map, `null` (or text that isn't JSON) an
        /// invalid variant, which QML reads as null.
        #[namespace = "lil_qt"]
        #[cxx_name = "jsonVariant"]
        fn json_variant(json: &str) -> QVariant;

        /// A new `Core` with no parent (the e2e tests', outside a QML engine).
        #[namespace = "lil_qt"]
        #[cxx_name = "newCore"]
        fn new_core() -> UniquePtr<Core>;
    }
}

pub use qobject::{Core, new_core};

/// `Core`'s Rust side.
pub struct CoreRust {
    build_id: QString,
    connection: QString,
    core_protocol: QString,
    core_takes_all_topics: bool,
    core_build_id: QString,
    core_instance: QString,
    proof_warning: QString,
    workspace: QVariant,
    /// The id of `workspace`, which each `call` and `app_call` is bound to.
    shown_workspace: ShownWorkspace,
    project: QString,
    unavailable: QVariant,
    /// `unavailable` as it came, to tell a change.
    unavailable_json: String,
    channel_scheme: QString,
    start_times: QVariant,
    source_commit: QString,
    source_dirty: bool,
    plan_branch: QString,
    source_stamped: bool,
    /// The open requests, with the task to abort on a cancel.
    requests: Requests<Option<AbortHandle>>,
    runtime: Option<Arc<Runtime>>,
}

impl Default for CoreRust {
    fn default() -> Self {
        let stamp = crate::build_stamp::current();
        Self {
            build_id: QString::from(lil_protocol::session::BUILD_ID),
            connection: QString::from("connecting"),
            core_protocol: QString::default(),
            core_takes_all_topics: false,
            core_build_id: QString::default(),
            core_instance: QString::default(),
            proof_warning: QString::default(),
            workspace: QVariant::default(),
            shown_workspace: ShownWorkspace::default(),
            project: QString::default(),
            unavailable: qobject::json_variant("null"),
            unavailable_json: "null".to_string(),
            channel_scheme: QString::default(),
            start_times: qobject::json_variant("{}"),
            source_commit: QString::from(stamp.commit.as_deref().unwrap_or_default()),
            source_dirty: stamp.dirty,
            plan_branch: QString::from(stamp.plan_branch.as_deref().unwrap_or_default()),
            source_stamped: stamp.stamped(),
            requests: Requests::new(),
            runtime: None,
        }
    }
}

/// The newest `Core`, told of the start times as `main.cpp` notes them.
static NEWEST: Mutex<Option<cxx_qt::CxxQtThread<Core>>> = Mutex::new(None);

impl cxx_qt::Initialize for Core {
    fn initialize(mut self: Pin<&mut Self>) {
        lil_client::mark_gui_thread();
        let thread = self.qt_thread();
        *NEWEST.lock().unwrap_or_else(PoisonError::into_inner) = Some(thread.clone());
        let post = Box::new(move |batch: Vec<Delivery>| {
            thread.queue(move |core| apply(core, batch)).map_err(|_| ())
        });
        let setup = super::setup();
        if let Some(scheme) = setup.as_ref().map(|cfg| cfg.env.activation_scheme()) {
            self.as_mut().rust_mut().channel_scheme = QString::from(scheme.as_str());
            self.as_mut().channel_scheme_changed();
        }
        match Runtime::start(setup, post) {
            Ok(runtime) => self.as_mut().rust_mut().runtime = Some(Arc::new(runtime)),
            Err(e) => {
                tracing::error!(error = %e, "the core session's runtime didn't start");
                self.as_mut().rust_mut().connection = QString::from("unavailable");
                self.as_mut().connection_changed();
            }
        }
        refresh_start_times(self);
    }
}

impl Drop for CoreRust {
    fn drop(&mut self) {
        let open = self.requests.drain().len();
        if open > 0 {
            // APP-029: a call still waiting on its confirmation is cancelled with the app.
            tracing::info!(
                open,
                "the app closed with requests open; they were cancelled"
            );
        }
    }
}

/// Applies a batch from the runtime, in order, on the GUI thread.
fn apply(mut core: Pin<&mut Core>, batch: Vec<Delivery>) {
    for delivery in batch {
        match delivery {
            Delivery::State(view) => {
                // Stored whole first: whatever runs on a signal reads this state, not half of it.
                let connection = QString::from(view.connection);
                let connection_changed = core.connection != connection;
                if connection_changed {
                    core.as_mut().rust_mut().connection = connection;
                }
                let protocol = view.core_protocol.map(|p| QString::from(p.as_str()));
                let protocol_changed = protocol.as_ref().is_some_and(|p| core.core_protocol != *p);
                if let (true, Some(protocol)) = (protocol_changed, protocol) {
                    core.as_mut().rust_mut().core_protocol = protocol;
                }
                let takes_changed = core.core_takes_all_topics != view.takes_all_topics;
                if takes_changed {
                    core.as_mut().rust_mut().core_takes_all_topics = view.takes_all_topics;
                }
                let build_id = view.core_build_id.map(|b| QString::from(b.as_str()));
                let build_id_changed = build_id.as_ref().is_some_and(|b| core.core_build_id != *b);
                if let (true, Some(build_id)) = (build_id_changed, build_id) {
                    core.as_mut().rust_mut().core_build_id = build_id;
                }
                let instance = view.core_instance.map(|i| QString::from(i.as_str()));
                let instance_changed = instance.as_ref().is_some_and(|i| core.core_instance != *i);
                if let (true, Some(instance)) = (instance_changed, instance) {
                    core.as_mut().rust_mut().core_instance = instance;
                }
                let warning = view.proof_warning.map(|w| QString::from(w.as_str()));
                let warning_changed = warning.as_ref().is_some_and(|w| core.proof_warning != *w);
                if let (true, Some(warning)) = (warning_changed, warning) {
                    core.as_mut().rust_mut().proof_warning = warning;
                }
                let workspace_changed = view.workspace.is_some();
                core.as_mut()
                    .rust_mut()
                    .shown_workspace
                    .apply(view.workspace.as_ref().map(Option::as_deref));
                if let Some(workspace) = view.workspace {
                    let json = workspace.unwrap_or_else(|| "null".to_string());
                    core.as_mut().rust_mut().workspace = qobject::json_variant(&json);
                }
                let unavailable_json = view.unavailable.unwrap_or_else(|| "null".to_string());
                let unavailable_changed = core.unavailable_json != unavailable_json;
                if unavailable_changed {
                    core.as_mut().rust_mut().unavailable = qobject::json_variant(&unavailable_json);
                    core.as_mut().rust_mut().unavailable_json = unavailable_json;
                }
                if protocol_changed {
                    core.as_mut().core_protocol_changed();
                }
                if takes_changed {
                    core.as_mut().core_takes_all_topics_changed();
                }
                if build_id_changed {
                    core.as_mut().core_build_id_changed();
                }
                if instance_changed {
                    core.as_mut().core_instance_changed();
                }
                if warning_changed {
                    core.as_mut().proof_warning_changed();
                }
                if unavailable_changed {
                    core.as_mut().unavailable_changed();
                }
                if workspace_changed {
                    core.as_mut().workspace_changed();
                }
                if connection_changed {
                    core.as_mut().connection_changed();
                }
            }
            Delivery::Finished { id, json } => {
                if core.as_mut().rust_mut().requests.finish(&id).is_some() {
                    core.as_mut()
                        .call_finished(QString::from(id.as_str()), QString::from(json.as_str()));
                }
            }
            Delivery::Failed { id, json } => {
                if core.as_mut().rust_mut().requests.finish(&id).is_some() {
                    core.as_mut()
                        .call_failed(QString::from(id.as_str()), QString::from(json.as_str()));
                }
            }
            Delivery::Pending { id, json, open } => {
                let still = if open {
                    core.requests.is_open(&id)
                } else {
                    core.as_mut().rust_mut().requests.finish(&id).is_some()
                };
                if still {
                    core.as_mut().call_pending_confirmation(
                        QString::from(id.as_str()),
                        QString::from(json.as_str()),
                    );
                }
            }
            Delivery::Subscribed(topic) => {
                core.as_mut()
                    .topic_subscribed(QString::from(topic.as_str()));
            }
            Delivery::Event(ev) => {
                let kind = match ev.kind {
                    EventKind::Event => "event",
                    EventKind::Snapshot => "snapshot",
                    EventKind::ResyncRequired => "resync_required",
                };
                #[allow(clippy::cast_precision_loss, reason = "seqs stay far below 2^53")]
                let seq = ev.seq as f64;
                core.as_mut().core_event(
                    QString::from(ev.topic.as_str()),
                    QString::from(kind),
                    seq,
                    QString::from(ev.data.to_string().as_str()),
                );
            }
        }
    }
    if let Some(runtime) = core.runtime.clone() {
        runtime.drained();
    }
}

/// `startTimes` from what `main.cpp` noted ([`super::note_start_time`]).
fn refresh_start_times(mut core: Pin<&mut Core>) {
    let times = super::start_times_json();
    core.as_mut().rust_mut().start_times = qobject::json_variant(&times);
    core.as_mut().start_times_changed();
}

/// Tells the newest `Core` that a start time was noted.
pub(super) fn start_time_noted() {
    let newest = NEWEST
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    if let Some(thread) = newest {
        // A Core that is gone has nothing to show.
        let _ = thread.queue(refresh_start_times);
    }
}

/// Fails request `id` with `core.unreachable` from the event loop, after the call that made it
/// has returned: a `Core` whose runtime didn't start.
fn unreachable_later(core: Pin<&mut Core>, id: &str) {
    let error = client_error(
        &lil_client::ClientError::NotConnected,
        &lil_client::mint_id("tr"),
    );
    let json = serde_json::to_string(&error).expect("an error body serialises");
    let id = id.to_string();
    // A Core that is gone has nobody to tell.
    let _ = core.qt_thread().queue(move |mut core| {
        if core.as_mut().rust_mut().requests.finish(&id).is_some() {
            core.as_mut()
                .call_failed(QString::from(id.as_str()), QString::from(json.as_str()));
        }
    });
}

impl qobject::Core {
    /// Opens a request and hands it to `start`, the runtime's call; without a runtime it fails
    /// `core.unreachable` from the event loop.
    fn request(
        mut self: Pin<&mut Self>,
        start: impl FnOnce(&Runtime, String) -> Option<AbortHandle>,
    ) -> QString {
        let id = self.as_mut().rust_mut().requests.open(None);
        match self.runtime.clone() {
            Some(runtime) => {
                if let Some(task) = start(&runtime, id.clone()) {
                    self.as_mut().rust_mut().requests.set(&id, Some(task));
                }
            }
            None => unreachable_later(self.as_mut(), &id),
        }
        QString::from(id.as_str())
    }

    /// Bound to the workspace `workspace` shows now, read here on the GUI thread (`runtime`
    /// module docs, "Bound calls").
    pub fn call(self: Pin<&mut Self>, tool: &QString, args_json: &QString) -> QString {
        let (tool, args) = (tool.to_string(), args_json.to_string());
        let workspace = self.shown_workspace.id().map(str::to_string);
        self.request(move |runtime, id| runtime.call(id, tool, &args, workspace))
    }

    /// Bound as `call` is.
    pub fn app_call(self: Pin<&mut Self>, method: &QString, params_json: &QString) -> QString {
        let (method, params) = (method.to_string(), params_json.to_string());
        let workspace = self.shown_workspace.id().map(str::to_string);
        self.request(move |runtime, id| runtime.app_call(id, method, &params, workspace))
    }

    /// Bound as `call` is.
    pub fn sheet_shown(self: Pin<&mut Self>, destination: &QString) -> QString {
        let destination = destination.to_string();
        let workspace = self.shown_workspace.id().map(str::to_string);
        self.request(move |runtime, id| runtime.sheet_shown(id, destination, workspace))
    }

    /// Bound as `call` is.
    pub fn add_state(self: Pin<&mut Self>, destination: &QString) -> QString {
        let destination = destination.to_string();
        let workspace = self.shown_workspace.id().map(str::to_string);
        self.request(move |runtime, id| runtime.add_state(id, destination, workspace))
    }

    pub fn set_workspace(self: Pin<&mut Self>, ws: &QString) -> QString {
        let ws = ws.to_string();
        self.request(move |runtime, id| runtime.set_workspace(id, ws))
    }

    pub fn use_default_workspace(self: Pin<&mut Self>) -> QString {
        self.request(Runtime::use_default_workspace)
    }

    pub fn cancel(mut self: Pin<&mut Self>, request_id: &QString) -> bool {
        match self
            .as_mut()
            .rust_mut()
            .requests
            .cancel(&request_id.to_string())
        {
            Some(task) => {
                if let Some(task) = task {
                    task.abort();
                }
                true
            }
            None => false,
        }
    }

    pub fn subscribe(self: Pin<&mut Self>, topic: &QString) {
        if let Some(runtime) = &self.runtime {
            runtime.subscribe(topic.to_string());
        }
    }

    pub fn unsubscribe(self: Pin<&mut Self>, topic: &QString) {
        if let Some(runtime) = &self.runtime {
            runtime.unsubscribe(topic.to_string());
        }
    }

    pub fn shown_text(&self, text: &QString, max_chars: i32) -> QString {
        let max = usize::try_from(max_chars).unwrap_or(0);
        QString::from(lil_parse::shown_text(&text.to_string(), max).as_str())
    }

    pub fn explanation_page(&self, code: &QString) -> QVariant {
        page_variant(&code.to_string())
    }

    pub fn shown_link_text(&self, text: &QString, max_chars: i32) -> QString {
        let max = usize::try_from(max_chars).unwrap_or(0);
        QString::from(crate::args::shown_outside(&text.to_string(), max).as_str())
    }

    pub fn note_project(mut self: Pin<&mut Self>, project: &QString) {
        if self.project != *project {
            self.as_mut().rust_mut().project = project.clone();
            self.as_mut().project_changed();
        }
    }

    pub fn retry_now(&self) {
        if let Some(runtime) = &self.runtime {
            runtime.retry_now();
        }
    }

    pub fn end_session(mut self: Pin<&mut Self>) {
        // The object holds the only lasting reference: dropping it is `Runtime::drop`, which
        // closes the session's connection within its short bound.
        if let Some(runtime) = self.as_mut().rust_mut().runtime.take() {
            drop(runtime);
            tracing::info!("the core session ended with the app");
        }
    }

    pub fn last_seq(&self, topic: &QString) -> f64 {
        #[allow(clippy::cast_precision_loss, reason = "seqs stay far below 2^53")]
        self.runtime
            .as_ref()
            .and_then(|r| r.last_seq(&topic.to_string()))
            .map_or(-1.0, |seq| seq as f64)
    }
}

/// `code`'s page from `lil_protocol::explanations` as a map of its three parts; an invalid
/// variant (QML's null) for a code with no page.
fn page_variant(code: &str) -> QVariant {
    let Some(page) = lil_protocol::explanations::page(code) else {
        return QVariant::default();
    };
    let mut map = QMap::<QMapPair_QString_QVariant>::default();
    for (part, text) in [
        ("happened", &page.happened),
        ("matters", &page.matters),
        ("todo", &page.todo),
    ] {
        map.insert(
            QString::from(part),
            QVariant::from(&QString::from(text.as_str())),
        );
    }
    QVariant::from(&map)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// QA-111: `Core.explanationPage` gives every catalogue code's page as the suite ships it,
    /// part for part, and null for a code with none.
    #[test]
    fn explanation_page_is_the_shipped_page_of_every_code() {
        for spec in lil_protocol::codes::ALL {
            let page = lil_protocol::explanations::page(spec.code)
                .unwrap_or_else(|| panic!("{} has a page", spec.code));
            let map = page_variant(spec.code)
                .value::<QMap<QMapPair_QString_QVariant>>()
                .unwrap_or_else(|| panic!("{}'s page is a map", spec.code));
            assert_eq!(map.len(), 3, "{}: three parts", spec.code);
            for (part, text) in [
                ("happened", &page.happened),
                ("matters", &page.matters),
                ("todo", &page.todo),
            ] {
                let shown = map
                    .get(&QString::from(part))
                    .and_then(|v| v.value::<QString>())
                    .map(|q| q.to_string());
                assert_eq!(
                    shown.as_deref(),
                    Some(text.as_str()),
                    "{} {part}",
                    spec.code
                );
            }
        }
        assert!(
            page_variant("no.such_code")
                .value::<QMap<QMapPair_QString_QVariant>>()
                .is_none()
        );
    }
}
