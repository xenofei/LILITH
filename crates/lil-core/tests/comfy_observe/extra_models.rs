//! ComfyUI's extra model folders, as the engine's own jobs meet them: what the inventory can't
//! read is told to Diagnostics (CORE-130, QA-106), and the check of a graph's models knows the
//! folders (CORE-018).

use super::*;
use lil_core::diagnostics::{Finding, State as FindingState};
use lil_core::engines::comfyui::InventoryHandler;
use lil_core::events::Reporter;
use lil_platform::fs::{DriveKind, drive_kind};
use lil_testkit::files::{remove_file, write_file};

/// The real probe, but for a file with a `.held` one beside it: Windows won't say what it is.
#[derive(Debug)]
struct Held;

impl Probe for Held {
    fn identity(&self, path: &Path) -> std::io::Result<FileIdentity> {
        if path.is_file() && path.with_extension("held").exists() {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        SystemProbe.identity(path)
    }

    fn volume_info(&self, path: &Path) -> std::io::Result<VolumeInfo> {
        SystemProbe.volume_info(path)
    }

    fn open_read(&self, path: &Path) -> std::io::Result<std::fs::File> {
        SystemProbe.open_read(path)
    }
}

/// An engine that is ready, its Diagnostics on the core's reporting route, and the fake's root.
struct Watched {
    rig: Rig,
    diagnostics: Arc<Diagnostics>,
    clock: Arc<FakeClock>,
}

impl Watched {
    /// The rig over `env` once its first inventory has ended.
    async fn new(env: &TestEnv) -> Watched {
        let rig = Rig::new(env);
        let clock = FakeClock::new();
        let diagnostics = Diagnostics::new(
            env.env.clone(),
            clock.clone(),
            rig.events.clone(),
            DiagnosticsSources::default(),
            Store::open(&env.env.local_dir().join(STORE_FILE), clock.clone()),
        );
        let route: Arc<dyn Reporter> = diagnostics.clone();
        rig.events.set_reporter(&route);
        let engines = Arc::downgrade(&rig.engines);
        rig.jobs
            .register(Arc::new(InventoryHandler::new(engines, Arc::new(Held))));
        rig.ready().await;
        rig.observed().await;
        Watched {
            rig,
            diagnostics,
            clock,
        }
    }

    /// Another inventory, some time after the last one.
    async fn scan_again(&self) {
        self.clock.advance(Duration::from_secs(60));
        let scan = inventory::inventory_spec(1);
        let scan = self.rig.jobs.submit(&self.rig.caller(), scan).await;
        let done = self.rig.done(&scan.unwrap().job_id).await;
        assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    }

    fn findings(&self) -> Vec<Finding> {
        self.diagnostics.findings(None, None).findings
    }
}

/// Whatever can't be read is one finding, however often it is met, and an inventory that reads
/// everything closes it. Where the thing is stays out of what Diagnostics keeps.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130, QA-106
async fn what_cannot_be_read_is_one_finding_until_a_scan_reads_everything() {
    type Step = fn(&Path);
    const YAML: &str = "extra_model_paths.yaml";
    let cases: [(&str, &str, Step, Step); 4] = [
        (
            "paths_file",
            "A file that lists extra model folders can't be read",
            |root| write_file(&root.join(YAML), b"- a list\n"),
            |root| write_file(&root.join(YAML), b"a:\n  loras: models/loras\n"),
        ),
        // ComfyUI's command line names it, so it has to be there.
        (
            "paths_file",
            "A file that lists extra model folders can't be read",
            |_| (),
            |root| write_file(&root.join("named.yaml"), b"a:\n  loras: models/loras\n"),
        ),
        (
            "folder",
            "A folder of models can't be read",
            |root| {
                write_file(&root.join("a_file"), b"");
                write_file(&root.join(YAML), b"a:\n  loras: a_file\n  vae: a_file\n");
            },
            |root| write_file(&root.join(YAML), b"a:\n  loras: models/loras\n"),
        ),
        (
            "file",
            "A model file can't be read",
            |root| {
                write_file(&root.join(r"models\loras\m.safetensors"), b"m");
                write_file(&root.join(r"models\loras\m.held"), b"");
            },
            |root| remove_file(&root.join(r"models\loras\m.held")),
        ),
    ];
    for (n, (what, words, break_it, mend_it)) in cases.into_iter().enumerate() {
        let env = TestEnv::new();
        let fake = FakeComfy::start();
        attach(&env, &fake, true);
        if n == 1 {
            fake.set_argv(&["main.py", "--extra-model-paths-config", "named.yaml"]);
        }
        break_it(&fake.root());
        let watched = Watched::new(&env).await;
        let found = watched.findings();
        assert_eq!(found.len(), 1, "case {n}: {found:?}");
        assert_eq!(
            (found[0].code.as_str(), found[0].place.as_str()),
            ("model.unreadable", "engine:comfyui"),
        );
        assert_eq!(
            (found[0].occurrences, found[0].state),
            (1, FindingState::New)
        );
        assert!(found[0].needs_you);
        let detail = watched.diagnostics.finding(&found[0].id).unwrap();
        let shown = &detail.occurrences[0];
        assert!(shown.message.starts_with(words), "case {n}: {shown:?}");
        assert_eq!(shown.data.as_ref().unwrap()["what"], what, "case {n}");
        let kept = serde_json::to_string(&detail).unwrap();
        let root = fake.root();
        for hidden in [
            root.file_name().unwrap().to_str().unwrap(),
            "a_file",
            ".safe",
        ] {
            assert!(!kept.contains(hidden), "case {n}: {kept}");
        }
        // The model may be where nobody could look.
        let (done, posted) = run_lora(&watched.rig, &fake, "gone.safetensors").await;
        assert_eq!((done.status, posted), (JobStatus::Succeeded, 1), "case {n}");

        watched.scan_again().await;
        let found = watched.findings();
        assert_eq!(found.len(), 1, "case {n}: {found:?}");
        assert_eq!(
            (found[0].occurrences, found[0].state),
            (2, FindingState::New)
        );

        mend_it(&fake.root());
        watched.scan_again().await;
        let found = watched.findings();
        assert_eq!(found.len(), 1, "case {n}: {found:?}");
        assert_eq!(found[0].state, FindingState::VerifiedFixed, "case {n}");
        let (done, posted) = run_lora(&watched.rig, &fake, "gone.safetensors").await;
        assert_eq!((done.status, posted), (JobStatus::Failed, 1), "case {n}");
    }
}

/// Example files name a folder for every kind; most people have a few of them. One that isn't
/// there holds nothing, so the model check goes on; one whose drive is off may hold the model.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130, QA-106
async fn an_extra_folder_that_is_not_there_is_no_finding_and_holds_nothing() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    write_file(
        &fake.root().join("extra_model_paths.yaml"),
        b"a:\n  base_path: nowhere\n  loras: loras\n  vae: vae\n",
    );
    let watched = Watched::new(&env).await;
    assert_eq!(watched.findings(), []);
    let (done, posted) = run_lora(&watched.rig, &fake, "gone.safetensors").await;
    assert_eq!((done.status, posted), (JobStatus::Failed, 0));

    let off = ('D'..='Z')
        .rev()
        .find(|l| drive_kind(*l) == DriveKind::NoRootDir);
    let yaml = format!(
        "a:\n  loras: {}:/loras\n",
        off.expect("a free drive letter")
    );
    write_file(&fake.root().join("extra_model_paths.yaml"), yaml.as_bytes());
    watched.scan_again().await;
    assert_eq!(watched.findings(), []);
    let (done, posted) = run_lora(&watched.rig, &fake, "gone.safetensors").await;
    assert_eq!((done.status, posted), (JobStatus::Succeeded, 1));
}

/// Runs a graph with the LoRA `name`; how its job ended, and how many graphs ComfyUI has now.
async fn run_lora(rig: &Rig, fake: &FakeComfy, name: &str) -> (JobSummary, usize) {
    let lora = json!({"class_type": "LoraLoader", "inputs": {"lora_name": name}});
    let id = rig.submit(graph_with(json!({ "3": lora }))).await;
    (rig.done(&id).await, posted(fake).len())
}

/// A graph names a model of an extra folder as ComfyUI lists it, by its path below the folder.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-018, CORE-130
async fn the_model_check_knows_the_extra_folders() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake, true);
    let shared = fake.root().join("shared");
    let yaml = fake.root().join("extra_model_paths.yaml");
    write_file(&yaml, b"a:\n  loras: shared\n");
    write_file(&shared.join(r"sub\listed.safetensors"), b"1");
    let rig = Rig::new(&env);
    rig.ready().await;
    rig.observed().await;

    let (done, posted) = run_lora(&rig, &fake, r"sub\listed.safetensors").await;
    assert_eq!((done.status, posted), (JobStatus::Succeeded, 1), "listed");

    write_file(&shared.join(r"sub\later.safetensors"), b"2");
    let (done, posted) = run_lora(&rig, &fake, r"sub\later.safetensors").await;
    assert_eq!((done.status, posted), (JobStatus::Succeeded, 2), "added");

    let (done, posted) = run_lora(&rig, &fake, "gone.safetensors").await;
    assert_eq!((done.status, posted), (JobStatus::Failed, 2), "nowhere");
    let error = done.error.unwrap();
    assert_eq!(error.code, "comfyui.execution_failed");
    assert_eq!(error.detail.unwrap().text, "gone.safetensors");

    // What the inventory read can't be read now, so the model may be there.
    write_file(&yaml, b"- a list\n");
    let (done, posted) = run_lora(&rig, &fake, "gone.safetensors").await;
    assert_eq!((done.status, posted), (JobStatus::Succeeded, 3), "unread");
}
