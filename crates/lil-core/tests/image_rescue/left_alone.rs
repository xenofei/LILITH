//! What isn't touched in ComfyUI's output folder.

use lil_testkit::files::write_file;
use lil_testkit::{CoreFixture, failpoints};
use serde_json::{Value, json};

use super::pictures::*;
use super::*;

/// A file in ComfyUI's output folder that goes on as `rest` after the prefix of the job `called`.
fn put(at: &Setup, called: &Value, rest: &str) {
    let name = format!("{}{rest}", at.prefix(called));
    write_file(&at.fake.output_dir().join(name), b"somebody's file");
}

/// A dead job's picture comes in, and everything beside it stays: a file of a job that nobody
/// knows, of another workspace's, of a `comfy.prompt` job, of one that worked and of one that never
/// started, a name of the dead job's own that goes on another way, and a folder.
#[test] // spec: IMG-142
fn only_the_pictures_of_a_dead_picture_job_are_taken() {
    let mut at = Setup::new();
    let ours = at.ws.clone();
    let theirs = at.env.make_workspace("theirs");
    copy_setup(&ours, &theirs);

    // The other workspace's job, dead after its first picture.
    at.env.register_workspace(&theirs, true);
    at.ws = theirs;
    let other = died_after(&at, 1, request(1));
    at.fake.restart(0);
    at.env.register_workspace(&ours, true);
    at.ws = ours;

    // One that worked, and a `comfy.prompt` job that dies after its first output.
    let core = CoreFixture::start(&at.env);
    let mut pipe = session(&at.env, &at.ws);
    let worked = pipe.tool_ok("image.generate", request(1), Some(&key()));
    assert_eq!(wait_done(&mut pipe, &worked)["status"], "succeeded");
    put(&at, &worked, "_00009_.png");
    at.fake.hold_next_after(1);
    let plain = pipe.tool_ok("test.comfy_submit", json!({"outputs": 2}), Some(&key()));
    let plain = json!({"job_id": plain["job"]["job_id"]});
    until("it saves its first output", || {
        at.left_of(&plain).len() == 1
    });
    core.kill();
    at.fake.restart(0);

    // The dead job, and one behind it that never starts.
    let core = CoreFixture::start(&at.env);
    let mut pipe = session(&at.env, &at.ws);
    let dead = drawing(&at, &mut pipe, 1, request(3));
    let waiting = pipe.tool_ok("image.generate", request(1), Some(&key()));
    core.kill();
    at.fake.restart(0);
    put(&at, &waiting, "_00001_.png");
    let nobodys = json!({"job_id": "j_0123456789abcdef"});
    put(&at, &nobodys, "_00001_.png");
    put(&at, &dead, "_notes.txt");
    put(&at, &dead, "4_00001_.png");
    put(&at, &dead, "00001_.png");
    put(&at, &dead, "_00007_.png/inside.png");

    let before = at.output();
    let picture = at.left_of(&dead);
    let picture = picture.iter().find(|n| n.contains("__00001_")).unwrap();
    let (_core, mut pipe) = next_core(&at);
    until("the dead job's picture comes in", || {
        staged_of(&at, &dead).len() == 1 && !at.output().contains(picture)
    });
    let staged = at.staged();
    are_pictures(&at, &dead, &staged, &[7]);
    until_listed(&at, &mut pipe, &staged);
    let mut after = before;
    after.retain(|name| name != picture);
    assert_eq!(at.output(), after);
    for called in [&other, &worked, &plain, &waiting, &nobodys] {
        assert_eq!(at.left_of(called).len(), 1, "{called}");
    }
    assert!(finding(&mut pipe, "core.upkeep_failed").is_none());
}

/// The core dies once the run is recorded and before its job is over: a picture of ComfyUI's that
/// the run has stays in both places, and one that no run has comes in.
#[test] // spec: IMG-142
fn a_picture_that_a_run_has_stays_in_both_places() {
    let at = Setup::new();
    let spec = failpoints::spec(&[("store.after_manifest", "abort")]);
    let core = CoreFixture::spawn_raw_with_env(&at.env, &[(failpoints::ENV, &spec)]);
    let mut pipe = session(&at.env, &at.ws);
    let call = json!({"jsonrpc": "2.0", "id": 9_100_002, "method": "tools/call", "params":
        {"name": "image.generate", "arguments": request(2), "idempotency_key": key()}});
    pipe.send_line(&call.to_string());
    assert!(core.wait_exit(DEADLINE).is_some());
    drop((pipe, core));
    let graph = at.graphs().remove(0);
    let save = graph[&save_of(&graph, 7)]["inputs"]["filename_prefix"].clone();
    let output = at.fake.output_dir();
    let has = format!("{}_00001_.png", save.as_str().unwrap());
    let new = format!("{}_00002_.png", save.as_str().unwrap());
    write_file(&output.join(&has), &at.picture(&graph, 7));
    write_file(&output.join(&new), b"another picture");

    let (_core, mut pipe) = next_core(&at);
    until("the new one comes in", || at.output() == [has.clone()]);
    let staged = at.staged();
    assert_eq!(staged.len(), 1, "{staged:?}");
    assert!(staged[0].ends_with(&new), "{staged:?}");
    assert_eq!(at.runs(&after::jobs(&mut pipe)[0]).len(), 1);
}

/// Gives the workspace `to` the project files and the model profile of `from`.
fn copy_setup(from: &std::path::Path, to: &std::path::Path) {
    for file in [
        "projects/demo/project.yaml".to_string(),
        "projects/gallery/project.yaml".to_string(),
        format!("library/resources/model_profile/{PROFILE}.json"),
    ] {
        write_file(&to.join(&file), &std::fs::read(from.join(&file)).unwrap());
    }
}
