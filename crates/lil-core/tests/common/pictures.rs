//! What the test programs of `image.generate` and `image.finish` share: a core with a workspace, a
//! ComfyUI that has the files of a small model profile, and how a test reads what a job left.
//!
//! The core is the real one, on a thread of the test's process, with the fake ComfyUI (QA-038).
//! Durations are failure deadlines and poll pauses only (QA-031).
#![allow(dead_code, reason = "each test program uses some of these")]

use std::io::{Read as _, Write as _};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use lil_core::CoreThread;
use lil_core::identity::TrustedDirs;
use lil_core::store::FailPoints;
use lil_schema::workspace_yaml::new_project_yaml;
use lil_testkit::fake_comfy::node_classes::{ModelFiles, for_pictures};
use lil_testkit::files::{sha256_bytes, write_file};
use lil_testkit::{FakeClock, FakeComfy, RawPipe, SeqIds, TestEnv, ensure_built};
use serde_json::{Value, json};

pub const DEADLINE: Duration = Duration::from_secs(60);
pub const POLL: Duration = Duration::from_millis(10);

/// The id of the tests' own profile, which stands beside the shipped ones.
pub const PROFILE: &str = "small";
/// Its model files, a few bytes each: (role, folder, name, content).
pub const FILES: [(&str, &str, &str, &[u8]); 3] = [
    (
        "model",
        "diffusion_models",
        "draw.safetensors",
        b"the model",
    ),
    (
        "text_encoder",
        "text_encoders",
        "words.safetensors",
        b"the text encoder",
    ),
    ("vae", "vae", "pixels.safetensors", b"the vae"),
];

/// The files of its finish.
pub const FINISH_FILES: [(&str, &str, &str, &[u8]); 2] = [
    (
        "finish_model",
        "diffusion_models",
        "fine.safetensors",
        b"the finish model",
    ),
    (
        "upscaler",
        "upscale_models",
        "larger.safetensors",
        b"the upscaler",
    ),
];

/// The profile's data. Its settings use the negative prompt.
pub fn profile() -> Value {
    let file = |(role, folder, name, content): (&str, &str, &str, &[u8])| {
        json!({"role": role, "folder": folder, "name": name, "size": content.len(),
               "sha256": sha256_bytes(content)})
    };
    json!({
        "adapter": "anima",
        "dialect": "anima",
        "files": FILES.map(file),
        "draft": {"steps": 8, "cfg": 4.0, "sampler": "euler", "scheduler": "simple"},
        "finish": {
            "files": FINISH_FILES.map(file),
            "pass": {"steps": 12, "cfg": 4.5, "sampler": "euler", "scheduler": "simple"},
            "scale": 1.5,
            "denoise": 0.35,
        },
        "size": {"multiple": 16, "min_side": 512, "max_side": 1536, "presets": [[1024, 1024]]},
        "loras": true,
        "licence": {"name": "A licence", "note": "Any use.", "flags": [], "read": "2026-12-24"},
    })
}

/// Saves `data` as the model profile `id` of `ws`'s library.
pub fn save_profile(ws: &Path, id: &str, data: &Value) {
    let resource = json!({"schema_version": 1, "kind": "model_profile", "id": id, "name": id,
        "created": "2026-12-24T10:00:00Z", "updated": "2026-12-24T10:00:00Z", "data": data});
    let file = ws.join(format!("library/resources/model_profile/{id}.json"));
    write_file(&file, resource.to_string().as_bytes());
}

/// A ComfyUI that has the profile's files and lists them.
pub fn comfy() -> FakeComfy {
    let fake = FakeComfy::start();
    for (_, folder, name, content) in FILES.into_iter().chain(FINISH_FILES) {
        write_file(&fake.root().join("models").join(folder).join(name), content);
    }
    fake.set_argv(&[&fake.root().join("main.py").display().to_string()]);
    fake.set_object_info(object_info(&[]));
    fake
}

/// The loaders' lists with the profile's files in them, and `add_ons`.
pub fn object_info(add_ons: &[&str]) -> Value {
    let [model, words, pixels] = FILES.map(|(_, _, name, _)| name);
    let [finish_model, upscaler] = FINISH_FILES.map(|(_, _, name, _)| name);
    for_pictures(&ModelFiles {
        diffusion_models: &[model, finish_model],
        text_encoders: &[words],
        vae: &[pixels],
        loras: add_ons,
        upscale_models: &[upscaler],
        ..ModelFiles::default()
    })
}

/// A key no other call of this process has.
pub fn key() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!(
        "pictures-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// The arguments of the usual request: `count` pictures with the seeds from 7 on.
pub fn request(count: u32) -> Value {
    json!({"prompt": "a red cube on a table", "width": 512, "height": 768,
           "seed_mode": "fixed", "seed": 7, "batch_count": count, "profile": PROFILE})
}

/// `base` with the keys of `changes` set.
pub fn with(mut base: Value, changes: Value) -> Value {
    for (key, value) in changes.as_object().expect("an object") {
        base[key] = value.clone();
    }
    base
}

/// `base` without `keys`.
pub fn without(mut base: Value, keys: &[&str]) -> Value {
    let map = base.as_object_mut().expect("an object");
    for key in keys {
        map.shift_remove(*key);
    }
    base
}

/// The folders of a test, before a core runs on them: a workspace with the project `demo` and
/// the profile [`PROFILE`], and a ComfyUI to draw with.
pub struct Setup {
    pub ws: PathBuf,
    pub fake: FakeComfy,
    /// Last: fields drop in order, and the folder can't go while a file in it is open.
    pub env: TestEnv,
}

impl Setup {
    pub fn new() -> Setup {
        Setup::with_comfy(comfy())
    }

    pub fn with_comfy(fake: FakeComfy) -> Setup {
        let env = TestEnv::new();
        env.suite_toml_set(&format!(
            "[engines.comfyui]\nport = {}\nroot = '{}'\nautostart = false\n",
            fake.port(),
            fake.root().display()
        ));
        let ws = env.make_workspace("pictures");
        write_file(
            &ws.join("projects/demo/project.yaml"),
            new_project_yaml("demo", "Demo", "image", "2026-12-24").as_bytes(),
        );
        write_file(
            &ws.join("projects/gallery/project.yaml"),
            new_project_yaml("gallery", "Gallery", "gallery", "2026-12-24").as_bytes(),
        );
        save_profile(&ws, PROFILE, &profile());
        env.register_workspace(&ws, true);
        Setup { ws, fake, env }
    }

    /// The core on these folders, in this process.
    pub fn core(self) -> Rig {
        let failpoints = FailPoints::none();
        let base = lil_core::CoreConfig::for_env(self.env.env.clone()).expect("a test channel");
        let core = lil_core::start_in_thread(lil_core::CoreConfig {
            clock: FakeClock::new(),
            ids: Arc::new(SeqIds::new()),
            test_parent_pid: None,
            failpoints: failpoints.clone(),
            // `lil-test-app.exe` is the owner's app here.
            trusted: TrustedDirs {
                app_dirs: vec![ensure_built().dir.clone()],
                test_app: true,
                ..base.trusted.clone()
            },
            ..base
        });
        let pipe = session(&self.env, &self.ws);
        Rig {
            pipe,
            core,
            failpoints,
            at: self,
        }
    }
}

/// A `cli` session in `ws`.
pub fn session(env: &TestEnv, ws: &Path) -> RawPipe {
    let mut pipe = RawPipe::connect(env);
    let hello = pipe.hello(json!({"workspace": env.workspace_id(ws)}));
    assert_eq!(hello["result"]["status"], "ok", "{hello}");
    pipe
}

/// A running core over a [`Setup`]. It is read as the setup itself.
pub struct Rig {
    pub pipe: RawPipe,
    pub core: CoreThread,
    pub failpoints: Arc<FailPoints>,
    pub at: Setup,
}

impl std::ops::Deref for Rig {
    type Target = Setup;

    fn deref(&self) -> &Setup {
        &self.at
    }
}

impl Rig {
    pub fn new() -> Rig {
        Setup::new().core()
    }

    /// Calls `image.generate`; its result.
    pub fn generate(&mut self, args: Value) -> Value {
        self.pipe.tool_ok("image.generate", args, Some(&key()))
    }

    /// Calls `image.generate`, which refuses; its error.
    pub fn refused(&mut self, args: Value) -> Value {
        let answer = self.pipe.tool("image.generate", args, Some(&key()));
        assert_eq!(answer["status"], "error", "{answer}");
        answer["error"].clone()
    }

    /// Calls `image.finish` with the candidate ref `picture`; its result.
    pub fn finish(&mut self, picture: &str) -> Value {
        let args = json!({"ref": picture});
        self.pipe.tool_ok("image.finish", args, Some(&key()))
    }

    /// Waits until the job that `called` named is final; the job.
    pub fn done(&mut self, called: &Value) -> Value {
        wait_done(&mut self.pipe, called)
    }

    /// Submits `args` and waits for the end of its job.
    pub fn ran(&mut self, args: Value) -> (Value, Value) {
        let called = self.generate(args);
        let job = self.done(&called);
        (called, job)
    }

    /// The job as it stands.
    pub fn job(&mut self, called: &Value) -> Value {
        let ids = json!({"ids": [called["job_id"]]});
        self.pipe.tool_ok("jobs.list", ids, None)["jobs"][0].clone()
    }

    /// Waits until the job's substatus is `substatus`.
    pub fn until(&mut self, called: &Value, substatus: &str) {
        let until = Instant::now() + DEADLINE;
        loop {
            let job = self.job(called);
            if job["substatus"] == substatus {
                return;
            }
            assert!(Instant::now() < until, "never {substatus}: {job}");
            std::thread::sleep(POLL);
        }
    }

    pub fn cancel(&mut self, called: &Value) -> Value {
        let id = &called["job_id"];
        self.pipe
            .tool_ok("job.cancel", json!({"job_id": id}), Some(&key()))
    }
}

impl Setup {
    /// The asset's folder.
    pub fn asset_dir(&self, called: &Value) -> PathBuf {
        let text = |key: &str| called[key].as_str().expect("the tool's result");
        self.ws
            .join("projects")
            .join(text("project"))
            .join("assets")
            .join(text("asset_id"))
    }

    /// The asset's manifest, when there is one.
    pub fn manifest(&self, called: &Value) -> Option<Value> {
        let id = called["asset_id"].as_str().expect("an asset id");
        let file = self.asset_dir(called).join(format!("{id}.manifest.json"));
        let bytes = std::fs::read(file).ok()?;
        Some(serde_json::from_slice(&bytes).expect("a manifest is JSON"))
    }

    /// The asset's candidate runs, oldest first.
    pub fn runs(&self, called: &Value) -> Vec<Value> {
        self.manifest(called)
            .and_then(|m| m["candidate_runs"].as_array().cloned())
            .unwrap_or_default()
    }

    /// The graphs ComfyUI was sent, oldest first.
    pub fn graphs(&self) -> Vec<Value> {
        self.fake
            .requests()
            .into_iter()
            .filter(|r| r.method == "POST" && r.path.trim_end_matches('/').ends_with("/prompt"))
            .filter_map(|r| r.body.map(|b| b["prompt"].clone()))
            .collect()
    }

    /// The start of the names under which ComfyUI saves the job's pictures.
    pub fn prefix(&self, called: &Value) -> String {
        let id = called["job_id"].as_str().expect("a job id");
        let id = id.strip_prefix("j_").expect("a job id");
        format!("lil_{}_", &id[..id.len().min(16)])
    }

    /// The last graph that the job sent.
    pub fn graph_of(&self, called: &Value) -> Value {
        let prefix = self.prefix(called);
        let mut graphs = self.graphs().into_iter().rev();
        let sent = graphs.find(|graph| graph.to_string().contains(&prefix));
        sent.expect("the job sent a graph")
    }

    /// The job's files in ComfyUI's output folder.
    pub fn left_of(&self, called: &Value) -> Vec<String> {
        let prefix = self.prefix(called);
        let mut left = self.output();
        left.retain(|name| name.starts_with(&prefix));
        left
    }

    /// Cancels the prompt sent last, as somebody does in ComfyUI's own window.
    pub fn cancel_in_comfyui(&self) {
        let prompt = self.prompts().pop().expect("a prompt was sent");
        let mut to = TcpStream::connect(("127.0.0.1", self.fake.port())).expect("ComfyUI is there");
        let request = format!(
            "POST /api/jobs/{prompt}/cancel HTTP/1.1\r\nhost: 127.0.0.1\r\nconnection: close\r\n\
             content-length: 0\r\n\r\n"
        );
        to.write_all(request.as_bytes()).expect("it listens");
        let mut answer = String::new();
        to.read_to_string(&mut answer).expect("it answers");
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    }

    /// The prompt ids ComfyUI was sent, oldest first.
    pub fn prompts(&self) -> Vec<String> {
        self.fake
            .requests()
            .into_iter()
            .filter(|r| r.method == "POST" && r.path.trim_end_matches('/').ends_with("/prompt"))
            .filter_map(|r| {
                r.body
                    .and_then(|b| b["prompt_id"].as_str().map(String::from))
            })
            .collect()
    }

    /// The picture `graph` draws with `seed`.
    pub fn picture(&self, graph: &Value, seed: u64) -> Vec<u8> {
        self.fake.picture(graph, &save_of(graph, seed))
    }

    /// The files of `run`, read: each as its seed and its bytes. Checks what every run of
    /// `image.generate` promises: names and takes from 1 on, all main files and candidates, each
    /// the picture its seed draws in `graph`.
    pub fn pictures(&self, called: &Value, run: &Value, graph: &Value) -> Vec<u64> {
        let id = run["run_id"].as_str().expect("a run id");
        let dir = self.asset_dir(called).join("candidates").join(id);
        let files = run["files"].as_array().expect("files");
        let mut on_disk = names(&dir);
        on_disk.retain(|n| n.ends_with(".png"));
        assert_eq!(on_disk.len(), files.len(), "{on_disk:?} {run}");
        (1..)
            .zip(files)
            .map(|(take, file)| {
                let name = format!("{id}_{take}.png");
                let path = file["path"].as_str().expect("a path");
                assert!(path.ends_with(&name), "{file}");
                assert_eq!(file["take"], take, "{file}");
                assert_eq!(file["primary"], true, "{file}");
                assert_eq!(file["role"], "candidate", "{file}");
                let seed = file["seed"].as_u64().expect("a seed");
                let bytes = std::fs::read(dir.join(&name)).expect("a picture");
                assert!(
                    bytes == self.picture(graph, seed),
                    "take {take} isn't the picture of seed {seed}"
                );
                seed
            })
            .collect()
    }

    /// The names in ComfyUI's output folder.
    pub fn output(&self) -> Vec<String> {
        names(&self.fake.output_dir())
    }

    /// The staging handles with their files, as `<handle>/<file>`.
    pub fn staged(&self) -> Vec<String> {
        let root = self.ws.join(".lilith/staging");
        names(&root)
            .into_iter()
            .flat_map(|handle| {
                let files = names(&root.join(&handle));
                files.into_iter().map(move |f| format!("{handle}/{f}"))
            })
            .collect()
    }

    /// How often ComfyUI was asked something whose path contains `part`: what it is
    /// (`/system_stats`), which a job asks first, or what its nodes list (`/object_info/`).
    pub fn asked(&self, part: &str) -> usize {
        let requests = self.fake.requests();
        requests.iter().filter(|r| r.path.contains(part)).count()
    }

    /// Waits until ComfyUI has saved `n` pictures.
    pub fn until_saved(&self, n: usize) {
        until("ComfyUI saves its pictures", || self.output().len() == n);
    }
}

/// The save node of the branch that draws `seed`.
pub fn save_of(graph: &Value, seed: u64) -> String {
    let nodes = graph.as_object().expect("a graph");
    let branch = |id: &String| id.parse::<u32>().expect("an id") / 100;
    let sampler = nodes
        .iter()
        .find(|(_, n)| {
            ["seed", "noise_seed"]
                .iter()
                .any(|key| n["inputs"][key] == seed)
        })
        .unwrap_or_else(|| panic!("no branch draws {seed}: {graph}"));
    nodes
        .iter()
        .find(|(id, n)| n["class_type"] == "SaveImage" && branch(id) == branch(sampler.0))
        .map(|(id, _)| id.clone())
        .expect("a branch saves")
}

/// The names in `dir`, sorted; none when it isn't there.
pub fn names(dir: &Path) -> Vec<String> {
    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    let mut names: Vec<String> = entries
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Waits until `pred` holds.
pub fn until(what: &str, mut pred: impl FnMut() -> bool) {
    let deadline = Instant::now() + DEADLINE;
    while !pred() {
        assert!(Instant::now() < deadline, "never: {what}");
        std::thread::sleep(POLL);
    }
}

/// Waits until the job that `called` named is final; the job.
pub fn wait_done(pipe: &mut RawPipe, called: &Value) -> Value {
    let deadline = Instant::now() + DEADLINE;
    loop {
        let waited = pipe.tool_ok(
            "job.wait",
            json!({"job_id": called["job_id"], "timeout_s": 5}),
            None,
        );
        if waited["done"] == true {
            return waited["job"].clone();
        }
        assert!(Instant::now() < deadline, "the job never ends: {waited}");
    }
}
