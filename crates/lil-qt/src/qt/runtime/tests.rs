//! The runtime's unit tests, its reports' and its answers' among them.

use std::sync::atomic::Ordering;

use lil_protocol::PROBE_TOOL;
use lil_protocol::session::{CoreInfo, HelloResult};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader};
use tokio::net::windows::named_pipe::NamedPipeServer;

use super::reports::HEARTBEAT_WAITING;
use super::*;

/// Once an attempt of a resend ended `Closed` (it may have been sent, and may have run), a
/// later attempt's "nothing was sent" is returned as `Closed`; without one, each failure stays
/// as it is.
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

/// A confirmations list the core can't send (over the line cap, -32603) would fail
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

    // The step `wait_for_answer` takes with each read: the over-cap list ends the wait.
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
    let server = lil_platform::pipe::create_instance(&env.env.pipe_name(), true).expect("the pipe");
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
        let (shared, mut fake, posted) = on_fake_core_with(&env, WS_NEW, quick(60_000, 100)).await;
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
        let (shared, mut fake, posted) = on_fake_core_with(&env, WS_NEW, quick(300, 2_000)).await;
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
        let (shared, mut fake, posted) = on_fake_core_with(&env, WS_NEW, quick(300, 2_000)).await;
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

/// A resend whose attempt ended `Closed` (it was sent, and may have run), when the next
/// connection is in another workspace, ends `Closed`, never "it wasn't sent again".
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
