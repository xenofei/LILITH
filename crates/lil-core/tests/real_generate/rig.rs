//! The core that the steps run on, and what a job left.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use image::RgbaImage;
use lil_core::engines::comfyui::ComfyClient;
use lil_schema::workspace_yaml::new_project_yaml;
use lil_testkit::comfy_shapes::uuid_v4;
use lil_testkit::files::write_file;
use lil_testkit::{CoreFixture, RawPipe, TestEnv};
use serde_json::{Value, json};

use super::pixels::picture;
use super::{PROMPT, SIZE, real};

/// How long all steps together may take before the test fails and says where it is. nextest stops a
/// test of this package after five minutes, without a word about the step.
const DEADLINE: Duration = Duration::from_secs(285);
const POLL: Duration = Duration::from_millis(20);

/// A core of the test's own, attached to the real ComfyUI.
pub struct Rig {
    pub pipe: RawPipe,
    started: Instant,
    ws: PathBuf,
    _core: CoreFixture,
    /// Last: fields drop in order, and the folder can't go while the core has files in it.
    _env: TestEnv,
}

/// What a job made.
pub struct Made {
    /// What the call answered.
    pub called: Value,
    pub job: Value,
    /// The asset's manifest after the job.
    pub manifest: Value,
    /// The run of the job in it.
    pub run: Value,
    pub files: Vec<PathBuf>,
}

impl Made {
    pub fn file(&self) -> &Path {
        &self.files[0]
    }

    pub fn picture(&self) -> RgbaImage {
        picture(self.file())
    }
}

impl Rig {
    pub fn start() -> Rig {
        let root = std::env::var("LIL_REAL_COMFYUI_ROOT").unwrap_or_else(|_| {
            panic!(
                "LIL_REAL_COMFYUI_ROOT is not set, and without ComfyUI's folder LILITH can't look \
                 for the model files: set [engines.comfyui] root in suite.toml and run the real \
                 tests with `lil test --real`"
            )
        });
        let env = TestEnv::new();
        env.suite_toml_set(&format!(
            "[engines.comfyui]\nport = {}\nroot = {}\nautostart = false\n",
            real::port(),
            toml::Value::String(root)
        ));
        let ws = env.make_workspace("real-pictures");
        write_file(
            &ws.join("projects/gallery/project.yaml"),
            new_project_yaml("gallery", "Gallery", "gallery", "2026-12-24").as_bytes(),
        );
        env.register_workspace(&ws, true);
        let core = CoreFixture::start(&env);
        let mut pipe = RawPipe::connect(&env);
        let hello = pipe.hello(json!({"workspace": env.workspace_id(&ws)}));
        assert_eq!(hello["result"]["status"], "ok", "{hello}");
        Rig {
            pipe,
            started: Instant::now(),
            ws,
            _core: core,
            _env: env,
        }
    }

    /// Asks for `count` pictures of [`PROMPT`] with the seeds from `seed` on.
    pub fn generate(&mut self, seed: u64, count: u32) -> Value {
        let args = json!({"prompt": PROMPT, "width": SIZE.0, "height": SIZE.1,
                          "seed_mode": "fixed", "seed": seed, "batch_count": count});
        self.pipe.tool_ok("image.generate", args, Some(&uuid_v4()))
    }

    /// Waits for the end of the job that `called` names, which has to be done with at least one
    /// picture; what it made.
    pub fn made(&mut self, called: Value) -> Made {
        let job = loop {
            let ask = json!({"job_id": called["job_id"], "timeout_s": 10});
            let waited = self.pipe.tool_ok("job.wait", ask, None);
            if waited["done"] == true {
                break waited["job"].clone();
            }
            self.in_time(&waited["job"]);
        };
        assert_eq!(job["status"], "succeeded", "{job}");
        let result = &job["result"]["structured"];
        let manifest = self.manifest(&called);
        let runs = manifest["candidate_runs"].as_array().unwrap();
        let run = runs.iter().find(|r| r["run_id"] == result["run_id"]);
        let run = run.unwrap_or_else(|| panic!("the job's run isn't in the manifest: {result}"));
        let files = result["files"].as_array().unwrap();
        let recorded = run["files"].as_array().unwrap();
        assert_eq!(recorded.len(), files.len(), "{run}");
        Made {
            files: files
                .iter()
                .map(|f| self.ws.join(f.as_str().unwrap()))
                .collect(),
            run: run.clone(),
            called,
            job,
            manifest,
        }
    }

    /// The manifest of the asset that `called` names.
    pub fn manifest(&self, called: &Value) -> Value {
        let id = called["asset_id"].as_str().unwrap();
        let file = format!("projects/gallery/assets/{id}/{id}.manifest.json");
        let bytes = std::fs::read(self.ws.join(&file)).unwrap_or_else(|e| panic!("{file}: {e}"));
        serde_json::from_slice(&bytes).unwrap()
    }

    /// Waits until ComfyUI has saved a picture of the job: it runs another node after a save node.
    /// Returns too when the job is over.
    pub fn until_one_is_saved(&mut self, called: &Value) {
        loop {
            let ask = json!({"ids": [called["job_id"]]});
            let job = self.pipe.tool_ok("jobs.list", ask, None)["jobs"][0].clone();
            let phases = phases(&job);
            let saving = phases.iter().position(|phase| *phase == "saving");
            if saving.is_some_and(|at| at + 1 < phases.len()) || job.get("finished").is_some() {
                return;
            }
            self.in_time(&job);
            std::thread::sleep(POLL);
        }
    }

    /// How many pictures ComfyUI's history has for the ended prompt of the job that `called` names.
    /// The prompt is the one whose files have the job's prefix.
    pub fn saved_by_comfyui(&self, called: &Value) -> usize {
        let id = called["job_id"].as_str().unwrap();
        let prefix = format!("lil_{}_", id.strip_prefix("j_").unwrap());
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let client = ComfyClient::new(&real::url()).unwrap();
            for prompt in client.jobs(20).await.unwrap() {
                let Some(history) = client.history(&prompt.id).await.unwrap() else {
                    continue;
                };
                if history["prompt"].to_string().contains(&prefix) {
                    let outputs = history["outputs"].as_object().unwrap().values();
                    let images = outputs.filter_map(|o| o["images"].as_array());
                    return images.map(Vec::len).sum();
                }
            }
            panic!("ComfyUI has no ended prompt of the job {id}")
        })
    }

    /// Fails once [`DEADLINE`] is over, with where `job` is.
    fn in_time(&self, job: &Value) {
        assert!(
            self.started.elapsed() < DEADLINE,
            "the time is over; the job: {job}"
        );
    }
}

/// The phases `job` was in, in order.
pub fn phases(job: &Value) -> Vec<&str> {
    let phases = job["subtasks"].as_array().into_iter().flatten();
    phases.filter_map(|phase| phase["name"].as_str()).collect()
}
