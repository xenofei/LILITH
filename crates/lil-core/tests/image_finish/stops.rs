//! What stops a finish: the draft, the owner, the asset, ComfyUI or the core. Nothing that was made
//! is lost, and the draft and its run are never touched.

use std::path::Path;

use lil_platform::fs::Share;
use lil_testkit::files::{remove_file, write_file};
use lil_testkit::{CoreFixture, HandleHolder};

use super::after::{app, forget_answer, orphans, owner};
use super::*;

/// The codes of the recent errors whose last one was the job's.
fn recent(rig: &mut Rig, called: &Value) -> Vec<String> {
    let recent = rig.pipe.tool_ok("diagnostics.recent", json!({}), None);
    assert!(!recent.to_string().contains("red cube"), "{recent}");
    let errors = recent["errors"].as_array().unwrap().iter();
    let ours = errors.filter(|e| e["last_job_id"] == called["job_id"]);
    ours.map(|e| e["code"].as_str().unwrap().to_string())
        .collect()
}

/// The asset has the runs it had before the finish, in `manifest`, and nothing of the job is left
/// anywhere. (Where a file was painted over, the core itself notes that in the manifest.)
fn nothing_new(rig: &Rig, draft: &Draft, called: &Value, manifest: &Value) {
    let now = rig.manifest(&draft.called).unwrap();
    assert_eq!(now["candidate_runs"], manifest["candidate_runs"]);
    let candidates = rig.asset_dir(&draft.called).join("candidates");
    assert_eq!(names(&candidates).len(), 1);
    assert_eq!(rig.left_of(called), [""; 0]);
    assert_eq!(rig.staged(), [""; 0]);
}

/// `job.retry` of the job finishes the picture.
fn retried(rig: &mut Rig, draft: &Draft, called: &Value) {
    let args = json!({"job_id": called["job_id"]});
    let again = rig.pipe.tool_ok("job.retry", args, Some(&key()))["job"].clone();
    let job = rig.done(&again);
    finished(rig, draft, &again, &job, 8);
}

/// The draft is painted over or removed while the job waits for its turn: nothing is sent, not even
/// the picture, and the job is over for good, with a sentence that names the take.
#[test] // spec: IMG-187, PFP-R13
fn a_draft_that_changed_meanwhile_is_not_finished() {
    let changes: [fn(&Path); 2] = [|file| write_file(file, b"painted over"), remove_file];
    for change in changes {
        let mut rig = Rig::new();
        let draft = draft(&mut rig);
        rig.fake.hold_next_after(1);
        let running = rig.generate(with(request(2), json!({"project": "demo"})));
        until("the other job draws", || rig.left_of(&running).len() == 1);
        let called = rig.finish(&draft.r#ref);
        let manifest = rig.manifest(&draft.called).unwrap();
        change(&draft.file);
        rig.fake.release(&rig.prompts()[1]);
        assert_eq!(rig.done(&running)["status"], "succeeded");

        let job = rig.done(&called);
        assert_eq!(job["status"], "failed", "{job}");
        assert_eq!(job["error"]["code"], "ref.hash_mismatch", "{job}");
        let message = job["error"]["message"].as_str().unwrap();
        let name = draft.path.rsplit('/').next().unwrap();
        assert!(
            message.contains(&format!("`{name}` was changed or removed")),
            "{message}"
        );
        assert_eq!(job["error"]["data"]["ref"], draft.r#ref);
        assert_eq!(rig.prompts().len(), 2, "nothing was sent for it");
        assert_eq!(rig.asked("/upload/image"), 0);
        assert_eq!(names(&rig.fake.root().join("input")), [""; 0]);
        nothing_new(&rig, &draft, &called, &manifest);
        assert_eq!(recent(&mut rig, &called), ["ref.hash_mismatch"]);
        assert_eq!(finishes(&mut rig.pipe).len(), 1, "not again by itself");
    }
}

/// Another program has the draft for itself when its turn comes: the job says that it can't be read,
/// not that it was changed or is no picture of the workspace, and Retry finishes it.
#[test] // spec: IMG-187, CORE-128
fn a_draft_that_cannot_be_read_can_be_finished_later() {
    let mut rig = Rig::new();
    let draft = draft(&mut rig);
    rig.fake.hold_next_after(1);
    let running = rig.generate(with(request(2), json!({"project": "demo"})));
    until("the other job draws", || rig.left_of(&running).len() == 1);
    let called = rig.finish(&draft.r#ref);
    let held = HandleHolder::hold(&draft.file, Share::None);
    rig.fake.release(&rig.prompts()[1]);
    let job = rig.done(&called);
    held.release();
    assert_eq!(job["status"], "failed", "{job}");
    assert_eq!(job["error"]["code"], "store.io", "{job}");
    let message = job["error"]["message"].as_str().unwrap();
    assert!(message.contains("can't be read"), "{message}");
    assert_eq!(rig.asked("/upload/image"), 0);
    retried(&mut rig, &draft, &called);
}

/// Once ComfyUI has it, the draft may go.
#[test] // spec: IMG-187, PFP-R13
fn a_draft_that_was_sent_is_not_needed_any_more() {
    let mut rig = Rig::new();
    let draft = draft(&mut rig);
    rig.fake.hold_prompts(true);
    let called = rig.finish(&draft.r#ref);
    rig.until(&called, "executing");
    remove_file(&draft.file);
    rig.fake.hold_prompts(false);
    let job = rig.done(&called);
    finished(&rig, &draft, &called, &job, 8);
}

/// Cancelled in the queue ComfyUI never hears of it, and cancelled while it is drawn nothing is
/// kept; the same job can be run again.
#[test] // spec: IMG-187, IMG-142
fn a_cancelled_finish_leaves_nothing() {
    for before in [true, false] {
        let mut rig = Rig::new();
        let draft = draft(&mut rig);
        let manifest = rig.manifest(&draft.called).unwrap();
        rig.fake.hold_prompts(true);
        let other = before.then(|| rig.generate(with(request(1), json!({"project": "demo"}))));
        if let Some(other) = &other {
            rig.until(other, "executing");
        }
        let called = rig.finish(&draft.r#ref);
        if !before {
            rig.until(&called, "executing");
        }
        rig.cancel(&called);
        rig.fake.hold_prompts(false);
        let job = rig.done(&called);
        assert_eq!(job["status"], "cancelled", "{job}");
        nothing_new(&rig, &draft, &called, &manifest);
        assert_eq!(rig.prompts().len(), 2);
        assert_eq!(rig.asked("/upload/image"), usize::from(!before));
        assert_eq!(recent(&mut rig, &called), [""; 0]);
        if let Some(other) = other {
            assert_eq!(rig.done(&other)["status"], "succeeded");
        }
        retried(&mut rig, &draft, &called);
    }
}

/// ComfyUI stops once it has drawn the picture and before it says so: the picture is an orphan, and
/// Retry finishes the draft.
#[test] // spec: IMG-187, CORE-038, CORE-128
fn a_comfyui_that_stops_loses_no_finished_picture() {
    let mut rig = Rig::new();
    let mut app = app(&rig);
    let draft = draft(&mut rig);
    let manifest = rig.manifest(&draft.called).unwrap();
    rig.fake.hold_next_after(1);
    let called = owner(&mut app, "image.finish", json!({"ref": draft.r#ref}));
    until("the picture is saved", || rig.left_of(&called).len() == 1);
    rig.fake.restart(0);
    let job = rig.done(&called);
    assert_eq!(job["substatus"], "interrupted", "{job}");
    assert_eq!(job["error"]["code"], "comfyui.unreachable", "{job}");
    assert_eq!(rig.manifest(&draft.called).unwrap(), manifest);
    let staged = rig.staged();
    assert_eq!(staged.len(), 1, "{staged:?}");
    let bytes = std::fs::read(rig.ws.join(".lilith/staging").join(&staged[0])).unwrap();
    assert!(bytes == rig.picture(&rig.graph_of(&called), 8));
    let (handle, _) = staged[0].split_once('/').unwrap();
    assert!(orphans(&mut rig.pipe).contains(handle));

    let args = json!({"job_id": called["job_id"]});
    let again = owner(&mut app, "job.retry", args)["job"].clone();
    assert_eq!(rig.done(&again)["status"], "succeeded");
    assert_eq!(rig.runs(&draft.called).len(), 2);
    assert_eq!(rig.staged(), staged, "it isn't touched");
}

/// The asset is blocked while its picture is finished: it takes no run, and the error says where
/// the picture is.
#[test] // spec: IMG-187, CORE-048, CORE-128
fn a_blocked_asset_takes_no_finished_picture() {
    let mut rig = Rig::new();
    let draft = draft(&mut rig);
    rig.fake.hold_next_after(1);
    let called = rig.finish(&draft.r#ref);
    until("the picture is saved", || rig.left_of(&called).len() == 1);
    let blocked = with(rig.manifest(&called).unwrap(), json!({"status": "blocked"}));
    let id = called["asset_id"].as_str().unwrap();
    let file = rig.asset_dir(&called).join(format!("{id}.manifest.json"));
    write_file(&file, blocked.to_string().as_bytes());
    rig.fake.release(&rig.prompts()[1]);
    let job = rig.done(&called);
    assert_eq!(job["status"], "failed", "{job}");
    assert_eq!(job["error"]["code"], "status.invalid_transition", "{job}");
    let message = job["error"]["message"].as_str().unwrap();
    assert!(
        message.contains(&format!("The asset `{id}` is blocked now")),
        "{message}"
    );
    assert_eq!(rig.manifest(&called).unwrap(), blocked);
    let folder = message.split('`').rev().nth(1).unwrap();
    let dir = rig.ws.join(folder);
    let files = names(&dir);
    assert_eq!(files.len(), 1, "{message}: {files:?}");
    let bytes = std::fs::read(dir.join(&files[0])).unwrap();
    assert!(bytes == rig.picture(&rig.graph_of(&called), 8));
}

/// The core dies while ComfyUI draws: the next one brings the picture in as an orphan.
#[test] // spec: IMG-187, IMG-142, CORE-038
fn a_dead_cores_finish_is_brought_in() {
    let at = Setup::new();
    let core = CoreFixture::start(&at.env);
    let mut pipe = session(&at.env, &at.ws);
    let called = pipe.tool_ok("image.generate", three(), Some(&key()));
    let job = wait_done(&mut pipe, &called);
    let draft = take(&at, &called, &job, 2);
    at.fake.hold_next_after(1);
    let args = json!({"ref": draft.r#ref});
    let called = pipe.tool_ok("image.finish", args, Some(&key()));
    until("the picture is saved", || at.left_of(&called).len() == 1);
    core.kill();
    drop(pipe);

    let _core = CoreFixture::start(&at.env);
    let mut pipe = session(&at.env, &at.ws);
    at.fake.release(&at.prompts()[1]);
    until("the picture comes in", || {
        at.staged().len() == 1 && at.left_of(&called).is_empty()
    });
    let staged = at.staged();
    let bytes = std::fs::read(at.ws.join(".lilith/staging").join(&staged[0])).unwrap();
    assert!(bytes == at.picture(&at.graph_of(&called), 8));
    let (handle, _) = staged[0].split_once('/').unwrap();
    until("it is an orphan", || orphans(&mut pipe).contains(handle));
    assert_eq!(at.runs(&called).len(), 1);
    assert_eq!(at.prompts().len(), 2, "nothing is drawn by itself");
}

/// The core dies before it can store the answer: the same call finds its job, since all that the
/// job is given comes from the draft and the profile.
#[test] // spec: CORE-016, IMG-187
fn the_same_finish_after_a_core_death_is_the_same_job() {
    let at = Setup::new();
    let core = CoreFixture::start(&at.env);
    let mut pipe = session(&at.env, &at.ws);
    let called = pipe.tool_ok("image.generate", three(), Some(&key()));
    let job = wait_done(&mut pipe, &called);
    let draft = |n| json!({"ref": take(&at, &called, &job, n).r#ref});
    at.fake.hold_prompts(true);
    let key = key();
    let first = pipe.tool_ok("image.finish", draft(2), Some(&key));
    core.kill();
    drop(pipe);
    forget_answer(&at, &key);

    let _core = CoreFixture::start(&at.env);
    let mut pipe = session(&at.env, &at.ws);
    let other = pipe.tool("image.finish", draft(1), Some(&key));
    assert_eq!(other["error"]["code"], "idempotency.conflict", "{other}");
    assert_eq!(pipe.tool_ok("image.finish", draft(2), Some(&key)), first);
    assert_eq!(finishes(&mut pipe).len(), 1);
}
