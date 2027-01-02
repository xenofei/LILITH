//! The model profile a picture is made with, and whether its files are there (Appendix H "Model
//! profiles", PFP-R7, PFP-R11; CORE-110, CORE-130): `image.profiles`, [`choose`], [`state`] and
//! [`check`], through an in-process core's dispatcher, jobs and engines, with the fake ComfyUI
//! (QA-038). Model files are a few bytes in the fake's own folder.
//!
//! The tests are in `image_profiles/`, one file per subject. This file holds the core and the
//! helpers that more than one of them uses.
#![allow(
    clippy::result_large_err,
    reason = "JobFailure holds the wire ErrorBody, as in lil-core itself"
)]

#[path = "image_profiles/engine.rs"]
mod engine;
#[path = "image_profiles/files.rs"]
mod files;
#[path = "image_profiles/profiles.rs"]
mod profiles;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use futures_util::future::BoxFuture;
use lil_core::engines::Engines;
use lil_core::engines::tools::EnginesSlot;
use lil_core::events::EventBus;
use lil_core::image::{Installed, State, check, choose, profile_hash, register_image_tools, state};
use lil_core::jobs::{
    JobCaller, JobCtx, JobDone, JobFailure, JobFuture, JobHandler, JobId, JobSpec, JobStatus,
    JobSummary, Lane, Priority, SubmittedSlot,
};
use lil_core::meter::{UsageCtx, UsageDraft, UsageSink};
use lil_core::resources::Resources;
use lil_core::session::Session;
use lil_core::state::StateRegistry;
use lil_core::store::{FailPoints, Personal};
use lil_core::telemetry::{HwSources, PowerSettings, Telemetry, TickMode};
use lil_core::tools::{Dispatcher, PipelineHooks, TestGates, core_registry, typed_tool};
use lil_core::workspace::{WorkspaceHub, WorkspaceRef};
use lil_platform::fs::{Probe, SystemProbe};
use lil_platform::sockets::OsSockets;
use lil_platform::{Clock, IdSource};
use lil_protocol::{CallerKind, EffectClass, ErrorBody, Outcome, ToolCallParams, codes};
use lil_schema::model_profile::{FileRole, ModelProfile};
use lil_testkit::fake_comfy::node_classes::{ModelFiles, for_pictures};
use lil_testkit::files::{sha256_bytes, write_file};
use lil_testkit::{FakeClock, FakeComfy, SeqIds, TestEnv};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// How long a test waits for a job before it fails (never a pass condition).
const DEADLINE: Duration = Duration::from_secs(30);

// The model files of the tests' profile: (folder, name, content).
const MODEL: (&str, &str, &[u8]) = ("diffusion_models", "draw.safetensors", b"the model");
const ENCODER: (&str, &str, &[u8]) = ("text_encoders", "words.safetensors", b"the text encoder");
const VAE: (&str, &str, &[u8]) = ("vae", "pixels.safetensors", b"the vae");
const ADD_ON: (&str, &str, &[u8]) = ("loras", "style/ink.safetensors", b"an add-on");
// Those of its finish.
const FINISH_MODEL: (&str, &str, &[u8]) =
    ("diffusion_models", "fine.safetensors", b"the finish model");
const UPSCALER: (&str, &str, &[u8]) = ("upscale_models", "larger.safetensors", b"the upscaler");

/// A file as a profile names it.
fn file(role: &str, (folder, name, content): (&str, &str, &[u8])) -> Value {
    json!({"role": role, "folder": folder, "name": name, "size": content.len(),
           "sha256": sha256_bytes(content)})
}

/// A `finish` that names [`FINISH_MODEL`] and [`UPSCALER`].
fn finish() -> Value {
    json!({
        "files": [file("finish_model", FINISH_MODEL), file("upscaler", UPSCALER)],
        "pass": {"steps": 12, "cfg": 4.5, "sampler": "euler", "scheduler": "simple"},
        "scale": 1.5,
        "denoise": 0.35,
    })
}

/// A profile's `data` that names [`MODEL`], [`ENCODER`] and [`VAE`].
fn profile() -> Value {
    json!({
        "adapter": "anima",
        "dialect": "anima",
        "files": [file("model", MODEL), file("text_encoder", ENCODER), file("vae", VAE)],
        "draft": {"steps": 8, "cfg": 1.0, "sampler": "euler", "scheduler": "simple"},
        "size": {"multiple": 16, "min_side": 512, "max_side": 1536, "presets": [[1024, 1024]]},
        "loras": true,
        "licence": {"name": "A licence", "note": "Any use.", "flags": [], "read": "2026-12-24"},
    })
}

/// [`profile`] with [`ADD_ON`] at strength 0.8.
fn profile_with_add_on() -> Value {
    let mut data = profile();
    let (_, name, content) = ADD_ON;
    data["add_ons"] = json!([{"name": name, "size": content.len(),
        "sha256": sha256_bytes(content), "strength": 0.8}]);
    data
}

/// Writes a model file into the ComfyUI in `root`.
fn put(root: &Path, (folder, name, content): (&str, &str, &[u8])) {
    write_file(&root.join("models").join(folder).join(name), content);
}

/// The model file's name with another content of the same size.
fn put_another(root: &Path, (folder, name, content): (&str, &str, &[u8])) {
    put(root, (folder, name, &vec![b'x'; content.len()]));
}

/// What a script in `root` gives as ComfyUI's command line.
fn main_py(root: &Path) -> String {
    root.join("main.py").display().to_string()
}

/// The loaders' lists with the tests' files in them.
fn lists(add_ons: &[&str]) -> Value {
    for_pictures(&ModelFiles {
        diffusion_models: &[MODEL.1, "other.safetensors"],
        text_encoders: &[ENCODER.1],
        vae: &[VAE.1],
        loras: add_ons,
        ..ModelFiles::default()
    })
}

/// A ComfyUI that has the profile's files and lists them.
fn fitting_comfy() -> FakeComfy {
    let fake = FakeComfy::start();
    for file in [MODEL, ENCODER, VAE] {
        put(&fake.root(), file);
    }
    fake.set_argv(&[&main_py(&fake.root())]);
    fake.set_object_info(lists(&[]));
    fake
}

/// Whether anything was sent to be drawn.
fn sent(fake: &FakeComfy) -> bool {
    fake.requests()
        .iter()
        .any(|r| r.method == "POST" && r.path.ends_with("/prompt"))
}

/// No job here costs anything.
struct NoUsage;

impl UsageSink for NoUsage {
    fn record<'a>(&'a self, _: UsageDraft, _: UsageCtx) -> BoxFuture<'a, ()> {
        Box::pin(std::future::ready(()))
    }
}

/// A job that runs [`check`] on the profile in its arguments.
struct Check(Arc<Engines>);

impl JobHandler for Check {
    fn kind(&self) -> &'static str {
        "t.check"
    }

    fn run<'a>(&'a self, job: &'a JobCtx) -> JobFuture<'a, Result<JobDone, JobFailure>> {
        Box::pin(async move {
            let profile = ModelProfile::parse(&job.spec.args["profile"]).expect("a profile");
            let found = check(job, &self.0, &profile.files, &profile.add_ons).await?;
            let files: Vec<Value> = found
                .files
                .iter()
                .map(|(role, name)| json!([role.as_str(), name]))
                .collect();
            Ok(JobDone {
                structured: json!({"files": files, "add_ons": found.add_ons}),
                artifacts: Vec::new(),
                record: None,
                windows: Vec::new(),
                stopped: None,
                folders: Vec::new(),
            })
        })
    }

    fn cancel_in_engine<'a>(&'a self, _job: &'a JobCtx) -> JobFuture<'a, ()> {
        Box::pin(std::future::ready(()))
    }
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ChooseArgs {
    wanted: Option<String>,
    #[expect(dead_code, reason = "the dispatcher resolves the project from it")]
    project: Option<String>,
}

/// What [`choose`] answered.
#[derive(Serialize, JsonSchema)]
struct ChosenRow {
    id: String,
    name: String,
    scope: String,
    hash: String,
}

/// An in-process core over a workspace, its engines set up for one ComfyUI.
struct Fx {
    dispatcher: Dispatcher,
    engines: Arc<Engines>,
    ws_ref: WorkspaceRef,
    ws: PathBuf,
    _states: Arc<StateRegistry>,
    _telemetry: Arc<Telemetry>,
    /// Last: fields drop in order, and the folder can't go while a database is open.
    env: TestEnv,
}

impl Fx {
    /// A core whose ComfyUI is the one in `root`, answering on `port`.
    fn new(port: u16, root: &Path) -> Fx {
        Fx::with(&format!(
            "[engines.comfyui]\nport = {port}\nroot = '{}'\nautostart = false\n",
            root.display()
        ))
    }

    fn with(suite_toml: &str) -> Fx {
        let env = TestEnv::new();
        env.suite_toml_set(suite_toml);
        let ws = env.make_workspace("pictures");
        env.register_workspace(&ws, true);
        let canonical = std::fs::canonicalize(&ws).expect("canonicalize");
        let text = canonical.to_string_lossy().into_owned();
        let ws_ref = WorkspaceRef {
            id: lil_platform::Env::workspace_hash(&canonical),
            path: PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)),
        };
        let states = Arc::new(
            StateRegistry::open(&env.env, Arc::new(|what: &str| panic!("fatal: {what}")))
                .expect("the suite state.db"),
        );
        let clock: Arc<dyn Clock> = FakeClock::new();
        let events = Arc::new(EventBus::new(clock.clone()));
        let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new());
        let probe: Arc<dyn Probe> = Arc::new(SystemProbe);
        let hub = WorkspaceHub::new(
            env.env.clone(),
            states.clone(),
            events.clone(),
            clock.clone(),
            ids.clone(),
            FailPoints::none(),
            probe.clone(),
            lil_core::watch::WatchConfig::default(),
        );
        let mut reg = core_registry(
            true,
            &Arc::new(TestGates::new()),
            &states,
            &hub,
            &env.env,
            &probe,
            Arc::default(),
            &lil_core::tools::AssetServices::unwired(),
        );
        let personal = Arc::new(Personal::new(
            env.env.data_dir().join("resources"),
            clock.clone(),
            ids.clone(),
            probe,
        ));
        let resources = Arc::new(Resources::new(personal, clock.clone()));
        let slot = EnginesSlot::default();
        register_image_tools(&mut reg, &resources, &slot);
        reg.register(typed_tool(
            "test.choose",
            "What `choose` answers.",
            EffectClass::Read,
            "test",
            move |ctx, args: ChooseArgs| {
                let resources = resources.clone();
                Box::pin(async move {
                    let chosen = choose(ctx, &resources, args.wanted.as_deref()).await?;
                    let row = ChosenRow {
                        id: chosen.id,
                        name: chosen.name,
                        scope: serde_json::to_value(chosen.scope).unwrap().to_string(),
                        hash: chosen.hash,
                    };
                    Ok((row, String::new()))
                })
            },
        ));
        let lifecycle =
            lil_core::Lifecycle::new(clock.clone(), lil_core::lifecycle::IDLE_EXIT_AFTER);
        let dispatcher = Dispatcher::new(
            reg,
            PipelineHooks::plan2(),
            states.clone(),
            events.clone(),
            hub,
            ids,
            clock.clone(),
            lifecycle,
        );
        let telemetry = Telemetry::start(
            HwSources::none(),
            env.env.local_dir().join("telemetry.db"),
            clock.clone(),
            PowerSettings::default(),
            events.clone(),
            TickMode::Manual,
        );
        let engines = Engines::new(
            env.env.clone(),
            dispatcher.jobs().clone(),
            telemetry.clone(),
            events,
            clock,
            FailPoints::none(),
            Arc::new(NoUsage),
            Arc::new(OsSockets),
        );
        assert!(slot.set(engines.clone()).is_ok());
        dispatcher.jobs().register(Arc::new(Check(engines.clone())));
        Fx {
            dispatcher,
            engines,
            ws_ref,
            ws,
            _states: states,
            _telemetry: telemetry,
            env,
        }
    }

    async fn call(&self, name: &str, args: Value) -> Result<Value, ErrorBody> {
        let Value::Object(arguments) = args else {
            panic!("arguments must be an object");
        };
        let session = Arc::new(Session {
            id: "s_image".into(),
            caller: CallerKind::Mcp,
            non_interactive: false,
            workspace: Some(self.ws_ref.clone()),
            capabilities: Vec::new(),
            client_pid: 1,
            profile_id: None,
        });
        let params = ToolCallParams {
            name: name.into(),
            arguments,
            idempotency_key: None,
            trace_id: None,
        };
        match self.dispatcher.call(session, params).await {
            Outcome::Ok(output) => Ok(output.structured),
            Outcome::Error { error } => Err(error),
            other => panic!("{name}: {other:?}"),
        }
    }

    async fn state(&self, data: &Value) -> State {
        let profile = ModelProfile::parse(data).expect("a profile");
        state(&self.engines, &profile.files, &profile.add_ons).await
    }

    /// The ended job that ran [`check`] on the profile `data`.
    async fn check(&self, data: &Value) -> JobSummary {
        static CALL: AtomicU64 = AtomicU64::new(1);
        let caller = JobCaller {
            idem_scope: "cli|none".into(),
            caller: CallerKind::Cli,
            workspace: None,
            trace_id: "t_image".into(),
            idem_key: None,
            call_id: format!("c_{:016}", CALL.fetch_add(1, Ordering::Relaxed)),
            reservation: None,
            submitted: Arc::new(SubmittedSlot::new()),
            origin: None,
            retry_of: None,
        };
        let spec = JobSpec {
            kind: "t.check",
            lane: Lane::Cpu,
            priority: Priority::Agent,
            module: "test".into(),
            args: json!({"profile": data}),
            project: None,
            asset_id: None,
            doc_id: None,
            expected_secs: 0,
            expected_output_bytes: 0,
            vram_need_mib: None,
            engine: None,
            group: None,
            external_side_effects: false,
        };
        let jobs = self.dispatcher.jobs();
        let id = jobs.submit(&caller, spec).await.unwrap().job_id;
        let (job, done) = jobs.wait(&caller, &JobId(id), DEADLINE).await.unwrap();
        assert!(done, "the check didn't end: {job:?}");
        job
    }

    /// What [`check`] found.
    async fn found(&self, data: &Value) -> Value {
        let job = self.check(data).await;
        assert_eq!(job.status, JobStatus::Succeeded, "{job:?}");
        job.result.unwrap().structured
    }

    /// The error [`check`] ended with, on its first attempt.
    async fn refused(&self, data: &Value) -> ErrorBody {
        let job = self.check(data).await;
        assert_eq!(job.status, JobStatus::Failed, "{job:?}");
        job.error.unwrap()
    }

    /// Saves a profile below `library` (the workspace's, or the personal folder).
    fn save(library: &Path, id: &str, name: &str, data: &Value) {
        let file = json!({"schema_version": 1, "kind": "model_profile", "id": id, "name": name,
            "created": "2026-12-30T00:00:00Z", "updated": "2026-12-30T00:00:00Z", "data": data});
        let path = library.join("model_profile").join(format!("{id}.json"));
        write_file(&path, file.to_string().as_bytes());
    }

    fn workspace_library(&self) -> PathBuf {
        self.ws.join("library").join("resources")
    }

    fn personal_library(&self) -> PathBuf {
        self.env.env.data_dir().join("resources")
    }
}
