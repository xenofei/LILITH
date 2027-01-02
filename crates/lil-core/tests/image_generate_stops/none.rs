//! Stopped before its first picture, a job leaves nothing.

use std::time::{Duration, Instant};

use lil_testkit::FakeFailure;
use lil_testkit::files::{sha256_bytes, write_file};
use serde_json::{Value, json};

use super::after::*;
use super::pictures::*;

/// `job.retry` of the job runs its request again; the new job's end.
fn retried(rig: &mut Rig, called: &Value) -> Value {
    let args = json!({"job_id": called["job_id"]});
    let again = rig.pipe.tool_ok("job.retry", args, Some(&key()));
    let job = rig.done(&again["job"]);
    assert_eq!(job["retry_of"], called["job_id"], "{job}");
    job
}

/// `called` was cancelled with nothing kept, without a word among the recent errors, and it may be
/// run again.
fn cancelled(rig: &mut Rig, called: &Value) {
    let job = rig.done(called);
    nothing_kept(rig, called, &job, "cancelled");
    assert_eq!(recent(&mut rig.pipe, called), [""; 0]);
    assert_eq!(retried(rig, called)["status"], "succeeded");
}

/// Waits until the core has read ComfyUI's model files by itself, as it does once when it finds
/// ComfyUI. What is written into a file afterwards stays unread until a job needs it.
fn files_read(rig: &mut Rig) {
    until("the inventory of ComfyUI's files", || {
        let status = rig.pipe.tool_ok("engines.status", json!({}), None);
        status["engines"][0]["inventory"].is_object()
    });
}

/// Cancelled while the models load: nothing is drawn, and no asset comes to be.
#[test] // spec: IMG-142, CORE-130
fn a_cancel_before_the_first_picture_leaves_nothing() {
    let mut rig = Rig::new();
    rig.fake.hold_prompts(true);
    let called = rig.generate(request(3));
    rig.until(&called, "executing");
    rig.cancel(&called);
    rig.fake.hold_prompts(false);
    cancelled(&mut rig, &called);
    let args = json!({"project": "gallery", "asset_id": called["asset_id"]});
    let gone = rig.pipe.tool("asset.get", args, None);
    assert_eq!(gone["error"]["code"], "asset.unknown", "{gone}");
}

/// Cancelled in the queue, a job is over at once: ComfyUI never hears of it, and the running one
/// isn't disturbed.
#[test] // spec: IMG-142, CORE-020
fn a_cancel_in_the_queue_sends_nothing() {
    let mut rig = Rig::new();
    rig.fake.hold_next_after(1);
    let running = rig.generate(request(2));
    rig.until_saved(1);
    let called = rig.generate(with(request(3), json!({"seed": 20})));
    rig.cancel(&called);
    let job = rig.done(&called);
    nothing_kept(&rig, &called, &job, "cancelled");
    assert_eq!(rig.job(&running)["substatus"], "executing");
    rig.fake.release(&rig.prompts()[0]);
    let job = rig.done(&running);
    drawn(&rig, &running, &job, &[7, 8]);
    assert_eq!(rig.prompts().len(), 1);
    cancelled(&mut rig, &called);
}

/// Cancelled while the lane is paused, a job doesn't wait for the pause to end, and isn't sent
/// afterwards.
#[test] // spec: CORE-160
fn a_cancel_in_a_paused_lane_is_at_once() {
    let mut rig = Rig::new();
    let mut app = app(&rig);
    pause(&mut app, true);
    let called = rig.generate(request(3));
    rig.until(&called, "queue_paused");
    rig.cancel(&called);
    let job = rig.done(&called);
    nothing_kept(&rig, &called, &job, "cancelled");
    pause(&mut app, false);
    the_lane_goes_on(&mut rig, &job);
    assert_eq!(rig.prompts().len(), 1);
}

/// Cancelled while ComfyUI is asked about its files and is silent, from the start or from the
/// middle of the check on: the job is over at once.
#[test] // spec: IMG-142, PFP-R7
fn a_cancel_does_not_wait_for_a_silent_check() {
    for silent_at in ["/system_stats", "/object_info/"] {
        let mut rig = Rig::new();
        rig.fake.hang_at(Some(silent_at));
        let called = rig.generate(request(3));
        until("ComfyUI is asked", || rig.asked(silent_at) > 0);
        let from = Instant::now();
        rig.cancel(&called);
        let job = rig.done(&called);
        assert!(
            from.elapsed() < Duration::from_secs(8),
            "ComfyUI's time limit is 10 s"
        );
        nothing_kept(&rig, &called, &job, "cancelled");
        assert_eq!(rig.prompts().len(), 0);
        rig.fake.hang_at(None);
        cancelled(&mut rig, &called);
    }
}

/// Cancelled once the job looks at its model files, one of which nobody has read: that file counts
/// as unread afterwards, and the next job reads it whole and draws. Whether the reading had begun
/// is left open here; that a cancel ends it is a test beside `hash_file`.
#[test] // spec: PFP-R7
fn a_cancel_while_the_files_are_checked_leaves_one_unread() {
    let mut rig = Rig::new();
    files_read(&mut rig);
    // It takes a moment to read.
    let content = vec![7; 64 << 20];
    let file = rig.fake.root().join("models/vae/pixels.safetensors");
    write_file(&file, &content);
    let mut data = profile();
    data["files"][2]["size"] = json!(content.len());
    data["files"][2]["sha256"] = json!(sha256_bytes(&content));
    save_profile(&rig.ws, PROFILE, &data);
    let asked = rig.asked("/system_stats");
    let called = rig.generate(request(3));
    until("the job asks ComfyUI", || {
        rig.asked("/system_stats") > asked
    });
    rig.cancel(&called);
    let job = rig.done(&called);
    nothing_kept(&rig, &called, &job, "cancelled");
    assert_eq!(rig.prompts().len(), 0);
    let profiles = rig.pipe.tool_ok("image.profiles", json!({}), None);
    assert!(profiles.to_string().contains("unchecked"), "{profiles}");
    cancelled(&mut rig, &called);
}

/// ComfyUI fails before a picture is saved, refuses the prompt, or is stopped from its own window:
/// the job fails at once, with nothing kept and its error among the recent ones, and can be run
/// again.
#[test] // spec: IMG-142, CORE-128, QA-083
fn a_failure_before_the_first_picture_leaves_nothing() {
    let node_errors = json!({"301": {"errors": [{"type": "value_not_in_list",
        "message": "Value not in list", "details": "sampler_name"}]}});
    let refusal = FakeFailure::Reject400 { node_errors };
    for (failure, says) in [
        (Some(an_error()), "ComfyUI"),
        (Some(refusal), "ComfyUI"),
        (None, "cancelled from outside the suite"),
    ] {
        let mut rig = Rig::new();
        let stopped_there = failure.is_none();
        rig.fake.hold_prompts(stopped_there);
        if let Some(failure) = failure {
            rig.fake.fail_next(failure);
        }
        let called = rig.generate(request(3));
        if stopped_there {
            rig.until(&called, "executing");
            rig.cancel_in_comfyui();
            rig.fake.hold_prompts(false);
        }
        let job = rig.done(&called);
        let error = nothing_kept(&rig, &called, &job, "failed");
        assert_eq!(error["code"], "comfyui.execution_failed", "{error}");
        assert!(error["message"].as_str().unwrap().contains(says), "{error}");
        assert_eq!(rig.prompts().len(), 1, "it isn't tried again by itself");
        assert_eq!(recent(&mut rig.pipe, &called), ["comfyui.execution_failed"]);
        assert_eq!(retried(&mut rig, &called)["status"], "succeeded");
        the_lane_goes_on(&mut rig, &job);
    }
}

/// Out of graphics memory every time, the last time before its first picture: the picture of the
/// first attempt isn't taken for the last one's, and isn't left behind.
#[test] // spec: CORE-163, IMG-142
fn out_of_memory_at_the_last_attempts_first_picture_leaves_nothing() {
    let mut rig = Rig::new();
    rig.fake.fail_next_after(1, FakeFailure::Oom);
    rig.fake.oom_next(2);
    let (called, job) = rig.ran(request(3));
    let error = nothing_kept(&rig, &called, &job, "failed");
    assert_eq!(error["code"], "comfyui.out_of_memory", "{error}");
    assert_eq!(rig.prompts().len(), 3);
    assert_eq!(recent(&mut rig.pipe, &called), ["comfyui.out_of_memory"]);
    assert_eq!(retried(&mut rig, &called)["status"], "succeeded");
}

/// A model file that turns out to be another one, or is gone when the job's turn comes, and a
/// ComfyUI of another program: the job fails once, before anything is sent.
#[test] // spec: PFP-R7, CORE-130
fn a_job_without_its_model_files_sends_nothing() {
    for (case, code, says) in [
        ("another", "model.missing", "pixels.safetensors"),
        ("gone", "model.missing", "pixels.safetensors"),
        ("elsewhere", "comfyui.unreachable", "another-comfyui"),
    ] {
        let mut rig = Rig::new();
        let file = rig.fake.root().join("models/vae/pixels.safetensors");
        let running = (case != "another").then(|| {
            rig.fake.hold_next_after(1);
            let running = rig.generate(request(2));
            rig.until_saved(1);
            running
        });
        if case == "another" {
            files_read(&mut rig);
            write_file(&file, b"not vae");
        }
        let called = rig.generate(with(request(3), json!({"seed": 20})));
        match case {
            "gone" => lil_testkit::files::remove_file(&file),
            "elsewhere" => {
                let main = rig.env.root().join("another-comfyui/main.py");
                write_file(&main, b"");
                rig.fake.set_argv(&[&main.display().to_string()]);
            }
            _ => {}
        }
        if let Some(running) = &running {
            rig.fake.release(&rig.prompts()[0]);
            rig.done(running);
        }
        let sent = rig.prompts().len();
        let job = rig.done(&called);
        let error = nothing_kept(&rig, &called, &job, "failed");
        assert_eq!(error["code"], code, "{case}: {error}");
        assert!(error["message"].as_str().unwrap().contains(says), "{error}");
        assert_eq!(job["attempt"], 1, "{case}: {job}");
        assert_eq!(rig.prompts().len(), sent);
        assert_eq!(recent(&mut rig.pipe, &called), [code]);
    }
}

/// A ComfyUI that stops answering while it is asked for its files is asked again a little later,
/// and the job goes on.
#[test] // spec: CORE-128, PFP-R7
fn a_check_without_an_answer_is_tried_again() {
    let mut rig = Rig::new();
    rig.fake.refuse_http(true);
    let called = rig.generate(request(3));
    rig.until(&called, "retrying_1_of_5");
    rig.fake.refuse_http(false);
    let job = rig.done(&called);
    drawn(&rig, &called, &job, &[7, 8, 9]);
    assert_eq!(job["attempt"], 2);
    assert_eq!(recent(&mut rig.pipe, &called), [""; 0]);
}
