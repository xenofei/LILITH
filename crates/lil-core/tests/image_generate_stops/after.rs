//! How a test reads what a stopped job left.

use lil_testkit::{FakeFailure, RawPipe, TestApp};
use serde_json::{Value, json};

use super::pictures::*;

/// The words of every request here that must not turn up in an error.
const WORDS: &str = "red cube";

/// The owner's app, in the rig's workspace.
pub fn app(rig: &Rig) -> TestApp {
    let mut capabilities = lil_testkit::TEST_APP_CAPABILITIES.to_vec();
    capabilities.push("queue.v1");
    TestApp::start_with_capabilities(&rig.at.env, Some(&rig.at.ws), &[], &capabilities)
}

/// Calls `name` as the owner; its result.
pub fn owner(app: &mut TestApp, name: &str, args: Value) -> Value {
    let answer = app.tool(name, args, Some(&key()));
    assert_eq!(answer["status"], "ok", "{name}: {answer}");
    answer["structured"].clone()
}

/// Pauses the lane of the pictures, or lets it go on.
pub fn pause(app: &mut TestApp, on: bool) {
    let method = if on {
        "app/queue.pause"
    } else {
        "app/queue.resume"
    };
    let answer = app.call(method, json!({"lane": "gpu-heavy"}));
    assert_eq!(answer["result"]["status"], "ok", "{answer}");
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
    assert_eq!(rig.staged(), [""; 0]);
    let refused = rig.pipe.tool(
        "job.retry",
        json!({"job_id": called["job_id"]}),
        Some(&key()),
    );
    assert_eq!(refused["error"]["code"], "job.not_retryable", "{refused}");
    result["stopped"]["error"].clone()
}

/// `job` is done with the pictures of `seeds`, in one run; its result.
pub fn drawn(at: &Setup, called: &Value, job: &Value, seeds: &[u64]) -> Value {
    assert_eq!(job["status"], "succeeded", "{job}");
    let runs = at.runs(called);
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert_eq!(runs[0]["status"], "open");
    assert_eq!(runs[0]["recipe"]["seeds"], called["seeds"]);
    let graph = at.graph_of(called);
    assert_eq!(at.pictures(called, &runs[0], &graph), seeds);
    let result = &job["result"]["structured"];
    assert_eq!(result["run_id"], runs[0]["run_id"]);
    assert_eq!(result["made"], seeds.len(), "{result}");
    assert_eq!(
        result["requested"],
        called["seeds"].as_array().unwrap().len()
    );
    assert_eq!(at.left_of(called), [""; 0]);
    result.clone()
}

/// `job` ended as `status` with nothing kept: no run, no asset folder, nothing in ComfyUI's folder
/// or in staging; its error.
pub fn nothing_kept(at: &Setup, called: &Value, job: &Value, status: &str) -> Value {
    assert_eq!(job["status"], status, "{job}");
    assert_eq!(job["result"]["structured"].get("made"), None, "{job}");
    assert!(!at.asset_dir(called).exists(), "an asset without a run");
    assert_eq!(at.left_of(called), [""; 0]);
    assert_eq!(at.staged(), [""; 0]);
    job["error"].clone()
}

/// The codes of the recent errors whose last one was the job's.
pub fn recent(pipe: &mut RawPipe, called: &Value) -> Vec<String> {
    let recent = pipe.tool_ok("diagnostics.recent", json!({}), None);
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

/// Every picture job there is.
pub fn jobs(pipe: &mut RawPipe) -> Vec<Value> {
    let of_kind = json!({"kind": "image.generate", "limit": 100});
    let list = pipe.tool_ok("jobs.list", of_kind, None);
    list["jobs"].as_array().expect("a list").clone()
}

/// Leaves the state database as a core does that dies once the job of the call `key` is written and
/// before the call's outcome is stored. No core runs on it meanwhile.
pub fn forget_answer(at: &Setup, key: &str) {
    let dir = at.env.env.workspace_local_dir(&at.ws).expect("a workspace");
    let db = rusqlite::Connection::open(dir.join("state.db")).expect("its database");
    let running = "UPDATE idempotency SET state = 'running', outcome = NULL, finished_utc = NULL \
                   WHERE key = ?1 AND state = 'done'";
    assert_eq!(db.execute(running, [key]), Ok(1), "the call was answered");
}

/// What `workspace.doctor` says of the orphans.
pub fn orphans(pipe: &mut RawPipe) -> String {
    let doctor = pipe.tool_ok("workspace.doctor", json!({"fix": false}), Some(&key()));
    let checks = doctor["checks"].as_array().expect("checks");
    let of_orphans = checks.iter().find(|c| c["id"] == "workspace.orphans");
    let detail = &of_orphans.expect("the check")["detail"];
    detail.as_str().expect("a text").to_string()
}

/// Calls `name` as the owner, who approves it when asked; its result.
pub fn approved(app: &mut TestApp, name: &str, args: Value) -> Value {
    let key = key();
    let asked = app.tool(name, args.clone(), Some(&key));
    assert_eq!(asked["status"], "pending_confirmation", "{asked}");
    let answer = json!({"confirmation_id": asked["confirmation_id"], "answer": "approve"});
    let answered = app.call("app/confirmation.answer", answer);
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
    let done = app.tool(name, args, Some(&key));
    assert_eq!(done["status"], "ok", "{done}");
    done["structured"].clone()
}

/// What holds whatever stopped the job: its error has no word of the prompt, no bare interrupt was
/// sent, and the lane goes on: the next job draws its picture.
pub fn the_lane_goes_on(rig: &mut Rig, job: &Value) {
    assert!(!job["error"].to_string().contains(WORDS), "{job}");
    let stopped = &job["result"]["structured"]["stopped"];
    assert!(!stopped.to_string().contains(WORDS), "{job}");
    let (called, next) = rig.ran(with(request(1), json!({"project": "gallery", "seed": 100})));
    drawn(rig, &called, &next, &[100]);
    let requests = rig.fake.requests();
    let mut posts = requests.iter().filter(|r| r.method == "POST");
    assert!(!posts.any(|r| r.path.ends_with("/interrupt")));
}
