//! A stand-in for the app, to rehearse the session test's steps ([`super`]) with no window. It
//! runs on a thread of its own and does what `main.cpp` and the runtime do, with the app's own
//! code for what it keeps, sends and counts ([`lil_qt::diagnostics`], [`lil_qt::session_run`]).
//!
//! Where it isn't the app: it speaks to the core through `lil-test-app`, so as `ui:test`; its
//! window, its click and its exit code are this file's; it writes the first frame's event itself,
//! as `lilshim::logEvent` is C++; its one QML file is named here; its clock runs `faster` times
//! as fast, so a session of seconds is one of 5 minutes to it.

use std::fs::File;
use std::io::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::Instant;

use lil_protocol::app::{DIAGNOSTICS_CAPABILITY, DIAGNOSTICS_REPORT};
use lil_qt::diagnostics::{UNSENT_FILE, load_unsent, next, save_unsent, sent};
use lil_qt::session_run::Run;
use lil_testkit::{FakeClock, TEST_APP_CAPABILITIES, TestApp, TestEnv};
use serde_json::{Value, json};

enum Asked {
    Click,
    Close,
}

pub struct StandIn {
    env: Arc<TestEnv>,
    faster: u32,
    window: Arc<AtomicBool>,
    asked: Option<Sender<Asked>>,
    main: Option<JoinHandle<i32>>,
    ended: Option<Option<i32>>,
}

impl StandIn {
    pub fn new(env: &Arc<TestEnv>, faster: u32) -> StandIn {
        StandIn {
            env: env.clone(),
            faster,
            window: Arc::default(),
            asked: None,
            main: None,
            ended: None,
        }
    }

    fn ask(&self, asked: Asked) {
        let _ = self.asked.as_ref().expect("it was started").send(asked);
    }
}

impl super::App for StandIn {
    fn start(&mut self, events: File) {
        let (tx, rx) = channel();
        let (env, window, faster) = (self.env.clone(), self.window.clone(), self.faster);
        self.asked = Some(tx);
        self.ended = None;
        self.main = Some(std::thread::spawn(move || {
            main(&env, events, &rx, &window, faster)
        }));
    }

    fn shown(&mut self) -> bool {
        self.window.load(Ordering::Acquire)
    }

    fn click(&mut self) {
        self.ask(Asked::Click);
    }

    fn close(&mut self) {
        self.ask(Asked::Close);
    }

    fn ended(&mut self) -> Option<Option<i32>> {
        if let Some(main) = self.main.take_if(|main| main.is_finished()) {
            self.ended = Some(main.join().ok());
        }
        self.ended
    }
}

/// Ends it, as the test's end kills the app.
impl Drop for StandIn {
    fn drop(&mut self) {
        self.asked = None;
        if let Some(main) = self.main.take() {
            let _ = main.join();
        }
    }
}

/// One run of the app; its exit code.
fn main(
    env: &TestEnv,
    mut events: File,
    asked: &Receiver<Asked>,
    window: &AtomicBool,
    faster: u32,
) -> i32 {
    let unsent = env.env.app_state_dir("image").join(UNSENT_FILE);
    let clock = FakeClock::new();
    let mut run = Run::default();
    load_unsent(&unsent);
    run.began();
    run.qml_file(super::TOP_BAR);
    window.store(true, Ordering::Release);
    let frame = json!({"event": "first_frame", "graphics_api": "none", "ms": 1.5, "t_ms": 1.5});
    writeln!(events, "{frame}").unwrap();
    run.window_shown(&*clock);
    let since = Instant::now();

    let mut offered = TEST_APP_CAPABILITIES.to_vec();
    offered.push(DIAGNOSTICS_CAPABILITY);
    let mut core = TestApp::start_with_capabilities(env, None, &[], &offered);
    let said = |key: &str| core.hello()[key].as_str().unwrap_or_default().to_string();
    run.core_ready(&said("instance_id"), &said("build_id"));
    // The shell's own reads.
    core.tool("diagnostics.findings", json!({}), None);
    run.core_answered();
    while let Some(report) = next() {
        let answer: Value = core.call(DIAGNOSTICS_REPORT, report);
        assert_eq!(answer["result"], json!({"status": "ok"}), "{answer}");
        sent();
    }

    loop {
        match asked.recv() {
            Ok(Asked::Click) => run.input(),
            Ok(Asked::Close) => break,
            Err(_) => return 1,
        }
    }
    window.store(false, Ordering::Release);
    drop(core);
    clock.advance(since.elapsed() * faster);
    save_unsent(&unsent, run.finished(&*clock)).unwrap();
    0
}
