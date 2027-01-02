//! `image.finish` (Appendix H "Picture tools", "Finish"; IMG-187, PFP-R13): what a call refuses,
//! what its job draws of a take and records, and what stops it.
//!
//! The usual draft is the second of three pictures, so that its seed, 8, is not that of its run. The
//! core is the real one and ComfyUI the fake one (QA-038); durations are failure deadlines and poll
//! pauses only (QA-031).

#[path = "common/pictures.rs"]
mod pictures;

#[allow(dead_code, reason = "these tests use some of these")]
#[path = "image_generate_stops/after.rs"]
mod after;

#[path = "image_finish/recorded.rs"]
mod recorded;
#[path = "image_finish/refused.rs"]
mod refused;
#[path = "image_finish/stops.rs"]
mod stops;
#[path = "image_finish/whole.rs"]
mod whole;

use std::path::PathBuf;

use lil_testkit::RawPipe;
use serde_json::{Value, json};

use pictures::*;

/// A take to finish.
struct Draft {
    /// What `image.generate` answered.
    called: Value,
    /// Its candidate ref.
    r#ref: String,
    /// Its path in the asset's folder.
    path: String,
    /// Its file.
    file: PathBuf,
}

/// The take `n` of the job `job` that `called` named.
fn take(at: &Setup, called: &Value, job: &Value, n: u32) -> Draft {
    assert_eq!(job["status"], "succeeded", "{job}");
    let result = &job["result"]["structured"];
    let run = result["run_id"].as_str().unwrap();
    let first = result["ref"].as_str().unwrap();
    let path = format!("candidates/{run}/{run}_{n}.png");
    Draft {
        called: called.clone(),
        r#ref: first.replace("_1.png", &format!("_{n}.png")),
        file: at.asset_dir(called).join(&path),
        path,
    }
}

/// The arguments that draw the usual draft.
fn three() -> Value {
    with(request(3), json!({"negative": "a blue ball"}))
}

/// The usual draft, drawn.
fn draft(rig: &mut Rig) -> Draft {
    let (called, job) = rig.ran(three());
    take(rig, &called, &job, 2)
}

/// The finished picture that `job` recorded as a second run of the draft's asset: its run, checked
/// for all that such a run promises.
fn finished(at: &Setup, draft: &Draft, called: &Value, job: &Value, seed: u64) -> Value {
    assert_eq!(job["status"], "succeeded", "{job}");
    let result = &job["result"]["structured"];
    let id = result["run_id"].as_str().unwrap();
    let runs = at.runs(&draft.called);
    let run = runs.iter().find(|r| r["run_id"] == *id).unwrap().clone();
    let name = format!("{id}_1.png");
    let file = &run["files"][0];
    assert_eq!(run["files"].as_array().unwrap().len(), 1, "{run}");
    for (key, value) in [
        ("path", json!(format!("candidates/{id}/{name}"))),
        ("role", json!("derived")),
        ("from", json!(draft.path)),
        ("take", json!(1)),
        ("primary", json!(true)),
        ("seed", json!(seed)),
    ] {
        assert_eq!(file[key], value, "{key}: {file}");
    }
    let folder = at.asset_dir(&draft.called).join("candidates").join(id);
    let bytes = std::fs::read(folder.join(&name)).unwrap();
    assert!(bytes == at.picture(&at.graph_of(called), seed));
    assert_eq!(
        (&result["requested"], &result["made"]),
        (&json!(1), &json!(1))
    );
    assert_eq!(at.left_of(called), [""; 0]);
    assert_eq!(at.staged(), [""; 0]);
    run
}

/// Every `image.finish` job there is.
fn finishes(pipe: &mut RawPipe) -> Vec<Value> {
    let of_kind = json!({"kind": "image.finish", "limit": 100});
    let list = pipe.tool_ok("jobs.list", of_kind, None);
    list["jobs"].as_array().unwrap().clone()
}

/// The files of the finish are read from `graph`, and the draft's own model isn't among them.
fn loads(graph: &Value) -> Vec<String> {
    let nodes = graph.as_object().unwrap().values();
    let inputs = nodes.filter_map(|n| n["inputs"].as_object()).flatten();
    let names = inputs.filter(|(key, _)| key.ends_with("_name") && *key != "sampler_name");
    let mut names: Vec<String> = names
        .map(|(_, name)| name.as_str().unwrap().into())
        .collect();
    names.sort();
    names
}
