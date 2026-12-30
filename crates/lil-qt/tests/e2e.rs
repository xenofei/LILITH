//! The `Core` object against a real test-channel core (APP-024, APP-026–029, APP-139, ARCH-118,
//! QA-026). CTest runs it as `lil_qt_e2e` (label `qml`):
//! `cargo test --locked -p lil_qt --features qt --test e2e`, with `QMAKE` naming the Qt pair's
//! qmake and its `bin` on `PATH`.
//!
//! **The Qt test identity (ruling Q4).** A real test core grants `ui:*` only to an app it can
//! verify from the client process's image: `lil-image.exe`, or on a test channel
//! `lil-test-app.exe`, in the folder of the core's own executable (ARCH-045, ARCH-046). A
//! cargo test binary is `cli`, and `cli` can't answer a confirmation (`caller.not_allowed`).
//! So each test runs in two processes:
//! 1. **The launcher** (the test as cargo runs it) copies the test binaries' `lil-core.exe` and
//!    this test binary itself, renamed `lil-test-app.exe`, into a fresh folder, and runs that
//!    copy with `--exact <test> --test-threads=1` and `LIL_QT_E2E_CHILD=1`. It only checks the
//!    copy's exit code and shows its output.
//! 2. **The copy** runs the test's body: it makes its own `TestEnv`, starts the core from its
//!    own folder (`CoreFixture::start_exe`), so that core trusts the folder and takes the copy
//!    for `ui:test`, and starts its own Qt event loop on a thread (`QCoreApplication`, which is
//!    all `CxxQtThread::queue` needs) with a `Core` object connected as `ui:test`. The body
//!    drives `Core` through its invokables on that thread and watches its signals.
//!
//! Tasks 19, 21 and 22 can do the same for any Qt test that needs a real core and an app's
//! answer: [`launch`] and [`Probe`] are the whole route. Tests that need the notification path
//! call `test.desktop {handlers: true}` first (a test core starts with handlers missing).

#![cfg(feature = "qt")]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use cxx_qt::Threading as _;
use cxx_qt_lib::{QCoreApplication, QString};
use lil_client::{ClientConfig, StartPolicy};
use lil_qt::qt::core_object::{Core, new_core};
use lil_testkit::{CoreFixture, FakeComfy, TestEnv, ensure_built};
use serde_json::{Value, json};

/// Set in the copy's environment: run the test's body.
const CHILD: &str = "LIL_QT_E2E_CHILD";
/// The file the copy writes beside itself once the body has passed: a test name that matched
/// nothing would run no body and exit 0, so the launcher requires it (review M-13).
const RAN: &str = "body-ran";
/// A failure deadline for each wait, never a measurement.
const DEADLINE: Duration = Duration::from_secs(30);

// ---------------------------------------------------------------------------------------------
// The two processes.
// ---------------------------------------------------------------------------------------------

/// Runs `body` in the copy (module docs); in the launcher, starts the copy and checks it.
fn launch(test: &str, body: impl FnOnce()) {
    if std::env::var_os(CHILD).is_some() {
        body();
        std::fs::write(own_folder().join(RAN), test).expect("write the body's marker");
        // The test passed. Its Qt event loop still runs on its own thread: ExitProcess ends
        // that thread before Qt's DLLs unload, where returning from main would run the exe's
        // static destructors under it.
        std::process::exit(0);
    }
    let folder = tempfile::Builder::new()
        .prefix("lil-qt-e2e-")
        .tempdir()
        .expect("a folder for the copies");
    let core = folder.path().join("lil-core.exe");
    let app = folder.path().join("lil-test-app.exe");
    std::fs::copy(&ensure_built().lil_core, &core).expect("copy lil-core.exe");
    std::fs::copy(std::env::current_exe().expect("this test's exe"), &app)
        .expect("copy this test as lil-test-app.exe");
    let out = folder.path().join("child.out");
    let err = folder.path().join("child.err");
    let mut child = Command::new(&app)
        .args([test, "--exact", "--nocapture", "--test-threads=1"])
        .env(CHILD, "1")
        .stdin(Stdio::null())
        .stdout(std::fs::File::create(&out).expect("child.out"))
        .stderr(std::fs::File::create(&err).expect("child.err"))
        .spawn()
        .expect("start the copy");
    let deadline = Instant::now() + Duration::from_secs(300);
    let status = loop {
        if let Some(status) = child.try_wait().expect("the copy's status") {
            break Some(status);
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            break None;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
    let ok = status.is_some_and(|s| s.success());
    assert!(
        ok,
        "the copy running {test} ended {status:?}\n--- stdout\n{}\n--- stderr\n{}",
        read(&out),
        read(&err)
    );
    assert_eq!(
        read(&folder.path().join(RAN)),
        test,
        "the copy ran no body for {test} (does the name match the test's?)\n--- stdout\n{}",
        read(&out)
    );
    // The copy's core has drained by now; a scanner may still hold a copy for a moment.
    for _ in 0..50 {
        if std::fs::remove_dir_all(folder.path()).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The copy's own folder, where its core and itself live.
fn own_folder() -> PathBuf {
    std::env::current_exe()
        .expect("this exe")
        .parent()
        .expect("its folder")
        .to_path_buf()
}

/// A test channel with its core started from the copy's folder, and a `Core` connected to it
/// as `ui:test`, ready.
struct Rig {
    probe: Probe,
    core: Option<CoreFixture>,
    env: TestEnv,
}

impl Rig {
    /// `prepare` runs before the core starts (`suite.toml`, a fake ComfyUI).
    fn start(prepare: impl FnOnce(&TestEnv)) -> Rig {
        Rig::start_on(|env| {
            prepare(env);
            lil_protocol::NO_WORKSPACE.to_string()
        })
    }

    /// As [`Rig::start`], with the session's first hello naming the workspace `prepare` returns.
    fn start_on(prepare: impl FnOnce(&TestEnv) -> String) -> Rig {
        let env = TestEnv::new();
        let workspace = prepare(&env);
        let core = CoreFixture::start_exe(&env, &own_folder().join("lil-core.exe"));
        let mut cfg = ClientConfig::for_env(env.env.clone(), "ui:test".parse().unwrap())
            .expect("a client configuration");
        cfg.start = StartPolicy::NoStart;
        cfg.workspace = workspace;
        let mut probe = Probe::start(cfg);
        probe.wait_for(
            "the connection",
            |s| matches!(s, Seen::Connection(c) if c == "ready"),
        );
        Rig {
            probe,
            core: Some(core),
            env,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The Qt side: a Core on its own event loop.
// ---------------------------------------------------------------------------------------------

/// A signal of `Core`, as it was seen.
#[derive(Debug, Clone)]
enum Seen {
    Finished(String, Value),
    Failed(String, Value),
    Pending(String, Value),
    Event {
        topic: String,
        kind: String,
        seq: u64,
        data: Value,
        at: Instant,
    },
    Connection(String),
    /// `topicSubscribed(topic)`.
    Subscribed(String),
    /// What a handler of `connectionChanged` reads: `connection`, `coreProtocol` and the id of
    /// `workspace` at that moment.
    State(String, String, Option<String>),
}

/// The id in `Core.workspace`.
fn workspace_id(core: &Core) -> Option<String> {
    core.workspace()
        .value::<cxx_qt_lib::QMap<cxx_qt_lib::QMapPair_QString_QVariant>>()
        .and_then(|m| m.get(&QString::from("id")))
        .and_then(|v| v.value::<QString>())
        .map(|s| s.to_string())
}

/// A string field of `Core.unavailable`.
fn unavailable_field(core: &Core, field: &str) -> Option<String> {
    core.unavailable()
        .value::<cxx_qt_lib::QMap<cxx_qt_lib::QMapPair_QString_QVariant>>()
        .and_then(|m| m.get(&QString::from(field)))
        .and_then(|v| v.value::<QString>())
        .map(|s| s.to_string())
}

/// A `Core` on a Qt event loop of its own thread, driven through its invokables.
struct Probe {
    thread: cxx_qt::CxxQtThread<Core>,
    rx: mpsc::Receiver<Seen>,
    seen: Vec<Seen>,
}

fn parse(json: &QString) -> Value {
    serde_json::from_str(&json.to_string()).unwrap_or(Value::Null)
}

impl Probe {
    fn start(cfg: ClientConfig) -> Probe {
        lil_qt::qt::serve(cfg);
        let (thread_tx, thread_rx) = mpsc::channel();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut app = QCoreApplication::new();
            let mut core = new_core();
            let mut pinned = core.pin_mut();
            let t = tx.clone();
            pinned
                .as_mut()
                .on_call_finished(move |_, id, json| {
                    let _ = t.send(Seen::Finished(id.to_string(), parse(&json)));
                })
                .release();
            let t = tx.clone();
            pinned
                .as_mut()
                .on_call_failed(move |_, id, json| {
                    let _ = t.send(Seen::Failed(id.to_string(), parse(&json)));
                })
                .release();
            let t = tx.clone();
            pinned
                .as_mut()
                .on_call_pending_confirmation(move |_, id, json| {
                    let _ = t.send(Seen::Pending(id.to_string(), parse(&json)));
                })
                .release();
            let t = tx.clone();
            pinned
                .as_mut()
                .on_core_event(move |_, topic, kind, seq, json| {
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let seq = seq as u64;
                    let _ = t.send(Seen::Event {
                        topic: topic.to_string(),
                        kind: kind.to_string(),
                        seq,
                        data: parse(&json),
                        at: Instant::now(),
                    });
                })
                .release();
            let t = tx.clone();
            pinned
                .as_mut()
                .on_topic_subscribed(move |_, topic| {
                    let _ = t.send(Seen::Subscribed(topic.to_string()));
                })
                .release();
            let t = tx;
            pinned
                .as_mut()
                .on_connection_changed(move |core| {
                    let _ = t.send(Seen::Connection(core.connection().to_string()));
                    let _ = t.send(Seen::State(
                        core.connection().to_string(),
                        core.core_protocol().to_string(),
                        workspace_id(&core),
                    ));
                })
                .release();
            thread_tx.send(pinned.qt_thread()).expect("the test waits");
            app.pin_mut().exec();
            drop(core);
        });
        Probe {
            thread: thread_rx
                .recv_timeout(DEADLINE)
                .expect("the Qt thread starts"),
            rx,
            seen: Vec::new(),
        }
    }

    /// Runs `f` on the Qt thread and returns what it returned.
    fn on_gui<R: Send + 'static>(
        &self,
        f: impl FnOnce(core::pin::Pin<&mut Core>) -> R + Send + 'static,
    ) -> R {
        let (tx, rx) = mpsc::channel();
        self.thread
            .queue(move |core| {
                let _ = tx.send(f(core));
            })
            .expect("the Core is alive");
        rx.recv_timeout(DEADLINE).expect("the Qt thread answers")
    }

    fn call(&self, tool: &str, args: Value) -> String {
        let (tool, args) = (
            QString::from(tool),
            QString::from(args.to_string().as_str()),
        );
        self.on_gui(move |core| core.call(&tool, &args).to_string())
    }

    fn app_call(&self, method: &str, params: Value) -> String {
        let (method, params) = (
            QString::from(method),
            QString::from(params.to_string().as_str()),
        );
        self.on_gui(move |core| core.app_call(&method, &params).to_string())
    }

    fn subscribe(&self, topic: &str) {
        let topic = QString::from(topic);
        self.on_gui(move |core| core.subscribe(&topic));
    }

    fn unsubscribe(&self, topic: &str) {
        let topic = QString::from(topic);
        self.on_gui(move |core| core.unsubscribe(&topic));
    }

    fn last_seq(&self, topic: &str) -> f64 {
        let topic = QString::from(topic);
        self.on_gui(move |core| core.last_seq(&topic))
    }

    /// `Core.setWorkspace(id)`, which must succeed: its hello, once `Core.workspace` shows it
    /// too. A call is bound to the workspace that property shows, and the hello's answer can
    /// come before the state that sets it.
    fn switch_to(&mut self, id: &str) -> Value {
        let ws = QString::from(id);
        let request = self.on_gui(move |core| core.set_workspace(&ws).to_string());
        let hello = self.finished(&request);
        poll("the workspace property", || {
            let shown = self.on_gui(|core| workspace_id(&core));
            (shown.as_deref() == Some(id)).then_some(())
        });
        hello
    }

    /// The first signal (seen before, or within [`DEADLINE`]) that `pred` accepts, taken.
    fn wait_for(&mut self, what: &str, pred: impl Fn(&Seen) -> bool) -> Seen {
        if let Some(i) = self.seen.iter().position(&pred) {
            return self.seen.remove(i);
        }
        let deadline = Instant::now() + DEADLINE;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(s) if pred(&s) => return s,
                Ok(s) => self.seen.push(s),
                Err(_) => panic!("no {what} within {DEADLINE:?}; seen: {:#?}", self.seen),
            }
        }
    }

    /// Every signal that arrives within `within`, kept for later waits too.
    fn gather(&mut self, within: Duration) -> Vec<Seen> {
        let deadline = Instant::now() + within;
        while let Ok(s) = self
            .rx
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        {
            self.seen.push(s);
        }
        self.seen.clone()
    }

    /// The outcome of request `id`.
    fn outcome(&mut self, id: &str) -> Seen {
        self.wait_for(&format!("outcome of {id}"), |s| match s {
            Seen::Finished(rid, _) | Seen::Failed(rid, _) | Seen::Pending(rid, _) => rid == id,
            _ => false,
        })
    }

    /// The result of request `id`, which must finish ok.
    fn finished(&mut self, id: &str) -> Value {
        match self.outcome(id) {
            Seen::Finished(_, v) => v,
            other => panic!("{id} didn't finish ok: {other:?}"),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The tests.
// ---------------------------------------------------------------------------------------------

/// `Core.call` returns a request id at once and its result arrives as `callFinished` for that
/// id, on the GUI thread; the connection properties follow the session.
#[test] // spec: APP-024, APP-026, APP-028
fn call_finishes_through_the_core_object() {
    launch("call_finishes_through_the_core_object", || {
        let mut rig = Rig::start(|_| {});
        let props = rig.probe.on_gui(|core| {
            (
                core.connection().to_string(),
                core.channel_scheme().to_string(),
                core.core_protocol().to_string(),
                core.core_build_id().to_string(),
            )
        });
        assert_eq!(props.0, "ready");
        assert_eq!(props.1, rig.env.env.activation_scheme());
        assert_eq!(props.2, lil_protocol::PROTOCOL.to_string());
        assert_eq!(
            props.3,
            lil_protocol::session::BUILD_ID,
            "the hello's build id"
        );
        let id = rig.probe.call("test.echo", json!({"text": "hi"}));
        assert!(id.starts_with("rq_"), "{id}");
        let result = rig.probe.finished(&id);
        assert_eq!(result["structured"]["text"], "hi", "{result}");
    });
}

/// A protocol fault is not an unreachable core (PROTO-3): a request the core faults as invalid,
/// or that is too long to send, is `params.invalid`, and a method the core doesn't define is
/// `core.bug`. Neither is `core.unreachable`, which tells a caller to send the same thing again.
#[test] // spec: APP-028, QA-010
fn a_protocol_fault_is_not_an_unreachable_core() {
    launch("a_protocol_fault_is_not_an_unreachable_core", || {
        let mut rig = Rig::start(|_| {});
        let failed = |rig: &mut Rig, id: &str| match rig.probe.outcome(id) {
            Seen::Failed(_, error) => error,
            other => panic!("{id} didn't fail: {other:?}"),
        };
        // The core's -32602: `held_only` is for a resume.
        let id = rig
            .probe
            .app_call("app/queue.pause", json!({"held_only": true}));
        let error = failed(&mut rig, &id);
        assert_eq!(error["code"], "params.invalid", "{error}");
        assert_eq!(error["retry"], "after_resolve", "{error}");
        assert!(
            error["message"]
                .as_str()
                .is_some_and(|m| m.contains("held_only")),
            "the fault's own text: {error}"
        );
        // The core's -32601.
        let id = rig.probe.app_call("app/not.a.method", json!({}));
        let error = failed(&mut rig, &id);
        assert_eq!(error["code"], "core.bug", "{error}");
        assert_eq!(error["retry"], "never", "{error}");
        // The client's own line cap: the core never sees it.
        let id = rig
            .probe
            .call("test.echo", json!({"text": "x".repeat(5 << 20)}));
        let error = failed(&mut rig, &id);
        assert_eq!(error["code"], "params.invalid", "{error}");
        assert!(
            error["message"]
                .as_str()
                .is_some_and(|m| m.starts_with("Nothing was sent")),
            "{error}"
        );
        // The connection is as it was.
        let id = rig.probe.call("test.echo", json!({"text": "still"}));
        assert_eq!(rig.probe.finished(&id)["structured"]["text"], "still");
    });
}

/// DG-07: `endSession` ends the app's session at once. `main.cpp` calls it once the event loop has
/// ended, before it waits for the exports, so in those seconds an agent's `open_in` is told the
/// app isn't running (and gets the launch command) rather than being sent to a window that's gone.
#[test] // spec: APP-063, APP-064
fn end_session_leaves_the_core_s_running_apps() {
    launch("end_session_leaves_the_core_s_running_apps", || {
        // The test app, installed beside the core: `ui:test` opens PNG images.
        let exe = own_folder().join("lil-test-app.exe");
        std::fs::create_dir_all(own_folder().join("apps")).expect("the apps folder");
        std::fs::write(
            own_folder().join("apps").join("test.toml"),
            format!(
                "app = \"test\"\nexe = '{}'\n[[opens]]\ntypes = [\"image\"]\nformats = [\"png\"]\nintents = [\"open\"]\n",
                exe.display()
            ),
        )
        .expect("the test app's registration");
        let mut rig = Rig::start(|_| {});
        // As the shell does: the app follows its open requests. The answer to a call made after
        // the subscribe shows that it reached the core.
        rig.probe.subscribe("open_requests:test");
        let fence = rig.probe.call("test.echo", json!({"text": "fence"}));
        rig.probe.finished(&fence);
        let open = json!({"app": "test", "target": r"C:\pics\a.png", "intent": "open"});
        let id = rig.probe.call("open_in", open.clone());
        let answer = rig.probe.finished(&id);
        assert_eq!(answer["structured"]["running"], true, "{answer}");

        rig.probe.on_gui(|core| core.end_session());

        let mut cfg = ClientConfig::for_env(rig.env.env.clone(), "cli".parse().unwrap())
            .expect("a client configuration");
        cfg.start = StartPolicy::NoStart;
        let agent = lil_client::blocking::BlockingClient::connect(&cfg).expect("connect");
        let args = match open {
            Value::Object(args) => args,
            _ => unreachable!(),
        };
        poll("the app no longer running", || {
            let answer = agent
                .call_tool("open_in", args.clone(), None)
                .expect("open_in");
            let answer = serde_json::to_value(&answer).unwrap();
            (answer["structured"]["running"] == false).then_some(())
        });
        // Calls after the end fail at once: there is no session to make them.
        let id = rig.probe.call("test.echo", json!({"text": "after"}));
        match rig.probe.outcome(&id) {
            Seen::Failed(_, error) => assert_eq!(error["code"], "core.unreachable", "{error}"),
            other => panic!("a call after endSession: {other:?}"),
        }
    });
}

/// A monthly cap of 1 USD: a `test.destructive` call costing 5 asks about the cap.
const MONTHLY_1: &str = "[money]\ndisplay_currency = \"USD\"\n[caps]\nmonthly = \"1\"\n";

/// APP-029: the app's own call that passes a cap gets `pending_confirmation`; the request stays
/// open; once the app answers (here through `Core.appCall`, as the shared dialog does), `Core`
/// sends the call again once with its retry token, and the same request finishes with the
/// result. The call ran once.
#[test] // spec: APP-029, APP-054, CORE-091
fn a_cap_pending_call_retries_after_an_app_answer() {
    launch("a_cap_pending_call_retries_after_an_app_answer", || {
        let mut rig = Rig::start(|env| env.suite_toml_set(MONTHLY_1));
        let id = rig.probe.call("test.destructive", json!({"cost": "5"}));
        let pending = match rig.probe.outcome(&id) {
            Seen::Pending(_, p) => p,
            other => panic!("expected a pending confirmation, got {other:?}"),
        };
        assert_eq!(pending["covers"], json!(["cap"]), "{pending}");
        assert!(
            pending["retry_token"]
                .as_str()
                .is_some_and(|t| t.starts_with("ik_")),
            "the call's own key: {pending}"
        );
        let answer = rig.probe.app_call(
            "app/confirmation.answer",
            json!({"confirmation_id": pending["confirmation_id"], "answer": "approve",
                   "cap": {"action": "allow_once"}}),
        );
        rig.probe.finished(&answer);
        let result = rig.probe.finished(&id);
        assert_eq!(result["structured"]["count"], 1, "it ran once: {result}");
        // Exactly one resend (review M-6): the core logs one line per `tools/call` it took,
        // a replay included, and both carry the call's trace id.
        let logs = rig.env.env.logs_dir();
        let calls = |logs: &Path| -> Vec<String> {
            core_log_lines(logs)
                .into_iter()
                .filter(|l| l.contains("test.destructive") && l.contains("\"tool call "))
                .collect()
        };
        let lines = poll("the core's line for the resend", || {
            let lines = calls(&logs);
            lines
                .iter()
                .any(|l| l.contains("tool call ok"))
                .then_some(lines)
        });
        // Nothing more for the request.
        let later = rig.probe.gather(Duration::from_millis(500));
        assert!(
            !later.iter().any(|s| matches!(s,
                Seen::Finished(rid, _) | Seen::Failed(rid, _) | Seen::Pending(rid, _) if *rid == id)),
            "{later:#?}"
        );
        let lines_now = calls(&logs);
        assert_eq!(
            lines_now.len(),
            2,
            "one send and one resend: {lines_now:#?}"
        );
        assert_eq!(lines.len(), 2, "{lines:#?}");
        assert!(
            lines_now[0].contains("waits for a confirmation"),
            "{lines_now:#?}"
        );
    });
}

/// What the Confirmations panel reads, from a real core: the fixtures in
/// `apps/lil-ui-kit/tests/ConfirmShapes.js` hold these fields, and `covers` names what the
/// confirmation is about, not files. A deny is recorded `confirmed_via: app`, goes to the history
/// with its time, and a second answer gets `confirm.already_answered`.
#[test] // spec: APP-044, APP-046, APP-115
fn the_confirmation_fixtures_are_what_the_core_sends() {
    launch("the_confirmation_fixtures_are_what_the_core_sends", || {
        let mut rig = Rig::start(|env| env.suite_toml_set(MONTHLY_1));
        let call = rig.probe.call("test.destructive", json!({"cost": "5"}));
        let Seen::Pending(_, pending) = rig.probe.outcome(&call) else {
            panic!("expected a pending confirmation");
        };
        let id = pending["confirmation_id"].clone();
        let list = rig.probe.app_call(
            "app/confirmations.list",
            json!({"state": "pending", "limit": 500}),
        );
        let listed = rig.probe.finished(&list);
        let row = &listed["confirmations"][0];
        assert_eq!(row["id"], id, "{listed}");
        assert_eq!(row["tool"], "test.destructive");
        assert_eq!(row["arguments"]["cost"], "5");
        assert_eq!(row["caller_kind"], "ui:test");
        assert_eq!(row["covers"], json!(["cap"]));
        assert_eq!(row["state"], "pending");
        assert!(row["created"].is_string() && row["expires_at"].is_string());
        for absent in ["confirmed_via", "answered"] {
            assert!(row.get(absent).is_none(), "{absent}: {row}");
        }
        let hit = &row["cap"][0];
        assert_eq!(hit["cap"], "monthly", "{row}");
        for field in ["limit", "settled", "held", "estimate", "currency"] {
            assert!(hit[field].is_string(), "{field}: {row}");
        }
        let answer = rig.probe.app_call(
            "app/confirmation.answer",
            json!({"confirmation_id": id, "answer": "deny"}),
        );
        let answered = rig.probe.finished(&answer);
        let row = &answered["confirmation"];
        assert_eq!(row["state"], "denied", "{answered}");
        assert_eq!(row["confirmed_via"], "app");
        assert!(row["answered"].is_string());
        let list = rig.probe.app_call(
            "app/confirmations.list",
            json!({"state": "history", "limit": 500}),
        );
        let listed = rig.probe.finished(&list);
        assert_eq!(listed["confirmations"][0]["id"], id, "{listed}");
        let again = rig.probe.app_call(
            "app/confirmation.answer",
            json!({"confirmation_id": id, "answer": "approve", "cap": {"action": "allow_once"}}),
        );
        let Seen::Failed(_, error) = rig.probe.outcome(&again) else {
            panic!("expected a refusal");
        };
        assert_eq!(error["code"], "confirm.already_answered", "{error}");
    });
}

/// APP-027, APP-139: a job's progress reaches QML leading-edge, then at most 10 times a second,
/// and the last value it shows is the newest. A burst of 300 steps from the fake ComfyUI comes
/// through as a handful of updates, 100 ms or more apart, the last one at 300 of 300.
#[test] // spec: APP-027, APP-139
fn progress_events_arrive_at_most_10_per_second() {
    launch("progress_events_arrive_at_most_10_per_second", || {
        let fake = FakeComfy::start();
        fake.hold_prompts(true);
        let mut rig = Rig::start(|env| {
            env.suite_toml_set(&format!(
                "[engines.comfyui]\nport = {}\nroot = '{}'\nautostart = false\n",
                fake.port(),
                fake.root().display().to_string().replace('\'', "''")
            ));
        });
        let submit = |probe: &mut Probe, graph: Value| -> String {
            let id = probe.call("test.comfy_submit", json!({"graph": graph}));
            let result = probe.finished(&id);
            result["structured"]["job"]["job_id"]
                .as_str()
                .unwrap_or_else(|| panic!("no job id: {result}"))
                .to_string()
        };
        // A held first job keeps the second one queued in the suite while it is subscribed.
        submit(&mut rig.probe, json!("tiny"));
        let first_prompt = poll("the first prompt in ComfyUI", || {
            posted_prompts(&fake).first()?["prompt_id"]
                .as_str()
                .map(str::to_string)
        });
        let steps = 300;
        let job = submit(
            &mut rig.probe,
            json!({
                "3": {"class_type": "KSampler", "inputs": {"steps": steps, "seed": 1}},
                "5": {"class_type": "SaveImage", "inputs": {"filename_prefix": "ComfyUI"}},
            }),
        );
        let topic = format!("job:{job}");
        rig.probe.subscribe(&topic);
        poll("the job topic's subscription", || {
            (rig.probe.last_seq(&topic) >= 0.0).then_some(())
        });
        fake.release(&first_prompt);

        let progress = |s: &Seen| {
            matches!(s, Seen::Event { topic: t, data, .. }
                if *t == topic && data["kind"] == "progress")
        };
        // The last step shows as its progress update, or, when the job's status came within
        // 100 ms of it and replaced the waiting update (throttle, "Order on a topic"), in that
        // status (review M-7).
        let at_max = |s: &Seen| match s {
            Seen::Event { topic: t, data, .. } if *t == topic => {
                (data["kind"] == "progress" && data["value"] == steps)
                    || (data["kind"] == "status" && data["job"]["progress"]["value"] == steps)
            }
            _ => false,
        };
        let Seen::Event {
            at: last_at,
            data: last,
            ..
        } = rig.probe.wait_for("the last step", at_max)
        else {
            unreachable!()
        };
        let seen = rig.probe.gather(Duration::from_millis(400));
        let mut arrivals: Vec<(Instant, u64)> = seen
            .iter()
            .filter(|s| progress(s))
            .map(|s| match s {
                Seen::Event { at, data, .. } => (*at, data["value"].as_u64().unwrap_or(0)),
                _ => unreachable!(),
            })
            .collect();
        // The last step's update, taken by the wait above.
        if last["kind"] == "progress" {
            arrivals.push((last_at, steps));
        }
        arrivals.sort_by_key(|(at, _)| *at);
        assert!(
            arrivals.len() < usize::try_from(steps).unwrap() / 10,
            "{} updates for {steps} steps: {arrivals:?}",
            arrivals.len()
        );
        for pair in arrivals.windows(2) {
            let gap = pair[1].0.duration_since(pair[0].0);
            // 100 ms apart where they leave the throttle; the GUI thread's delivery jitters.
            assert!(
                gap >= Duration::from_millis(60),
                "two updates {gap:?} apart: {arrivals:?}"
            );
        }
        assert!(
            arrivals.iter().filter(|(_, v)| *v == steps).count()
                == usize::from(last["kind"] == "progress"),
            "the newest value once: {arrivals:?}"
        );
        fake.hold_prompts(false);
    });
}

/// ARCH-118: the trace id the app sends with a tool call (`tr_<16 hex>`, minted by `Core`)
/// comes back in the call's error and is on the core's log line for that call.
#[test] // spec: ARCH-118
fn trace_ids_reach_the_core_log() {
    launch("trace_ids_reach_the_core_log", || {
        let mut rig = Rig::start(|_| {});
        let id = rig
            .probe
            .call("test.write", json!({"label": "traced", "fail": true}));
        let error = match rig.probe.outcome(&id) {
            Seen::Failed(_, e) => e,
            other => panic!("expected the failure, got {other:?}"),
        };
        let trace = error["trace_id"].as_str().unwrap_or_default().to_string();
        assert!(
            trace.len() == 19
                && trace.starts_with("tr_")
                && trace[3..].bytes().all(|b| b.is_ascii_hexdigit()),
            "the app's own trace id: {error}"
        );
        let logs = rig.env.env.logs_dir();
        let line = poll("the core's log line with the trace id", || {
            core_log_lines(&logs).into_iter().find(|l| {
                l.contains(&trace) && l.contains("test.write") && l.contains("tool call failed")
            })
        });
        let line: Value = serde_json::from_str(&line).expect("a JSON log line");
        assert_eq!(
            line["fields"]["trace_id"], trace,
            "the line's own trace_id: {line}"
        );
    });
}

/// The session's `note_live` wiring (14b re-review 3, M1): a live-only subscribe sets the
/// topic's last seq from the core's answer, so a topic with history starts at its current seq:
/// the events published before the subscribe never come, the next one does.
#[test] // spec: ARCH-100, APP-033
fn a_live_subscribe_starts_at_the_topics_seq() {
    launch("a_live_subscribe_starts_at_the_topics_seq", || {
        let mut rig = Rig::start(|_| {});
        for n in 1..=3 {
            let id = rig
                .probe
                .call("test.emit", json!({"topic": "live", "data": {"n": n}}));
            rig.probe.finished(&id);
        }
        assert!(rig.probe.last_seq("test:live") < 0.0, "not subscribed yet");
        rig.probe.subscribe("test:live");
        poll("the subscribe's answer", || {
            (rig.probe.last_seq("test:live") >= 0.0).then_some(())
        });
        assert!(
            (rig.probe.last_seq("test:live") - 3.0).abs() < f64::EPSILON,
            "the answer's seq"
        );
        let id = rig
            .probe
            .call("test.emit", json!({"topic": "live", "data": {"n": 4}}));
        rig.probe.finished(&id);
        let ev = rig.probe.wait_for(
            "the live event",
            |s| matches!(s, Seen::Event { topic, .. } if topic == "test:live"),
        );
        let Seen::Event {
            seq, data, kind, ..
        } = ev
        else {
            unreachable!()
        };
        assert_eq!(
            (seq, kind.as_str(), data["n"].as_u64()),
            (4, "event", Some(4))
        );
    });
}

/// `*` (since `ALL_TOPICS_SINCE`, the event log's): `topicSubscribed("*")` says the core sends
/// every topic from then on, and an event of a topic nothing follows by name comes through `Core`.
#[test] // spec: APP-134, QA-106, APP-028
fn every_topic_comes_through_the_core_object_once_its_subscribe_is_answered() {
    launch(
        "every_topic_comes_through_the_core_object_once_its_subscribe_is_answered",
        || {
            let mut rig = Rig::start(|_| {});
            rig.probe.subscribe("*");
            rig.probe.wait_for(
                "the subscribe's answer",
                |s| matches!(s, Seen::Subscribed(topic) if topic == "*"),
            );
            let id = rig
                .probe
                .call("test.emit", json!({"topic": "anywhere", "data": {"n": 1}}));
            rig.probe.finished(&id);
            let ev = rig.probe.wait_for(
                "the event of a topic only `*` follows",
                |s| matches!(s, Seen::Event { topic, .. } if topic == "test:anywhere"),
            );
            let Seen::Event { seq, data, .. } = ev else {
                unreachable!()
            };
            assert_eq!((seq, data["n"].as_u64()), (1, Some(1)));
        },
    );
}

/// P4a-R34: `Core.setWorkspace` says a new hello naming the workspace; its result is that hello,
/// the `workspace` property follows, and a workspace the core doesn't serve fails with the
/// core's own code, `workspace.unsupported`, leaving the session where it was.
#[test] // spec: ARCH-030, ARCH-090
fn set_workspace_switches_or_fails_with_the_cores_code() {
    launch(
        "set_workspace_switches_or_fails_with_the_cores_code",
        || {
            let (mut served, mut other) = (PathBuf::new(), PathBuf::new());
            let mut rig = Rig::start(|env| {
                served = env.make_workspace("served");
                other = env.make_workspace("other");
                env.register_workspace(&served, true);
                env.register_workspace(&other, false);
            });
            let served_id = rig.env.workspace_id(&served);
            let ws = QString::from(served_id.as_str());
            let id = rig
                .probe
                .on_gui(move |core| core.set_workspace(&ws).to_string());
            let hello = rig.probe.finished(&id);
            assert_eq!(hello["workspace"]["id"], served_id.as_str(), "{hello}");
            poll("the workspace property", || {
                let shown = rig.probe.on_gui(|core| {
                    core.workspace()
                        .value::<cxx_qt_lib::QMap<cxx_qt_lib::QMapPair_QString_QVariant>>()
                        .and_then(|m| m.get(&QString::from("id")))
                        .and_then(|v| v.value::<QString>())
                        .map(|s| s.to_string())
                });
                (shown.as_deref() == Some(served_id.as_str())).then_some(())
            });

            let ws = QString::from(rig.env.workspace_id(&other).as_str());
            let id = rig
                .probe
                .on_gui(move |core| core.set_workspace(&ws).to_string());
            match rig.probe.outcome(&id) {
                Seen::Failed(_, error) => {
                    assert_eq!(error["code"], "workspace.unsupported", "{error}");
                }
                other => panic!("expected workspace.unsupported, got {other:?}"),
            }
            let still = rig.probe.call("test.echo", json!({"text": "still here"}));
            assert_eq!(
                rig.probe.finished(&still)["structured"]["text"],
                "still here"
            );
        },
    );
}

/// A state is stored whole before any signal, so nothing reads half of it: a screen reader would
/// otherwise hear "No workspace is open" on every start, as `ready` came before the workspace.
#[test] // spec: APP-033, APP-156
fn a_state_is_whole_when_connection_signals() {
    launch("a_state_is_whole_when_connection_signals", || {
        let mut served = PathBuf::new();
        let mut rig = Rig::start_on(|env| {
            served = env.make_workspace("served");
            env.register_workspace(&served, true);
            env.workspace_id(&served)
        });
        let expected = rig.env.workspace_id(&served);
        match rig.probe.wait_for(
            "the state at `ready`",
            |s| matches!(s, Seen::State(c, _, _) if c == "ready"),
        ) {
            Seen::State(_, protocol, workspace) => {
                assert!(!protocol.is_empty(), "the protocol is in already");
                assert_eq!(workspace.as_deref(), Some(expected.as_str()));
            }
            other => panic!("{other:?}"),
        }
    });
}

/// "Make this the default" against the real core: from `workspace.set_default`'s answer on, the
/// old session's every tool call is refused, and a new hello with the answer's id gets it back.
#[test] // spec: ARCH-030, ARCH-090, APP-006
fn after_set_default_the_old_session_is_refused_until_a_new_hello() {
    launch(
        "after_set_default_the_old_session_is_refused_until_a_new_hello",
        || {
            let (mut a, mut b) = (PathBuf::new(), PathBuf::new());
            let mut rig = Rig::start_on(|env| {
                a = env.make_workspace("a");
                b = env.make_workspace("b");
                env.register_workspace(&a, true);
                env.register_workspace(&b, false);
                env.workspace_id(&a)
            });
            rig.probe.subscribe("workspace");
            // The answer to a call made after the subscribe shows that it reached the core.
            let fence = rig.probe.call("test.echo", json!({"text": "fence"}));
            rig.probe.finished(&fence);
            let id = rig.probe.call(
                "workspace.set_default",
                json!({"path": b.display().to_string()}),
            );
            let answer = rig.probe.finished(&id);
            let new_id = answer["structured"]["id"].as_str().unwrap().to_string();
            assert_eq!(new_id, rig.env.workspace_id(&b), "{answer}");
            // The top bar follows this, so another client's move shows without a list read.
            match rig.probe.wait_for(
                "default_changed",
                |s| matches!(s, Seen::Event { topic, .. } if topic == "workspace"),
            ) {
                Seen::Event { kind, data, .. } => {
                    assert_eq!(kind, "event");
                    assert_eq!(data["kind"], "default_changed", "{data}");
                    assert_eq!(data["id"], new_id.as_str(), "{data}");
                }
                other => panic!("{other:?}"),
            }

            for (tool, args) in [
                ("test.echo", json!({"text": "old"})),
                ("workspaces.list", json!({})),
            ] {
                let id = rig.probe.call(tool, args);
                match rig.probe.outcome(&id) {
                    Seen::Failed(_, error) => {
                        assert_eq!(error["code"], "workspace.unsupported", "{tool}: {error}");
                    }
                    other => panic!("{tool} on the old session: {other:?}"),
                }
            }

            let hello = rig.probe.switch_to(&new_id);
            assert_eq!(hello["workspace"]["id"], new_id.as_str());
            let id = rig.probe.call("test.echo", json!({"text": "new"}));
            assert_eq!(rig.probe.finished(&id)["structured"]["text"], "new");
            let id = rig.probe.app_call("app/set_context", json!({}));
            let context = rig.probe.finished(&id);
            // A workspace without projects: its default project (CORE-182).
            assert_eq!(context["effective_project"], "gallery", "{context}");
        },
    );
}

/// The no-workspace banner reads the list again on this: a session with no workspace hears of it.
#[test] // spec: APP-016, ARCH-090
fn default_changed_reaches_a_session_with_no_workspace() {
    launch(
        "default_changed_reaches_a_session_with_no_workspace",
        || {
            let mut b = PathBuf::new();
            let mut rig = Rig::start(|env| {
                b = env.make_workspace("b");
                env.register_workspace(&b, false);
            });
            rig.probe.subscribe("workspace");
            let fence = rig.probe.call("workspaces.list", json!({}));
            rig.probe.finished(&fence);
            let id = rig.probe.call(
                "workspace.set_default",
                json!({"path": b.display().to_string()}),
            );
            let answer = rig.probe.finished(&id);
            match rig.probe.wait_for(
                "default_changed",
                |s| matches!(s, Seen::Event { topic, .. } if topic == "workspace"),
            ) {
                Seen::Event { data, .. } => {
                    assert_eq!(data["id"], answer["structured"]["id"], "{data}");
                }
                other => panic!("{other:?}"),
            }
        },
    );
}

/// `lil workspace use` elsewhere, then a lost connection: the hello names the old workspace and is
/// refused. `Core.unavailable` carries the core's words, and `useDefaultWorkspace` gets out.
#[test] // spec: ARCH-100, ARCH-090
fn a_refused_hello_shows_its_cause_and_the_default_gets_out() {
    launch(
        "a_refused_hello_shows_its_cause_and_the_default_gets_out",
        || {
            let (mut a, mut b) = (PathBuf::new(), PathBuf::new());
            let mut rig = Rig::start_on(|env| {
                a = env.make_workspace("a");
                b = env.make_workspace("b");
                env.register_workspace(&a, true);
                env.register_workspace(&b, false);
                env.workspace_id(&a)
            });
            // Another client's `lil workspace use`: the core is down, and suite.toml moves on.
            rig.core = None;
            rig.env.register_workspace(&b, true);
            rig.probe.wait_for(
                "the lost connection",
                |s| matches!(s, Seen::Connection(c) if c == "reconnecting"),
            );
            rig.core = Some(CoreFixture::start_exe(
                &rig.env,
                &own_folder().join("lil-core.exe"),
            ));
            rig.probe.wait_for(
                "the refused hello",
                |s| matches!(s, Seen::Connection(c) if c == "unavailable"),
            );
            let (cause, code, reason) = rig.probe.on_gui(|core| {
                (
                    unavailable_field(&core, "cause"),
                    unavailable_field(&core, "code"),
                    unavailable_field(&core, "reason"),
                )
            });
            assert_eq!(cause.as_deref(), Some("refused"));
            assert_eq!(code.as_deref(), Some("workspace.unsupported"));
            let reason = reason.unwrap_or_default();
            assert!(reason.contains("lil workspace use"), "the fix: {reason}");

            // A workspace file above the app's data folder (in the user folder, say) is never
            // what "Use the default workspace" opens (SH-07).
            assert!(rig.env.env.local_dir().starts_with(rig.env.root()));
            std::fs::write(rig.env.root().join("lilith.yaml"), "name: above\n")
                .expect("a workspace file above the data folder");
            let id = rig
                .probe
                .on_gui(|core| core.use_default_workspace().to_string());
            let hello = rig.probe.finished(&id);
            let new_id = rig.env.workspace_id(&b);
            assert_eq!(hello["workspace"]["id"], new_id.as_str(), "{hello}");
            poll("the workspace property", || {
                let shown = rig.probe.on_gui(|core| workspace_id(&core));
                (shown.as_deref() == Some(new_id.as_str())).then_some(())
            });
            poll("the cause cleared", || {
                let cause = rig.probe.on_gui(|core| unavailable_field(&core, "cause"));
                cause.is_none().then_some(())
            });
        },
    );
}

/// Review I-1: subscriptions are counted per topic and reach the session in order. Two panels
/// follow one topic: one leaves, the other keeps its events. An unsubscribe and a subscribe in a
/// row (a Loader reloading its panel) end subscribed.
///
/// The order rests on the runtime's one editor task (`edit_topics`), which makes the session's
/// subscribes and unsubscribes one at a time, as QML made them. The test fences on that: the
/// answer to a subscribe of another topic made after the four edits shows that they are all
/// done, so the event that follows shows the state they left (re-review R-M6).
#[test] // spec: APP-028, ARCH-100
fn topic_subscriptions_are_counted_and_kept_in_order() {
    launch("topic_subscriptions_are_counted_and_kept_in_order", || {
        let mut rig = Rig::start(|_| {});
        let emit = |probe: &mut Probe, n: u64| {
            let id = probe.call("test.emit", json!({"topic": "shared", "data": {"n": n}}));
            probe.finished(&id);
        };
        let event_n = |probe: &mut Probe, n: u64| {
            probe.wait_for(&format!("event {n}"), |s| {
                matches!(s, Seen::Event { topic, data, .. }
                    if topic == "test:shared" && data["n"] == n)
            });
        };
        // Two subscribers, then one leaves.
        rig.probe.subscribe("test:shared");
        rig.probe.subscribe("test:shared");
        poll("the subscription", || {
            (rig.probe.last_seq("test:shared") >= 0.0).then_some(())
        });
        rig.probe.unsubscribe("test:shared");
        emit(&mut rig.probe, 1);
        event_n(&mut rig.probe, 1);
        assert!(
            rig.probe.last_seq("test:shared") >= 1.0,
            "the session still follows it"
        );

        // The last one leaves and comes back at once: the session ends subscribed.
        rig.probe.unsubscribe("test:shared");
        rig.probe.subscribe("test:shared");
        rig.probe.unsubscribe("test:shared");
        rig.probe.subscribe("test:shared");
        rig.probe.subscribe("test:fence");
        poll("the fence's subscription", || {
            (rig.probe.last_seq("test:fence") >= 0.0).then_some(())
        });
        assert!(
            rig.probe.last_seq("test:shared") >= 0.0,
            "the last edit, a subscribe, left it subscribed"
        );
        emit(&mut rig.probe, 2);
        event_n(&mut rig.probe, 2);
    });
}

/// What the Settings panel reads and sends, from the real core: `desktop.get`'s fields, the one-key
/// `app/desktop.set` answered with the whole settings, the `desktop` topic's `{kind: "settings"}`,
/// and a category the core doesn't list refused, with nothing written.
#[test] // spec: APP-146, APP-039
fn desktop_settings_answer_as_the_settings_panel_reads_them() {
    launch(
        "desktop_settings_answer_as_the_settings_panel_reads_them",
        || {
            let mut rig = Rig::start(|_| {});
            rig.probe.subscribe("desktop");
            poll("the subscription", || {
                (rig.probe.last_seq("desktop") >= 0.0).then_some(())
            });

            let id = rig.probe.call("desktop.get", json!({"fresh": true}));
            let first = rig.probe.finished(&id)["structured"].clone();
            let categories = [
                "job_finished",
                "job_failed",
                "confirmation_waiting",
                "cap_alert",
                "director_decision",
                "agent_activity",
                "diagnostics",
            ];
            let mut listed: Vec<&str> = first["notifications"]
                .as_object()
                .expect("notifications")
                .keys()
                .map(String::as_str)
                .collect();
            listed.sort_unstable();
            let mut known = categories;
            known.sort_unstable();
            assert_eq!(listed, known, "exactly the suite's seven");
            for category in categories {
                assert_eq!(first["notifications"][category], true, "{category}");
            }
            assert_eq!(first["quiet_while_fullscreen"], true);
            assert_eq!(first["fullscreen_autopause"], false);
            assert_eq!(first["keep_awake_gpu"], true);
            assert!(first["keep_awake_available"].is_boolean());
            // A test core starts with its handlers missing, as the first-start card's fixtures do.
            assert_eq!(first["notification_path"]["handlers"], "missing");
            assert_eq!(first["notification_path"]["shortcut"], "ok");
            assert_eq!(first["notification_path"]["toasts"], "ready");

            // One key: the answer is the whole settings, directly (an `app/*` result).
            let id = rig.probe.app_call(
                "app/desktop.set",
                json!({"notifications": {"job_failed": false}}),
            );
            let answer = rig.probe.finished(&id);
            assert_eq!(answer["notifications"]["job_failed"], false);
            assert_eq!(answer["notifications"]["job_finished"], true);
            assert_eq!(answer["quiet_while_fullscreen"], true);
            assert!(answer["notification_path"].is_object());
            let event = rig.probe.wait_for("the settings event", |s| {
                matches!(s, Seen::Event { topic, data, .. }
                if topic == "desktop" && data["kind"] == "settings")
            });
            let Seen::Event { kind, data, .. } = event else {
                unreachable!()
            };
            assert_eq!(kind, "event");
            assert_eq!(data["settings"]["notifications"]["job_failed"], false);

            // Each switch's own field.
            let id = rig
                .probe
                .app_call("app/desktop.set", json!({"fullscreen_autopause": true}));
            assert_eq!(rig.probe.finished(&id)["fullscreen_autopause"], true);

            // A category it doesn't list: refused, and nothing changes.
            let id = rig.probe.app_call(
                "app/desktop.set",
                json!({"notifications": {"job_progress": true, "job_failed": true}}),
            );
            let Seen::Failed(_, error) = rig.probe.outcome(&id) else {
                panic!("job_progress wasn't refused")
            };
            // A -32602 reaches the app as a refusal, not as a lost core (PROTO-3).
            assert_eq!(error["code"], "params.invalid", "{error}");
            assert_eq!(error["retry"], "after_resolve", "{error}");
            let message = error["message"].as_str().expect("a message");
            assert!(message.contains("protocol error (-32602)"), "{message}");
            assert!(message.contains("job_progress"), "{message}");
            let id = rig.probe.call("desktop.get", json!({"fresh": true}));
            let after = rig.probe.finished(&id)["structured"].clone();
            assert_eq!(after["notifications"]["job_failed"], false);
            assert!(after["notifications"].get("job_progress").is_none());

            // The notification path a test sets is what a fresh read says, and an unavailable one has
            // its reason beside it.
            let id = rig.probe.call(
                "test.desktop",
                json!({"handlers": true, "toasts": "disabled_for_app"}),
            );
            rig.probe.finished(&id);
            let id = rig.probe.call("desktop.get", json!({"fresh": true}));
            let path = rig.probe.finished(&id)["structured"]["notification_path"].clone();
            assert_eq!(
                path,
                json!({"toasts": "unavailable", "toasts_reason": "disabled_for_app",
                   "shortcut": "ok", "handlers": "ok"})
            );
        },
    );
}

/// Set up's read never touches the app's cap prompts (Appendix G "Connections"). The app's session
/// asks; it reconnects, which leaves the old session on the core's list of those left; the read as
/// the bridge makes it comes, and the prompt stays pending. So it does when the app's connection
/// closes while a read is open. A Core object isn't used: its own session would hide the second case.
#[test] // spec: APP-022, APP-051
fn setup_s_read_leaves_a_pending_prompt_alone() {
    launch("setup_s_read_leaves_a_pending_prompt_alone", || {
        let env = TestEnv::new();
        env.suite_toml_set(MONTHLY_1);
        let ws = env.make_workspace("served");
        env.register_workspace(&ws, true);
        let _core = CoreFixture::start_exe(&env, &own_folder().join("lil-core.exe"));
        let mut cfg = ClientConfig::for_env(env.env.clone(), "ui:test".parse().unwrap())
            .expect("a client configuration");
        cfg.start = StartPolicy::NoStart;
        cfg.workspace = env.workspace_id(&ws);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let connect = |cfg: &ClientConfig| {
            rt.block_on(lil_client::Client::connect(cfg))
                .expect("connect")
        };
        let state_of = |c: &lil_client::Client, id: &str| -> String {
            for which in ["pending", "history"] {
                let got = rt
                    .block_on(c.app_call("app/confirmations.list", json!({"state": which})))
                    .expect("the list");
                let got = serde_json::to_value(&got).unwrap();
                let rows = got["confirmations"].as_array().cloned().unwrap_or_default();
                if let Some(row) = rows.iter().find(|r| r["id"] == id) {
                    return row["state"].as_str().unwrap_or_default().to_string();
                }
            }
            "not listed".to_string()
        };
        let ask_cap = |c: &lil_client::Client, key: &str| -> String {
            let mut args = serde_json::Map::new();
            args.insert("cost".to_string(), json!("5"));
            let got = rt
                .block_on(c.call_tool("test.destructive", args, Some(key.to_string())))
                .expect("the tool");
            let got = serde_json::to_value(&got).unwrap();
            got["confirmation_id"]
                .as_str()
                .unwrap_or_else(|| panic!("{got}"))
                .to_string()
        };
        let settle = || std::thread::sleep(Duration::from_millis(500));

        // A reconnect in the same workspace, then the read.
        let first = connect(&cfg);
        let prompt = ask_cap(&first, "ik_00000000000000b1");
        assert_eq!(state_of(&first, &prompt), "pending");
        drop(first);
        settle();
        let again = connect(&cfg);
        settle();
        assert_eq!(state_of(&again, &prompt), "pending", "a reconnect keeps it");
        let mut fresh = serde_json::Map::new();
        fresh.insert("fresh".to_string(), json!(true));
        let answer = lil_qt::setup::ask_core(&cfg, "desktop.get", fresh).expect("the read");
        assert!(matches!(answer, lil_protocol::Outcome::Ok(_)), "{answer:?}");
        settle();
        assert_eq!(state_of(&again, &prompt), "pending", "after Set up's read");

        // The app's connection closes while a read's is open.
        let read = connect(&lil_qt::setup::read_config(&cfg));
        drop(again);
        settle();
        let back = connect(&cfg);
        settle();
        assert_eq!(
            state_of(&back, &prompt),
            "pending",
            "after the app's connection closed beside a read"
        );
        drop(read);
        settle();
        assert_eq!(state_of(&back, &prompt), "pending", "and the read's closed");
    });
}

/// A toast's Deny, sent from the app's own process as `ui:*` with no workspace
/// (`single_instance::send_deny`, on `boot.rs`'s `deny_cfg`), ends only what it denies: the app's
/// unrelated cap prompt stays pending (Appendix G "Connections"). On the first connection, after a
/// same-core reconnect in the same workspace, when the app's connection closes while a Deny's is open,
/// and for an app with no workspace. A Core object isn't used: its own session would hide the third.
#[test] // spec: APP-029, APP-051
fn a_toast_s_deny_leaves_the_app_s_cap_prompts_alone() {
    launch("a_toast_s_deny_leaves_the_app_s_cap_prompts_alone", || {
        let env = TestEnv::new();
        env.suite_toml_set(MONTHLY_1);
        let ws = env.make_workspace("served");
        env.register_workspace(&ws, true);
        let _core = CoreFixture::start_exe(&env, &own_folder().join("lil-core.exe"));
        let mut app = ClientConfig::for_env(env.env.clone(), "ui:test".parse().unwrap())
            .expect("a client configuration");
        app.start = StartPolicy::NoStart;
        // As `deny_cfg`: the app's caller, no workspace named.
        let deny = app.clone();
        assert_eq!(deny.workspace, lil_protocol::NO_WORKSPACE);
        app.workspace = env.workspace_id(&ws);
        let mut script = app.clone();
        script.caller_kind = "cli".parse().unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let connect = |cfg: &ClientConfig| {
            rt.block_on(lil_client::Client::connect(cfg))
                .expect("connect")
        };
        let map = |v: Value| -> serde_json::Map<String, Value> {
            let Value::Object(m) = v else { unreachable!() };
            m
        };
        let state_of = |c: &lil_client::Client, id: &str| -> String {
            for which in ["pending", "history"] {
                let got = rt
                    .block_on(c.app_call("app/confirmations.list", json!({"state": which})))
                    .expect("the list");
                let got = serde_json::to_value(&got).unwrap();
                let rows = got["confirmations"].as_array().cloned().unwrap_or_default();
                if let Some(row) = rows.iter().find(|r| r["id"] == id) {
                    return row["state"].as_str().unwrap_or_default().to_string();
                }
            }
            "not listed".to_string()
        };
        let ask_cap = |c: &lil_client::Client, key: &str| -> String {
            let got = rt
                .block_on(c.call_tool(
                    "test.destructive",
                    map(json!({"cost": "5"})),
                    Some(key.to_string()),
                ))
                .expect("the tool");
            let got = serde_json::to_value(&got).unwrap();
            got["confirmation_id"]
                .as_str()
                .unwrap_or_else(|| panic!("{got}"))
                .to_string()
        };
        let cli = connect(&script);
        let told = rt
            .block_on(cli.call_tool("test.desktop", map(json!({"handlers": true})), None))
            .expect("test.desktop");
        assert!(matches!(told, lil_protocol::Outcome::Ok(_)), "{told:?}");
        // A script's confirmation, with its toast: the id and its real Deny token.
        let scripts_toast = |key: &str| -> (String, String) {
            let got = rt
                .block_on(cli.call_tool("test.destructive", map(json!({})), Some(key.to_string())))
                .expect("the tool");
            let got = serde_json::to_value(&got).unwrap();
            let id = got["confirmation_id"]
                .as_str()
                .unwrap_or_else(|| panic!("{got}"))
                .to_string();
            let head = format!(":deny/{id}/");
            let token = poll("the toast's Deny", || {
                let seen = rt
                    .block_on(cli.call_tool("test.desktop", map(json!({})), None))
                    .expect("test.desktop");
                let seen = serde_json::to_value(&seen).unwrap();
                let toasts = seen["structured"]["toasts"].as_array().cloned()?;
                toasts.iter().rev().find_map(|t| {
                    let xml = t["xml"].as_str()?;
                    let at = xml.find(&head)?;
                    Some(
                        xml[at + head.len()..]
                            .chars()
                            .take_while(char::is_ascii_hexdigit)
                            .collect::<String>(),
                    )
                })
            });
            (id, token)
        };
        let settle = || std::thread::sleep(Duration::from_millis(600));
        let do_deny = |id: &str, token: &str, c: &lil_client::Client, deny: &ClientConfig| {
            let outcome = lil_qt::single_instance::send_deny(deny, id, token);
            assert!(
                matches!(outcome, lil_qt::single_instance::DenyOutcome::Denied),
                "{outcome:?}"
            );
            settle();
            assert_eq!(state_of(c, id), "denied");
        };

        // The app's first connection, with its prompt.
        let first = connect(&app);
        let unrelated = ask_cap(&first, "ik_00000000000000c1");
        assert_eq!(state_of(&first, &unrelated), "pending");
        let (id, token) = scripts_toast("ik_00000000000000c2");
        do_deny(&id, &token, &first, &deny);
        assert_eq!(
            state_of(&first, &unrelated),
            "pending",
            "on a first connection"
        );

        // A same-core reconnect in the same workspace, then a Deny.
        drop(first);
        settle();
        let second = connect(&app);
        settle();
        assert_eq!(
            state_of(&second, &unrelated),
            "pending",
            "a reconnect keeps it"
        );
        let (id, token) = scripts_toast("ik_00000000000000c3");
        do_deny(&id, &token, &second, &deny);
        assert_eq!(
            state_of(&second, &unrelated),
            "pending",
            "after a reconnect, then a Deny of something else"
        );

        // The app's connection closes while a Deny's is open.
        let another = ask_cap(&second, "ik_00000000000000c4");
        let held = connect(&deny);
        drop(second);
        settle();
        let third = connect(&app);
        settle();
        assert_eq!(
            state_of(&third, &another),
            "pending",
            "after the app's connection closed beside a Deny's"
        );
        drop(held);
        drop(third);
        settle();

        // An app with no workspace.
        let mut none = app.clone();
        none.workspace = lil_protocol::NO_WORKSPACE.to_string();
        let c = connect(&none);
        let its_own = ask_cap(&c, "ik_00000000000000c5");
        drop(c);
        settle();
        let c = connect(&none);
        settle();
        let (id, token) = scripts_toast("ik_00000000000000c6");
        do_deny(&id, &token, &c, &deny);
        assert_eq!(
            state_of(&c, &its_own),
            "pending",
            "an app with no workspace"
        );
    });
}

/// XT-01 M5: an app that switches workspace (its process has a session in another workspace when
/// its old connection closes) has its old session's cap prompts cancelled at once, not when the
/// process exits. The default moves by an edit of `suite.toml`, which leaves the old workspace open
/// in the core, so the cancel is seen in its list (`workspace.set_default` closes it, and its
/// rows can't be read until it opens again).
#[test] // spec: APP-029, ARCH-030
fn a_switch_cancels_the_old_workspace_s_cap_prompts_at_once() {
    launch(
        "a_switch_cancels_the_old_workspace_s_cap_prompts_at_once",
        || {
            let env = TestEnv::new();
            env.suite_toml_set(MONTHLY_1);
            let one = env.make_workspace("one");
            let two = env.make_workspace("two");
            env.register_workspace(&one, true);
            env.register_workspace(&two, false);
            let _core = CoreFixture::start_exe(&env, &own_folder().join("lil-core.exe"));
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let connect = |workspace: String| {
                let mut cfg = ClientConfig::for_env(env.env.clone(), "ui:test".parse().unwrap())
                    .expect("a client configuration");
                cfg.start = StartPolicy::NoStart;
                cfg.workspace = workspace;
                rt.block_on(lil_client::Client::connect(&cfg))
                    .expect("connect")
            };
            let call = |c: &lil_client::Client, tool: &str, args: Value| -> Value {
                let Value::Object(args) = args else {
                    unreachable!()
                };
                let key = Some(lil_client::mint_id("ik"));
                let got = rt.block_on(c.call_tool(tool, args, key)).expect("the tool");
                serde_json::to_value(&got).unwrap()
            };
            let state_of = |c: &lil_client::Client, id: &str| -> String {
                for which in ["pending", "history"] {
                    let got = rt
                        .block_on(c.app_call("app/confirmations.list", json!({"state": which})))
                        .expect("the list");
                    let got = serde_json::to_value(&got).unwrap();
                    let rows = got["confirmations"].as_array().cloned().unwrap_or_default();
                    if let Some(row) = rows.iter().find(|r| r["id"] == id) {
                        return row["state"].as_str().unwrap_or_default().to_string();
                    }
                }
                "not listed".to_string()
            };

            // A, in workspace one, asks about the cap.
            let a = connect(env.workspace_id(&one));
            let asked = call(&a, "test.destructive", json!({"cost": "5"}));
            let id = asked["confirmation_id"]
                .as_str()
                .unwrap_or_else(|| panic!("{asked}"))
                .to_string();
            // The default moves, then the new hello: B, in workspace two, from the same process,
            // while A's connection is still open.
            env.register_workspace(&two, true);
            let b = connect(env.workspace_id(&two));
            assert_eq!(state_of(&b, &id), "pending", "A's connection is open");

            // A's connection closes: the process is in workspace two now, so the prompt ends
            // now, though the process still runs.
            drop(a);
            poll("the old workspace's prompt cancelled", || {
                (state_of(&b, &id) == "cancelled").then_some(())
            });
        },
    );
}

/// GT-19: a raise sent as the cap prompt sends it, against the real core. The prompt takes the cap's
/// name from the core's own view of the confirmation (`view.cap[i].cap`, CapPrompt.qml) and
/// answers `{action: "raise", raise_to: {cap, amount}}`; the core sets the cap, and the call that
/// asked is sent again once and runs once.
#[test] // spec: APP-029, CORE-008, CORE-091
fn a_raise_sent_as_the_cap_prompt_sends_it_sets_the_cap_and_runs_the_call_once() {
    launch(
        "a_raise_sent_as_the_cap_prompt_sends_it_sets_the_cap_and_runs_the_call_once",
        || {
            let mut rig = Rig::start(|env| env.suite_toml_set(MONTHLY_1));
            let id = rig.probe.call("test.destructive", json!({"cost": "5"}));
            let pending = match rig.probe.outcome(&id) {
                Seen::Pending(_, p) => p,
                other => panic!("expected a pending confirmation, got {other:?}"),
            };
            let confirmation = pending["confirmation_id"].as_str().unwrap().to_string();
            // The prompt's rows are the core's view of the confirmation.
            let list = rig
                .probe
                .app_call("app/confirmations.list", json!({"state": "pending"}));
            let listed = rig.probe.finished(&list);
            let view = listed["confirmations"]
                .as_array()
                .and_then(|rows| rows.iter().find(|r| r["id"] == confirmation.as_str()))
                .cloned()
                .unwrap_or_else(|| panic!("{confirmation} isn't listed: {listed}"));
            let cap = view["cap"][0]["cap"].clone();
            assert!(cap.is_string(), "the view's cap row: {view}");

            let answer = rig.probe.app_call(
                "app/confirmation.answer",
                json!({"confirmation_id": confirmation, "answer": "approve",
                       "cap": {"action": "raise", "raise_to": {"cap": cap, "amount": "10"}}}),
            );
            let answered = rig.probe.finished(&answer);
            assert_eq!(answered["confirmation"]["state"], "approved", "{answered}");
            let result = rig.probe.finished(&id);
            assert_eq!(result["structured"]["count"], 1, "it ran once: {result}");

            // The cap reads the raised amount.
            let read = rig.probe.call("caps.get", json!({}));
            let caps = rig.probe.finished(&read);
            let row = caps["structured"]["caps"]
                .as_array()
                .and_then(|rows| rows.iter().find(|r| r["cap"] == cap))
                .cloned()
                .unwrap_or_else(|| panic!("no {cap} row: {caps}"));
            assert_eq!(row["limit"], "10", "{caps}");
            // Nothing more for the request: it finished once.
            let later = rig.probe.gather(Duration::from_millis(500));
            assert!(
                !later.iter().any(|s| matches!(s,
                    Seen::Finished(rid, _) | Seen::Failed(rid, _) | Seen::Pending(rid, _) if *rid == id)),
                "{later:#?}"
            );
            let history = rig
                .probe
                .app_call("app/confirmations.list", json!({"state": "history"}));
            let history = rig.probe.finished(&history);
            let row = history["confirmations"]
                .as_array()
                .and_then(|rows| rows.iter().find(|r| r["id"] == confirmation.as_str()))
                .cloned()
                .unwrap_or_else(|| panic!("{confirmation} isn't in the history: {history}"));
            assert_eq!(row["state"], "approved", "{row}");
        },
    );
}

// ---------------------------------------------------------------------------------------------
// Helpers.
// ---------------------------------------------------------------------------------------------

/// Home's reads leave the session's project and the workspace's hint alone (ARCH-088): a call that
/// names a project makes it the active one and writes the hint, so Home names none. The hint is
/// `harbor`; every read Home makes, with its arguments, leaves it so, and `project.status {}` answers
/// for `harbor`. Reading `{project: "lantern"}` moves it, which is why Home mustn't.
#[test] // spec: APP-111, ARCH-088
fn home_s_reads_leave_the_hint_alone() {
    launch("home_s_reads_leave_the_hint_alone", || {
        let mut served = PathBuf::new();
        let mut rig = Rig::start(|env| {
            served = env.make_workspace("home");
            env.register_workspace(&served, true);
        });
        let served_id = rig.env.workspace_id(&served);
        rig.probe.switch_to(&served_id);
        for project in ["lantern", "harbor"] {
            let id = rig.probe.call(
                "project.create",
                json!({"project": project, "name": project}),
            );
            rig.probe.finished(&id);
        }
        let state = served.join(".lilith").join("state.json");
        let hint = || std::fs::read_to_string(&state).unwrap_or_default();
        let before = hint();
        assert!(before.contains("harbor"), "{before}");
        for (tool, args) in [
            ("projects.list", json!({})),
            ("project.status", json!({})),
            (
                "assets.query",
                json!({"sort": {"field": "updated", "dir": "desc"}, "limit": 12}),
            ),
            ("jobs.list", json!({"limit": 100, "status": "running"})),
            ("jobs.list", json!({"limit": 100, "order": "queue"})),
            ("jobs.list", json!({"limit": 100, "status": "queued"})),
            (
                "jobs.list",
                json!({"limit": 100, "since": "2026-01-01T00:00:00.500Z"}),
            ),
        ] {
            let id = rig.probe.call(tool, args.clone());
            let answer = rig.probe.finished(&id);
            if tool == "project.status" {
                assert_eq!(answer["structured"]["project"], "harbor", "{answer}");
            }
            assert_eq!(hint(), before, "{tool} {args} moved the hint");
        }
        let id = rig
            .probe
            .app_call("app/confirmations.list", json!({"state": "pending"}));
        rig.probe.finished(&id);
        assert_eq!(hint(), before);
        let id = rig
            .probe
            .call("project.status", json!({"project": "lantern"}));
        rig.probe.finished(&id);
        assert!(
            hint().contains("lantern"),
            "naming one moves it: {}",
            hint()
        );
    });
}

/// What the card lists on a real core (APP-111), as `home-check.ps1` steps through it: a job that
/// finished before the kept time, two that finished after it, each read through `jobs.list {since}`
/// and `away_items`. A kept time a second or more after a job's end doesn't list it again.
#[test] // spec: APP-111
fn the_card_lists_what_finished_after_the_kept_time() {
    launch("the_card_lists_what_finished_after_the_kept_time", || {
        let mut served = PathBuf::new();
        let mut rig = Rig::start(|env| {
            served = env.make_workspace("home");
            env.register_workspace(&served, true);
        });
        let served_id = rig.env.workspace_id(&served);
        rig.probe.switch_to(&served_id);
        let finish = |rig: &mut Rig| {
            let id = rig.probe.call("test.job", json!({"lane": "cpu"}));
            let job = rig.probe.finished(&id)["structured"]["job"]["job_id"]
                .as_str()
                .unwrap_or_else(|| panic!("no job id"))
                .to_string();
            let id = rig
                .probe
                .call("job.wait", json!({"job_id": job, "timeout_s": 30}));
            let waited = rig.probe.finished(&id);
            assert_eq!(
                waited["structured"]["job"]["status"], "succeeded",
                "{waited}"
            );
            job
        };
        // Now with a fraction, as Home keeps it.
        let kept_now = || {
            let secs = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or_default();
            lil_schema::time::rfc3339(secs).replace('Z', ".250Z")
        };
        let lines = |rig: &mut Rig, kept: &str| -> Vec<String> {
            let id = rig
                .probe
                .call("jobs.list", json!({"since": kept, "limit": 100}));
            let page = rig.probe.finished(&id);
            let items = lil_qt::away::away_items_json(&json!([page]).to_string(), "[]", kept);
            items
                .as_array()
                .unwrap_or_else(|| panic!("{items}"))
                .iter()
                .map(|l| l["id"].as_str().unwrap_or_default().to_string())
                .collect()
        };
        let first = finish(&mut rig);
        std::thread::sleep(Duration::from_millis(2100));
        let kept = kept_now();
        assert_eq!(
            lines(&mut rig, &kept),
            Vec::<String>::new(),
            "before: {first} is past"
        );
        let (second, third) = (finish(&mut rig), finish(&mut rig));
        let mut listed = lines(&mut rig, &kept);
        listed.sort();
        let mut want = vec![second.clone(), third.clone()];
        want.sort();
        assert_eq!(listed, want, "the two since, not {first}");
        // A time at least two seconds on, as the one more read's start would be, lists neither.
        std::thread::sleep(Duration::from_millis(2100));
        assert_eq!(lines(&mut rig, &kept_now()), Vec::<String>::new());
        // The old time still lists them: they aren't lost until the time moves.
        assert_eq!(lines(&mut rig, &kept).len(), 2);
    });
}

/// A session's project is set when `app/set_context` has answered: `project.status {}` asked after
/// that answers for it, and Home reads the counts again then (the switcher's `contextSet`).
#[test] // spec: APP-111, ARCH-088
fn counts_read_after_set_context_answer_for_its_project() {
    launch(
        "counts_read_after_set_context_answer_for_its_project",
        || {
            let mut served = PathBuf::new();
            let mut rig = Rig::start(|env| {
                served = env.make_workspace("home");
                env.register_workspace(&served, true);
            });
            let served_id = rig.env.workspace_id(&served);
            rig.probe.switch_to(&served_id);
            for project in ["lantern", "harbor"] {
                let id = rig.probe.call(
                    "project.create",
                    json!({"project": project, "name": project}),
                );
                rig.probe.finished(&id);
            }
            for i in 0..20 {
                let want = if i % 2 == 0 { "lantern" } else { "harbor" };
                let id = rig
                    .probe
                    .app_call("app/set_context", json!({"project": want}));
                rig.probe.finished(&id);
                let id = rig.probe.call("project.status", json!({}));
                let status = rig.probe.finished(&id);
                assert_eq!(status["structured"]["project"], want, "{status}");
            }
        },
    );
}

/// Home's reads against a real core (APP-111): each answers in the shape the panel reads, a time
/// with a fraction is taken as `since`, and the finished job it lists comes out of `away_items`.
#[test] // spec: APP-111
fn home_s_reads_have_the_shapes_home_reads() {
    launch("home_s_reads_have_the_shapes_home_reads", || {
        let mut served = PathBuf::new();
        let mut rig = Rig::start(|env| {
            served = env.make_workspace("home");
            env.register_workspace(&served, true);
        });
        let served_id = rig.env.workspace_id(&served);
        rig.probe.switch_to(&served_id);

        let id = rig.probe.call(
            "project.create",
            json!({"project": "lantern", "name": "Lantern"}),
        );
        rig.probe.finished(&id);
        let id = rig.probe.call("projects.list", json!({}));
        let list = rig.probe.finished(&id);
        let lantern = list["structured"]["projects"]
            .as_array()
            .and_then(|rows| rows.iter().find(|p| p["project"] == "lantern"))
            .cloned()
            .unwrap_or_else(|| panic!("{list}"));
        assert_eq!(lantern["name"], "Lantern", "{lantern}");
        assert_eq!(lantern["status"], "active", "{lantern}");
        assert_eq!(lantern["assets"], 0, "{lantern}");

        let id = rig
            .probe
            .call("project.status", json!({"project": "lantern"}));
        let status = rig.probe.finished(&id);
        assert_eq!(status["structured"]["project"], "lantern", "{status}");
        assert!(
            status["structured"]["assets_by_status"].is_object(),
            "{status}"
        );
        let id = rig
            .probe
            .call("project.status", json!({"project": "no-such-project"}));
        match rig.probe.outcome(&id) {
            Seen::Failed(_, error) => assert_eq!(error["code"], "project.unknown", "{error}"),
            other => panic!("expected project.unknown, got {other:?}"),
        }

        let id = rig.probe.call(
            "assets.query",
            json!({"sort": {"field": "updated", "dir": "desc"}, "limit": 12}),
        );
        let assets = rig.probe.finished(&id);
        assert!(assets["structured"]["assets"].is_array(), "{assets}");

        let id = rig.probe.call("test.job", json!({"lane": "cpu"}));
        let job = rig.probe.finished(&id)["structured"]["job"]["job_id"].clone();
        let job = job.as_str().unwrap_or_else(|| panic!("{job}")).to_string();
        let id = rig
            .probe
            .call("job.wait", json!({"job_id": job, "timeout_s": 30}));
        let waited = rig.probe.finished(&id);
        assert_eq!(
            waited["structured"]["job"]["status"], "succeeded",
            "{waited}"
        );

        let since = "2026-01-01T00:00:00.500Z";
        let id = rig
            .probe
            .call("jobs.list", json!({"since": since, "limit": 100}));
        let page = rig.probe.finished(&id);
        assert!(page["structured"]["next_cursor"].is_null(), "{page}");
        let id = rig
            .probe
            .app_call("app/confirmations.list", json!({"state": "pending"}));
        let pending = rig.probe.finished(&id);
        let rows = pending["confirmations"].to_string();
        assert!(pending["confirmations"].is_array(), "{pending}");

        let items = lil_qt::away::away_items_json(&json!([page]).to_string(), &rows, since);
        let line = items
            .as_array()
            .and_then(|lines| lines.iter().find(|l| l["id"] == job.as_str()))
            .cloned()
            .unwrap_or_else(|| panic!("{items}"));
        assert_eq!(line["kind"], "finished", "{line}");
        assert!(
            line["title"]
                .as_str()
                .is_some_and(|t| t.starts_with("Test job · ")),
            "{line}"
        );
        // Counted from after it, it isn't listed: by the core, nor by the card.
        let later = "2099-01-01T00:00:00Z";
        let id = rig
            .probe
            .call("jobs.list", json!({"since": later, "limit": 100}));
        let page = rig.probe.finished(&id);
        assert_eq!(page["structured"]["jobs"], json!([]), "{page}");
    });
}

/// Polls `f` every 20 ms until it gives a value, for at most [`DEADLINE`].
fn poll<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + DEADLINE;
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < deadline, "no {what} within {DEADLINE:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The bodies of the prompts the suite posted to the fake ComfyUI, in order.
fn posted_prompts(fake: &FakeComfy) -> Vec<Value> {
    fake.requests()
        .into_iter()
        .filter(|r| r.method == "POST" && r.path.trim_start_matches("/api") == "/prompt")
        .map(|r| r.body.unwrap_or(Value::Null))
        .collect()
}

/// Every line of the core's log files in `logs`.
fn core_log_lines(logs: &Path) -> Vec<String> {
    let Ok(dir) = std::fs::read_dir(logs) else {
        return Vec::new();
    };
    dir.filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("lil-core."))
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .flat_map(|text| text.lines().map(str::to_string).collect::<Vec<_>>())
        .collect()
}
