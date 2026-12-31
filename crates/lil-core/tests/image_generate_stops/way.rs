//! A job gives way to the owner's, or its lane is paused.

use lil_testkit::{FakeFailure, TestApp};
use serde_json::{Value, json};

use super::after::*;
use super::pictures::*;

/// A core whose agents' jobs give way.
fn giving_way() -> Rig {
    let setup = Setup::new();
    setup
        .env
        .suite_toml_set("[jobs]\npreempt_agent_batches = true\n");
    setup.core()
}

/// An interactive job of the owner's in the pictures' lane; it runs until [`release`].
fn interactive(app: &mut TestApp) -> Value {
    let args = json!({"lane": "gpu-heavy", "priority": "interactive", "gated": true});
    owner(app, "test.job", args)["job"].clone()
}

fn release(app: &mut TestApp, job: &Value) {
    owner(app, "test.job_release", json!({"job_id": job["job_id"]}));
}

/// An agent's job gives way after two of four pictures and is drawn whole afterwards, with the same
/// seeds; nothing of the first attempt is left. The owner's own job doesn't give way.
#[test] // spec: CORE-124, CORE-125, PFP-R2
fn a_job_that_gives_way_draws_them_all_again() {
    let mut rig = giving_way();
    let mut app = app(&rig);
    rig.fake.hold_next_after(2);
    let called = rig.generate(request(4));
    rig.until_saved(2);
    let other = interactive(&mut app);
    rig.until(&other, "executing");
    assert_eq!(rig.job(&called)["status"], "queued");
    assert_eq!(rig.runs(&called).len(), 0);
    release(&mut app, &other);
    let job = rig.done(&called);
    let result = drawn(&rig, &called, &job, &[7, 8, 9, 10]);
    assert_eq!(result.get("stopped"), None, "{result}");
    assert_eq!(rig.output(), [""; 0]);
    assert_eq!(rig.prompts().len(), 2);
    assert_eq!(recent(&mut rig.pipe, &called), [""; 0]);

    rig.fake.hold_next_after(1);
    let own = owner(
        &mut app,
        "image.generate",
        with(request(2), json!({"seed": 30})),
    );
    rig.until_saved(1);
    let other = interactive(&mut app);
    assert_eq!(rig.job(&other)["substatus"], "waiting");
    rig.fake.release(&rig.prompts()[2]);
    let job = rig.done(&own);
    drawn(&rig, &own, &job, &[30, 31]);
    assert_eq!(rig.prompts().len(), 3);
    release(&mut app, &other);
    rig.done(&other);
}

/// Cancelled while it gives way, a job keeps its picture as long as ComfyUI hasn't stopped it; back
/// in the queue it has none, and nothing is left. It never runs again, and the other job isn't
/// disturbed.
#[test] // spec: IMG-142, CORE-125
fn a_cancel_while_a_job_gives_way() {
    for back_in_the_queue in [false, true] {
        let mut rig = giving_way();
        let mut app = app(&rig);
        rig.fake.hold_next_after(1);
        let called = rig.generate(request(3));
        rig.until_saved(1);
        rig.fake.hold_cancels(!back_in_the_queue);
        let other = interactive(&mut app);
        if back_in_the_queue {
            rig.until(&other, "executing");
        } else {
            until("it is told to stop", || rig.asked("/cancel") == 1);
        }
        rig.cancel(&called);
        rig.fake.hold_cancels(false);
        let job = rig.done(&called);
        if back_in_the_queue {
            nothing_kept(&rig, &called, &job, "cancelled");
        } else {
            kept_part(&mut rig, &called, &job, &[7], "cancelled");
        }
        rig.until(&other, "executing");
        release(&mut app, &other);
        assert_eq!(rig.done(&other)["status"], "succeeded");
        assert_eq!(rig.prompts().len(), 1);
        assert_eq!(recent(&mut rig.pipe, &called), [""; 0]);
        the_lane_goes_on(&mut rig, &job);
    }
}

/// A pause doesn't stop what is being drawn: its run is recorded while the lane is paused, and the
/// next job waits for the resume.
#[test] // spec: CORE-160
fn a_pause_lets_the_pictures_be_finished() {
    let mut rig = Rig::new();
    let mut app = app(&rig);
    rig.fake.hold_next_after(1);
    let called = rig.generate(request(3));
    rig.until_saved(1);
    pause(&mut app, true);
    let next = rig.generate(with(request(1), json!({"seed": 30})));
    rig.fake.release(&rig.prompts()[0]);
    let job = rig.done(&called);
    let result = drawn(&rig, &called, &job, &[7, 8, 9]);
    assert_eq!(result.get("stopped"), None, "{result}");
    assert_eq!(rig.job(&next)["substatus"], "queue_paused");
    pause(&mut app, false);
    let job = rig.done(&next);
    drawn(&rig, &next, &job, &[30]);
}

/// Paused between two attempts, a job draws them all once the lane goes on; cancelled meanwhile it
/// is over, and nothing of its first attempt is left.
#[test] // spec: CORE-160, CORE-163, IMG-142
fn a_pause_between_two_attempts_holds_the_job() {
    for cancelled in [false, true] {
        let mut rig = Rig::new();
        let mut app = app(&rig);
        rig.fake.hold_next_after(1);
        rig.fake.fail_next_after(1, FakeFailure::Oom);
        let called = rig.generate(request(3));
        rig.until_saved(1);
        pause(&mut app, true);
        rig.fake.release(&rig.prompts()[0]);
        rig.until(&called, "queue_paused");
        if cancelled {
            rig.cancel(&called);
            let job = rig.done(&called);
            nothing_kept(&rig, &called, &job, "cancelled");
        }
        pause(&mut app, false);
        if !cancelled {
            let job = rig.done(&called);
            drawn(&rig, &called, &job, &[7, 8, 9]);
        }
        assert_eq!(rig.output(), [""; 0]);
        let job = rig.job(&called);
        the_lane_goes_on(&mut rig, &job);
        assert_eq!(recent(&mut rig.pipe, &called), [""; 0]);
    }
}
