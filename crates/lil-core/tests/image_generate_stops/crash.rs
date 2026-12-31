//! The core dies while a picture job runs, at every step that matters, and another one starts
//! (QA-055): there is at most one run, the job is over, nothing is drawn again by itself, what was
//! drawn is still there, and Retry works. How the pictures come into staging is in
//! `image_rescue.rs`.

use std::collections::BTreeSet;
use std::time::Instant;

use lil_core::store::failpoints::ABORT_EXIT_CODE;
use lil_testkit::{CoreFixture, RawPipe, failpoints};
use serde_json::{Value, json};

use super::after::*;
use super::pictures::*;

/// Runs a core that dies at `point`, asks it for the pictures of `args`, and starts another one:
/// it with a session, and the job as it finds it, with the seeds it was to draw.
fn died_at(at: &Setup, point: &str, args: &Value) -> (CoreFixture, RawPipe, Value) {
    let spec = failpoints::spec(&[(point, "abort")]);
    let core = CoreFixture::spawn_raw_with_env(&at.env, &[(failpoints::ENV, &spec)]);
    let mut pipe = session(&at.env, &at.ws);
    let call = json!({"jsonrpc": "2.0", "id": 9_100_001, "method": "tools/call",
        "params": {"name": "image.generate", "arguments": args, "idempotency_key": key()}});
    pipe.send_line(&call.to_string());
    let until = Instant::now() + DEADLINE;
    // It dies before or after it answers.
    while pipe
        .read_line(until.saturating_duration_since(Instant::now()))
        .is_some()
    {}
    assert_eq!(core.wait_exit(DEADLINE), Some(ABORT_EXIT_CODE), "{point}");
    drop((pipe, core));
    let core = CoreFixture::start(&at.env);
    let mut pipe = session(&at.env, &at.ws);
    let job = jobs(&mut pipe).remove(0);
    (core, pipe, with(job, json!({"seeds": [7, 8, 9]})))
}

/// The job was interrupted by the core's stop.
fn interrupted(pipe: &mut RawPipe, called: &Value) {
    let job = wait_done(pipe, called);
    assert_eq!(job["substatus"], "interrupted", "{job}");
    assert_eq!(job["error"]["code"], "core.draining", "{job}");
}

/// Retry of the job draws the pictures into one run of their own.
fn retried(at: &Setup, pipe: &mut RawPipe, called: &Value) {
    let args = json!({"job_id": called["job_id"]});
    let again = pipe.tool_ok("job.retry", args, Some(&key()))["job"].clone();
    let job = wait_done(pipe, &again);
    assert_eq!(job["status"], "succeeded", "{job}");
    let id = &job["result"]["structured"]["run_id"];
    let runs = at.runs(&again);
    let run = runs.iter().find(|r| r["run_id"] == *id).unwrap();
    assert_eq!(at.pictures(&again, run, &at.graph_of(&again)), [7, 8, 9]);
}

/// The folders of runs under `called`'s asset.
fn run_folders(at: &Setup, called: &Value) -> Vec<String> {
    names(&at.asset_dir(called).join("candidates"))
}

/// The names of the job's pictures, in ComfyUI's folder and in staging.
fn kept(at: &Setup, called: &Value) -> BTreeSet<String> {
    let name = |file: String| file.split_once('/').map(|(_, name)| name.to_string());
    let staged = at.staged().into_iter().filter_map(name);
    at.left_of(called).into_iter().chain(staged).collect()
}

/// Dead before the run is recorded: around the POST, and with the first picture in staging.
#[test] // spec: ARCH-022, CORE-038, CORE-120, IMG-142, QA-055
fn a_core_that_dies_before_the_record_leaves_no_run() {
    for (point, sent) in [
        ("jobs.after_submitting", 0),
        ("jobs.after_post", 1),
        ("jobs.after_outputs", 1),
    ] {
        let at = Setup::new();
        let (_core, mut pipe, called) = died_at(&at, point, &request(3));
        interrupted(&mut pipe, &called);
        assert_eq!(at.prompts().len(), sent, "{point}: nothing is sent again");
        assert!(!at.asset_dir(&called).exists(), "{point}");
        // ComfyUI draws on, and each picture is kept.
        until("it draws them all", || kept(&at, &called).len() == sent * 3);
        if point == "jobs.after_outputs" {
            until("they come in", || at.left_of(&called).is_empty());
            assert_eq!(at.staged().len(), 3, "{:?}", at.staged());
        }
        let staged = at.staged();
        for file in &staged {
            let (handle, _) = file.split_once('/').unwrap();
            until("it is an orphan", || orphans(&mut pipe).contains(handle));
        }
        retried(&at, &mut pipe, &called);
        let after = at.staged();
        assert!(staged.iter().all(|file| after.contains(file)), "{point}");
        assert_eq!(kept(&at, &called).len(), sent * 3, "{point}");
        assert_eq!(jobs(&mut pipe).len(), 2, "{point}");
    }
}

/// Dead between the pictures' move and the manifest's edit: the run folder is an orphan, of an
/// asset that was there and of a new one, which has no manifest yet.
#[test] // spec: ARCH-075, CORE-038, IMG-142, QA-055
fn a_core_that_dies_during_the_record_leaves_an_orphan() {
    for new_asset in [true, false] {
        let at = Setup::new();
        let mut args = with(request(3), json!({"project": "demo"}));
        let mut before = None;
        if !new_asset {
            let core = CoreFixture::start(&at.env);
            let mut pipe = session(&at.env, &at.ws);
            let one = with(request(1), json!({"project": "demo", "seed": 50}));
            let asset = pipe.tool_ok("image.generate", one, Some(&key()));
            wait_done(&mut pipe, &asset);
            before = Some((at.manifest(&asset).unwrap(), run_folders(&at, &asset)));
            args["asset_id"] = asset["asset_id"].clone();
            drop((pipe, core));
        }
        let (_core, mut pipe, called) = died_at(&at, "store.after_output", &args);
        interrupted(&mut pipe, &called);
        let (manifest, old) = before.map_or((None, vec![]), |(m, runs)| (Some(m), runs));
        assert_eq!(at.manifest(&called), manifest);
        let mut folders = run_folders(&at, &called);
        folders.retain(|run| !old.contains(run));
        assert_eq!(folders.len(), 1, "{folders:?}");
        let dir = at.asset_dir(&called).join("candidates").join(&folders[0]);
        assert_eq!(names(&dir).len(), 3);
        assert!(orphans(&mut pipe).contains(&folders[0]));
        let files: Vec<_> = (names(&dir).iter())
            .map(|name| std::fs::read(dir.join(name)).unwrap())
            .collect();
        retried(&at, &mut pipe, &called);
        for (name, bytes) in names(&dir).iter().zip(files) {
            assert!(std::fs::read(dir.join(name)).unwrap() == bytes, "{name}");
        }
    }
}

/// Dead right after the manifest was written: the run is recorded, once.
#[test] // spec: ARCH-075, IMG-142, QA-055
fn a_core_that_dies_after_the_record_has_one_run() {
    let at = Setup::new();
    let (_core, mut pipe, called) = died_at(&at, "store.after_manifest", &request(3));
    let job = wait_done(&mut pipe, &called);
    let runs = at.runs(&called);
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert_eq!(
        at.pictures(&called, &runs[0], &at.graph_of(&called)),
        [7, 8, 9]
    );
    let listed = orphans(&mut pipe);
    assert!(
        !listed.contains(runs[0]["run_id"].as_str().unwrap()),
        "{listed}"
    );
    let args = json!({"project": called["project"], "asset_id": called["asset_id"]});
    let got = pipe.tool_ok("asset.get", args, None);
    assert!(got.to_string().contains("_3.png"), "{got}");
    assert_eq!(at.prompts().len(), 1);
    if job["status"] == "failed" {
        interrupted(&mut pipe, &called);
        retried(&at, &mut pipe, &called);
        assert_eq!(at.runs(&called).len(), 1, "Retry draws a new asset");
    }
}

/// Killed after the first picture, also while the job is being cancelled: ComfyUI is somebody
/// else's here and draws on. Nothing is sent by itself, no picture is deleted, and what Retry sends
/// waits until ComfyUI is done with the old prompt.
#[test] // spec: ARCH-022, ARCH-064, IMG-142
fn a_core_that_is_killed_sends_nothing_again() {
    for cancelling in [false, true] {
        let at = Setup::new();
        let core = CoreFixture::start(&at.env);
        let mut pipe = session(&at.env, &at.ws);
        at.fake.hold_next_after(1);
        let called = pipe.tool_ok("image.generate", request(3), Some(&key()));
        at.until_saved(1);
        if cancelling {
            at.fake.hold_cancels(true);
            let args = json!({"job_id": called["job_id"]});
            pipe.tool_ok("job.cancel", args, Some(&key()));
        }
        core.kill();
        drop(pipe);
        let _core = CoreFixture::start(&at.env);
        let mut pipe = session(&at.env, &at.ws);
        interrupted(&mut pipe, &called);
        assert_eq!(at.prompts().len(), 1);
        assert_eq!(at.left_of(&called).len(), 1);
        assert_eq!(at.runs(&called).len(), 0);

        let args = json!({"job_id": called["job_id"]});
        let again = pipe.tool_ok("job.retry", args, Some(&key()))["job"].clone();
        until("ComfyUI has both", || {
            at.prompts().len() == 2 || at.asked("/queue") > 3
        });
        assert_eq!(at.left_of(&again), [""; 0], "not beside the old one");
        at.fake.hold_cancels(false);
        at.fake.release(&at.prompts()[0]);
        let job = wait_done(&mut pipe, &again);
        assert_eq!(job["status"], "succeeded", "{job}");
        assert_eq!(at.prompts().len(), 2);
        let made = if cancelling { 1 } else { 3 };
        until("they come in", || at.left_of(&called).is_empty());
        assert_eq!(at.staged().len(), made, "nobody deletes them");
    }
}
