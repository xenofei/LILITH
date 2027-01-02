//! The pictures are drawn and can't be recorded, or the asset changes meanwhile: a job never says
//! that it worked without its run, and what was drawn is never deleted.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use lil_testkit::files::write_file;
use serde_json::{Value, json};

use super::after::*;
use super::pictures::*;

/// Windows' ERROR_DISK_FULL.
const DISK_FULL: i32 = 112;

/// Makes the fail point `point` report a full disk, once.
fn fill_the_disk(rig: &Rig, point: &str) {
    let full = AtomicBool::new(true);
    let hook = move || {
        if full.swap(false, Ordering::SeqCst) {
            return Err(std::io::Error::from_raw_os_error(DISK_FULL));
        }
        Ok(())
    };
    rig.failpoints.on(point, Box::new(hook));
}

/// An asset of the project `demo` with one run, and the arguments of the usual request for it.
fn an_asset(rig: &mut Rig) -> (Value, Value) {
    let (asset, _) = rig.ran(with(request(1), json!({"project": "demo", "seed": 50})));
    let into = json!({"project": "demo", "asset_id": asset["asset_id"]});
    (asset, with(request(3), into))
}

fn manifest_file(rig: &Rig, called: &Value) -> PathBuf {
    let id = called["asset_id"].as_str().unwrap();
    rig.asset_dir(called).join(format!("{id}.manifest.json"))
}

/// `folder` of the workspace holds the pictures of `seeds` and nothing else, and is an orphan.
fn kept(rig: &mut Rig, called: &Value, folder: &str, seeds: &[u64]) {
    let folder = folder.trim_end_matches('/');
    let dir = rig.ws.join(folder);
    let graph = rig.graph_of(called);
    let mut found: Vec<Vec<u8>> = (names(&dir).iter())
        .map(|name| std::fs::read(dir.join(name)).unwrap())
        .collect();
    let mut made: Vec<Vec<u8>> = (seeds.iter()).map(|s| rig.picture(&graph, *s)).collect();
    found.sort();
    made.sort();
    assert!(found == made, "{folder}: {:?}", names(&dir));
    let listed = orphans(&mut rig.pipe);
    assert!(listed.contains(folder), "{folder}: {listed}");
}

/// The folder that an error names, which its last line ends with.
fn folder_in(error: &Value) -> String {
    let message = error["message"].as_str().unwrap();
    let parts: Vec<&str> = message.split('`').collect();
    parts[parts.len() - 2].to_string()
}

/// The disk is full while the pictures are brought in: they stay with ComfyUI.
#[test] // spec: CORE-128, IMG-142
fn a_full_disk_leaves_the_pictures_with_comfyui() {
    let mut rig = Rig::new();
    fill_the_disk(&rig, "jobs.after_outputs");
    let (called, job) = rig.ran(request(3));
    assert_eq!(job["status"], "failed", "{job}");
    assert_eq!(job["error"]["code"], "store.disk_full", "{job}");
    assert!(!rig.asset_dir(&called).exists());
    assert_eq!(rig.left_of(&called).len(), 3);
    assert_eq!(rig.staged(), [""; 0]);
    assert_eq!(rig.prompts().len(), 1, "not again by itself");
    assert_eq!(recent(&mut rig.pipe, &called), ["store.disk_full"]);
    the_lane_goes_on(&mut rig, &job);
    assert_eq!(rig.left_of(&called).len(), 3);
}

/// The disk is full while the run is recorded, after its pictures were moved: the manifest is as
/// it was, and the pictures are orphans, for ComfyUI's copies are gone.
#[test] // spec: CORE-128, ARCH-075, IMG-142
fn a_full_disk_at_the_record_keeps_the_pictures() {
    let mut rig = Rig::new();
    let (_, into) = an_asset(&mut rig);
    rig.fake.hold_next_after(1);
    let called = rig.generate(into);
    rig.until_saved(1);
    fill_the_disk(&rig, "store.after_output");
    let before = std::fs::read(manifest_file(&rig, &called)).unwrap();
    rig.fake.release(&rig.prompts()[1]);
    let job = rig.done(&called);
    assert_eq!(job["status"], "failed", "{job}");
    assert_eq!(job["error"]["code"], "store.disk_full", "{job}");
    assert_eq!(std::fs::read(manifest_file(&rig, &called)).unwrap(), before);
    let runs = names(&rig.asset_dir(&called).join("candidates"));
    let recorded = &rig.runs(&called)[0]["run_id"];
    let run = runs.iter().find(|r| recorded != r.as_str()).unwrap();
    let asset = called["asset_id"].as_str().unwrap();
    let folder = format!("projects/demo/assets/{asset}/candidates/{run}");
    assert_eq!(folder_in(&job["error"]), folder, "{job}");
    kept(&mut rig, &called, &folder, &[7, 8, 9]);
    assert_eq!(rig.prompts().len(), 2, "not again by itself");
    assert_eq!(recent(&mut rig.pipe, &called), ["store.disk_full"]);
    the_lane_goes_on(&mut rig, &job);
}

/// The asset is blocked, deprecated or broken while its pictures are drawn, also when the last
/// one fails: there is no run, the manifest is as it was found, and the pictures are where the
/// error says. As long as the asset is blocked, Retry is refused.
#[test] // spec: CORE-048, CORE-170, ARCH-079, IMG-142
fn an_asset_that_changed_takes_no_run() {
    for (change, code, fails, seeds) in [
        (
            "blocked",
            "status.invalid_transition",
            false,
            &[7, 8, 9][..],
        ),
        ("deprecated", "status.invalid_transition", true, &[7, 8]),
        ("broken", "manifest.needs_repair", false, &[7, 8, 9]),
    ] {
        let mut rig = Rig::new();
        let (_, into) = an_asset(&mut rig);
        rig.fake.hold_next_after(1);
        if fails {
            rig.fake.fail_next_after(2, an_error());
        }
        let called = rig.generate(into);
        rig.until_saved(1);
        let file = manifest_file(&rig, &called);
        let changed = match change {
            "broken" => "{ not a manifest".to_string(),
            status => with(rig.manifest(&called).unwrap(), json!({"status": status})).to_string(),
        };
        write_file(&file, changed.as_bytes());
        rig.fake.release(&rig.prompts()[1]);
        let job = rig.done(&called);
        assert_eq!(job["status"], "failed", "{change}: {job}");
        assert_eq!(job["error"]["code"], code, "{change}: {job}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), changed, "{change}");
        if change != "broken" {
            let said = job["error"]["message"].as_str().unwrap();
            assert!(said.contains(&format!("` is {change} now")), "{said}");
        }
        let folder = folder_in(&job["error"]);
        kept(&mut rig, &called, &folder, seeds);
        let recent = recent(&mut rig.pipe, &called);
        assert!(recent.contains(&code.to_string()), "{change}: {recent:?}");
        let args = json!({"job_id": called["job_id"]});
        let retry = rig.pipe.tool("job.retry", args, Some(&key()));
        assert_eq!(retry["error"]["code"], code, "{change}: {retry}");
        assert_eq!(rig.prompts().len(), 2, "{change}");
        the_lane_goes_on(&mut rig, &job);
    }
}

/// The project is gone when the pictures are drawn: no folder comes back to life for them, and
/// they stay in staging.
#[test] // spec: CORE-023, IMG-142
fn a_project_that_is_gone_takes_no_run() {
    let mut rig = Rig::new();
    rig.fake.hold_next_after(1);
    let called = rig.generate(with(request(3), json!({"project": "demo"})));
    rig.until_saved(1);
    let project = rig.ws.join("projects/demo");
    move_away(&project, &rig.env.root().join("demo"));
    rig.fake.release(&rig.prompts()[0]);
    let job = rig.done(&called);
    assert_eq!(job["status"], "failed", "{job}");
    assert_eq!(job["error"]["code"], "project.unknown", "{job}");
    assert!(!project.exists());
    let folder = folder_in(&job["error"]);
    kept(&mut rig, &called, &folder, &[7, 8, 9]);
    the_lane_goes_on(&mut rig, &job);
}

/// Moves a folder, as a person would in Explorer.
#[allow(
    clippy::disallowed_methods,
    reason = "a test moves a folder as a person would"
)]
fn move_away(from: &std::path::Path, to: &std::path::Path) {
    std::fs::rename(from, to).unwrap();
}

/// An asset can't go to the trash while pictures are drawn for it; afterwards it takes the new
/// run along.
#[test] // spec: CORE-157
fn an_asset_in_use_is_not_trashed() {
    let mut rig = Rig::new();
    let mut app = app(&rig);
    let (_, into) = an_asset(&mut rig);
    rig.fake.hold_next_after(1);
    let called = rig.generate(into);
    let args = json!({"project": "demo", "asset_id": called["asset_id"]});
    rig.until_saved(1);
    let refused = app.tool("asset.trash", args.clone(), Some(&key()));
    assert_eq!(refused["error"]["code"], "asset.in_use", "{refused}");
    rig.fake.release(&rig.prompts()[1]);
    let job = rig.done(&called);
    assert_eq!(job["status"], "succeeded", "{job}");
    assert_eq!(rig.runs(&called).len(), 2);
    approved(&mut app, "asset.trash", args);
    assert!(!rig.asset_dir(&called).exists());
}

/// Another round of the asset is signed off while pictures are drawn: the sign-off doesn't wait,
/// and the new round stands beside the sealed version.
#[test] // spec: CORE-023
fn a_sign_off_does_not_wait_for_the_pictures() {
    let mut rig = Rig::new();
    let mut app = app(&rig);
    let (asset, into) = an_asset(&mut rig);
    rig.fake.hold_next_after(1);
    let called = rig.generate(into);
    rig.until_saved(1);
    let run = rig.runs(&asset)[0]["run_id"].clone();
    let args = json!({"project": "demo", "asset_id": asset["asset_id"], "run_id": run,
                      "takes": [1]});
    owner(&mut app, "asset.signoff", args);
    assert_eq!(rig.job(&called)["substatus"], "executing");
    rig.fake.release(&rig.prompts()[1]);
    let job = rig.done(&called);
    assert_eq!(job["status"], "succeeded", "{job}");
    let manifest = rig.manifest(&called).unwrap();
    assert_eq!(manifest["status"], "approved");
    assert_eq!(manifest["approved_version"], "1.0.0", "{manifest}");
    let new = &job["result"]["structured"]["run_id"];
    let runs = rig.runs(&called);
    let new = runs.iter().find(|r| r["run_id"] == *new).unwrap();
    assert_eq!(new["status"], "open", "{new}");
    assert_ne!(new["target_version"], "1.0.0", "{new}");
    assert_eq!(
        rig.pictures(&called, new, &rig.graph_of(&called)),
        [7, 8, 9]
    );
}
