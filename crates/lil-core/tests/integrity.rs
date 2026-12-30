//! The integrity pass in a running core (OPS-109; Appendix L "The integrity pass"):
//! `integrity.run` answers with its job at once and `integrity.status` reads stored state only,
//! even while a step is held mid-hash; each new finding raises one `integrity_mismatch` on
//! `backups`, and none is repaired; every file that doesn't match is an occurrence of the
//! workspace's one finding in Diagnostics, in every cycle; an idle step yields to a call and none
//! runs while a backup holds the backup lock; and nothing is checked over an index that isn't
//! ready (`integrity/index_not_ready.rs`).
//!
//! The cores run in this process over the sample workspace, with a fake clock: the 5 minutes of
//! idle time are the clock's, moved by the test. The fail point `integrity.mid_hash` holds a step
//! after a file's first block and counts each file a step reads. Wall-clock durations are
//! failure deadlines only (QA-031), but for the one window in which nothing may happen.

#[path = "integrity/index_not_ready.rs"]
mod index_not_ready;

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use lil_core::backup::Shared;
use lil_core::backup::integrity::{DB_OVERDUE, IDLE_AFTER, Timing};
use lil_core::identity::{MCP_EXE, TrustedDirs};
use lil_core::store::FailPoints;
use lil_core::tools::integrity_tools::{CHECKING, MISMATCH_MESSAGE, STOPPED_FOR_BACKUP, WAITING};
use lil_core::{CoreConfig, CoreThread, start_in_thread};
use lil_platform::process::{ProcessInfo, ProcessInspector, SystemInspector};
use lil_testkit::files::write_file;
use lil_testkit::owner_words::assert_owner_words;
use lil_testkit::{FakeClock, RawPipe, TestEnv};
use serde_json::{Value, json};

use index_not_ready::HeldIndex;

/// Says this test process is the MCP server under Claude Code, so a session that says it is
/// `mcp` is one.
#[derive(Debug)]
struct McpHere {
    dir: PathBuf,
}

impl ProcessInspector for McpHere {
    fn inspect(&self, pid: u32) -> std::io::Result<ProcessInfo> {
        let mut info = SystemInspector.inspect(pid)?;
        let me = SystemInspector.inspect(std::process::id())?;
        if pid == me.pid {
            info.image = self.dir.join(MCP_EXE);
        } else if Some(pid) == me.parent_pid {
            info.image = self.dir.join("claude.exe");
        }
        Ok(info)
    }

    fn started(&self, pid: u32) -> std::io::Result<u64> {
        SystemInspector.started(pid)
    }
}

/// A failure deadline only (QA-031).
const DEADLINE: Duration = Duration::from_secs(60);

/// The sealed files of the sample workspace: one in `chr_paper_crane`, five in
/// `prop_signal_lamp`.
const SEALED: usize = 6;

struct Fx {
    core: Option<CoreThread>,
    /// What the core started with, to start it again ([`Fx::restart_without_an_index`]).
    cfg: CoreConfig,
    /// While held, the index's first run doesn't end.
    index: Arc<HeldIndex>,
    clock: Arc<FakeClock>,
    shared: Shared,
    /// While set, a step waits at `integrity.mid_hash`.
    hold: Arc<AtomicBool>,
    /// A step is waiting there.
    held: Arc<AtomicBool>,
    /// The files a step read past their first block.
    passes: Arc<AtomicUsize>,
    /// The idle looks that found nothing holding the pass off (`integrity.idle_look`).
    looks: Arc<AtomicUsize>,
    /// Every look of the idle pass, whatever holds it off (`integrity.look`).
    all_looks: Arc<AtomicUsize>,
    /// The cycles whose end a step saved (`integrity.cycle_done`).
    cycles: Arc<AtomicUsize>,
    /// Set when a hold ran out (`failpoints.hold_ran_out`) instead of being released.
    hold_ran_out: Arc<AtomicBool>,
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
        let hold_ran_out = Arc::new(AtomicBool::new(false));
        {
            let ran_out = hold_ran_out.clone();
            fp.on(
                "failpoints.hold_ran_out",
                Box::new(move || {
                    ran_out.store(true, Ordering::SeqCst);
                    Ok(())
                }),
            );
        }
        let (looks, all_looks, cycles) = (
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicUsize::new(0)),
            Arc::new(AtomicUsize::new(0)),
        );
        for (name, count) in [
            ("integrity.idle_look", looks.clone()),
            ("integrity.look", all_looks.clone()),
            ("integrity.cycle_done", cycles.clone()),
        ] {
            fp.on(
                name,
                Box::new(move || {
                    count.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                }),
            );
        }
        let clock = FakeClock::new();
        let shared = base.backup.clone();
        let mcp_dir = env.root().join("mcp bin");
        let index = Arc::new(HeldIndex::default());
        let cfg = CoreConfig {
            inspector: Arc::new(McpHere {
                dir: mcp_dir.clone(),
            }),
            trusted: TrustedDirs {
                app_dirs: base.trusted.app_dirs.clone(),
                mcp_dirs: vec![mcp_dir],
                test_app: base.trusted.test_app,
            },
            failpoints: fp,
            probe: index.clone(),
            clock: clock.clone(),
            backup: shared.clone(),
            test_parent_pid: None,
            integrity: Timing {
                poll: Duration::from_millis(10),
                ..Timing::default()
            },
            ..base
        };
        Fx {
            core: Some(start_in_thread(cfg.clone())),
            cfg,
            index,
            clock,
            shared,
            hold,
            held,
            passes,
            looks,
            all_looks,
            cycles,
            hold_ran_out,
            ws,
            env,
        }
    }

    /// A `cli` connection to the workspace, subscribed to `backups`, its first reconcile done.
    fn cli(&self) -> RawPipe {
        self.session("cli")
    }

    /// A connection of `caller` to the workspace, subscribed to `backups`, its first reconcile
    /// done.
    fn session(&self, caller: &str) -> RawPipe {
        let mut pipe = RawPipe::connect(&self.env);
        let hello = pipe
            .hello(json!({"workspace": self.env.workspace_id(&self.ws), "caller_kind": caller}));
        assert_eq!(hello["result"]["caller_kind"], caller, "{hello}");
        let subscribed = pipe.call("lil/subscribe", json!({"topics": ["backups"]}));
        assert!(subscribed.get("result").is_some(), "{subscribed}");
        pipe.fence(&self.ws);
        pipe
    }

    fn passes(&self) -> usize {
        self.passes.load(Ordering::SeqCst)
    }

    /// Waits until the backup lock, just let go, is seen free by a look of the idle pass: the
    /// looks are one after another, so none that saw it held can start the idle time again
    /// after this returns.
    fn seen_free(&self, guard: lil_core::backup::BackupGuard) {
        let looked = self.looks.load(Ordering::SeqCst);
        drop(guard);
        wait_until("a look sees the lock free", || {
            self.looks.load(Ordering::SeqCst) > looked
        });
    }

    /// Waits until two more looks of the idle pass are done (QA-031: a barrier, not a sleep).
    /// The looks run one after another, each with its step if it runs one: the second started
    /// after this was called, so it saw the clock and the activity as they are now, and whatever
    /// step it ran is done.
    fn two_looks(&self) {
        let seen = self.all_looks.load(Ordering::SeqCst);
        wait_until("two more looks of the idle pass", || {
            self.all_looks.load(Ordering::SeqCst) >= seen + 3
        });
    }

    /// Waits until a step saved the end of a cycle (the workspace's, whose step comes first).
    fn cycle_ended(&self) {
        wait_until("the cycle ends", || self.cycles.load(Ordering::SeqCst) >= 1);
    }
}

/// Every test checks, once its core is stopped, that each hold at `integrity.mid_hash` ended
/// because the test let it go, never because its minute ran out.
impl Drop for Fx {
    fn drop(&mut self) {
        self.hold.store(false, Ordering::SeqCst);
        self.index.release();
        drop(self.core.take());
        if !std::thread::panicking() {
            assert!(
                !self.hold_ran_out.load(Ordering::SeqCst),
                "a hold at a fail point ran out instead of being released by the test"
            );
        }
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

/// A run of whole cycles from the start, ended.
fn full_run(pipe: &mut RawPipe, key: &str) {
    let id = run(pipe, json!({"full": true}), key);
    let job = wait_job(pipe, &id);
    assert_eq!(job["status"], "succeeded", "{job}");
    assert_eq!(job["result"]["structured"]["cycle_done"], true, "{job}");
}

/// Makes three sealed files of the sample workspace, in two assets, no longer match: one zeroed,
/// one changed, one missing. Returns each with the bytes it was sealed with.
fn three_faults(ws: &std::path::Path) -> [(PathBuf, Vec<u8>); 3] {
    let assets = ws.join("projects").join("sketchbook").join("assets");
    let sealed = |asset: &str, file: &str| {
        let path = assets.join(asset).join("v1.0.0").join(file);
        let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        (path, bytes)
    };
    let faults = [
        sealed("chr_paper_crane", "crane_b.png"),
        sealed("prop_signal_lamp", "notes.txt"),
        sealed("prop_signal_lamp", "signal_lamp_a.png"),
    ];
    write_file(&faults[0].0, &vec![0u8; faults[0].1.len()]);
    write_file(&faults[1].0, b"not the sealed notes");
    remove(&faults[2].0);
    faults
}

/// The one `integrity.mismatch` finding Diagnostics holds, whatever its state.
fn the_finding(pipe: &mut RawPipe) -> Value {
    let listed = pipe.tool_ok("diagnostics.findings", json!({}), None);
    let found: Vec<&Value> = listed["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == "integrity.mismatch")
        .collect();
    assert_eq!(found.len(), 1, "{listed}");
    found[0].clone()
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
        assert_eq!(event["message"], MISMATCH_MESSAGE, "{event}");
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

/// Three sealed files that don't match are one finding at their workspace, each an occurrence of
/// it that names its project and asset, and no path or file name; the pass's own list still has
/// all three.
#[test] // spec: OPS-109, QA-123, QA-113
fn mismatched_files_are_one_finding_of_their_workspace() {
    let fx = Fx::new();
    three_faults(&fx.ws);
    let mut pipe = fx.cli();
    full_run(&mut pipe, "ir-1");
    let finding = the_finding(&mut pipe);
    let place = format!("workspace:{}", fx.env.workspace_id(&fx.ws));
    assert_eq!(finding["place"], json!(place), "{finding}");
    assert_eq!(finding["state"], "new", "{finding}");
    assert_eq!(finding["needs_you"], true, "{finding}");
    assert_eq!(finding["occurrences"], 3, "{finding}");
    let detail = pipe.tool_ok("diagnostics.finding", json!({"id": finding["id"]}), None);
    let rows: Vec<(&Value, &Value, &Value)> = detail["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| (&o["message"], &o["data"], &o["repeats"]))
        .collect();
    // The clock stands still, so an asset's second file counts in the row of its first.
    let data =
        |kind: &str, asset: &str| json!({"kind": kind, "project": "sketchbook", "asset_id": asset});
    assert_eq!(
        rows,
        [
            (
                &json!(MISMATCH_MESSAGE),
                &data("damaged", "chr_paper_crane"),
                &json!(1)
            ),
            (
                &json!(MISMATCH_MESSAGE),
                &data("changed", "prop_signal_lamp"),
                &json!(2)
            ),
        ],
        "{detail}"
    );
    let status = pipe.tool_ok("integrity.status", json!({}), None);
    assert_eq!(status["findings_total"], 3, "{status}");
}

/// Every cycle reports what is still wrong, though the pass knows it: a finding dismissed while
/// its files are still damaged comes back.
#[test] // spec: OPS-109, QA-113
fn a_dismissed_mismatch_comes_back_in_the_next_cycle() {
    let fx = Fx::new();
    three_faults(&fx.ws);
    let mut pipe = fx.cli();
    full_run(&mut pipe, "ir-1");
    let id = the_finding(&mut pipe)["id"].clone();
    pipe.tool_ok("diagnostics.dismiss", json!({"id": id}), Some("dismiss-1"));
    assert_eq!(the_finding(&mut pipe)["state"], "dismissed");
    full_run(&mut pipe, "ir-2");
    let finding = the_finding(&mut pipe);
    assert_eq!(finding["state"], "came_back", "{finding}");
    assert_eq!(finding["occurrences"], 6, "{finding}");
}

/// The finding is verified fixed, with no claim, by the first cycle that ends with nothing left
/// that doesn't match; while one file is still wrong it stays open.
#[test] // spec: OPS-109, QA-114
fn a_cycle_that_finds_every_file_right_verifies_the_finding() {
    let fx = Fx::new();
    let [zeroed, changed, missing] = three_faults(&fx.ws);
    let mut pipe = fx.cli();
    full_run(&mut pipe, "ir-1");
    for (path, sealed) in [&zeroed, &missing] {
        write_file(path, sealed);
    }
    full_run(&mut pipe, "ir-2");
    let finding = the_finding(&mut pipe);
    assert_eq!(finding["state"], "new", "one is still wrong: {finding}");
    assert_eq!(finding["occurrences"], 4, "{finding}");
    write_file(&changed.0, &changed.1);
    full_run(&mut pipe, "ir-3");
    let finding = the_finding(&mut pipe);
    assert_eq!(finding["state"], "verified_fixed", "{finding}");
    assert_eq!(finding["claim"], Value::Null, "{finding}");
    let status = pipe.tool_ok("integrity.status", json!({}), None);
    assert_eq!(status["findings_total"], 0, "{status}");
}

/// After 5 minutes with no counted call, an idle step runs; a call that starts while it is held
/// mid-hash makes it yield before its next read, keeping the file partway; the next idle time's
/// step goes on from there and ends the cycle, reading no file twice. An app-less read (`cli`)
/// counts as a call.
#[test] // spec: OPS-109
fn an_idle_step_yields_to_a_call() {
    let fx = Fx::new();
    let mut pipe = fx.cli();
    fx.hold.store(true, Ordering::SeqCst);
    // Not yet: 5 minutes less a second.
    fx.clock.advance(IDLE_AFTER - Duration::from_secs(1));
    fx.two_looks();
    assert!(!fx.held.load(Ordering::SeqCst), "a step ran too early");
    fx.clock.advance(Duration::from_secs(1));
    wait_until("an idle step is held mid-hash", || {
        fx.held.load(Ordering::SeqCst)
    });
    // A call starts: the step yields once released.
    let status = pipe.tool_ok("integrity.status", json!({}), None);
    assert_eq!(status["last_full"], Value::Null, "{status}");
    fx.hold.store(false, Ordering::SeqCst);
    // The yielded step read its first file's first block (one pass) and kept it partway: the
    // cycle under way goes on from there once the core is idle again.
    fx.clock.advance(IDLE_AFTER);
    wait_until("the next idle step reads the rest", || {
        fx.passes() >= SEALED
    });
    // Its databases, then the cycle's end.
    fx.cycle_ended();
    assert_eq!(fx.passes(), SEALED, "no file read twice");
    let status = pipe.tool_ok("integrity.status", json!({}), None);
    assert_eq!(status["cursor_percent"], 100, "{status}");
    assert!(status["last_full"].is_string(), "{status}");
    // Ended, no cycle is due for 30 days: idle time runs no step.
    fx.clock.advance(IDLE_AFTER * 2);
    fx.two_looks();
    assert_eq!(fx.passes(), SEALED);
}

/// While a backup holds the backup lock, no idle step runs, however long the core is idle, and
/// `integrity.run`'s job gives way at once, saying so; once the lock is free the idle pass
/// checks everything.
#[test] // spec: OPS-109
fn nothing_runs_during_a_backup() {
    let fx = Fx::new();
    let mut pipe = fx.cli();
    let guard = fx.shared.lock.try_take().expect("the lock is free");
    fx.clock.advance(IDLE_AFTER * 3);
    // The one window in which nothing may happen: whole looks of the core, the idle time past.
    fx.two_looks();
    assert_eq!(fx.passes(), 0, "a step ran during a backup");
    // The job gives way at once: a backup that holds the lock waits for the cpu lane.
    let id = run(&mut pipe, json!({}), "ir-1");
    let job = wait_job(&mut pipe, &id);
    assert_eq!(job["status"], "succeeded", "{job}");
    let result = &job["result"]["structured"];
    assert_eq!(result["cycle_done"], false, "{job}");
    assert_eq!(result["line"], STOPPED_FOR_BACKUP, "{job}");
    assert_owner_words("the give-way line", result["line"].as_str().unwrap());
    assert_eq!(fx.passes(), 0, "the job read during a backup");
    // Once the lock is free, the idle pass checks everything. The core sees the lock free
    // before the idle time passes; a call would hold the pass off again, so none is made until
    // the cycle has ended.
    fx.seen_free(guard);
    fx.clock.advance(IDLE_AFTER);
    wait_until("the idle pass reads every file", || fx.passes() >= SEALED);
    fx.cycle_ended();
    assert_eq!(fx.passes(), SEALED);
    let status = pipe.tool_ok("integrity.status", json!({}), None);
    assert_eq!(status["cursor_percent"], 100, "{status}");
}

/// `integrity.run {full: true}` starts its new cycle before it can give way: a full run made
/// while a backup holds the lock leaves the cycle under way from the start, so the idle pass
/// reads the file the earlier cycle had already checked again.
#[test] // spec: OPS-109
fn a_full_run_that_gives_way_keeps_its_new_cycle() {
    let fx = Fx::new();
    let mut pipe = fx.cli();
    // A cycle under way: a run checks its first file, then gives way to a backup.
    fx.hold.store(true, Ordering::SeqCst);
    let first = run(&mut pipe, json!({}), "ir-1");
    wait_until("the first run is held mid-hash", || {
        fx.held.load(Ordering::SeqCst)
    });
    let guard = fx.shared.lock.try_take().expect("the lock is free");
    fx.hold.store(false, Ordering::SeqCst);
    let job = wait_job(&mut pipe, &first);
    assert_eq!(
        job["result"]["structured"]["line"], STOPPED_FOR_BACKUP,
        "{job}"
    );
    assert_eq!(fx.passes(), 1, "{job}");
    // A full run while the lock is still held gives way at once, its new cycle saved.
    let full = run(&mut pipe, json!({"full": true}), "ir-2");
    let job = wait_job(&mut pipe, &full);
    assert_eq!(job["status"], "succeeded", "{job}");
    assert_eq!(
        job["result"]["structured"]["line"], STOPPED_FOR_BACKUP,
        "{job}"
    );
    assert_eq!(fx.passes(), 1, "the full run read during a backup");
    // Once the lock is free, the idle pass carries the new cycle on from its start: every
    // file, the one the first cycle checked included.
    fx.seen_free(guard);
    fx.clock.advance(IDLE_AFTER);
    wait_until("the idle pass reads every file", || fx.passes() > SEALED);
    fx.cycle_ended();
    assert_eq!(fx.passes(), SEALED + 1, "the new cycle began at its start");
    let status = pipe.tool_ok("integrity.status", json!({}), None);
    assert_eq!(status["cursor_percent"], 100, "{status}");
}

/// A database's 14 days count from when the core knew it, the suite's from the core's start and
/// a workspace's from its opening: one that no step has ever reached is overdue once more than
/// that has passed, with no step run.
#[test] // spec: OPS-109
fn a_database_no_step_reached_becomes_overdue() {
    let fx = Fx::new();
    // A backup holds the lock throughout, so no step runs, however long the core is idle.
    let _guard = fx.shared.lock.try_take().expect("the lock is free");
    let mut pipe = fx.cli();
    let databases =
        |pipe: &mut RawPipe| pipe.tool_ok("integrity.status", json!({}), None)["databases"].clone();
    let unchecked = |overdue: bool| {
        json!([
            {"role": "workspace state", "last_checked": null, "overdue": overdue},
            {"role": "suite state", "last_checked": null, "overdue": overdue},
        ])
    };
    let until = std::time::Instant::now() + DEADLINE;
    while databases(&mut pipe) != unchecked(false) {
        assert!(
            std::time::Instant::now() < until,
            "both databases known: {}",
            databases(&mut pipe)
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    fx.clock.advance(DB_OVERDUE);
    assert_eq!(
        databases(&mut pipe),
        unchecked(false),
        "overdue only past the age"
    );
    fx.clock.advance(Duration::from_secs(1));
    assert_eq!(databases(&mut pipe), unchecked(true));
    assert_eq!(fx.passes(), 0, "no step ran");
}

/// A finding's path goes to `cli` (and `ui:*`) callers only: an agent's `integrity.status` has
/// no `path` key, and no `integrity_mismatch` event has one; an agent may run the pass, and its
/// job's result names no path either.
#[test] // spec: OPS-109
fn an_agent_runs_the_pass_and_never_sees_a_path() {
    let fx = Fx::new();
    let lamp = fx
        .ws
        .join("projects")
        .join("sketchbook")
        .join("assets")
        .join("prop_signal_lamp")
        .join("v1.0.0");
    write_file(&lamp.join("notes.txt"), b"not the sealed notes");
    let mut agent = fx.session("mcp");
    let id = run(&mut agent, json!({}), "ir-agent");
    let job = wait_job(&mut agent, &id);
    assert_eq!(job["status"], "succeeded", "{job}");
    assert_eq!(job["result"]["structured"]["found"], 1, "{job}");
    assert!(!job.to_string().contains("notes.txt"), "a path: {job}");
    let events = mismatches(&mut agent, Duration::from_millis(500));
    assert_eq!(events.len(), 1, "{events:?}");
    assert!(events[0].get("path").is_none(), "{events:?}");
    assert!(!events[0].to_string().contains("notes.txt"), "{events:?}");
    let seen = agent.tool_ok("integrity.status", json!({}), None);
    let finding = &seen["findings"][0];
    assert!(finding.get("path").is_none(), "{seen}");
    assert_eq!(finding["kind"], "changed", "{seen}");
    assert!(finding["ref"].is_string(), "{seen}");
    let mut cli = fx.cli();
    let owner = cli.tool_ok("integrity.status", json!({}), None);
    assert_eq!(
        owner["findings"][0]["path"],
        "projects/sketchbook/assets/prop_signal_lamp/v1.0.0/notes.txt",
        "{owner}"
    );
}

/// A second `integrity.run` while a check runs answers at once; its job says it waits for the
/// first, then checks once the first ends.
#[test] // spec: OPS-109
fn a_second_run_waits_for_the_first_and_says_so() {
    let fx = Fx::new();
    let mut pipe = fx.cli();
    fx.hold.store(true, Ordering::SeqCst);
    let first = run(&mut pipe, json!({}), "ir-1");
    wait_until("the first is held mid-hash", || {
        fx.held.load(Ordering::SeqCst)
    });
    let second = run(&mut pipe, json!({}), "ir-2");
    let until = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let waited = pipe.tool_ok("job.wait", json!({"job_id": second, "timeout_s": 1}), None);
        if waited["job"]["phase"] == WAITING {
            assert_owner_words("the queued line", WAITING);
            break;
        }
        assert!(
            std::time::Instant::now() < until,
            "the second never says it waits: {waited}"
        );
    }
    // A running job holds the idle steps off, however long the core is idle.
    fx.clock.advance(IDLE_AFTER * 3);
    fx.two_looks();
    assert_eq!(fx.passes(), 0, "an idle step ran beside a job");
    fx.hold.store(false, Ordering::SeqCst);
    assert_eq!(wait_job(&mut pipe, &first)["status"], "succeeded");
    let job = wait_job(&mut pipe, &second);
    assert_eq!(job["status"], "succeeded", "{job}");
    assert_eq!(job["phase"], CHECKING, "{job}");
    assert_owner_words("the checking line", job["phase"].as_str().unwrap());
    assert_eq!(fx.passes(), SEALED * 2, "each run read every file once");
}
