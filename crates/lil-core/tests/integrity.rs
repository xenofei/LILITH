//! The integrity pass in a running core (OPS-109; Appendix L "The integrity pass"):
//! `integrity.run` answers with its job at once and `integrity.status` reads stored state only,
//! even while a step is held mid-hash; each new finding raises one `integrity_mismatch` on
//! `backups`, and none is repaired; an idle step yields to a call and none runs while a backup
//! holds the backup lock.
//!
//! The cores run in this process over the sample workspace, with a fake clock: the 5 minutes of
//! idle time are the clock's, moved by the test. The fail point `integrity.mid_hash` holds a step
//! after a file's first block and counts each file a step reads. Wall-clock durations are
//! failure deadlines only (QA-031), but for the one window in which nothing may happen.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use lil_core::backup::Shared;
use lil_core::backup::integrity::{IDLE_AFTER, Timing};
use lil_core::store::FailPoints;
use lil_core::{CoreConfig, CoreThread, start_in_thread};
use lil_testkit::files::write_file;
use lil_testkit::{FakeClock, RawPipe, TestEnv};
use serde_json::{Value, json};

/// A failure deadline only (QA-031).
const DEADLINE: Duration = Duration::from_secs(60);

/// The sealed files of the sample workspace: one in `chr_paper_crane`, five in
/// `prop_signal_lamp`.
const SEALED: usize = 6;

struct Fx {
    core: Option<CoreThread>,
    clock: Arc<FakeClock>,
    shared: Shared,
    /// While set, a step waits at `integrity.mid_hash`.
    hold: Arc<AtomicBool>,
    /// A step is waiting there.
    held: Arc<AtomicBool>,
    /// The files a step read past their first block.
    passes: Arc<AtomicUsize>,
    ws: PathBuf,
    env: TestEnv,
}

impl Fx {
    fn new() -> Fx {
        let env = TestEnv::new();
        let ws = env.copy_fixture_workspace("w");
        env.register_workspace(&ws, true);
        let base = CoreConfig::for_env(env.env.clone()).expect("core config");
        let (hold, held, passes) = (
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicUsize::new(0)),
        );
        let fp = FailPoints::none();
        {
            let (hold, held, passes) = (hold.clone(), held.clone(), passes.clone());
            fp.on(
                "integrity.mid_hash",
                Box::new(move || {
                    if hold.load(Ordering::SeqCst) {
                        held.store(true, Ordering::SeqCst);
                        Err(std::io::Error::other("the test holds the step"))
                    } else {
                        held.store(false, Ordering::SeqCst);
                        passes.fetch_add(1, Ordering::SeqCst);
                        Ok(())
                    }
                }),
            );
        }
        let clock = FakeClock::new();
        let shared = base.backup.clone();
        let core = start_in_thread(CoreConfig {
            failpoints: fp,
            clock: clock.clone(),
            backup: shared.clone(),
            test_parent_pid: None,
            integrity: Timing {
                poll: Duration::from_millis(10),
                ..Timing::default()
            },
            ..base
        });
        Fx {
            core: Some(core),
            clock,
            shared,
            hold,
            held,
            passes,
            ws,
            env,
        }
    }

    /// A `cli` connection to the workspace, subscribed to `backups`, its first reconcile done.
    fn cli(&self) -> RawPipe {
        let mut pipe = RawPipe::connect(&self.env);
        let hello = pipe.hello(json!({"workspace": self.env.workspace_id(&self.ws)}));
        assert_eq!(hello["result"]["caller_kind"], "cli", "{hello}");
        let subscribed = pipe.call("lil/subscribe", json!({"topics": ["backups"]}));
        assert!(subscribed.get("result").is_some(), "{subscribed}");
        pipe.fence(&self.ws);
        pipe
    }

    fn passes(&self) -> usize {
        self.passes.load(Ordering::SeqCst)
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        self.hold.store(false, Ordering::SeqCst);
        drop(self.core.take());
    }
}

/// Removes a file of the test's own workspace.
#[allow(clippy::disallowed_methods)]
fn remove(path: &std::path::Path) {
    std::fs::remove_file(path).unwrap();
}

/// Waits until `done`, failing at the deadline.
fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let until = std::time::Instant::now() + DEADLINE;
    while !done() {
        assert!(std::time::Instant::now() < until, "never: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Waits for the job `id` to end; returns it.
fn wait_job(pipe: &mut RawPipe, id: &str) -> Value {
    loop {
        let waited = pipe.tool_ok("job.wait", json!({"job_id": id, "timeout_s": 60}), None);
        if waited["done"] == true {
            return waited["job"].clone();
        }
    }
}

/// `integrity.run`'s job, submitted: its id.
fn run(pipe: &mut RawPipe, args: Value, key: &str) -> String {
    let out = pipe.tool("integrity.run", args, Some(key));
    assert_eq!(out["status"], "ok", "{out}");
    out["structured"]["job"]["job_id"]
        .as_str()
        .unwrap_or_else(|| panic!("no job id: {out}"))
        .to_string()
}

/// The `integrity_mismatch` events that arrived within `within`.
fn mismatches(pipe: &mut RawPipe, within: Duration) -> Vec<Value> {
    let mut found = Vec::new();
    while let Some(event) = pipe.next_event(within) {
        if event["topic"] == "backups" && event["data"]["kind"] == "integrity_mismatch" {
            found.push(event["data"].clone());
        }
    }
    found
}

/// `integrity.run` answers with its job while the job is held mid-hash, and `integrity.status`
/// answers from what is stored meanwhile; once released, the job checks every sealed file and
/// the databases, finds nothing in the sample workspace, and the status shows the cycle ended.
#[test] // spec: OPS-109
fn run_and_status_answer_while_a_step_is_held_mid_hash() {
    let fx = Fx::new();
    let mut pipe = fx.cli();
    fx.hold.store(true, Ordering::SeqCst);
    let id = run(&mut pipe, json!({}), "ir-1");
    wait_until("the job is held mid-hash", || {
        fx.held.load(Ordering::SeqCst)
    });
    let status = pipe.tool_ok("integrity.status", json!({}), None);
    assert_eq!(status["last_full"], Value::Null, "{status}");
    assert_eq!(status["cursor_percent"], 0, "{status}");
    assert_eq!(status["findings"], json!([]), "{status}");
    assert_eq!(status["findings_total"], 0, "{status}");
    assert!(status.get("findings_cut").is_none(), "{status}");
    // A second run answers too, while the first is held.
    let second = run(&mut pipe, json!({}), "ir-2");
    assert_ne!(second, id);
    fx.hold.store(false, Ordering::SeqCst);
    let job = wait_job(&mut pipe, &id);
    assert_eq!(job["status"], "succeeded", "{job}");
    let result = &job["result"]["structured"];
    assert_eq!(result["checked_files"], SEALED, "{job}");
    assert_eq!(result["found"], 0, "{job}");
    assert_eq!(result["cycle_done"], true, "{job}");
    let job = wait_job(&mut pipe, &second);
    assert_eq!(job["status"], "succeeded", "{job}");
    let status = pipe.tool_ok("integrity.status", json!({}), None);
    assert_eq!(status["cursor_percent"], 100, "{status}");
    assert!(status["last_full"].is_string(), "{status}");
    assert_eq!(status["skipped"], 0, "{status}");
}

/// A changed, a missing and a damaged sealed file are each found once: one
/// `integrity_mismatch` each, with no path; the `cli` caller sees the paths and refs; a second
/// full run finds them again and raises nothing; the files stay as they were.
#[test] // spec: OPS-109, CORE-034
fn each_finding_raises_one_event_and_nothing_is_repaired() {
    let fx = Fx::new();
    let lamp = fx
        .ws
        .join("projects")
        .join("sketchbook")
        .join("assets")
        .join("prop_signal_lamp")
        .join("v1.0.0");
    assert!(
        lamp.join("notes.txt").is_file(),
        "the sample's sealed files moved"
    );
    write_file(&lamp.join("notes.txt"), b"not the sealed notes");
    remove(&lamp.join("signal_lamp_a.png"));
    let size = std::fs::metadata(lamp.join("signal_lamp_b.png"))
        .unwrap()
        .len();
    write_file(&lamp.join("signal_lamp_b.png"), &vec![0u8; size as usize]);
    let mut pipe = fx.cli();
    let id = run(&mut pipe, json!({}), "ir-1");
    let job = wait_job(&mut pipe, &id);
    assert_eq!(job["status"], "succeeded", "{job}");
    assert_eq!(job["result"]["structured"]["found"], 3, "{job}");
    let events = mismatches(&mut pipe, Duration::from_millis(500));
    let mut kinds: Vec<&str> = events
        .iter()
        .map(|e| e["mismatch"].as_str().unwrap())
        .collect();
    kinds.sort_unstable();
    assert_eq!(kinds, ["changed", "damaged", "missing"], "{events:?}");
    for event in &events {
        assert_eq!(event["code"], "integrity.mismatch", "{event}");
        assert!(
            !event.to_string().contains("signal_lamp"),
            "a path: {event}"
        );
    }
    let status = pipe.tool_ok("integrity.status", json!({}), None);
    assert_eq!(status["findings_total"], 3, "{status}");
    let mut found: Vec<(String, String)> = status["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| {
            assert!(
                f["ref"]
                    .as_str()
                    .is_some_and(|r| r.ends_with("/sketchbook/prop_signal_lamp@1.0.0")),
                "{f}"
            );
            (
                f["path"].as_str().unwrap().to_string(),
                f["kind"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    found.sort();
    let at = |name: &str| format!("projects/sketchbook/assets/prop_signal_lamp/v1.0.0/{name}");
    assert_eq!(
        found,
        [
            (at("notes.txt"), "changed".to_string()),
            (at("signal_lamp_a.png"), "missing".to_string()),
            (at("signal_lamp_b.png"), "damaged".to_string()),
        ]
    );
    // Found again from the start: nothing new, nothing raised.
    let id = run(&mut pipe, json!({"full": true}), "ir-2");
    let job = wait_job(&mut pipe, &id);
    assert_eq!(job["result"]["structured"]["found"], 0, "{job}");
    assert_eq!(
        mismatches(&mut pipe, Duration::from_millis(300)),
        Vec::<Value>::new()
    );
    assert_eq!(
        pipe.tool_ok("integrity.status", json!({}), None)["findings_total"],
        3
    );
    // Nothing repaired.
    assert_eq!(
        std::fs::read(lamp.join("notes.txt")).unwrap(),
        b"not the sealed notes"
    );
    assert!(!lamp.join("signal_lamp_a.png").exists());
    assert!(
        std::fs::read(lamp.join("signal_lamp_b.png"))
            .unwrap()
            .iter()
            .all(|&b| b == 0)
    );
}

/// After 5 minutes with no counted call, an idle step runs; a call that starts while it is held
/// mid-hash makes it yield before its next block, the file unchecked; the next idle time's step
/// checks that file again and ends the cycle. An app-less read (`cli`) counts as a call.
#[test] // spec: OPS-109
fn an_idle_step_yields_to_a_call() {
    let fx = Fx::new();
    let mut pipe = fx.cli();
    fx.hold.store(true, Ordering::SeqCst);
    // Not yet: 5 minutes less a second.
    fx.clock.advance(IDLE_AFTER - Duration::from_secs(1));
    std::thread::sleep(Duration::from_millis(200));
    assert!(!fx.held.load(Ordering::SeqCst), "a step ran too early");
    fx.clock.advance(Duration::from_secs(1));
    wait_until("an idle step is held mid-hash", || {
        fx.held.load(Ordering::SeqCst)
    });
    // A call starts: the step yields once released.
    let status = pipe.tool_ok("integrity.status", json!({}), None);
    assert_eq!(status["last_full"], Value::Null, "{status}");
    fx.hold.store(false, Ordering::SeqCst);
    // The yielded step read its first file's first block only (one pass), and saved nothing:
    // the cycle under way starts at that file again once the core is idle again.
    fx.clock.advance(IDLE_AFTER);
    wait_until("the next idle step ends the cycle", || fx.passes() > SEALED);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(
        fx.passes(),
        1 + SEALED,
        "the held file is read again, the rest once"
    );
    let status = pipe.tool_ok("integrity.status", json!({}), None);
    assert_eq!(status["cursor_percent"], 100, "{status}");
    assert!(status["last_full"].is_string(), "{status}");
    // Ended, no cycle is due for 30 days: idle time runs no step.
    fx.clock.advance(IDLE_AFTER * 2);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(fx.passes(), 1 + SEALED);
}

/// While a backup holds the backup lock, no idle step runs, however long the core is idle, and
/// `integrity.run`'s job waits; once the lock is free the job checks everything.
#[test] // spec: OPS-109
fn nothing_runs_during_a_backup() {
    let fx = Fx::new();
    let mut pipe = fx.cli();
    let guard = fx.shared.lock.try_take().expect("the lock is free");
    fx.clock.advance(IDLE_AFTER * 3);
    // The one window in which nothing may happen: 40 of the core's looks.
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(fx.passes(), 0, "a step ran during a backup");
    let id = run(&mut pipe, json!({}), "ir-1");
    std::thread::sleep(Duration::from_millis(400));
    assert_eq!(fx.passes(), 0, "the job ran during a backup");
    drop(guard);
    let job = wait_job(&mut pipe, &id);
    assert_eq!(job["status"], "succeeded", "{job}");
    assert_eq!(fx.passes(), SEALED);
}
