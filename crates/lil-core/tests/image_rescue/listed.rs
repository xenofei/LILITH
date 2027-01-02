//! The pictures a job couldn't keep are in the finding while the core runs on, with nobody asking
//! the doctor.

use serde_json::json;

use super::pictures::*;
use super::*;

/// ComfyUI stops after the first picture: the finding names the folder it was brought into.
#[test] // spec: IMG-142, CORE-038
fn a_lost_prompts_picture_is_listed_at_once() {
    let mut rig = Rig::new();
    let called = drawing(&rig.at, &mut rig.pipe, 1, request(3));
    rig.fake.restart(0);
    rig.done(&called);
    let staged = staged_of(&rig, &called);
    are_pictures(&rig, &called, &staged, &[7]);
    until_listed(&rig.at, &mut rig.pipe, &staged);
}

/// The project goes while its pictures are drawn, so no run can be recorded: the finding names the
/// folder they stay in.
#[test] // spec: IMG-142, CORE-038
#[allow(
    clippy::disallowed_methods,
    reason = "a test moves a folder as a person would"
)]
fn pictures_without_a_run_are_listed_at_once() {
    let mut rig = Rig::new();
    let args = with(request(3), json!({"project": "demo"}));
    let called = drawing(&rig.at, &mut rig.pipe, 1, args);
    let away = rig.env.root().join("demo");
    std::fs::rename(rig.ws.join("projects/demo"), away).unwrap();
    rig.fake.release(&rig.prompts()[0]);
    let job = rig.done(&called);
    assert_eq!(job["error"]["code"], "project.unknown", "{job}");
    let staged = staged_of(&rig, &called);
    are_pictures(&rig, &called, &staged, &[7, 8, 9]);
    until_listed(&rig.at, &mut rig.pipe, &staged);
}
