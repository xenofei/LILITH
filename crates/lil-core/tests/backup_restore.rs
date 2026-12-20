//! `backup.restore` (OPS-075, OPS-087, CORE-005; Appendix L "Restore", "Restoring", "Bringing
//! work back"): every refusal before restic restores anything, what each part restores, a
//! sealed file that doesn't match its manifest listed for the owner only, and, with the real
//! restic, a workspace backed up under a running writer and brought back beside its original and
//! in place of it.
//!
//! The core runs in this process and is called over its pipe, by `cli` and the `ui:test` app.
//! The drive is a temporary folder posing as a mounted volume, restic is the stand-in
//! (`lil-test-restic`) except in the test marked `restic`, the secret store is in memory and no
//! test reads this PC's volumes (OPS-090). Wall-clock durations are failure deadlines only
//! (QA-031).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use lil_core::backup::Shared;
use lil_core::backup::drive::Location;
use lil_core::backup::run::{Facts, Setup};
use lil_core::backup::secret::{MemoryStore, Secret, SecretEnv};
use lil_core::identity::TrustedDirs;
use lil_core::{CoreConfig, CoreThread, start_in_thread};
use lil_platform::fs::SyncProvider;
use lil_platform::volume::Volume;
use lil_testkit::files::write_file;
use lil_testkit::{RawPipe, SeqIds, TestApp, TestEnv, ensure_built};
use serde_json::{Value, json};

const GUID: &str = "{aaaaaaaa-0000-0000-0000-000000000001}";
const REPO_ID: &str = "5f1e00aa";
/// The stand-in's one backup.
const SNAP: &str = "3c4f5e6d7a8b9c0d1e2f3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d";
/// A failure deadline only (QA-031).
const DEADLINE: Duration = Duration::from_secs(60);
/// How many arguments the runner puts before a call's own (`--json`, the repository, the cache
/// and the password command).
const GLOBAL_FLAGS: usize = 7;

// ---------------------------------------------------------------------------------------------
// Log capture.
// ---------------------------------------------------------------------------------------------

/// Every log line of this test binary, as text.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<String>>>);

struct Fields(String);

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.push_str(&format!(" {}={value:?}", field.name()));
    }
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Captured {
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let mut fields = Fields(String::new());
        event.record(&mut fields);
        self.0.lock().unwrap().push(fields.0);
    }
}

fn captured() -> &'static Captured {
    static CAPTURED: OnceLock<Captured> = OnceLock::new();
    CAPTURED.get_or_init(|| {
        use tracing_subscriber::layer::SubscriberExt as _;
        let captured = Captured::default();
        tracing::subscriber::set_global_default(
            tracing_subscriber::registry().with(captured.clone()),
        )
        .expect("the only global subscriber of this test binary");
        captured
    })
}

// ---------------------------------------------------------------------------------------------
// The core, the drive and the stand-in.
// ---------------------------------------------------------------------------------------------

/// The core's write gate is one per process: every test here takes its turn.
static ONE: Mutex<()> = Mutex::new(());

/// What the core's facts read, set by a test.
#[derive(Clone)]
struct Knobs {
    drive: PathBuf,
    /// The free space every folder has.
    free: Arc<AtomicU64>,
}

impl Knobs {
    fn facts(&self) -> Facts {
        let (root, free) = (self.drive.clone(), self.free.clone());
        Facts {
            volumes: Arc::new(move || {
                vec![Volume {
                    guid: GUID.into(),
                    root: root.clone(),
                    label: "BLUE".into(),
                    disks: vec![9],
                    fixed: true,
                    free_bytes: 1 << 40,
                }]
            }),
            // A folder named `synced...` stands for one a sync client keeps.
            synced_by: Arc::new(|path: &Path| {
                path.components()
                    .any(|c| c.as_os_str().to_string_lossy().starts_with("synced"))
                    .then_some(SyncProvider::OneDrive)
            }),
            protected: Arc::new(|_: &Path| (Location::Local, vec![1])),
            free_bytes: Arc::new(move |_: &Path| Ok(free.load(Ordering::SeqCst))),
        }
    }
}

struct Fx {
    core: Option<CoreThread>,
    knobs: Knobs,
    shared: Shared,
    setup: Setup,
    script: PathBuf,
    log: PathBuf,
    ws: PathBuf,
    env: TestEnv,
    _turn: std::sync::MutexGuard<'static, ()>,
}

impl Fx {
    /// The fixture workspace `ws-w`, registered and the default, and a core whose restic is the
    /// stand-in.
    fn stand_in() -> Fx {
        let env = TestEnv::new();
        let mut fx = Fx::with(env, |env, knobs| Setup {
            facts: knobs.facts(),
            restic_exe: ensure_built().test_restic.clone(),
            lil_exe: env.root().join("bin").join("lil.exe"),
            restic_env: SecretEnv::none()
                .with(
                    "LIL_TEST_RESTIC_SCRIPT",
                    Secret::new(env.root().join("script.json").display().to_string()),
                )
                .with(
                    "LIL_TEST_RESTIC_LOG",
                    Secret::new(env.root().join("calls.jsonl").display().to_string()),
                ),
            drain_within: Duration::from_secs(30),
            restic_within: DEADLINE,
            while_paused: None,
        });
        fx.script = fx.env.root().join("script.json");
        fx.log = fx.env.root().join("calls.jsonl");
        fx.script(&[]);
        fx.start();
        fx
    }

    fn with(env: TestEnv, setup: impl FnOnce(&TestEnv, &Knobs) -> Setup) -> Fx {
        let turn = ONE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        captured();
        let ws = env.copy_fixture_workspace("w");
        env.register_workspace(&ws, true);
        let drive = env.root().join("drive");
        lil_core::store::fsops::ensure_dir(&drive).unwrap();
        let knobs = Knobs {
            drive,
            free: Arc::new(AtomicU64::new(1 << 40)),
        };
        let base = CoreConfig::for_env(env.env.clone()).expect("core config");
        let shared = Shared {
            secrets: Arc::new(MemoryStore::for_env(&env.env)),
            ..base.backup.clone()
        };
        let setup = setup(&env, &knobs);
        Fx {
            core: None,
            knobs,
            shared,
            setup,
            script: PathBuf::new(),
            log: PathBuf::new(),
            ws,
            env,
            _turn: turn,
        }
    }

    /// Starts a core (another one after [`Fx::stop`]) on the same secret store and facts.
    fn start(&mut self) {
        assert!(self.core.is_none());
        let base = CoreConfig::for_env(self.env.env.clone()).expect("core config");
        self.core = Some(start_in_thread(CoreConfig {
            backup: self.shared.clone(),
            ids: Arc::new(SeqIds::new()),
            test_parent_pid: None,
            trusted: TrustedDirs {
                app_dirs: vec![ensure_built().dir.clone()],
                test_app: true,
                ..base.trusted.clone()
            },
            backup_setup: self.setup.clone(),
            ..base
        }));
    }

    /// Stops the core, so its databases are closed.
    fn stop(&mut self) {
        drop(self.core.take());
    }

    /// The stand-in's script: `front`, then a `restic init` that succeeds.
    fn script(&self, front: &[Value]) {
        let mut rows = front.to_vec();
        rows.push(row(
            &["init"],
            &[
                json!({"message_type": "initialized", "id": REPO_ID, "repository": "x"})
                    .to_string(),
            ],
        ));
        write_file(&self.script, Value::Array(rows).to_string().as_bytes());
    }

    fn app(&self) -> TestApp {
        TestApp::start(
            &self.env,
            Some(&self.ws),
            &["backups", "jobs", "confirmations"],
        )
    }

    /// A `cli` connection in `ws`'s workspace.
    fn cli_in(&self, ws: &Path) -> RawPipe {
        let mut pipe = RawPipe::connect(&self.env);
        let hello = pipe.hello(json!({"workspace": self.env.workspace_id(ws)}));
        assert_eq!(hello["result"]["caller_kind"], "cli", "{hello}");
        pipe
    }

    /// Every stand-in call's own arguments, after the runner's global flags.
    fn calls(&self) -> Vec<Vec<String>> {
        std::fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(|l| {
                serde_json::from_str::<Value>(l).unwrap()["args"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .skip(GLOBAL_FLAGS)
                    .map(|a| a.as_str().unwrap().to_string())
                    .collect()
            })
            .collect()
    }
}

fn row(args: &[&str], stdout: &[String]) -> Value {
    json!({"args_contain": args, "stdout": stdout, "exit": 0})
}

fn next_key() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("rs-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Adds the drive from the app, which approves its confirmation: the destination's id.
fn add_drive(app: &mut TestApp) -> String {
    let key = next_key();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let first = app.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(first["status"], "pending_confirmation", "{first}");
    let id = first["confirmation_id"].as_str().unwrap().to_string();
    let answered = app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
    let added = app.tool("backup.destination_add", args, Some(&key));
    assert_eq!(added["status"], "ok", "{added}");
    added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// `path` as restic names it in a backup (`/C/a/b`).
fn in_backup(path: &Path) -> String {
    let text = path.display().to_string();
    let (drive, rest) = text
        .split_once(":\\")
        .expect("an absolute path with a drive");
    format!("/{drive}/{}", rest.replace('\\', "/"))
}

/// The error `(code, message)` of a tool's outcome.
fn refusal(out: &Value) -> (String, String) {
    assert_eq!(out["status"], "error", "{out}");
    (
        out["error"]["code"].as_str().unwrap().to_string(),
        out["error"]["message"].as_str().unwrap().to_string(),
    )
}

/// Waits for `job` from `pipe`, up to `within_s` seconds (a failure deadline): its summary.
/// Each `job.wait` waits 20 s at most, within the pipe's own deadline for an answer.
fn wait_job(pipe: &mut RawPipe, job: &str, within_s: u64) -> Value {
    let until = std::time::Instant::now() + Duration::from_secs(within_s);
    loop {
        let waited = pipe.tool("job.wait", json!({"job_id": job, "timeout_s": 20}), None);
        assert_eq!(waited["status"], "ok", "{waited}");
        let job = waited["structured"]["job"].clone();
        if ["succeeded", "failed", "cancelled"].contains(&job["status"].as_str().unwrap()) {
            return job;
        }
        assert!(
            std::time::Instant::now() < until,
            "the job never ended: {job}"
        );
    }
}

/// Calls `backup.restore` of `what` from `backup` into `to`.
fn restore(pipe: &mut RawPipe, destination: &str, backup: &str, what: Value, to: &Path) -> Value {
    pipe.tool(
        "backup.restore",
        json!({
            "destination": destination,
            "backup_id": backup,
            "what": what,
            "to": to.display().to_string(),
        }),
        Some(&next_key()),
    )
}

/// Every file under `dir`, by its path relative to `dir`, read whole; `skip` left out.
fn tree(dir: &Path, skip: &[&Path]) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(dir: &Path, base: &Path, skip: &[&Path], out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entries.flatten() {
            let path = e.path();
            if skip.iter().any(|s| path.starts_with(s)) {
                continue;
            }
            if e.file_type().unwrap().is_dir() {
                walk(&path, base, skip, out);
            } else {
                let rel = path.strip_prefix(base).unwrap().to_path_buf();
                let bytes =
                    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                out.insert(rel, bytes);
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(dir, dir, skip, &mut out);
    out
}

/// The files that differ between `before` and `after`.
fn changed(
    before: &BTreeMap<PathBuf, Vec<u8>>,
    after: &BTreeMap<PathBuf, Vec<u8>>,
) -> Vec<PathBuf> {
    let mut names: Vec<PathBuf> = before
        .keys()
        .chain(after.keys())
        .filter(|k| before.get(*k) != after.get(*k))
        .cloned()
        .collect();
    names.sort();
    names.dedup();
    names
}

// ---------------------------------------------------------------------------------------------
// With the stand-in.
// ---------------------------------------------------------------------------------------------

/// The stand-in's answers for the backup [`SNAP`] of `fx`'s workspace, whose stage map is
/// `map`: `snapshots`, the map's `dump` and an `ls` listing the files `nodes`.
fn backup_rows(fx: &Fx, map: &Value, nodes: &[String]) -> Vec<Value> {
    let stage = fx.env.env.local_dir().join("backup-stage");
    let snapshot = json!([{
        "id": SNAP,
        "time": "2026-12-19T10:00:00Z",
        "tags": ["manual", format!("ws-{}", fx.env.workspace_id(&fx.ws))],
        "paths": [
            fx.ws.display().to_string(),
            fx.env.env.data_dir().display().to_string(),
            stage.display().to_string(),
        ],
        "summary": {"total_files_processed": 10, "total_bytes_processed": 4096},
    }]);
    let ls: Vec<String> = std::iter::once(json!({"message_type": "snapshot", "id": SNAP}))
        .chain(
            nodes
                .iter()
                .map(|p| json!({"message_type": "node", "type": "file", "path": p, "size": 100})),
        )
        .map(|v| v.to_string())
        .collect();
    vec![
        row(&["snapshots"], &[snapshot.to_string()]),
        row(
            &["dump", &format!("{}/stage-map.json", in_backup(&stage))],
            &[map.to_string()],
        ),
        row(&["ls"], &ls),
    ]
}

/// A stage map of `fx`'s workspace whose items are `items`.
fn map_of(fx: &Fx, items: Value) -> Value {
    json!({
        "version": 1,
        "made": "2026-12-19T10:00:00Z",
        "roots": {
            "<workspace>": fx.ws.display().to_string(),
            "<data>": fx.env.env.data_dir().display().to_string(),
            "<local>": fx.env.env.local_dir().display().to_string(),
            "<workspace-local>": fx.env.workspace_local_dir(&fx.ws).display().to_string(),
        },
        "items": items,
    })
}

const INSIDE: &str =
    "That folder is inside a workspace or LILITH's own folders. Pick a folder outside them.";

/// A folder that exists and isn't empty, one inside the workspace, one inside the settings
/// folder, a synced one and one on a drive without room are each refused in Appendix L's words,
/// as are a backup that isn't on the drive and a part it doesn't hold; restic restores nothing
/// and no folder is made.
#[test] // spec: OPS-075
fn every_refusal_comes_before_restic_restores_anything() {
    let fx = Fx::stand_in();
    let assets = fx.ws.join("projects").join("sketchbook").join("assets");
    let node = format!(
        "{}/projects/sketchbook/assets/chr_paper_crane/a.png",
        in_backup(&fx.ws)
    );
    fx.script(&backup_rows(&fx, &map_of(&fx, json!([])), &[node]));
    let mut app = fx.app();
    let dst = add_drive(&mut app);
    let mut cli = fx.cli_in(&fx.ws);
    let full = fx.env.root().join("full");
    write_file(&full.join("x.txt"), b"x");
    let whole = json!({"kind": "workspace"});
    let new = fx.env.root().join("restored");
    let cases: Vec<(&str, Value, PathBuf, &str, &str)> = vec![
        (
            &SNAP[..8],
            whole.clone(),
            full.clone(),
            "params.invalid",
            "That folder isn't empty. Pick an empty or new folder.",
        ),
        (
            &SNAP[..8],
            whole.clone(),
            assets.join("restored"),
            "params.invalid",
            INSIDE,
        ),
        (
            &SNAP[..8],
            whole.clone(),
            fx.env.env.data_dir().join("restored"),
            "params.invalid",
            INSIDE,
        ),
        (
            &SNAP[..8],
            whole.clone(),
            fx.env.root().join("synced").join("restored"),
            "backup.synced_folder",
            "That folder is synced by OneDrive. Pick a folder that isn't synced.",
        ),
        (
            "ffff0000",
            whole.clone(),
            new.clone(),
            "params.invalid",
            "That backup isn't on BLUE any more.",
        ),
        (
            &SNAP[..8],
            json!({"kind": "file", "path": "projects/sketchbook/gone.png"}),
            new.clone(),
            "params.invalid",
            "That backup doesn't hold what you picked.",
        ),
    ];
    for (i, (backup, what, to, code, message)) in cases.into_iter().enumerate() {
        let out = restore(&mut cli, &dst, backup, what, &to);
        assert_eq!(
            refusal(&out),
            (code.to_string(), message.to_string()),
            "case {i}"
        );
        assert!(
            !to.exists() || to == full,
            "case {i}: {} was made",
            to.display()
        );
    }
    // No room: less free space than what the restore needs (an asset's files as `ls` lists
    // them; a whole workspace's size as its backup's summary gives it).
    fx.knobs.free.store(99, Ordering::SeqCst);
    let crane = json!({"kind": "asset", "ref": "sketchbook/chr_paper_crane"});
    let out = restore(&mut cli, &dst, &SNAP[..8], crane, &new);
    assert_eq!(
        refusal(&out),
        (
            "store.disk_full".to_string(),
            "That drive has 99 B free and the restore needs about 100 B. Pick another folder."
                .to_string()
        )
    );
    fx.knobs.free.store(1000, Ordering::SeqCst);
    let out = restore(&mut cli, &dst, &SNAP[..8], whole, &new);
    assert_eq!(
        refusal(&out),
        (
            "store.disk_full".to_string(),
            "That drive has 1,000 B free and the restore needs about 4 KiB. Pick another folder."
                .to_string()
        )
    );
    assert!(!new.exists());
    assert!(
        fx.calls().iter().all(|c| c[0] != "restore"),
        "{:?}",
        fx.calls()
    );
    assert_eq!(std::fs::read(full.join("x.txt")).unwrap(), b"x");
}

/// An asset restores its folder and its staged manifest into the side folder; the sealed file
/// whose bytes aren't its manifest's is listed and the job ends `partial`. Its folder and the
/// listed path reach the `cli` caller only: not the job's events, nor any log line.
#[test] // spec: OPS-075, CORE-034
fn a_mismatched_file_is_listed_for_its_owner_and_the_job_ends_partial() {
    let fx = Fx::stand_in();
    let asset_rel = "projects/p/assets/a";
    let manifest = json!({
        "asset_id": "a",
        "project": "p",
        "hashes": {
            "v1/good.png": lil_schema::sha256_hex(b"good"),
            "v1/bad.png": lil_schema::sha256_hex(b"bad"),
        },
    })
    .to_string();
    let map = map_of(
        &fx,
        json!([{
            "staged": format!("workspace/{asset_rel}/a.manifest.json"),
            "restores_to": format!("<workspace>/{asset_rel}/a.manifest.json"),
            "kind": "file",
            "sha256": lil_schema::sha256_hex(manifest.as_bytes()),
        }]),
    );
    let stage = in_backup(&fx.env.env.local_dir().join("backup-stage"));
    let from_ws = format!("{}/{asset_rel}", in_backup(&fx.ws));
    let from_stage = format!("{stage}/workspace/{asset_rel}");
    let mut rows = backup_rows(&fx, &map, &[format!("{from_ws}/v1/good.png")]);
    let mut files = row(&["restore", &format!("{SNAP}:{from_ws}")], &[]);
    files["files"] = json!({"v1/good.png": "good", "v1/bad.png": "changed"});
    let mut staged = row(&["restore", &format!("{SNAP}:{from_stage}")], &[]);
    staged["files"] = json!({ "a.manifest.json": manifest });
    rows.extend([files, staged]);
    fx.script(&rows);
    let mut app = fx.app();
    let dst = add_drive(&mut app);
    let mut cli = fx.cli_in(&fx.ws);
    let to = fx.env.root().join("restored-part");
    let out = restore(
        &mut cli,
        &dst,
        &SNAP[..12],
        json!({"kind": "asset", "ref": "p/a"}),
        &to,
    );
    assert_eq!(out["status"], "ok", "{out}");
    let job_id = out["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    let job = wait_job(&mut cli, &job_id, 60);
    assert_eq!(job["status"], "succeeded", "{job}");
    let result = &job["result"]["structured"];
    assert_eq!(result["outcome"], "partial", "{job}");
    assert_eq!(result["folder"], to.display().to_string());
    assert_eq!(
        result["mismatched"],
        json!([format!("workspace/{asset_rel}/v1/bad.png")])
    );
    assert_eq!(result["verified"], 1);
    assert_eq!(result["files"], 3);
    assert_eq!(result["overlay"], false);
    let side_asset = to
        .join("workspace")
        .join("projects")
        .join("p")
        .join("assets")
        .join("a");
    assert_eq!(
        std::fs::read_to_string(side_asset.join("a.manifest.json")).unwrap(),
        manifest
    );
    assert!(
        !to.join("restore.json").exists(),
        "only a whole workspace has one"
    );

    // What restic was asked: the asset's folder, then its staged manifest, into one folder.
    let restores: Vec<Vec<String>> = fx
        .calls()
        .into_iter()
        .filter(|c| c[0] == "restore")
        .collect();
    let target = side_asset.display().to_string();
    let call = |from: &str| {
        vec![
            "restore".to_string(),
            format!("{SNAP}:{from}"),
            "--target".into(),
            target.clone(),
            "--overwrite".into(),
            "never".into(),
        ]
    };
    assert_eq!(restores, [call(&from_ws), call(&from_stage)]);

    // An agent that reads the job sees neither the folder nor the list; nor do the job's
    // events or any log line.
    let folder_json = serde_json::to_string(&to.display().to_string()).unwrap();
    let folder_json = folder_json.trim_matches('"').to_string();
    let mut events = Vec::new();
    while let Some(e) = app.next_event(Duration::from_millis(500)) {
        events.push(e.to_string());
    }
    assert!(
        events.iter().any(|e| e.contains(&job_id)),
        "the job's events reached the app: {events:?}"
    );
    for text in events.iter().chain(captured().0.lock().unwrap().iter()) {
        assert!(
            !text.contains("restored-part") && !text.contains(&folder_json),
            "{text}"
        );
        assert!(!text.contains("bad.png"), "{text}");
    }
}

// ---------------------------------------------------------------------------------------------
// With the real restic.
// ---------------------------------------------------------------------------------------------

/// A copy of the test build's `lil.exe` in this test binary's folder: `lil` trusts a core only
/// when the core's executable is in its own folder (ARCH-027), and the in-process core's
/// executable is this test binary.
#[allow(clippy::disallowed_methods)] // a copy of a test binary, beside the test binary
fn lil_beside_this_core() -> PathBuf {
    let here = std::env::current_exe().unwrap();
    let copy = here.parent().unwrap().join("lil-for-backup-restore.exe");
    std::fs::copy(&ensure_built().lil, &copy).unwrap();
    copy
}

/// The ids of the checks a `workspace.doctor` report finds a problem with, and their details.
fn problems(report: &Value) -> Vec<(String, String)> {
    report["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["state"] == "problem")
        .map(|c| (c["id"].to_string(), c["detail"].to_string()))
        .collect()
}

/// `PRAGMA quick_check` of the database at `path`.
fn quick_check(path: &Path) -> String {
    let db =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    db.query_row("PRAGMA quick_check", [], |r| r.get(0))
        .unwrap()
}

/// The real restic (`lil dev fetch-tools`), in temporary folders, through the core: a backup
/// made while a writer keeps creating projects, restored whole twice.
///
/// Beside its original, the restored workspace registers as a copy with an id of its own
/// (OPS-087, CORE-005), its new local data folder is filled from the staged local data before
/// it opens (the staged `state.db`), it opens, and its sealed files and databases check clean.
/// In place of its original, lost, on the original's volume, it keeps the original's id and the
/// original's local data folder stays as it was, byte for byte. In both, the staged local data
/// stays in the side folder, and nothing outside the side folder and the new local data folder
/// changes: not the original workspace, its local data or the settings.
#[test] // spec: OPS-075, OPS-087, CORE-005
#[ignore = "restic"]
fn the_real_restic_brings_a_workspace_back_beside_and_in_place_of_its_original() {
    let exe = lil_platform::env::dev_tool_path("restic").unwrap();
    assert!(
        exe.is_file(),
        "{} is missing: run lil dev fetch-tools",
        exe.display()
    );
    let lil = lil_beside_this_core();
    let mut fx = Fx::with(TestEnv::new(), |env, knobs| {
        let mut restic_env = SecretEnv::none();
        for (name, value) in env.child_env() {
            restic_env = restic_env.with(
                name.to_string_lossy(),
                Secret::new(value.to_string_lossy().into_owned()),
            );
        }
        Setup {
            facts: knobs.facts(),
            restic_exe: exe.clone(),
            lil_exe: lil.clone(),
            restic_env,
            drain_within: Duration::from_secs(30),
            restic_within: Duration::from_secs(600),
            while_paused: None,
        }
    });
    fx.start();
    let original_id = fx.env.workspace_id(&fx.ws);
    let original_local = fx.env.workspace_local_dir(&fx.ws);

    // A backup, while a writer keeps creating projects in the workspace.
    let mut app = fx.app();
    let dst = add_drive(&mut app);
    let stop = Arc::new(AtomicBool::new(false));
    let writer = {
        let (stop, mut pipe) = (stop.clone(), fx.cli_in(&fx.ws));
        std::thread::spawn(move || {
            let mut made = 0;
            while !stop.load(Ordering::SeqCst) {
                let out = pipe.tool(
                    "project.create",
                    json!({"project": format!("busy-{made}"), "name": format!("Busy {made}")}),
                    Some(&next_key()),
                );
                assert_eq!(out["status"], "ok", "{out}");
                made += 1;
            }
            made
        })
    };
    let mut cli = fx.cli_in(&fx.ws);
    let run = cli.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(run["status"], "ok", "{run}");
    let job = wait_job(
        &mut cli,
        run["structured"]["job"]["job_id"].as_str().unwrap(),
        600,
    );
    stop.store(true, Ordering::SeqCst);
    let made = writer.join().unwrap();
    assert_eq!(job["status"], "succeeded", "{job}");
    assert!(made > 0, "the writer wrote during the backup");
    let listed = cli.tool_ok("backup.list", json!({"destination": dst}), None);
    let backup_id = listed["backups"][0]["id"].as_str().unwrap().to_string();
    // What the doctor finds in the original (the fixture's own gaps: no Git setup, a sealed
    // file never made read-only), for the restored copy's to be compared with.
    let original_problems =
        problems(&cli.tool_ok("workspace.doctor", json!({"fix": false}), Some(&next_key())));

    // Two restores of the whole workspace; nothing outside their folders changes meanwhile
    // (the open workspace's databases aside: the core keeps the jobs there, and holds them
    // locked, as it does the workspace's core.lock; they are compared byte for byte below, with
    // the core stopped).
    let open_dbs: Vec<PathBuf> = std::fs::read_dir(&original_local)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().contains(".db"))
        .collect();
    let core_lock = fx.ws.join(".lilith").join("core.lock");
    let watched = |fx: &Fx| {
        let skip: Vec<&Path> = open_dbs.iter().map(PathBuf::as_path).collect();
        (
            tree(&fx.ws, &[&core_lock]),
            tree(&original_local, &skip),
            tree(&fx.env.env.data_dir(), &[]),
        )
    };
    let before = watched(&fx);
    let beside = fx.env.root().join("restored-beside");
    let in_place = fx.env.root().join("restored-in-place");
    for to in [&beside, &in_place] {
        let out = restore(&mut cli, &dst, &backup_id, json!({"kind": "workspace"}), to);
        assert_eq!(out["status"], "ok", "{out}");
        let job = wait_job(
            &mut cli,
            out["structured"]["job"]["job_id"].as_str().unwrap(),
            600,
        );
        assert_eq!(job["status"], "succeeded", "{job}");
        let result = &job["result"]["structured"];
        assert_eq!(result["outcome"], "ok", "{job}");
        assert_eq!(result["mismatched"], json!([]), "{job}");
        assert_eq!(result["overlay"], true);
        assert!(result["verified"].as_u64().unwrap() > 0, "{job}");
        assert!(to.join("restore.json").is_file());
        assert!(to.join("workspace").join("lilith.yaml").is_file());
        let local = to.join("local-data");
        assert!(local.join("workspace").join("state.db").is_file());
        assert!(local.join("suite").join("state.db").is_file());
        assert!(to.join("settings").join("suite.toml").is_file());
    }
    let after = watched(&fx);
    // In the workspace, only the core's own job log, which records each restore's job, and
    // names neither folder.
    for name in changed(&before.0, &after.0) {
        assert!(
            name.starts_with("queue"),
            "the workspace: {}",
            name.display()
        );
        let log = String::from_utf8(after.0[&name].clone()).unwrap();
        assert!(!log.contains("restored-"), "{log}");
    }
    assert_eq!(
        changed(&before.1, &after.1),
        Vec::<PathBuf>::new(),
        "the original's local data"
    );
    assert_eq!(
        changed(&before.2, &after.2),
        Vec::<PathBuf>::new(),
        "the settings"
    );
    drop(cli);
    drop(app);
    fx.stop();

    // Beside the original: a copy with its own id, its new local data folder filled from the
    // staged local data before it opens.
    let staged_db = |side: &Path| {
        std::fs::read(side.join("local-data").join("workspace").join("state.db")).unwrap()
    };
    let beside_staged = staged_db(&beside);
    // Another workspace is the default (a core serves only the default), so the original
    // doesn't open again.
    let home = fx.env.make_workspace("home");
    fx.env.register_workspace(&home, true);
    let kept = (
        tree(&fx.ws, &[]),
        tree(&original_local, &[]),
        tree(&in_place, &[]),
    );
    fx.start();
    let mut home_cli = fx.cli_in(&home);
    let made = home_cli.tool_ok(
        "workspace.create",
        json!({"path": beside.join("workspace").display().to_string(), "default": false}),
        Some(&next_key()),
    );
    let copy_id = made["id"].as_str().unwrap().to_string();
    assert_ne!(copy_id, original_id, "{made}");
    assert_eq!(made["created"], false, "{made}");
    assert!(
        made["warnings"].as_array().unwrap().iter().any(|w| w
            .as_str()
            .unwrap()
            .contains("copy of the registered workspace")),
        "{made}"
    );
    let copy_local = fx
        .env
        .env
        .workspace_local_dir_for(
            &std::fs::canonicalize(beside.join("workspace")).unwrap(),
            &copy_id,
        )
        .unwrap();
    assert_ne!(copy_local, original_local);
    assert_eq!(
        std::fs::read(copy_local.join("state.db")).unwrap(),
        beside_staged,
        "the new local data folder holds the staged state.db"
    );
    assert_eq!(
        staged_db(&beside),
        beside_staged,
        "the side folder keeps it"
    );
    // It opens as the default, and checks clean: nothing needs repair or is missing, and the
    // doctor finds nothing the original didn't have.
    home_cli.tool_ok(
        "workspace.set_default",
        json!({"path": beside.join("workspace").display().to_string()}),
        Some(&next_key()),
    );
    drop(home_cli);
    let mut copy_cli = fx.cli_in(&beside.join("workspace"));
    let report = copy_cli.tool_ok("workspace.doctor", json!({"fix": false}), Some(&next_key()));
    for id in [
        "workspace.needs_repair",
        "workspace.missing",
        "workspace.orphans",
    ] {
        let check = report["checks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .unwrap_or_else(|| panic!("{id}: {report}"));
        assert_eq!(check["state"], "ok", "{report}");
    }
    assert_eq!(problems(&report), original_problems, "{report}");
    drop(copy_cli);
    fx.stop();
    for db in ["state.db", "index.db"] {
        let path = copy_local.join(db);
        if path.exists() {
            assert_eq!(quick_check(&path), "ok", "{db}");
        }
    }
    assert_eq!(
        changed(&kept.0, &tree(&fx.ws, &[])),
        Vec::<PathBuf>::new(),
        "the original workspace"
    );
    assert_eq!(
        changed(&kept.1, &tree(&original_local, &[])),
        Vec::<PathBuf>::new(),
        "the original's local data"
    );
    assert_eq!(
        changed(&kept.2, &tree(&in_place, &[])),
        Vec::<PathBuf>::new(),
        "the other side folder"
    );

    // In place of the original, lost, on its volume: its id, and its local data folder as it
    // was, byte for byte.
    let lost = fx.env.root().join("lost-original");
    #[allow(clippy::disallowed_methods)] // the test's own folder, moved out of the way
    std::fs::rename(&fx.ws, &lost).unwrap();
    let in_place_staged = staged_db(&in_place);
    let kept = (
        tree(&original_local, &[]),
        tree(&beside, &[]),
        tree(&copy_local, &[]),
    );
    fx.env.register_workspace(&home, true);
    fx.start();
    let mut home_cli = fx.cli_in(&home);
    let made = home_cli.tool_ok(
        "workspace.create",
        json!({"path": in_place.join("workspace").display().to_string(), "default": false}),
        Some(&next_key()),
    );
    assert_eq!(made["id"], original_id, "{made}");
    assert_eq!(made["warnings"], json!([]), "{made}");
    assert_eq!(
        fx.env.workspace_local_dir(&in_place.join("workspace")),
        original_local
    );
    assert_eq!(
        changed(&kept.0, &tree(&original_local, &[])),
        Vec::<PathBuf>::new(),
        "the original's local data folder"
    );
    assert_eq!(
        staged_db(&in_place),
        in_place_staged,
        "the side folder keeps it"
    );
    drop(home_cli);
    fx.stop();
    assert_eq!(
        changed(&kept.0, &tree(&original_local, &[])),
        Vec::<PathBuf>::new(),
        "the original's local data folder"
    );
    assert_eq!(changed(&kept.1, &tree(&beside, &[])), Vec::<PathBuf>::new());
    assert_eq!(
        changed(&kept.2, &tree(&copy_local, &[])),
        Vec::<PathBuf>::new()
    );
}
