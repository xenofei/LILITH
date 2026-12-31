//! How a test reads what a stopped job left.

use lil_testkit::{FakeFailure, TestApp};
use serde_json::{Value, json};

use super::pictures::*;

/// The words of every request here that must not turn up in an error.
const WORDS: &str = "red cube";

/// The owner's app, in the rig's workspace.
pub fn app(rig: &Rig) -> TestApp {
    TestApp::start(&rig.at.env, Some(&rig.at.ws), &[])
}

/// Calls `name` as the owner; its result.
pub fn owner(app: &mut TestApp, name: &str, args: Value) -> Value {
    let answer = app.tool(name, args, Some(&key()));
    assert_eq!(answer["status"], "ok", "{name}: {answer}");
    answer["structured"].clone()
}

/// An error of ComfyUI's own.
pub fn an_error() -> FakeFailure {
    let message = "a sample failure".into();
    FakeFailure::Execution { message }
}

/// Has the next three-picture prompts draw the branches of `seeds` in that order. The save nodes by
/// their seeds are only known from a graph, so one is drawn first.
pub fn draw_in_order(rig: &mut Rig, seeds: [u64; 3]) {
    let _ = rig.ran(request(3));
    let graph = rig.graphs().pop().expect("a graph was sent");
    let saves = seeds.map(|seed| save_of(&graph, seed));
    let saves = saves.each_ref().map(String::as_str);
    rig.fake.run_branches_in(&saves);
}

/// `job` is done with the pictures of `seeds` only, in one run, because of `why`; its error.
/// Nothing of the job is left in ComfyUI's folder or in staging.
pub fn kept_part(rig: &mut Rig, called: &Value, job: &Value, seeds: &[u64], why: &str) -> Value {
    let result = drawn(rig, called, job, seeds);
    assert_eq!(result["stopped"]["why"], why, "{result}");
    let refused = rig.pipe.tool(
        "job.retry",
        json!({"job_id": called["job_id"]}),
        Some(&key()),
    );
    assert_eq!(refused["error"]["code"], "job.not_retryable", "{refused}");
    result["stopped"]["error"].clone()
}

/// `job` is done with the pictures of `seeds`, in one run; its result.
pub fn drawn(rig: &Rig, called: &Value, job: &Value, seeds: &[u64]) -> Value {
    assert_eq!(job["status"], "succeeded", "{job}");
    let runs = rig.runs(called);
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert_eq!(runs[0]["status"], "open");
    assert_eq!(runs[0]["recipe"]["seeds"], called["seeds"]);
    let graph = rig.graph_of(called);
    assert_eq!(rig.pictures(called, &runs[0], &graph), seeds);
    let result = &job["result"]["structured"];
    assert_eq!(result["run_id"], runs[0]["run_id"]);
    assert_eq!(result["made"], seeds.len(), "{result}");
    assert_eq!(
        result["requested"],
        called["seeds"].as_array().unwrap().len()
    );
    assert_eq!(rig.left_of(called), [""; 0]);
    assert_eq!(rig.staged(), [""; 0]);
    result.clone()
}

/// `job` ended as `status` with nothing kept: no run, no asset folder, nothing in ComfyUI's folder
/// or in staging; its error.
pub fn nothing_kept(rig: &Rig, called: &Value, job: &Value, status: &str) -> Value {
    assert_eq!(job["status"], status, "{job}");
    assert_eq!(job["result"]["structured"].get("made"), None, "{job}");
    assert!(!rig.asset_dir(called).exists(), "an asset without a run");
    assert_eq!(rig.left_of(called), [""; 0]);
    assert_eq!(rig.staged(), [""; 0]);
    job["error"].clone()
}

/// The codes of the recent errors whose last one was the job's.
pub fn recent(rig: &mut Rig, called: &Value) -> Vec<String> {
    let recent = rig.pipe.tool_ok("diagnostics.recent", json!({}), None);
    assert!(!recent.to_string().contains(WORDS), "{recent}");
    let of_job = recent["errors"].as_array().expect("a list").iter();
    of_job
        .filter(|e| e["last_job_id"] == called["job_id"])
        .map(|e| {
            assert_eq!(e["last_tool"], "image.generate", "{e}");
            assert_eq!(e["count"], 1, "{e}");
            e["code"].as_str().expect("a code").to_string()
        })
        .collect()
}

/// What holds whatever stopped the job: its error has no word of the prompt, no bare interrupt was
/// sent, and the lane goes on: the next job draws its picture.
pub fn the_lane_goes_on(rig: &mut Rig, job: &Value) {
    assert!(!job["error"].to_string().contains(WORDS), "{job}");
    let stopped = &job["result"]["structured"]["stopped"];
    assert!(!stopped.to_string().contains(WORDS), "{job}");
    let (called, next) = rig.ran(with(request(1), json!({"seed": 100})));
    drawn(rig, &called, &next, &[100]);
    let requests = rig.fake.requests();
    let mut posts = requests.iter().filter(|r| r.method == "POST");
    assert!(!posts.any(|r| r.path.ends_with("/interrupt")));
}
