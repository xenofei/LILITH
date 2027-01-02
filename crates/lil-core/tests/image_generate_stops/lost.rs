//! ComfyUI stops while it draws, or Windows ends the session: nothing is kept in a run, and nothing
//! that was drawn is deleted.

use lil_platform::fs::Share;
use lil_platform::session_end::SessionEndSim;
use lil_testkit::{CoreFixture, HandleHolder};
use serde_json::{Value, json};

use super::after::*;
use super::pictures::*;

/// `job` was interrupted because ComfyUI lost its prompt, and has no run.
fn interrupted(rig: &mut Rig, called: &Value, job: &Value) {
    assert_eq!(job["status"], "failed", "{job}");
    assert_eq!(job["substatus"], "interrupted", "{job}");
    assert_eq!(job["error"]["code"], "comfyui.unreachable", "{job}");
    assert!(!rig.asset_dir(called).exists());
    assert_eq!(recent(&mut rig.pipe, called), ["comfyui.unreachable"]);
}

/// ComfyUI stops after the first of three pictures: the job is interrupted, the picture is listed
/// as an orphan while the core runs on, and stays one until its owner throws it away. Retry draws
/// them all, under a new name.
#[test] // spec: IMG-142, CORE-038, CORE-128, QA-009
fn a_comfyui_that_stops_leaves_its_picture_as_an_orphan() {
    let mut rig = Rig::new();
    let mut app = app(&rig);
    rig.fake.hold_next_after(1);
    let called = owner(&mut app, "image.generate", request(3));
    rig.until_saved(1);
    rig.fake.restart(0);
    let job = rig.done(&called);
    interrupted(&mut rig, &called, &job);
    assert_eq!(rig.left_of(&called), [""; 0], "it was brought in");
    let staged = rig.staged();
    assert_eq!(staged.len(), 1, "{staged:?}");
    let graph = rig.graph_of(&called);
    let bytes = std::fs::read(rig.ws.join(".lilith/staging").join(&staged[0])).unwrap();
    assert!(bytes == rig.picture(&graph, 7));
    let (handle, _) = staged[0].split_once('/').unwrap();
    let orphan = format!(".lilith/staging/{handle}");
    assert!(orphans(&mut rig.pipe).contains(&orphan));

    let args = json!({"job_id": called["job_id"]});
    let again = owner(&mut app, "job.retry", args)["job"].clone();
    let job = rig.done(&again);
    assert_eq!(job["retry_of"], called["job_id"]);
    let again = with(again, json!({"seeds": [7, 8, 9]}));
    drawn(&rig, &again, &job, &[7, 8, 9]);
    assert_ne!(again["asset_id"], called["asset_id"]);
    assert_eq!(rig.staged(), staged, "it isn't touched");
    assert_eq!(jobs(&mut rig.pipe).len(), 2, "nothing ran by itself");

    let args = json!({"orphan": orphan});
    let back = app.tool("orphan.put_back", args.clone(), Some(&key()));
    assert_ne!(back["status"], "ok", "no run has it: {back}");
    assert_eq!(rig.staged(), staged);
    approved(&mut app, "orphan.trash", args);
    assert_eq!(rig.staged(), [""; 0]);
}

/// As above, but the picture can't be copied: it stays in ComfyUI's folder.
#[test] // spec: IMG-142, QA-011
fn a_picture_that_cannot_be_brought_in_stays_where_it_is() {
    let mut rig = Rig::new();
    let mut app = app(&rig);
    rig.fake.hold_next_after(1);
    let called = owner(&mut app, "image.generate", request(3));
    rig.until_saved(1);
    let made = rig.left_of(&called);
    let file = rig.fake.output_dir().join(&made[0]);
    let held = HandleHolder::hold(&file, Share::None);
    rig.fake.restart(0);
    let job = rig.done(&called);
    held.release();
    interrupted(&mut rig, &called, &job);
    assert_eq!(rig.left_of(&called), made);
    assert_eq!(rig.staged(), [""; 0]);
    the_lane_goes_on(&mut rig, &job);
    assert_eq!(rig.left_of(&called), made);
}

/// ComfyUI stops while its prompt is being cancelled, or just before: the job is interrupted, the
/// picture an orphan, and an agent's job isn't run again, for it was being cancelled.
#[test] // spec: IMG-142, CORE-128
fn a_comfyui_that_stops_counts_more_than_a_cancel() {
    for cancelled_first in [true, false] {
        let mut rig = Rig::new();
        rig.fake.hold_next_after(1);
        let called = rig.generate(request(3));
        rig.until_saved(1);
        if cancelled_first {
            rig.fake.hold_cancels(true);
            rig.cancel(&called);
            rig.fake.restart(0);
        } else {
            rig.fake.hang_http(true);
            rig.fake.restart(0);
            let mut other = session(&rig.env, &rig.ws);
            let args = json!({"job_id": called["job_id"]});
            let cancel =
                std::thread::spawn(move || other.tool_ok("job.cancel", args, Some(&key())));
            rig.until(&called, "cancelling");
            rig.fake.hang_http(false);
            cancel.join().unwrap();
        }
        let job = rig.done(&called);
        interrupted(&mut rig, &called, &job);
        assert_eq!(rig.staged().len(), 1);
        assert_eq!(jobs(&mut rig.pipe).len(), 1, "{:?}", jobs(&mut rig.pipe));
        rig.fake.hold_cancels(false);
        the_lane_goes_on(&mut rig, &job);
    }
}

/// An agent's job whose ComfyUI stopped is run again once by itself, with the same seeds and into
/// the same asset, and its run has only its own pictures. A second loss is the end of it.
#[test] // spec: CORE-128, QA-009, PFP-R2
fn an_agents_interrupted_job_is_run_again_once() {
    for lost_again in [false, true] {
        let mut rig = Rig::new();
        rig.fake.hold_next_after(1);
        if lost_again {
            rig.fake.hold_next_after(1);
        }
        // Seeds of its own, which a second request would not get.
        let args = without(request(3), &["seed", "seed_mode"]);
        let called = rig.generate(args);
        rig.until_saved(1);
        rig.fake.restart(0);
        let first = rig.done(&called);
        assert_eq!(first["substatus"], "interrupted", "{first}");
        until("it runs again", || jobs(&mut rig.pipe).len() == 2);
        let all = jobs(&mut rig.pipe);
        let again = all.iter().find(|j| j["job_id"] != called["job_id"]);
        let again = with(again.unwrap().clone(), json!({"seeds": called["seeds"]}));
        assert_eq!(again["retry_of"], called["job_id"]);
        assert_eq!(again["asset_id"], called["asset_id"]);
        if lost_again {
            until("it draws", || !rig.left_of(&again).is_empty());
            rig.fake.restart(0);
        }
        let job = rig.done(&again);
        if lost_again {
            assert_eq!(job["substatus"], "interrupted", "{job}");
            assert_eq!(rig.runs(&called).len(), 0);
        } else {
            let seeds: Vec<u64> = serde_json::from_value(called["seeds"].clone()).unwrap();
            drawn(&rig, &again, &job, &seeds);
        }
        the_lane_goes_on(&mut rig, &job);
        assert_eq!(jobs(&mut rig.pipe).len(), 3, "the last is the next request");
    }
}

/// Retry of an interrupted request without a seed draws new ones, and a second Retry makes no
/// second job.
#[test] // spec: PFP-R2, CORE-020
fn a_retry_draws_new_seeds_once() {
    let mut rig = Rig::new();
    let mut app = app(&rig);
    rig.fake.hold_next_after(1);
    let args = without(request(3), &["seed", "seed_mode"]);
    let called = owner(&mut app, "image.generate", args);
    rig.until_saved(1);
    rig.fake.restart(0);
    rig.done(&called);
    let args = json!({"job_id": called["job_id"]});
    let again = owner(&mut app, "job.retry", args.clone())["job"].clone();
    let second = app.tool("job.retry", args, Some(&key()));
    assert_eq!(second["error"]["code"], "job.not_retryable", "{second}");
    assert_eq!(rig.done(&again)["status"], "succeeded");
    let run = &rig.runs(&again)[0];
    let seeds: Vec<u64> = serde_json::from_value(run["recipe"]["seeds"].clone()).unwrap();
    assert_eq!(rig.pictures(&again, run, &rig.graph_of(&again)), seeds);
    let old: Vec<u64> = serde_json::from_value(called["seeds"].clone()).unwrap();
    assert!(seeds.iter().all(|seed| !old.contains(seed)), "{seeds:?}");
}

/// Windows ends the session while pictures are drawn: the prompt is cancelled, the job is
/// interrupted by the core's stop and not cancelled by anybody, its picture isn't deleted, and
/// nothing runs by itself afterwards.
#[test] // spec: ARCH-021, ARCH-022, IMG-142
fn the_end_of_the_windows_session_interrupts_the_job() {
    let mut rig = Rig::new();
    rig.fake.hold_next_after(1);
    let called = rig.generate(request(3));
    rig.until_saved(1);
    rig.core.expect_drops("client_queue_full");
    assert!(rig.core.core().simulate_session_end(SessionEndSim::End));
    let Rig { pipe, core, at, .. } = rig;
    drop(pipe);
    drop(core);
    assert_eq!(at.asked("/cancel"), 1);
    assert_eq!(at.asked("/interrupt"), 0);
    let _core = CoreFixture::start(&at.env);
    let mut pipe = session(&at.env, &at.ws);
    let job = wait_done(&mut pipe, &called);
    assert_eq!(job["substatus"], "interrupted", "{job}");
    assert_eq!(job["error"]["code"], "core.draining", "{job}");
    assert_eq!(at.runs(&called).len(), 0);
    until("it comes in", || at.left_of(&called).is_empty());
    assert_eq!(at.staged().len(), 1);
    assert_eq!(jobs(&mut pipe).len(), 1);
    assert_eq!(at.prompts().len(), 1);
}
