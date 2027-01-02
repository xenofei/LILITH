//! What becomes of the draft and of the finished picture afterwards: trust records and sign-offs.

use lil_testkit::files::write_file;

use super::after::{app, owner};
use super::*;

/// What isn't known to be the suite's own work stays so: the trust record of a draft goes over to
/// the picture made from it, and nothing else about the draft changes.
#[test] // spec: IMG-187, ARCH-060
fn the_trust_record_of_a_draft_goes_over() {
    let mut rig = Rig::new();
    let draft = draft(&mut rig);
    let mut manifest = rig.manifest(&draft.called).unwrap();
    let record = json!({"untrusted": true, "sources": [{"kind": "import", "ref": "a drawing"}]});
    manifest["trust"] = json!({ draft.path.as_str(): record });
    let id = draft.called["asset_id"].as_str().unwrap();
    let file = rig
        .asset_dir(&draft.called)
        .join(format!("{id}.manifest.json"));
    write_file(&file, manifest.to_string().as_bytes());

    let called = rig.finish(&draft.r#ref);
    let job = rig.done(&called);
    let run = finished(&rig, &draft, &called, &job, 8);
    let after = rig.manifest(&draft.called).unwrap();
    let trust = after["trust"].as_object().unwrap();
    assert_eq!(trust.len(), 2, "{trust:?}");
    assert_eq!(trust[&draft.path], record);
    let of_finish = &trust[run["files"][0]["path"].as_str().unwrap()];
    assert_eq!(of_finish["untrusted"], true, "{of_finish}");
    let sources = of_finish["sources"].as_array().unwrap();
    assert_eq!(sources[0], record["sources"][0]);
    assert_eq!(sources[1], json!({"kind": "derived", "ref": draft.path}));
    assert_eq!(after["candidate_runs"][0], manifest["candidate_runs"][0]);
}

/// Signs off the take `take` of the run `run`.
fn sign_off(rig: &Rig, called: &Value, run: &Value, take: u32) -> Value {
    let mut app = app(rig);
    let args = json!({"project": called["project"], "asset_id": called["asset_id"],
                      "run_id": run["run_id"], "takes": [take]});
    owner(&mut app, "asset.signoff", args)
}

/// Both rounds can be signed off as any other: the finished picture, and the draft's run, whose
/// other takes can still be finished.
#[test] // spec: IMG-187, CORE-023
fn a_draft_and_a_finished_picture_are_signed_off() {
    for of_finish in [true, false] {
        let mut rig = Rig::new();
        let draft = draft(&mut rig);
        let called = rig.finish(&draft.r#ref);
        let job = rig.done(&called);
        let run = finished(&rig, &draft, &called, &job, 8);
        let (chosen, take) = if of_finish {
            (run, 1)
        } else {
            (rig.runs(&draft.called)[0].clone(), 2)
        };
        sign_off(&rig, &called, &chosen, take);
        let manifest = rig.manifest(&called).unwrap();
        assert_eq!(manifest["approved_version"], "1.0.0", "{manifest}");
        let name = format!("{}_{take}.png", chosen["run_id"].as_str().unwrap());
        assert!(rig.asset_dir(&called).join("v1.0.0").join(name).is_file());
        assert_eq!(rig.manifest(&called).unwrap()["status"], "approved");
    }
}

/// A run that was signed off has its other takes still.
#[test] // spec: IMG-187
fn another_take_of_a_signed_off_run_can_be_finished() {
    let mut rig = Rig::new();
    let (called, job) = rig.ran(three());
    let chosen = rig.runs(&called)[0].clone();
    sign_off(&rig, &called, &chosen, 1);
    assert_eq!(rig.runs(&called)[0]["status"], "selected");
    let draft = take(&rig, &called, &job, 3);
    let called = rig.finish(&draft.r#ref);
    let job = rig.done(&called);
    finished(&rig, &draft, &called, &job, 9);
}
