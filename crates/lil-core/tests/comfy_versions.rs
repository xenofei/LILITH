//! The versions of ComfyUI that the core works with: the tested one, 0.49.3, which the fake
//! answers like; 0.42.1 before it, which says less; and later ones, whose new keys and messages
//! are ignored. A node that goes from running back to pending (0.48.0) never takes the job back
//! to waiting (CORE-117, CORE-130).
//!
//! Each test runs a test core against the in-process `FakeComfy` and says what is different
//! through it.

use std::time::{Duration, Instant};

use lil_core::engines::comfyui::{ComfyClient, RemoteState};
use lil_testkit::{CoreFixture, FakeComfy, RawPipe, TestEnv};
use serde_json::{Value, json};

/// How long a test waits for something before it fails (never a pass condition).
const DEADLINE: Duration = Duration::from_secs(30);

/// A `comfy.prompt` job whose prompt is held in ComfyUI after its sampler (node `2`, 4 steps),
/// with the job's events subscribed.
struct Held {
    fake: FakeComfy,
    pipe: RawPipe,
    job_id: String,
    prompt_id: String,
    _core: CoreFixture,
    _env: TestEnv,
}

impl Held {
    fn new(fake: FakeComfy) -> Held {
        let env = TestEnv::new();
        env.suite_toml_set(&format!(
            "[engines.comfyui]\nport = {}\nroot = '{}'\nautostart = false\n",
            fake.port(),
            fake.root().to_str().unwrap()
        ));
        fake.hold_prompts(true);
        let core = CoreFixture::start(&env);
        let mut pipe = RawPipe::connect(&env);
        assert_eq!(pipe.hello(json!({}))["result"]["status"], "ok");
        let graph = json!({
            "1": {"class_type": "EmptyLatentImage",
                  "inputs": {"width": 64, "height": 64, "batch_size": 1}},
            "2": {"class_type": "KSampler",
                  "inputs": {"seed": 1, "steps": 4, "latent_image": ["1", 0]}},
            "3": {"class_type": "SaveImage",
                  "inputs": {"images": ["2", 0], "filename_prefix": "ComfyUI"}},
        });
        let made = pipe.tool_ok(
            "test.comfy_submit",
            json!({ "graph": graph }),
            Some("comfy-versions-1"),
        );
        let job_id = made["job"]["job_id"].as_str().unwrap().to_string();
        let deadline = Instant::now() + DEADLINE;
        loop {
            let job = job(&mut pipe, &job_id);
            if job["progress"]["value"] == 4 {
                assert_eq!(job["substatus"], "executing", "{job}");
                break;
            }
            assert!(Instant::now() < deadline, "the sampler never ran: {job}");
            std::thread::sleep(Duration::from_millis(20));
        }
        let subscribed = pipe.call(
            "lil/subscribe",
            json!({"topics": [format!("job:{job_id}")]}),
        );
        assert!(subscribed["error"].is_null(), "{subscribed}");
        let prompt_id = fake
            .requests()
            .iter()
            .find(|r| r.method == "POST" && r.path.ends_with("/prompt"))
            .and_then(|r| r.body.as_ref()?["prompt_id"].as_str().map(String::from))
            .expect("the posted prompt");
        Held {
            fake,
            pipe,
            job_id,
            prompt_id,
            _core: core,
            _env: env,
        }
    }

    /// Sends the prompt's `progress_state` with `nodes`: `(id, state, value)`, each of 4 steps.
    fn progress_state(&self, nodes: &[(&str, &str, u32)]) {
        let nodes: serde_json::Map<String, Value> = nodes
            .iter()
            .map(|(id, state, value)| {
                let entry = json!({"value": f64::from(*value), "max": 4.0, "state": state,
                    "node_id": id, "prompt_id": self.prompt_id, "display_node_id": id,
                    "parent_node_id": null, "real_node_id": id});
                ((*id).to_string(), entry)
            })
            .collect();
        self.fake.send_message(&json!({"type": "progress_state",
            "data": {"prompt_id": self.prompt_id, "nodes": nodes}}));
    }

    /// Sends the sampler's step `step`, and returns the job's events up to it: the core has then
    /// read everything sent before.
    fn events_until_step(&mut self, step: u32) -> Vec<Value> {
        self.progress_state(&[("1", "finished", 4), ("2", "running", step)]);
        let mut events = Vec::new();
        loop {
            let event = self
                .pipe
                .next_event(DEADLINE)
                .unwrap_or_else(|| panic!("the step {step} never came: {events:?}"));
            let data = event["data"].clone();
            let reached = data["kind"] == "progress" && data["value"] == step;
            events.push(data);
            if reached {
                return events;
            }
        }
    }

    fn job(&mut self) -> Value {
        job(&mut self.pipe, &self.job_id)
    }

    /// Lets the prompt finish; the job has succeeded with its one picture.
    fn finish(&mut self) {
        self.fake.release(&self.prompt_id);
        let waited = self.pipe.tool_ok(
            "job.wait",
            json!({"job_id": self.job_id, "timeout_s": 30}),
            None,
        );
        assert_eq!(waited["job"]["status"], "succeeded", "{waited}");
        let artifacts = &waited["job"]["result"]["artifacts"];
        assert_eq!(artifacts.as_array().map(Vec::len), Some(1), "{waited}");
    }

    /// What the core knows of ComfyUI's asset catalogue.
    fn asset_catalogue(&mut self) -> Value {
        let engines = self.pipe.tool_ok("engines.status", json!({}), None);
        engines["engines"][0]["asset_catalogue"].clone()
    }

    /// The detail of the finished prompt says to the client that it is done.
    fn assert_done(&self) {
        let client = ComfyClient::new(&self.fake.url()).unwrap();
        let state = tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(client.state(&self.prompt_id))
            .unwrap();
        assert!(matches!(state, RemoteState::Done(_)), "{state:?}");
    }
}

fn job(pipe: &mut RawPipe, id: &str) -> Value {
    pipe.tool_ok("jobs.list", json!({"ids": [id]}), None)["jobs"][0].clone()
}

/// New keys (in a job's detail, more feature flags) and messages nobody asked for change nothing:
/// neither the job nor what the core knows of ComfyUI.
#[test] // spec: CORE-130, CORE-117
fn what_a_newer_comfyui_adds_is_ignored() {
    let fake = FakeComfy::start();
    let flags = json!({"supports_preview_metadata": true, "assets": true,
                       "a_flag_nobody_announced": {"on": true}});
    fake.set_features(200, flags.clone());
    let meta = json!({"3": {"node_id": "3", "display_node": "3"}});
    fake.add_to_job_details("a_key_nobody_announced", meta.clone());
    let mut held = Held::new(fake);
    let before = held.job();
    held.fake
        .send_message(&json!({"type": "feature_flags", "data": flags}));
    held.fake.send_message(&json!({"type": "execution_meta",
        "data": {"prompt_id": held.prompt_id, "node": "3", "meta": meta}}));
    let events = held.events_until_step(2);
    assert_eq!(events.len(), 1, "only the step itself: {events:?}");
    let after = held.job();
    for key in ["status", "substatus", "phase", "error"] {
        assert_eq!(after[key], before[key], "{key}: {after}");
    }
    assert_eq!(held.asset_catalogue(), "on");
    held.finish();
    held.assert_done();
}

/// What 0.42.1 doesn't say yet isn't missed: a job's detail has no `execution_meta` (0.44.0), and
/// there are only six feature flags.
#[test] // spec: CORE-130, CORE-117
fn what_an_older_comfyui_lacks_is_not_missed() {
    let fake = FakeComfy::start();
    let flags = json!({"supports_preview_metadata": true, "supports_model_type_tags": true,
        "max_upload_size": 104_857_600, "node_replacements": true, "assets": false,
        "extension": {"manager": {"supports_v4": true, "supports_csrf_post": true}}});
    fake.set_features(200, flags);
    fake.add_to_job_details("execution_meta", Value::Null);
    let mut held = Held::new(fake);
    assert_eq!(held.asset_catalogue(), "off");
    held.finish();
    held.assert_done();
}

/// Since 0.48.0 a node that has started goes back to pending while it waits for inputs it asked
/// for late: it drops out of `progress_state`, another node runs, and then it runs again. The
/// job stays running throughout, also if ComfyUI should name the pending node.
#[test] // spec: CORE-117, CORE-130
fn a_node_that_goes_back_to_pending_never_takes_the_job_back_to_waiting() {
    let mut held = Held::new(FakeComfy::start());
    held.progress_state(&[("2", "running", 1)]);
    held.progress_state(&[]);
    held.progress_state(&[("2", "pending", 0)]);
    held.progress_state(&[("1", "running", 0), ("2", "pending", 0)]);
    let events = held.events_until_step(3);
    let left: Vec<&Value> = events
        .iter()
        .filter(|e| e["kind"] == "status" && e["job"]["substatus"] != "executing")
        .collect();
    assert!(left.is_empty(), "the job left executing: {left:?}");
    let job = held.job();
    assert_eq!(
        (&job["status"], &job["substatus"]),
        (&json!("running"), &json!("executing")),
        "{job}"
    );
    held.finish();
}
