//! Stopped after its first picture, a job is done with what it has.

use std::sync::Mutex;
use std::sync::mpsc::channel;

use lil_testkit::FakeFailure;
use serde_json::{Value, json};

use super::after::*;
use super::pictures::*;

/// Cancelled between two pictures, whichever was drawn first: the one that is made is take 1 with
/// its own seed. A second cancel and one after the end change nothing, and neither does the same
/// call again.
#[test] // spec: IMG-142, CORE-016, CORE-023
fn a_cancel_between_two_pictures_keeps_the_first() {
    let mut rig = Rig::new();
    draw_in_order(&mut rig, [8, 7, 9]);
    rig.fake.hold_next_after(1);
    let one = Some("the one call");
    let called = rig.pipe.tool_ok("image.generate", request(3), one);
    rig.until_saved(1);
    rig.fake.hold_cancels(true);
    rig.cancel(&called);
    rig.until(&called, "cancelling");
    rig.cancel(&called);
    rig.fake.hold_cancels(false);
    let job = rig.done(&called);
    let error = kept_part(&mut rig, &called, &job, &[8], "cancelled");
    assert_eq!(error, Value::Null);
    let run = &rig.runs(&called)[0];
    assert_eq!(run["recipe"]["seed"], 8, "take 1's");
    assert_eq!(rig.manifest(&called).unwrap()["status"], "candidate");
    assert_eq!(recent(&mut rig.pipe, &called), [""; 0]);

    let sent = rig.prompts().len();
    rig.cancel(&called);
    assert_eq!(rig.job(&called)["result"], job["result"]);
    let again = rig.pipe.tool_ok("image.generate", request(3), one);
    assert_eq!(again, called);
    assert_eq!(rig.prompts().len(), sent);
    let progress = std::fs::read_to_string(rig.ws.join("projects/gallery/progress.md")).unwrap();
    assert_eq!(
        progress
            .matches(called["asset_id"].as_str().unwrap())
            .count(),
        1,
        "{progress}"
    );
    the_lane_goes_on(&mut rig, &job);
}

/// Cancelled while the last picture is drawn, it has the two before it.
#[test] // spec: IMG-142
fn a_cancel_at_the_last_picture_keeps_the_others() {
    let mut rig = Rig::new();
    draw_in_order(&mut rig, [9, 7, 8]);
    rig.fake.hold_next_after(2);
    let called = rig.generate(request(3));
    rig.until_saved(2);
    rig.cancel(&called);
    let job = rig.done(&called);
    kept_part(&mut rig, &called, &job, &[7, 9], "cancelled");
}

/// Once ComfyUI has drawn them all a cancel changes nothing, wherever it finds the job: before the
/// core knows, while the pictures are brought in, and on both sides of the edit that records them.
#[test] // spec: IMG-142, ARCH-075
fn a_cancel_after_the_last_picture_changes_nothing() {
    for point in [
        "",
        "jobs.after_outputs",
        "store.after_output",
        "store.after_manifest",
    ] {
        let mut rig = Rig::new();
        let (here, at_point) = channel();
        let (go, on_go) = channel::<()>();
        let on_go = Mutex::new(on_go);
        if point.is_empty() {
            rig.fake.hold_history(true);
        } else {
            let hook = move || {
                // Only the first time: the hook is one of the core's threads.
                if here.send(()).is_ok() {
                    let _ = on_go.lock().unwrap().recv();
                }
                Ok(())
            };
            rig.failpoints.on(point, Box::new(hook));
        }
        let called = rig.generate(request(3));
        if point.is_empty() {
            rig.until_saved(3);
        } else {
            at_point.recv_timeout(DEADLINE).expect(point);
            drop(at_point);
        }
        rig.cancel(&called);
        rig.fake.hold_history(false);
        drop(go);
        let job = rig.done(&called);
        let result = drawn(&rig, &called, &job, &[7, 8, 9]);
        assert_eq!(result.get("stopped"), None, "{point}: {result}");
        assert_eq!(recent(&mut rig.pipe, &called), [""; 0], "{point}");
    }
}

/// A cancelled job waits for a ComfyUI that takes requests and answers none, or refuses them all:
/// once it answers the job is done with its picture, also when the cancel itself got lost.
#[test] // spec: IMG-142, CORE-123, CORE-130
fn a_cancel_waits_for_a_comfyui_that_does_not_answer() {
    for refuses in [false, true] {
        let mut rig = Rig::new();
        rig.fake.hold_next_after(1);
        let called = rig.generate(request(3));
        rig.until_saved(1);
        let next = rig.generate(with(request(1), json!({"seed": 30})));
        rig.fake.refuse_http(refuses);
        rig.fake.hang_http(!refuses);
        let mut other = session(&rig.at.env, &rig.at.ws);
        let args = json!({"job_id": called["job_id"]});
        let cancel = std::thread::spawn(move || other.tool_ok("job.cancel", args, Some(&key())));
        rig.until(&called, "cancelling");
        assert_eq!(rig.job(&next)["substatus"], "waiting");
        if refuses {
            // It has heard the refusal.
            cancel.join().unwrap();
            rig.fake.refuse_http(false);
        } else {
            rig.fake.hang_http(false);
            cancel.join().unwrap();
        }
        let job = rig.done(&called);
        kept_part(&mut rig, &called, &job, &[7], "cancelled");
        rig.done(&next);
        assert_eq!(rig.prompts().len(), 2);
        the_lane_goes_on(&mut rig, &job);
    }
}

/// ComfyUI's error at a later picture: the job is done with the ones before it, and its error is
/// among the recent ones although the job counts as done.
#[test] // spec: IMG-142, QA-083
fn an_error_at_a_later_picture_keeps_the_ones_before_it() {
    let mut rig = Rig::new();
    rig.fake.fail_next_after(1, an_error());
    let (called, job) = rig.ran(request(3));
    let error = kept_part(&mut rig, &called, &job, &[7], "failed");
    assert_eq!(error["code"], "comfyui.execution_failed", "{error}");
    assert_eq!(recent(&mut rig.pipe, &called), ["comfyui.execution_failed"]);
    assert_eq!(rig.prompts().len(), 1, "it isn't tried again");
    the_lane_goes_on(&mut rig, &job);
}

/// Out of graphics memory in every attempt: only the last one's picture is kept.
#[test] // spec: CORE-163, IMG-142
fn out_of_memory_every_time_keeps_the_last_attempts_picture() {
    let mut rig = Rig::new();
    for _ in 0..3 {
        rig.fake.fail_next_after(1, FakeFailure::Oom);
    }
    let (called, job) = rig.ran(request(3));
    let error = kept_part(&mut rig, &called, &job, &[7], "failed");
    assert_eq!(error["code"], "comfyui.out_of_memory", "{error}");
    let message = error["message"].as_str().unwrap();
    assert!(message.contains("also on 2 retries"), "{message}");
    assert_eq!(recent(&mut rig.pipe, &called), ["comfyui.out_of_memory"]);
    assert_eq!(rig.prompts().len(), 3);
    let requests = rig.fake.requests();
    let freed = requests.iter().filter(|r| r.path.ends_with("/free"));
    assert!(
        freed.count() >= 2,
        "memory is freed before each new attempt"
    );
    the_lane_goes_on(&mut rig, &job);
}

/// Out of graphics memory once: the second attempt draws them all, and nothing of the first is
/// left.
#[test] // spec: CORE-163, IMG-142
fn out_of_memory_once_draws_them_all_again() {
    let mut rig = Rig::new();
    rig.fake.fail_next_after(1, FakeFailure::Oom);
    let (called, job) = rig.ran(request(3));
    let result = drawn(&rig, &called, &job, &[7, 8, 9]);
    assert_eq!(result.get("stopped"), None, "{result}");
    assert_eq!(recent(&mut rig.pipe, &called), [""; 0]);
}

/// Somebody stops the prompt in ComfyUI's own window: nobody cancelled the job, so its picture is
/// kept with an error that says so. It isn't sent again.
#[test] // spec: IMG-142, CORE-130
fn a_prompt_stopped_in_comfyui_keeps_its_picture() {
    let mut rig = Rig::new();
    rig.fake.hold_next_after(1);
    let called = rig.generate(request(3));
    rig.until_saved(1);
    rig.cancel_in_comfyui();
    let job = rig.done(&called);
    let error = kept_part(&mut rig, &called, &job, &[7], "failed");
    let message = error["message"].as_str().unwrap();
    assert!(
        message.contains("cancelled from outside the suite"),
        "{error}"
    );
    assert_eq!(rig.prompts().len(), 1);
}

/// The connection for progress drops after the first picture, for a while or for good: the job
/// finds its end without it, and nothing is sent twice.
#[test] // spec: CORE-120, CORE-130
fn a_lost_connection_loses_no_picture() {
    for comes_back in [true, false] {
        let mut rig = Rig::new();
        rig.fake.hold_next_after(1);
        let called = rig.generate(request(3));
        rig.until_saved(1);
        rig.fake.refuse_ws(true);
        rig.fake.refuse_ws(!comes_back);
        rig.fake.release(&rig.prompts()[0]);
        let job = rig.done(&called);
        let result = drawn(&rig, &called, &job, &[7, 8, 9]);
        assert_eq!(result.get("stopped"), None, "{result}");
        assert_eq!(rig.prompts().len(), 1);
        assert_eq!(recent(&mut rig.pipe, &called), [""; 0]);
    }
}
