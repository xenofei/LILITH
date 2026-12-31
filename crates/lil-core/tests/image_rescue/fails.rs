//! Pictures that can't be copied, a core that dies in the middle of it, and starts with nothing
//! left to do.

use std::fs::{File, OpenOptions};
use std::path::Path;

use lil_platform::fs::Share;
use lil_testkit::{CoreFixture, HandleHolder, failpoints};
use serde_json::{Value, json};

use super::pictures::*;
use super::*;

const UPKEEP: &str = "core.upkeep_failed";

/// A core that died with `made` pictures drawn, and a ComfyUI that knows nothing of it any more.
fn left_behind(at: &Setup, made: u32) -> Value {
    let called = died_after(at, made, request(3));
    at.fake.restart(0);
    called
}

/// Marks the finding `id` as fixed, so that from now on its good runs are counted.
fn mark_fixed(pipe: &mut RawPipe, id: &Value) {
    pipe.tool_ok("diagnostics.mark_fixed", json!({"id": id}), Some(&key()));
}

/// Waits until the marked finding has had `n` good runs.
fn until_good_runs(pipe: &mut RawPipe, n: u64) {
    until("a good run", || {
        finding(pipe, UPKEEP).is_some_and(|(f, _)| f["claim"]["good_runs"] == n)
    });
}

/// One of three pictures is held open: the other two come in, the finding says that one stays, and
/// the next start takes it, which counts as a good run. A start after that finds nothing to do and
/// reports nothing.
#[test] // spec: IMG-142, QA-106, QA-114
fn a_picture_that_cannot_be_copied_is_told_and_taken_next_time() {
    let at = Setup::new();
    let called = left_behind(&at, 3);
    let made = at.left_of(&called);
    let held = HandleHolder::hold(&at.fake.output_dir().join(&made[1]), Share::None);
    let (core, mut pipe) = next_core(&at);
    until("the finding", || finding(&mut pipe, UPKEEP).is_some());
    let (found, newest) = finding(&mut pipe, UPKEEP).unwrap();
    assert_eq!(
        newest["data"]["jobs"],
        json!([called["job_id"]]),
        "{newest}"
    );
    assert_eq!(newest["data"]["code"], "store.busy", "{newest}");
    let message = newest["message"].as_str().unwrap();
    assert!(message.contains("1 picture"), "{message}");
    assert!(message.contains("next start"), "{message}");
    assert!(!message.contains("red cube"), "{message}");
    assert_eq!(at.left_of(&called), made[1..2]);
    let staged = staged_of(&at, &called);
    are_pictures(&at, &called, &staged, &[7, 9]);
    until_listed(&at, &mut pipe, &staged);
    mark_fixed(&mut pipe, &found["id"]);
    drop((pipe, core));
    held.release();

    let (core, mut pipe) = next_core(&at);
    let staged = until_brought_in(&at, &called, 3);
    are_pictures(&at, &called, &staged, &[7, 8, 9]);
    until("they are told of again", || told(&mut pipe) == 3);
    until_good_runs(&mut pipe, 1);
    drop((pipe, core));

    let (_core, mut pipe) = next_core(&at);
    until_good_runs(&mut pipe, 2);
    assert_eq!(at.staged(), staged);
    assert_eq!(finding(&mut pipe, UPKEEP).unwrap().0["occurrences"], 1);
}

/// Sets the substatus of the workspace's one job. A row can't be read when it isn't one.
fn set_substatus(at: &Setup, to: &str) {
    let file = at.env.workspace_local_dir(&at.ws).join("state.db");
    let db = rusqlite::Connection::open(file).unwrap();
    let changed = db.execute("UPDATE jobs SET substatus = ?1", [to]);
    assert_eq!(changed.unwrap(), 1);
}

/// The dead job's row can't be read: nothing says whose the pictures are, so they stay, and the
/// finding says so. Once it can be read, the next start takes them.
#[test] // spec: IMG-142, QA-106
fn pictures_of_a_job_that_cannot_be_read_are_told() {
    let at = Setup::new();
    let called = died_after(&at, 2, request(3));
    // A core that ends the job in its row, and can't ask whether the pictures may come in.
    at.fake.refuse_http(true);
    let (core, mut pipe) = next_core(&at);
    wait_done(&mut pipe, &called);
    drop(pipe);
    core.kill();
    at.fake.refuse_http(false);
    at.fake.restart(0);
    set_substatus(&at, "no substatus");

    let (core, mut pipe) = next_core(&at);
    until("the finding", || finding(&mut pipe, UPKEEP).is_some());
    let (_, newest) = finding(&mut pipe, UPKEEP).unwrap();
    let job = json!([called["job_id"]]);
    assert_eq!(newest["data"]["jobs"], job, "{newest}");
    assert_eq!(newest["data"]["code"], "state.unavailable", "{newest}");
    let message = newest["message"].as_str().unwrap();
    assert!(message.contains("2 pictures"), "{message}");
    assert_eq!(at.left_of(&called).len(), 2);
    assert_eq!(at.staged(), [""; 0]);
    drop(pipe);
    core.kill();

    set_substatus(&at, "interrupted");
    let (_core, _pipe) = next_core(&at);
    let staged = until_brought_in(&at, &called, 2);
    are_pictures(&at, &called, &staged, &[7, 8]);
}

/// Two starts one after another: the second leaves everything as the first one made it, and its
/// only word on the orphans is the one of every open.
#[test] // spec: IMG-142
fn a_second_start_finds_nothing_to_do() {
    let at = Setup::new();
    let called = left_behind(&at, 2);
    let (core, mut pipe) = next_core(&at);
    let staged = until_brought_in(&at, &called, 2);
    until_listed(&at, &mut pipe, &staged);
    assert_eq!(told(&mut pipe), 1);
    drop((pipe, core));
    let (_core, mut pipe) = next_core(&at);
    until("the open tells of them", || told(&mut pipe) == 2);
    assert_eq!(at.staged(), staged);
    assert!(finding(&mut pipe, UPKEEP).is_none());
}

/// A picture somebody still writes to isn't taken, and nothing is said of it: it comes in once it
/// is let go, with no other start.
#[test] // spec: IMG-142
fn a_picture_being_written_is_looked_at_again() {
    let at = Setup::new();
    let called = left_behind(&at, 2);
    let made = at.left_of(&called);
    let writer = open_for_writing(&at.fake.output_dir().join(&made[0]));
    let (_core, mut pipe) = next_core(&at);
    until("the other one comes in", || {
        staged_of(&at, &called).len() == 1 && at.left_of(&called) == made[..1]
    });
    assert!(finding(&mut pipe, UPKEEP).is_none());
    drop(writer);
    let staged = until_brought_in(&at, &called, 2);
    are_pictures(&at, &called, &staged, &[7, 8]);
    until_listed(&at, &mut pipe, &staged);
    assert!(finding(&mut pipe, UPKEEP).is_none());
}

#[allow(
    clippy::disallowed_methods,
    reason = "a test holds a file as ComfyUI does while it writes one"
)]
fn open_for_writing(file: &Path) -> File {
    OpenOptions::new().append(true).open(file).unwrap()
}

/// The core dies between a picture's copy and the removal of ComfyUI's: afterwards each picture is
/// there once.
#[test] // spec: IMG-142, QA-055
fn a_core_that_dies_after_a_copy_leaves_no_second_one() {
    let at = Setup::new();
    let called = left_behind(&at, 3);
    let spec = failpoints::spec(&[("jobs.after_rescue_copy", "abort")]);
    let core = CoreFixture::spawn_raw_with_env(&at.env, &[(failpoints::ENV, &spec)]);
    let code = lil_core::store::failpoints::ABORT_EXIT_CODE;
    assert_eq!(core.wait_exit(DEADLINE), Some(code));
    drop(core);
    assert_eq!(at.left_of(&called).len(), 3);
    assert_eq!(at.staged().len(), 1, "{:?}", at.staged());

    let (_core, mut pipe) = next_core(&at);
    let staged = until_brought_in(&at, &called, 3);
    are_pictures(&at, &called, &staged, &[7, 8, 9]);
    until("the open and the pictures", || told(&mut pipe) == 2);
}
