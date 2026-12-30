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
use lil_core::identity::{MCP_EXE, TrustedDirs};
use lil_core::store::FailPoints;
use lil_core::tools::integrity_tools::STOPPED_FOR_BACKUP;
use lil_core::{CoreConfig, CoreThread, start_in_thread};
use lil_platform::fs::SyncProvider;
use lil_platform::process::{ProcessInfo, ProcessInspector, SystemInspector};
use lil_platform::volume::Volume;
use lil_testkit::files::write_file;
use lil_testkit::owner_words::assert_owner_words;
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

/// Says this test process is `lil-mcp.exe` in a trusted MCP folder and its parent (the test
/// runner) is `claude.exe`, so a hello that declares `mcp` is granted it (ARCH-046, ARCH-047);
/// one that declares nothing is `cli`, and every other process is the real one.
#[derive(Debug)]
struct McpHere {
    dir: PathBuf,
}

impl ProcessInspector for McpHere {
    fn inspect(&self, pid: u32) -> std::io::Result<ProcessInfo> {
        let mut info = SystemInspector.inspect(pid)?;
        let me = SystemInspector.inspect(std::process::id())?;
        if pid == me.pid {
            info.image = self.dir.join(MCP_EXE);
        } else if Some(pid) == me.parent_pid {
            info.image = self.dir.join("claude.exe");
        }
        Ok(info)
    }

    fn started(&self, pid: u32) -> std::io::Result<u64> {
        SystemInspector.started(pid)
    }
}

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
    /// The core's fail points, for a test's own hooks.
    fp: Arc<FailPoints>,
    /// Set when a hold at one of them ran out (`failpoints.hold_ran_out`) instead of being
    /// released by the test.
    hold_ran_out: Arc<AtomicBool>,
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
        let exe = ensure_built().test_restic.clone();
        let pin = lil_core::backup::pin::Pin::for_tests_of_file(&exe);
        Fx::stand_in_at(exe, pin)
    }

    /// [`Fx::stand_in`] with restic at `exe` and pinned to `pin`.
    fn stand_in_at(exe: PathBuf, pin: lil_core::backup::pin::Pin) -> Fx {
        let env = TestEnv::new();
        let mut fx = Fx::with(env, |env, knobs| Setup {
            facts: knobs.facts(),
            restic_exe: exe,
            restic_pin: pin,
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
            sheet_ack_within: lil_core::backup::run::SHEET_ACK_WITHIN,
            left_retry: lil_core::backup::run::LEFT_RETRY,
            away_poll: lil_core::backup::run::AWAY_POLL,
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
        let fp = FailPoints::none();
        let hold_ran_out = Arc::new(AtomicBool::new(false));
        let ran_out = hold_ran_out.clone();
        fp.on(
            "failpoints.hold_ran_out",
            Box::new(move || {
                ran_out.store(true, Ordering::SeqCst);
                Ok(())
            }),
        );
        Fx {
            core: None,
            knobs,
            shared,
            setup,
            fp,
            hold_ran_out,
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
            failpoints: self.fp.clone(),
            ids: Arc::new(SeqIds::new()),
            test_parent_pid: None,
            inspector: Arc::new(McpHere {
                dir: self.env.root().join("mcp"),
            }),
            trusted: TrustedDirs {
                app_dirs: vec![ensure_built().dir.clone()],
                mcp_dirs: vec![self.env.root().join("mcp")],
                test_app: true,
            },
            backup_setup: self.setup.clone(),
            ..base
        }));
    }

    /// Stops the core, so its databases are closed.
    fn stop(&mut self) {
        drop(self.core.take());
    }

    /// Every hold at a fail point so far ended because the test let it go, never because its
    /// minute ran out.
    fn released_every_hold(&self) {
        assert!(
            !self.hold_ran_out.load(Ordering::SeqCst),
            "a hold at a fail point ran out instead of being released by the test"
        );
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

    /// A `ui:test` app that shares `backups.v1`, so it can acknowledge a recovery sheet.
    fn app(&self) -> TestApp {
        let mut caps = lil_testkit::TEST_APP_CAPABILITIES.to_vec();
        caps.push(lil_protocol::backup::BACKUPS_CAPABILITY);
        TestApp::start_with_capabilities(
            &self.env,
            Some(&self.ws),
            &["backups", "jobs", "confirmations"],
            &caps,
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
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    // A new password's destination stands once its sheet is acknowledged.
    if added["structured"]["recovery_sheet"].is_object() {
        let shown = app.call("backup/sheet_shown", json!({"destination": id}));
        assert_eq!(shown["result"]["status"], "ok", "{shown}");
    }
    let until = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        let status = app.tool("backup.status", json!({}), None);
        let listed = status["structured"]["destinations"]
            .as_array()
            .is_some_and(|d| d.iter().any(|d| d["id"] == id.as_str()));
        if listed {
            break id;
        }
        assert!(std::time::Instant::now() < until, "never listed: {status}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// `path` as restic names it in a backup (`/C/a/b`).
fn in_backup(path: &Path) -> String {
    let text = path.display().to_string();
    let (drive, rest) = text
        .split_once(":\\")
        .expect("an absolute path with a drive");
    format!("/{drive}/{}", rest.replace('\\', "/"))
}

/// The error `(code, message)` of a tool's outcome; its message names nothing internal
/// (OPS-103).
fn refusal(out: &Value) -> (String, String) {
    assert_eq!(out["status"], "error", "{out}");
    let (code, message) = (
        out["error"]["code"].as_str().unwrap().to_string(),
        out["error"]["message"].as_str().unwrap().to_string(),
    );
    assert_owner_words(&code, &message);
    (code, message)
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
            // A job's error and line name nothing internal (OPS-103).
            for words in [
                &job["error"]["message"],
                &job["result"]["structured"]["line"],
            ] {
                if let Some(words) = words.as_str() {
                    assert_owner_words("a job's words", words);
                }
            }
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

/// An `ls` of `path` in the backup [`SNAP`] listing the files `nodes`, 100 bytes each.
fn ls_row(path: &str, nodes: &[String]) -> Value {
    let lines: Vec<String> = std::iter::once(json!({"message_type": "snapshot", "id": SNAP}))
        .chain(
            nodes
                .iter()
                .map(|p| json!({"message_type": "node", "type": "file", "path": p, "size": 100})),
        )
        .map(|v| v.to_string())
        .collect();
    row(&["ls", path], &lines)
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
    // The stage folder's listing: its 100 bytes are written twice by a whole restore.
    let stage = in_backup(&fx.env.env.local_dir().join("backup-stage"));
    let mut rows = vec![ls_row(&stage, &[format!("{stage}/workspace/lilith.yaml")])];
    rows.extend(backup_rows(&fx, &map_of(&fx, json!([])), &[node]));
    fx.script(&rows);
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
    // them; a whole workspace's size as its backup's summary gives it, and its stage folder's
    // files once more, as `ls` lists them).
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
    let out = restore(&mut cli, &dst, &SNAP[..8], whole.clone(), &new);
    assert_eq!(
        refusal(&out),
        (
            "store.disk_full".to_string(),
            "That drive has 1,000 B free and the restore needs about 4.1 KiB. Pick another \
             folder."
                .to_string()
        )
    );
    // Room for the backup's 4,096 bytes, not for the stage's 100 more.
    fx.knobs.free.store(4100, Ordering::SeqCst);
    let out = restore(&mut cli, &dst, &SNAP[..8], whole.clone(), &new);
    assert_eq!(
        refusal(&out),
        (
            "store.disk_full".to_string(),
            "That drive has 4 KiB free and the restore needs about 4.1 KiB. Pick another folder."
                .to_string()
        )
    );
    assert!(!new.exists());
    // A short id two backups share.
    let mut two = backup_rows(&fx, &map_of(&fx, json!([])), &[]);
    let mut listed: Vec<Value> =
        serde_json::from_str(two[0]["stdout"][0].as_str().unwrap()).unwrap();
    let mut other = listed[0].clone();
    other["id"] = json!(format!("{}{}", &SNAP[..8], "0".repeat(56)));
    listed.push(other);
    two[0]["stdout"] = json!([Value::Array(listed).to_string()]);
    fx.script(&two);
    let out = restore(&mut cli, &dst, &SNAP[..8], whole, &new);
    assert_eq!(
        refusal(&out),
        (
            "params.invalid".to_string(),
            "That backup id matches more than one backup on BLUE. Give more of its characters."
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
/// listed path reach the `cli` caller only: an agent's `job.wait` and `jobs.list` (the tools
/// that read a job) leave them out, and the job's events, which do reach the app, and every log line name
/// neither.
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

    // The owner reads both through jobs.list too; an agent that reads the job sees neither,
    // through either tool.
    let listed = cli.tool_ok("jobs.list", json!({}), None);
    let mine = listed["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|j| j["job_id"] == job_id.as_str())
        .unwrap_or_else(|| panic!("{listed}"));
    assert_eq!(mine["result"]["structured"], *result, "{listed}");
    let mut agent = RawPipe::connect(&fx.env);
    let hello =
        agent.hello(json!({"workspace": fx.env.workspace_id(&fx.ws), "caller_kind": "mcp"}));
    assert_eq!(hello["result"]["caller_kind"], "mcp", "{hello}");
    let waited = agent.tool_ok("job.wait", json!({"job_id": job_id, "timeout_s": 1}), None);
    let listed = agent.tool_ok("jobs.list", json!({}), None);
    let theirs = listed["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|j| j["job_id"] == job_id.as_str())
        .unwrap_or_else(|| panic!("{listed}"))
        .clone();
    for seen in [&waited["job"], &theirs] {
        let structured = &seen["result"]["structured"];
        assert_eq!(structured["outcome"], "partial", "{seen}");
        assert_eq!(structured["verified"], 1, "{seen}");
        assert!(structured.get("folder").is_none(), "{seen}");
        assert!(structured.get("mismatched").is_none(), "{seen}");
    }

    // The job's events and the log lines name neither the folder nor the file.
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

/// Starts a restore of `what` into `to` from the `cli` connection: its job id.
fn start_restore(cli: &mut RawPipe, dst: &str, what: Value, to: &Path) -> String {
    let out = restore(cli, dst, &SNAP[..8], what, to);
    assert_eq!(out["status"], "ok", "{out}");
    out["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// The `restore` calls the stand-in got.
fn restores(fx: &Fx) -> Vec<Vec<String>> {
    fx.calls()
        .into_iter()
        .filter(|c| c[0] == "restore")
        .collect()
}

/// A file asked for in another case than the backup's is found, and restic is asked for it as
/// the backup names it (Windows paths ignore case, restic's don't).
#[test] // spec: OPS-075
fn a_file_named_in_another_case_is_restored_as_the_backup_names_it() {
    let fx = Fx::stand_in();
    let root = in_backup(&fx.ws);
    let asked = format!("{root}/Projects/Sketchbook/Notes.MD");
    let named = format!("{root}/projects/sketchbook/notes.md");
    let mut rows = vec![
        // The path as asked: nothing.
        ls_row(&asked, &[]),
        // The workspace: the file as the backup names it.
        ls_row(&root, &[format!("{root}/lilith.yaml"), named.clone()]),
        ls_row(&named, std::slice::from_ref(&named)),
    ];
    rows.extend(backup_rows(&fx, &map_of(&fx, json!([])), &[]));
    let mut file = row(
        &["restore", &format!("{SNAP}:{root}/projects/sketchbook")],
        &[],
    );
    file["files"] = json!({"notes.md": "notes"});
    rows.push(file);
    fx.script(&rows);
    let mut app = fx.app();
    let dst = add_drive(&mut app);
    let mut cli = fx.cli_in(&fx.ws);
    let to = fx.env.root().join("restored-file");
    let job = start_restore(
        &mut cli,
        &dst,
        json!({"kind": "file", "path": "Projects\\Sketchbook\\Notes.MD"}),
        &to,
    );
    let job = wait_job(&mut cli, &job, 60);
    assert_eq!(job["status"], "succeeded", "{job}");
    assert_eq!(job["result"]["structured"]["outcome"], "ok", "{job}");
    assert_eq!(job["result"]["structured"]["files"], 1, "{job}");
    let target = to.join("workspace").join("projects").join("sketchbook");
    assert_eq!(
        restores(&fx),
        [vec![
            "restore".to_string(),
            format!("{SNAP}:{root}/projects/sketchbook"),
            "--target".into(),
            target.display().to_string(),
            "--overwrite".into(),
            "never".into(),
            "--include".into(),
            "/notes.md".into(),
        ]]
    );
    assert_eq!(
        std::fs::read_to_string(target.join("notes.md")).unwrap(),
        "notes"
    );
}

/// A file of a sealed version: its manifest isn't restored with it, so it is read with
/// `restic dump`. A dump that meets a stale lock (exit code 11) is unlocked and retried
/// (OPS-081), and the file is checked; one that keeps failing leaves the file unverified:
/// it is listed, and the job ends `partial`.
#[test] // spec: OPS-075, OPS-081, CORE-034
fn a_manifest_dump_is_unlocked_and_retried_and_one_that_keeps_failing_is_listed() {
    let fx = Fx::stand_in();
    let asset = "projects/p/assets/a";
    let manifest = json!({
        "asset_id": "a",
        "project": "p",
        "hashes": {"v1/good.png": lil_schema::sha256_hex(b"good")},
    })
    .to_string();
    let map = map_of(
        &fx,
        json!([{
            "staged": format!("workspace/{asset}/a.manifest.json"),
            "restores_to": format!("<workspace>/{asset}/a.manifest.json"),
            "kind": "file",
            "sha256": lil_schema::sha256_hex(manifest.as_bytes()),
        }]),
    );
    let root = in_backup(&fx.ws);
    let stage = in_backup(&fx.env.env.local_dir().join("backup-stage"));
    let file = format!("{root}/{asset}/v1/good.png");
    let dump = format!("{stage}/workspace/{asset}/a.manifest.json");
    let script = |dump_rows: Vec<Value>| {
        let mut rows = dump_rows;
        rows.extend(backup_rows(&fx, &map, std::slice::from_ref(&file)));
        let mut restored = row(&["restore", &format!("{SNAP}:{root}/{asset}/v1")], &[]);
        restored["files"] = json!({"good.png": "good"});
        rows.extend([restored, row(&["unlock"], &[])]);
        fx.script(&rows);
    };
    let mut locked = json!({"args_contain": ["dump", dump], "stdout": [], "exit": 11});
    locked["times"] = json!(1);
    script(vec![
        locked,
        row(&["dump", &dump], std::slice::from_ref(&manifest)),
    ]);
    let mut app = fx.app();
    let dst = add_drive(&mut app);
    let mut cli = fx.cli_in(&fx.ws);
    let what = json!({"kind": "file", "path": format!("{asset}/v1/good.png")});
    let to = fx.env.root().join("restored-unlocked");
    let job = start_restore(&mut cli, &dst, what.clone(), &to);
    let job = wait_job(&mut cli, &job, 60);
    let result = &job["result"]["structured"];
    assert_eq!(result["outcome"], "ok", "{job}");
    assert_eq!(result["verified"], 1, "{job}");
    assert_eq!(result["mismatched"], json!([]), "{job}");
    let calls: Vec<String> = fx
        .calls()
        .into_iter()
        .map(|c| c[0].clone())
        .filter(|c| c == "dump" || c == "unlock")
        .collect();
    // The stage map's dump, then the manifest's: locked, unlocked, and again.
    assert_eq!(calls, ["dump", "dump", "unlock", "dump"]);

    // A dump that keeps failing: the file is listed, unverified.
    script(vec![
        json!({"args_contain": ["dump", dump], "stdout": [], "exit": 1}),
    ]);
    let to = fx.env.root().join("restored-unverified");
    let job = start_restore(&mut cli, &dst, what, &to);
    let job = wait_job(&mut cli, &job, 60);
    let result = &job["result"]["structured"];
    assert_eq!(job["status"], "succeeded", "{job}");
    assert_eq!(result["outcome"], "partial", "{job}");
    assert_eq!(result["verified"], 0, "{job}");
    assert_eq!(
        result["mismatched"],
        json!([format!("workspace/{asset}/v1/good.png")]),
        "{job}"
    );
}

/// A whole workspace whose staged copy doesn't match its SHA-256 in the stage map: that item
/// isn't put in place but listed, the rest of the overlay goes on, and the job ends `partial`.
#[test] // spec: OPS-075
fn a_staged_copy_that_doesnt_match_the_map_is_listed_not_put_in_place() {
    let fx = Fx::stand_in();
    let yaml = "id: restored\n";
    let map = map_of(
        &fx,
        json!([
            {
                "staged": "workspace/lilith.yaml",
                "restores_to": "<workspace>/lilith.yaml",
                "kind": "file",
                "sha256": lil_schema::sha256_hex(yaml.as_bytes()),
            },
            {
                "staged": "workspace-local/state.db",
                "restores_to": "<workspace-local>/state.db",
                "kind": "sqlite",
                "sha256": lil_schema::sha256_hex(b"the database as it was staged"),
            },
        ]),
    );
    let stage = in_backup(&fx.env.env.local_dir().join("backup-stage"));
    let mut rows = vec![ls_row(&stage, &[])];
    rows.extend(backup_rows(&fx, &map, &[]));
    let restored = |from: &str, files: Value| {
        let mut r = row(&["restore", &format!("{SNAP}:{from}")], &[]);
        r["files"] = files;
        r
    };
    rows.extend([
        restored(&in_backup(&fx.ws), json!({"notes.md": "notes"})),
        restored(
            &in_backup(&fx.env.env.data_dir()),
            json!({"suite.toml": "x = 1"}),
        ),
        restored(
            &stage,
            json!({
                "stage-map.json": map.to_string(),
                "workspace/lilith.yaml": yaml,
                "workspace-local/state.db": "damaged",
            }),
        ),
    ]);
    fx.script(&rows);
    let mut app = fx.app();
    let dst = add_drive(&mut app);
    let mut cli = fx.cli_in(&fx.ws);
    let to = fx.env.root().join("restored-whole");
    let job = start_restore(&mut cli, &dst, json!({"kind": "workspace"}), &to);
    let job = wait_job(&mut cli, &job, 60);
    assert_eq!(job["status"], "succeeded", "{job}");
    let result = &job["result"]["structured"];
    assert_eq!(result["outcome"], "partial", "{job}");
    assert_eq!(result["overlay"], true, "{job}");
    assert_eq!(
        result["mismatched"],
        json!(["local-data/workspace/state.db"]),
        "{job}"
    );
    assert_eq!(
        std::fs::read_to_string(to.join("workspace").join("lilith.yaml")).unwrap(),
        yaml
    );
    assert!(
        !to.join("local-data")
            .join("workspace")
            .join("state.db")
            .exists()
    );
    assert!(to.join("restore.json").is_file());
}

/// A restore while a backup runs is refused with `backup.busy` in a backup's words; a backup,
/// and another restore, while a restore is out are refused in a restore's (Appendix L).
#[test] // spec: OPS-075, OPS-078
fn a_restore_and_a_backup_exclude_each_other_in_their_own_words() {
    let fx = Fx::stand_in();
    let release = fx.env.root().join("release");
    let summary =
        json!({"message_type": "summary", "snapshot_id": SNAP, "data_added": 1}).to_string();
    let mut held = row(&["backup"], &[summary]);
    held["wait_for"] = json!(release.display().to_string());
    let root = in_backup(&fx.ws);
    let file = format!("{root}/notes.md");
    let mut rows = vec![
        held,
        row(&["forget"], &[]),
        row(&["prune"], &[]),
        row(&["check"], &[]),
    ];
    rows.extend(backup_rows(&fx, &map_of(&fx, json!([])), &[file]));
    let mut restoring = row(&["restore"], &[]);
    restoring["wait_for"] = json!(release.display().to_string());
    rows.push(restoring);
    fx.script(&rows);
    let mut app = fx.app();
    let dst = add_drive(&mut app);
    let mut cli = fx.cli_in(&fx.ws);
    let what = json!({"kind": "file", "path": "notes.md"});
    let busy = |out: &Value, message: &str| {
        assert_eq!(
            refusal(out),
            ("backup.busy".to_string(), message.to_string())
        );
    };

    let run = cli.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(run["status"], "ok", "{run}");
    let to = fx.env.root().join("restored-busy");
    busy(
        &restore(&mut cli, &dst, &SNAP[..8], what.clone(), &to),
        "A backup is running. Wait for it to finish, then restore.",
    );
    write_file(&release, b"go");
    wait_job(
        &mut cli,
        run["structured"]["job"]["job_id"].as_str().unwrap(),
        60,
    );
    lil_core::store::fsops::remove_file(&release).unwrap();

    let job = start_restore(&mut cli, &dst, what.clone(), &to);
    busy(
        &cli.tool("backup.run", json!({}), Some(&next_key())),
        "A restore is running. Wait for it to finish.",
    );
    busy(
        &restore(
            &mut cli,
            &dst,
            &SNAP[..8],
            what,
            &fx.env.root().join("restored-again"),
        ),
        "A restore is running. Wait for it to finish.",
    );
    write_file(&release, b"go");
    let job = wait_job(&mut cli, &job, 60);
    assert_eq!(job["status"], "succeeded", "{job}");
    let run = cli.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(run["status"], "ok", "the lock is free again: {run}");
    wait_job(
        &mut cli,
        run["structured"]["job"]["job_id"].as_str().unwrap(),
        60,
    );
}

/// What a list, a restore's call and its job say of a connected drive whose backups can't be reached:
/// that none is left on it, or that restic can't open them while files of theirs are still there.
/// None says to connect it, and no folder is made by a refused call.
#[test] // spec: OPS-051, OPS-075, OPS-078
#[allow(clippy::disallowed_methods)] // a folder of the test's own drive
fn a_list_and_a_restore_say_why_the_drives_backups_arent_there() {
    let fx = Fx::stand_in();
    let node = format!("{}/notes.md", in_backup(&fx.ws));
    let backup = || backup_rows(&fx, &map_of(&fx, json!([])), std::slice::from_ref(&node));
    fx.script(&backup());
    let mut app = fx.app();
    let dst = add_drive(&mut app);
    let mut cli = fx.cli_in(&fx.ws);
    let what = json!({"kind": "file", "path": "notes.md"});
    let folder = fx.knobs.drive.join("LILITH-Backups");
    let missing = |message: &str| {
        (
            "backup.destination_missing".to_string(),
            message.to_string(),
        )
    };
    let none = missing("The backup drive BLUE is connected, but LILITH's backups aren't on it.");
    let unopened = missing(
        "The backup drive BLUE is connected, but LILITH can't open its backups: a file they need \
         is missing.",
    );
    let refused = |cli: &mut RawPipe, says: &(String, String)| {
        let list = cli.tool("backup.list", json!({"destination": dst}), None);
        assert_eq!(&refusal(&list), says);
        let to = fx.env.root().join("refused");
        assert_eq!(
            &refusal(&restore(cli, &dst, &SNAP[..8], what.clone(), &to)),
            says
        );
        assert!(!to.exists());
    };
    let no_repository = |call: &str| {
        let mut row = row(&[call], &[]);
        row["exit"] = json!(10);
        row
    };
    for (i, says) in [&none, &unopened].into_iter().enumerate() {
        if says == &unopened {
            let file = folder.join(REPO_ID).join("snapshots").join("1111aaaa");
            write_file(&file, b"a backup");
        }
        fx.script(&[no_repository("snapshots")]);
        refused(&mut cli, says);
        let mut rows = backup();
        rows.push(no_repository("restore"));
        fx.script(&rows);
        let to = fx.env.root().join(format!("restored-{i}"));
        let job_id = start_restore(&mut cli, &dst, what.clone(), &to);
        let job = wait_job(&mut cli, &job_id, 60);
        assert_eq!(job["status"], "failed", "{job}");
        let error = json!({"status": "error", "error": job["error"]});
        assert_eq!(&refusal(&error), says);
    }

    fx.script(&backup());
    std::fs::rename(&folder, fx.knobs.drive.join("aside")).unwrap();
    refused(&mut cli, &none);
}

/// Every `params.invalid` refusal of the backup and restore tools, an unknown destination id and
/// a drive that holds a destination already, each given back through the real tool calls, in
/// words that name nothing internal (OPS-103; lil-cli's `tests/owner_words.rs` lists every path
/// checked at run time).
#[test] // spec: OPS-103, OPS-075, OPS-078
fn each_refusal_of_the_backup_tools_names_nothing_internal() {
    use lil_core::backup::records::NO_SUCH_DRIVE;
    let fx = Fx::stand_in();
    let node = format!("{}/notes.md", in_backup(&fx.ws));
    fx.script(&backup_rows(&fx, &map_of(&fx, json!([])), &[node]));
    let mut app = fx.app();
    let dst = add_drive(&mut app);
    let mut cli = fx.cli_in(&fx.ws);
    let new = fx.env.root().join("restored");
    let a_file = fx.env.root().join("a-file.txt");
    write_file(&a_file, b"x");
    let invalid = |out: &Value, message: &str| {
        assert_eq!(
            refusal(out),
            ("params.invalid".to_string(), message.to_string())
        );
    };

    // backup.restore's own refusals of what it restores and where to.
    for (what, to, message) in [
        (
            json!({"kind": "project", "ref": "a/b"}),
            new.clone(),
            "That project name isn't a valid one.",
        ),
        (
            json!({"kind": "project"}),
            new.clone(),
            "To restore a project, give its slug and no file path.",
        ),
        (
            json!({"kind": "asset", "ref": "sketchbook"}),
            new.clone(),
            "Name an asset as <project slug>/<asset id>.",
        ),
        (
            json!({"kind": "asset", "path": "notes.md"}),
            new.clone(),
            "To restore an asset, give <project slug>/<asset id> and no file path.",
        ),
        (
            json!({"kind": "file", "path": "../notes.md"}),
            new.clone(),
            "Give the file's path relative to the workspace folder, such as \
             projects/<slug>/notes.md.",
        ),
        (
            json!({"kind": "file", "ref": "x", "path": "notes.md"}),
            new.clone(),
            "To restore a file, give its path alone.",
        ),
        (
            json!({"kind": "workspace", "ref": "x"}),
            new.clone(),
            "To restore the whole workspace, give no project, asset or file.",
        ),
        (
            json!({"kind": "notes"}),
            new.clone(),
            "Pick what to restore: the whole workspace, a project, an asset or a file.",
        ),
        (
            json!({"kind": "workspace"}),
            PathBuf::from("restored"),
            "Give the full path of the folder to restore into.",
        ),
        (
            json!({"kind": "workspace"}),
            a_file.clone(),
            "That is a file, not a folder. Pick an empty or new folder.",
        ),
    ] {
        invalid(&restore(&mut cli, &dst, &SNAP[..8], what, &to), message);
    }

    // An id no destination here has, to each tool that takes one.
    let whole = json!({"kind": "workspace"});
    for out in [
        cli.tool(
            "backup.run",
            json!({"destination": "dst_0000beef"}),
            Some(&next_key()),
        ),
        cli.tool("backup.list", json!({"destination": "dst_0000beef"}), None),
        cli.tool(
            "backup.destination_remove",
            json!({"id": "dst_0000beef"}),
            Some(&next_key()),
        ),
        restore(&mut cli, "dst_0000beef", &SNAP[..8], whole, &new),
    ] {
        invalid(&out, NO_SUCH_DRIVE);
    }

    // backup.run's tag, and backup.destination_add's own refusals.
    invalid(
        &cli.tool("backup.run", json!({"tag": "pre-risky"}), Some(&next_key())),
        "Only a manual backup can be started this way.",
    );
    let add = |app: &mut TestApp, args: Value| {
        app.tool("backup.destination_add", args, Some(&next_key()))
    };
    invalid(
        &add(&mut app, json!({"kind": "b2", "volume_guid": GUID})),
        "Only a drive can be added as a backup destination.",
    );
    invalid(
        &add(
            &mut app,
            json!({"kind": "drive", "volume_guid": GUID, "label": "a\u{7}b"}),
        ),
        "A drive's name has 1 to 64 characters, and no control characters.",
    );
    let away = add(
        &mut app,
        json!({"kind": "drive", "volume_guid": "{bbbbbbbb-0000-0000-0000-000000000002}"}),
    );
    assert_eq!(
        refusal(&away).1,
        "That drive isn't connected. Connect it, then try again."
    );
    invalid(
        &add(&mut app, json!({"kind": "drive", "volume_guid": GUID})),
        "That drive already holds a backup destination.",
    );
    assert!(
        fx.calls().iter().all(|c| c[0] != "restore"),
        "{:?}",
        fx.calls()
    );
}

/// A whole restore from a backup whose record of where its local data goes is damaged fails in
/// plain words, one for each way the restore can meet it, and puts none of that data in place;
/// a staged file that meets one already there fails in the overlay's words (OPS-075, OPS-103).
/// The record's other reasons can't be met through a restore: a known folder is always the
/// side folder's, and a staged copy that doesn't match or can't be read is listed instead.
#[test] // spec: OPS-075, OPS-103
fn a_damaged_record_of_where_local_data_goes_fails_in_plain_words() {
    let fx = Fx::stand_in();
    let yaml = "x: 1\n";
    let sha = lil_schema::sha256_hex(yaml.as_bytes());
    let item = |restores_to: &str| {
        json!({
            "staged": "workspace/a.yaml",
            "restores_to": restores_to,
            "kind": "file",
            "sha256": sha,
        })
    };
    let damaged = "The backup's record of where LILITH's data goes is damaged, so none of it was \
                   put in place: ";
    let cases = [
        (
            item("<nowhere>/a.yaml"),
            "store.path_invalid",
            format!("{damaged}an item names a folder LILITH doesn't know"),
        ),
        (
            item("workspace/a.yaml"),
            "store.path_invalid",
            format!("{damaged}an item doesn't say which folder it goes in"),
        ),
        (
            item("<workspace>/../a.yaml"),
            "store.path_invalid",
            format!("{damaged}an item's path would lead out of its folder"),
        ),
        (
            json!({
                "staged": "workspace/a.yaml",
                "restores_to": "<workspace>/a.yaml",
                "kind": "file",
                "sha256": null,
            }),
            "store.path_invalid",
            format!("{damaged}an item of the workspace has no checksum to check its copy by"),
        ),
        (
            json!({
                "staged": "workspace/a.yaml",
                "live": "<workspace>/a.yaml",
                "restores_to": "<workspace>/a.yaml",
                "kind": "file",
                "sha256": sha,
            }),
            "store.path_invalid",
            format!("{damaged}an item of the workspace doesn't say clearly where its copy is"),
        ),
        (
            item("<workspace>/notes.md"),
            "store.io",
            "The restored local data couldn't be put in place: a file of the workspace couldn't \
             be put in place (a file is already there)"
                .to_string(),
        ),
    ];
    let mut app = fx.app();
    let dst = add_drive(&mut app);
    let mut cli = fx.cli_in(&fx.ws);
    let stage = in_backup(&fx.env.env.local_dir().join("backup-stage"));
    for (i, (item, code, message)) in cases.into_iter().enumerate() {
        let map = map_of(&fx, json!([item]));
        let mut rows = vec![ls_row(&stage, &[])];
        rows.extend(backup_rows(&fx, &map, &[]));
        let restored = |from: &str, files: Value| {
            let mut r = row(&["restore", &format!("{SNAP}:{from}")], &[]);
            r["files"] = files;
            r
        };
        rows.extend([
            restored(&in_backup(&fx.ws), json!({"notes.md": "notes"})),
            restored(
                &in_backup(&fx.env.env.data_dir()),
                json!({"suite.toml": "x = 1"}),
            ),
            restored(
                &stage,
                json!({"stage-map.json": map.to_string(), "workspace/a.yaml": yaml}),
            ),
        ]);
        fx.script(&rows);
        let to = fx.env.root().join(format!("restored-{i}"));
        let job = start_restore(&mut cli, &dst, json!({"kind": "workspace"}), &to);
        let job = wait_job(&mut cli, &job, 60);
        assert_eq!(job["status"], "failed", "case {i}: {job}");
        assert_eq!(job["error"]["code"], code, "case {i}: {job}");
        assert_eq!(job["error"]["message"], message.as_str(), "case {i}: {job}");
        assert!(
            !to.join("workspace").join("a.yaml").exists(),
            "case {i}: put in place"
        );
    }
}

/// An add whose restic.exe is missing, or doesn't match its pin, fails in the pin's words, and
/// they name nothing internal (OPS-049, OPS-103).
#[test] // spec: OPS-049, OPS-103
fn an_add_the_pin_refuses_fails_in_its_words() {
    use lil_core::backup::pin::{self, Pin};
    let stand_in = ensure_built().test_restic.clone();
    for (exe, pinned, why) in [
        (None, Pin::compiled(), pin::MISSING),
        (
            Some(stand_in.clone()),
            Pin::expecting(&"0".repeat(64)),
            pin::MISMATCH,
        ),
    ] {
        let missing = std::env::temp_dir().join("lil-no-tools").join("restic.exe");
        let fx = Fx::stand_in_at(exe.unwrap_or(missing), pinned);
        let mut app = fx.app();
        let key = next_key();
        let args = json!({"kind": "drive", "volume_guid": GUID});
        let mut out = app.tool("backup.destination_add", args.clone(), Some(&key));
        if out["status"] == "pending_confirmation" {
            let id = out["confirmation_id"].as_str().unwrap().to_string();
            app.call(
                "app/confirmation.answer",
                json!({"confirmation_id": id, "answer": "approve"}),
            );
            out = app.tool("backup.destination_add", args, Some(&key));
        }
        let (code, message) = refusal(&out);
        assert_eq!(code, "backup.tool", "{out}");
        assert!(message.contains(why), "{message}");
    }
}

/// An integrity check never keeps a backup or a restore waiting (OPS-109): they take the backup
/// lock first and then queue their job on the cpu lane the check's job holds, so the check gives
/// way, whether held mid-hash or as a database's check starts, and ends with its place saved and
/// "Stopped while LILITH works on its backups…"; the backup or restore then runs and both finish.
#[test] // spec: OPS-109, OPS-075
fn an_integrity_check_gives_way_to_a_backup_and_a_restore() {
    let fx = Fx::stand_in();
    let hold: Arc<Mutex<Option<&'static str>>> = Arc::default();
    let held: Arc<Mutex<Option<&'static str>>> = Arc::default();
    for point in ["integrity.mid_hash", "integrity.mid_check"] {
        let (hold, held) = (hold.clone(), held.clone());
        fx.fp.on(
            point,
            Box::new(move || {
                if *hold.lock().unwrap() == Some(point) {
                    *held.lock().unwrap() = Some(point);
                    Err(std::io::Error::other("the test holds the step"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    let summary =
        json!({"message_type": "summary", "snapshot_id": SNAP, "data_added": 1}).to_string();
    let root = in_backup(&fx.ws);
    let mut rows = vec![
        row(&["backup"], &[summary]),
        row(&["forget"], &[]),
        row(&["prune"], &[]),
        row(&["check"], &[]),
    ];
    rows.extend(backup_rows(
        &fx,
        &map_of(&fx, json!([])),
        &[format!("{root}/notes.md")],
    ));
    rows.push(row(&["restore"], &[]));
    fx.script(&rows);
    let mut app = fx.app();
    let dst = add_drive(&mut app);
    let mut cli = fx.cli_in(&fx.ws);
    let job_of = |out: &Value| {
        assert_eq!(out["status"], "ok", "{out}");
        out["structured"]["job"]["job_id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    for (n, (point, other)) in [
        ("integrity.mid_hash", "backup"),
        ("integrity.mid_check", "backup"),
        ("integrity.mid_hash", "restore"),
    ]
    .into_iter()
    .enumerate()
    {
        *hold.lock().unwrap() = Some(point);
        let check = job_of(&cli.tool("integrity.run", json!({"full": true}), Some(&next_key())));
        let until = std::time::Instant::now() + DEADLINE;
        while *held.lock().unwrap() != Some(point) {
            assert!(std::time::Instant::now() < until, "never held at {point}");
            std::thread::sleep(Duration::from_millis(10));
        }
        let other_job = if other == "backup" {
            job_of(&cli.tool("backup.run", json!({}), Some(&next_key())))
        } else {
            start_restore(
                &mut cli,
                &dst,
                json!({"kind": "file", "path": "notes.md"}),
                &fx.env.root().join(format!("restored-{n}")),
            )
        };
        *hold.lock().unwrap() = None;
        *held.lock().unwrap() = None;
        let checked = wait_job(&mut cli, &check, 60);
        assert_eq!(checked["status"], "succeeded", "{point}: {checked}");
        let result = &checked["result"]["structured"];
        assert_eq!(result["cycle_done"], false, "{point}: {checked}");
        assert_eq!(result["line"], STOPPED_FOR_BACKUP, "{point}: {checked}");
        let ended = wait_job(&mut cli, &other_job, 60);
        assert_eq!(ended["status"], "succeeded", "{point}, {other}: {ended}");
    }
    fx.released_every_hold();
}

/// A restore whose job is still queued when LILITH stops is never held for after the restart:
/// it ends `interrupted` with `core.draining`, as any job that can't run again does, and
/// `job.retry` says to start the restore again.
#[test] // spec: OPS-075, ARCH-022
fn a_restore_queued_at_a_restart_ends_interrupted() {
    let mut fx = Fx::stand_in();
    let file = format!("{}/notes.md", in_backup(&fx.ws));
    fx.script(&backup_rows(&fx, &map_of(&fx, json!([])), &[file]));
    let mut caps = lil_testkit::TEST_APP_CAPABILITIES.to_vec();
    caps.push("queue.v1");
    caps.push(lil_protocol::backup::BACKUPS_CAPABILITY);
    let mut app = TestApp::start_with_capabilities(
        &fx.env,
        Some(&fx.ws),
        &["backups", "jobs", "confirmations"],
        &caps,
    );
    let dst = add_drive(&mut app);
    let paused = app.call("app/queue.pause", json!({"lane": "cpu"}));
    assert_eq!(paused["result"]["status"], "ok", "{paused}");
    let mut cli = fx.cli_in(&fx.ws);
    let to = fx.env.root().join("restored-later");
    let job = start_restore(
        &mut cli,
        &dst,
        json!({"kind": "file", "path": "notes.md"}),
        &to,
    );
    let queued = cli.tool_ok("job.wait", json!({"job_id": job, "timeout_s": 1}), None);
    assert_eq!(queued["job"]["status"], "queued", "{queued}");
    drop(cli);
    drop(app);
    fx.stop();
    fx.start();
    let mut cli = fx.cli_in(&fx.ws);
    let after = cli.tool_ok("job.wait", json!({"job_id": job, "timeout_s": 1}), None);
    let after = &after["job"];
    assert_eq!(after["status"], "failed", "{after}");
    assert_eq!(after["substatus"], "interrupted", "{after}");
    assert_eq!(after["error"]["code"], "core.draining", "{after}");
    let retried = cli.tool("job.retry", json!({"job_id": job}), Some(&next_key()));
    assert_eq!(
        refusal(&retried),
        (
            "job.not_retryable".to_string(),
            "That job is a restore, and LILITH keeps no copy of what it restores or where; start \
             the restore again."
                .to_string()
        )
    );
    assert!(restores(&fx).is_empty(), "{:?}", fx.calls());
    assert!(!to.exists());
}

/// A restore's job checks its folder again as the call did: a folder that became part of a
/// workspace while the job was queued is refused with the call's words, and restic restores
/// nothing.
#[test] // spec: OPS-075
fn a_folder_that_became_a_workspaces_while_queued_is_refused_by_the_job() {
    let fx = Fx::stand_in();
    let file = format!("{}/notes.md", in_backup(&fx.ws));
    fx.script(&backup_rows(&fx, &map_of(&fx, json!([])), &[file]));
    let mut caps = lil_testkit::TEST_APP_CAPABILITIES.to_vec();
    caps.push("queue.v1");
    caps.push(lil_protocol::backup::BACKUPS_CAPABILITY);
    let mut app = TestApp::start_with_capabilities(
        &fx.env,
        Some(&fx.ws),
        &["backups", "jobs", "confirmations"],
        &caps,
    );
    let dst = add_drive(&mut app);
    let paused = app.call("app/queue.pause", json!({"lane": "cpu"}));
    assert_eq!(paused["result"]["status"], "ok", "{paused}");
    let mut cli = fx.cli_in(&fx.ws);
    let later = fx.env.root().join("later-workspace");
    let to = later.join("restored");
    let job = start_restore(
        &mut cli,
        &dst,
        json!({"kind": "file", "path": "notes.md"}),
        &to,
    );
    let queued = cli.tool_ok("job.wait", json!({"job_id": job, "timeout_s": 1}), None);
    assert_eq!(queued["job"]["status"], "queued", "{queued}");
    // Meanwhile the folder above it becomes a workspace.
    write_file(&later.join("lilith.yaml"), b"id: later\n");
    fx.env.register_workspace(&later, false);
    let resumed = app.call("app/queue.resume", json!({"lane": "cpu"}));
    assert_eq!(resumed["result"]["paused"], false, "{resumed}");
    let ended = wait_job(&mut cli, &job, 60);
    assert_eq!(ended["status"], "failed", "{ended}");
    assert_eq!(ended["error"]["code"], "params.invalid", "{ended}");
    assert_eq!(ended["error"]["message"], INSIDE, "{ended}");
    assert!(restores(&fx).is_empty(), "{:?}", fx.calls());
    assert!(!to.exists());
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

/// Every row of every table of the SQLite database at `path`, each as text, sorted; the rows
/// that name any of `leave_out` left out. Read-only, so a database the core has open can be
/// read as it stands.
fn rows_of(path: &Path, leave_out: &[String]) -> Vec<String> {
    let db =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let tables: Vec<String> = db
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(Result::unwrap)
        .collect();
    let mut rows = Vec::new();
    for table in tables {
        let mut select = db.prepare(&format!("SELECT * FROM \"{table}\"")).unwrap();
        let columns = select.column_count();
        let mut found = select.query([]).unwrap();
        while let Some(row) = found.next().unwrap() {
            let values: Vec<String> = (0..columns)
                .map(|i| match row.get_ref(i).unwrap() {
                    rusqlite::types::ValueRef::Text(t) => String::from_utf8_lossy(t).into_owned(),
                    other => format!("{other:?}"),
                })
                .collect();
            let text = format!("{table}: {}", values.join(" | "));
            if !leave_out.iter().any(|l| text.contains(l.as_str())) {
                rows.push(text);
            }
        }
    }
    rows.sort();
    rows
}

/// The rows in one of `before` and `after` but not the other.
fn rows_changed(before: &[String], after: &[String]) -> Vec<String> {
    let mut out: Vec<String> = before
        .iter()
        .filter(|r| !after.contains(r))
        .chain(after.iter().filter(|r| !before.contains(r)))
        .cloned()
        .collect();
    out.sort();
    out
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
/// changes: not the original workspace, its local data, the settings or the suite's local data
/// (its stage folder and its `state.db`). The only writes a restore makes outside its folder are
/// its job's own bookkeeping: the session workspace's job log, its rows in that workspace's live
/// `state.db`, the job log's row in its `index.db`, and the suite `state.db`'s job counter.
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
            restic_pin: lil_core::backup::pin::Pin::compiled(),
            lil_exe: lil.clone(),
            restic_env,
            drain_within: Duration::from_secs(30),
            restic_within: Duration::from_secs(600),
            sheet_ack_within: lil_core::backup::run::SHEET_ACK_WITHIN,
            left_retry: lil_core::backup::run::LEFT_RETRY,
            away_poll: lil_core::backup::run::AWAY_POLL,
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
    // Each write's times, as RFC 3339 to the second: when it was sent, when it was answered.
    let writer = {
        let (stop, mut pipe) = (stop.clone(), fx.cli_in(&fx.ws));
        std::thread::spawn(move || {
            let now = || {
                let secs = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_secs();
                lil_schema::time::rfc3339(i64::try_from(secs).unwrap())
            };
            let mut writes = Vec::new();
            while !stop.load(Ordering::SeqCst) {
                let sent = now();
                let made = writes.len();
                let out = pipe.tool(
                    "project.create",
                    json!({"project": format!("busy-{made}"), "name": format!("Busy {made}")}),
                    Some(&next_key()),
                );
                assert_eq!(out["status"], "ok", "{out}");
                writes.push((sent, now()));
            }
            writes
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
    let writes = writer.join().unwrap();
    assert_eq!(job["status"], "succeeded", "{job}");
    // A write sent in a later second than the job was made, and answered in an earlier
    // second than it ended, landed while the backup ran.
    let (made, ended) = (
        job["created"].as_str().unwrap(),
        job["updated"].as_str().unwrap(),
    );
    let during = writes
        .iter()
        .filter(|(sent, done)| sent.as_str() > made && done.as_str() < ended)
        .count();
    assert!(
        during > 0,
        "no write landed while the backup ran ({made} to {ended}): {writes:?}"
    );
    let listed = cli.tool_ok("backup.list", json!({"destination": dst}), None);
    let backup_id = listed["backups"][0]["id"].as_str().unwrap().to_string();
    // What the doctor finds in the original (the fixture's own gaps: no Git setup, a sealed
    // file never made read-only), for the restored copy's to be compared with.
    let original_problems =
        problems(&cli.tool_ok("workspace.doctor", json!({"fix": false}), Some(&next_key())));

    // Two restores of the whole workspace; nothing outside their folders changes meanwhile.
    // The workspace's core.lock and its local data folder's open databases (the core holds
    // them, so their files can't be read whole) are left out of the file comparison; the
    // databases are compared row by row instead, as are the suite's `state.db`, read as they
    // stand. The one exception is each restore's own job bookkeeping (P6c-R7): in the session
    // workspace's live `state.db`, the rows naming its job or its call's idempotency key and the
    // jobs table's row counter; in its `index.db`, the row of the job log the file comparison
    // allows; and in the suite's `state.db`, the one-row counter that orders every job
    // submitted (`job_order`).
    let open_dbs: Vec<PathBuf> = std::fs::read_dir(&original_local)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.to_string_lossy().contains(".db"))
        .collect();
    let databases: Vec<PathBuf> = open_dbs
        .iter()
        .filter(|p| p.extension().is_some_and(|e| e == "db"))
        .cloned()
        .chain([fx.env.env.local_dir().join("state.db")])
        .collect();
    assert!(
        databases
            .iter()
            .any(|d| d.ends_with("state.db") && d.starts_with(&original_local))
            && databases.iter().any(|d| d.ends_with("index.db")),
        "{databases:?}"
    );
    let suite_stage = fx.env.env.local_dir().join("backup-stage");
    let core_lock = fx.ws.join(".lilith").join("core.lock");
    let watched = |fx: &Fx| {
        let skip: Vec<&Path> = open_dbs.iter().map(PathBuf::as_path).collect();
        (
            tree(&fx.ws, &[&core_lock]),
            tree(&original_local, &skip),
            tree(&fx.env.env.data_dir(), &[]),
            tree(&suite_stage, &[]),
        )
    };
    let before = watched(&fx);
    let suite_db = fx.env.env.local_dir().join("state.db");
    // Each restore's job id and its call's idempotency key.
    let mut restores: Vec<String> = Vec::new();
    let rows_before: Vec<Vec<String>> = databases.iter().map(|d| rows_of(d, &[])).collect();
    let beside = fx.env.root().join("restored-beside");
    let in_place = fx.env.root().join("restored-in-place");
    for to in [&beside, &in_place] {
        let key = next_key();
        let out = cli.tool(
            "backup.restore",
            json!({
                "destination": dst,
                "backup_id": backup_id,
                "what": {"kind": "workspace"},
                "to": to.display().to_string(),
            }),
            Some(&key),
        );
        assert_eq!(out["status"], "ok", "{out}");
        let job_id = out["structured"]["job"]["job_id"].as_str().unwrap();
        restores.extend([job_id.to_string(), key]);
        let job = wait_job(&mut cli, job_id, 600);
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
    assert_eq!(
        changed(&before.3, &after.3),
        Vec::<PathBuf>::new(),
        "the suite's stage folder"
    );
    drop(cli);
    drop(app);
    fx.stop();
    // The databases, row by row, with the core stopped: only the restores' own bookkeeping,
    // each database's own.
    let bookkeeping = |db: &Path| -> Vec<String> {
        if db == suite_db {
            vec!["job_order: ".to_string()]
        } else if db.file_name().is_some_and(|n| n == "index.db") {
            vec!["files: QUEUE/JOBS.".to_string()]
        } else if db.file_name().is_some_and(|n| n == "state.db") {
            let mut own = restores.clone();
            own.push("sqlite_sequence: jobs |".to_string());
            own
        } else {
            Vec::new()
        }
    };
    for (db, rows) in databases.iter().zip(&rows_before) {
        let after = rows_of(db, &[]);
        if *db == suite_db {
            // The counter is one row, before and after.
            for rows in [rows, &after] {
                let counters = rows.iter().filter(|r| r.starts_with("job_order: ")).count();
                assert_eq!(counters, 1, "{rows:?}");
            }
        }
        let own = bookkeeping(db);
        let left = |rows: &[String]| -> Vec<String> {
            rows.iter()
                .filter(|r| !own.iter().any(|b| r.contains(b.as_str())))
                .cloned()
                .collect()
        };
        assert_eq!(
            rows_changed(&left(rows), &left(&after)),
            Vec::<String>::new(),
            "{}",
            db.display()
        );
    }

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
    // And the integrity pass, run in full, finds every sealed file and both databases as they
    // should be.
    let run = copy_cli.tool_ok("integrity.run", json!({"full": true}), Some(&next_key()));
    let job = wait_job(&mut copy_cli, run["job"]["job_id"].as_str().unwrap(), 120);
    assert_eq!(job["status"], "succeeded", "{job}");
    assert_eq!(job["result"]["structured"]["found"], 0, "{job}");
    assert_eq!(job["result"]["structured"]["cycle_done"], true, "{job}");
    let integrity = copy_cli.tool_ok("integrity.status", json!({}), None);
    assert_eq!(integrity["findings_total"], 0, "{integrity}");
    assert_eq!(integrity["cursor_percent"], 100, "{integrity}");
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
