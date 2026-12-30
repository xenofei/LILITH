//! The steps of `desktop_a_used_session_counts_at_the_next_start`, for any [`App`]: the deployed
//! one in the Windows Sandbox, and the stand-in ([`stand_in`]) that rehearses them against the
//! real core on any PC, as the Sandbox run takes minutes and needs the owner.

pub mod stand_in;

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use lil_qt::diagnostics::{At, Offline, UNSENT_FILE};
use lil_testkit::{RawPipe, TestEnv};
use serde_json::{Value, json};

use crate::evidence::Evidence;
use crate::wait_by;

/// A file every session of the app loads.
const TOP_BAR: &str = "qrc:/qt/qml/Lilith/UiKit/qml/shell/TopBar.qml";

/// What the test does with the app, and sees of it.
pub trait App {
    /// Starts it, its events going to `events`. An earlier start has ended.
    fn start(&mut self, events: File);
    /// Whether its window is there and shown, not minimized.
    fn shown(&mut self) -> bool;
    /// A click in its window.
    fn click(&mut self);
    /// Closes its window, as its close button does.
    fn close(&mut self);
    /// Its exit code once it has ended (`Some(None)`: it ended with none).
    fn ended(&mut self) -> Option<Option<i32>>;
}

/// The file the events of the app's start `run` go to.
fn events_file(env: &TestEnv, run: u32) -> PathBuf {
    env.root().join(format!("app-events-{run}.jsonl"))
}

/// [`wait_by`] while the app runs: its end is said at once.
fn wait(app: &mut dyn App, end: Instant, what: &str, mut ready: impl FnMut(&mut dyn App) -> bool) {
    wait_by(end, what, || {
        if let Some(code) = app.ended() {
            panic!("the app ended (exit code {code:?}) before {what}");
        }
        ready(app)
    });
}

/// Starts the app and waits, until `end`, for its window and its first frame: from then on the
/// app counts how long it is shown.
fn start(env: &TestEnv, app: &mut dyn App, run: u32, end: Instant, evidence: &Evidence) {
    let events = events_file(env, run);
    app.start(File::create(&events).unwrap());
    wait(app, end, "the app's window", |app| app.shown());
    wait(app, end, "the app's first frame", |_| {
        let text = std::fs::read_to_string(&events).unwrap_or_default();
        text.lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .any(|line| line["event"] == "first_frame")
    });
    evidence.shot(&format!("start-{run}"));
}

/// Closes the app and waits, until `end`, for its clean end.
fn close(app: &mut dyn App, end: Instant) {
    app.close();
    let mut code = None;
    wait_by(end, "the app's end after its window was closed", || {
        code = app.ended();
        code.is_some()
    });
    assert_eq!(code, Some(Some(0)), "a clean end");
}

/// What the app logged, kept and told the core, on stderr when the test fails.
struct Told<'a> {
    env: &'a TestEnv,
    unsent: &'a Path,
}

impl Drop for Told<'_> {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            return;
        }
        let read = |path: &Path| std::fs::read_to_string(path).unwrap_or_else(|e| e.to_string());
        for run in 0..3 {
            let events = read(&events_file(self.env, run));
            eprintln!("the app's events, run {run}:\n{events}");
        }
        eprintln!("{}: {}", self.unsent.display(), read(self.unsent));
        // On a thread of its own, as a call that fails panics.
        let env = self.env;
        let findings = std::thread::scope(|s| {
            let ask = || {
                let mut pipe = RawPipe::connect(env);
                pipe.hello(json!({}));
                pipe.tool("diagnostics.findings", json!({}), None)
            };
            s.spawn(ask).join()
        });
        match findings {
            Ok(findings) => eprintln!("the core's findings: {findings}"),
            Err(_) => eprintln!("the core's findings can't be read (above)"),
        }
    }
}

/// The steps: a finding, marked as fixed; a session of the app, clicked and shown for `session`,
/// which counts toward it once, at the app's next start. The core of `env` runs. The waits
/// together end at `end`, `session` aside.
pub fn counts_at_the_next_start(
    env: &TestEnv,
    app: &mut dyn App,
    mut end: Instant,
    session: Duration,
    evidence: &Evidence,
) {
    let unsent = env.env.app_state_dir("image").join(UNSENT_FILE);
    let _told = Told {
        env,
        unsent: &unsent,
    };
    let connected = || {
        let mut pipe = RawPipe::connect(env);
        let hello = pipe.hello(json!({}));
        (pipe, hello["result"].clone())
    };
    let at = At::qt_message("qml", TOP_BAR, 1, "");
    let finding = |pipe: &mut RawPipe| {
        let listed = pipe.tool_ok("diagnostics.findings", json!({}), None);
        let found = listed["findings"].as_array().unwrap().iter();
        found
            .into_iter()
            .find(|f| f["place"] == at.place())
            .cloned()
            .unwrap_or(Value::Null)
    };

    // The app's report of it, left by an earlier run of this build, goes at the app's start.
    let (mut pipe, hello) = connected();
    let build = hello["build_id"].as_str().expect("the core's build");
    let mut left = Offline::new();
    left.push(json!({
        "code": "ui.qt_warning",
        "place": at.place(),
        "message": "a warning",
        "data": {},
    }));
    left.save(&unsent, build).unwrap();
    start(env, app, 0, end, evidence);
    wait(app, end, "the finding", |_| !finding(&mut pipe).is_null());
    // Until its answer came, the app would keep the report and send it again after the claim.
    wait(app, end, "the app's file of unsent reports gone", |_| {
        !unsent.exists()
    });
    close(app, end);
    // As "Mark as fixed" does.
    let id = finding(&mut pipe)["id"].clone();
    pipe.tool_ok("diagnostics.mark_fixed", json!({"id": id}), Some("k-fixed"));
    let marked = finding(&mut pipe);
    assert_eq!(marked["state"], "verifying", "marked as fixed: {marked}");
    drop(pipe);

    // The session: clicked, and shown for its whole time.
    start(env, app, 1, end, evidence);
    let shown = Instant::now();
    end += session;
    app.click();
    // The app's own clock started at its first frame, before `shown`.
    while shown.elapsed() < session {
        assert_eq!(app.ended(), None, "the app runs ({:?})", shown.elapsed());
        assert!(
            app.shown(),
            "its window stays shown ({:?})",
            shown.elapsed()
        );
        std::thread::sleep(Duration::from_secs(1).min(session / 10));
    }
    evidence.shot("session-end");
    close(app, end);
    let kept = std::fs::read_to_string(&unsent).unwrap_or_else(|e| format!("no file: {e}"));
    let (mut pipe, _) = connected();
    let claim = finding(&mut pipe)["claim"].clone();
    assert!(
        kept.contains("\"session\""),
        "the app kept its session for the next start; it kept {kept}, and the claim is {claim}"
    );
    assert!(claim["good_runs"].is_null(), "not told yet: {claim}");

    // The next start tells of it.
    start(env, app, 2, end, evidence);
    let what = format!("a good run (the app had kept {kept})");
    let good_runs = |pipe: &mut RawPipe| finding(pipe)["claim"]["good_runs"].clone();
    wait(app, end, &what, |_| !good_runs(&mut pipe).is_null());
    close(app, end);
    assert_eq!(good_runs(&mut pipe), 1, "one good run, and only one");
}
