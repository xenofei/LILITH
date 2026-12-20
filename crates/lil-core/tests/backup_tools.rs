//! The backup tools (CORE-058, CORE-108, CORE-109, OPS-050, OPS-078; Appendix L "Tools",
//! "Words", "The recovery sheet"): who may call what, each tool's answer, `backup_changed` on
//! `backups`, the status states, and that neither the password nor the recovery sheet's words
//! are kept anywhere but the password's own entry.
//!
//! The agent callers (`mcp`, `assistant`) are sessions of a dispatcher built here; everything
//! else runs over the pipe of an in-process core with the `ui:test` app. The drive is a
//! temporary folder posing as a mounted volume, restic is the stand-in (`lil-test-restic`), the
//! secret store is in memory and no test reads this PC's volumes (OPS-090). Wall-clock
//! durations are failure deadlines only (QA-031).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use lil_core::backup::Shared;
use lil_core::backup::drive::{BACKUPS_FOLDER, Location, MARKER_FILE};
use lil_core::backup::run::{Facts, Setup};
use lil_core::backup::secret::{Secret, SecretEnv, entry};
use lil_core::confirm::{
    AgentConfirm, Confirm, ListState, McpConfirmation, NoNotificationPath, UiPresence,
};
use lil_core::identity::TrustedDirs;
use lil_core::lifecycle::Lifecycle;
use lil_core::session::Session;
use lil_core::state::StateRegistry;
use lil_core::tools::backup_tools::{BackupParts, Backups, NOT_ALLOWED, register_backup_tools};
use lil_core::tools::{Dispatcher, PipelineHooks, Registry};
use lil_core::{CoreConfig, CoreThread, start_in_thread};
use lil_platform::volume::Volume;
use lil_platform::{Clock, IdSource};
use lil_protocol::{CallerKind, Outcome, ToolCallParams, ToolOutput};
use lil_testkit::files::write_file;
use lil_testkit::{FakeClock, RawPipe, SeqIds, TestApp, TestEnv, ensure_built};
use serde_json::{Value, json};

const GUID: &str = "{aaaaaaaa-0000-0000-0000-000000000001}";
const REPO_ID: &str = "5f1e00aa";
const FIRST: &str = "1111aaaa";
const SECOND: &str = "2222bbbb";
/// A failure deadline only (QA-031).
const DEADLINE: Duration = Duration::from_secs(60);
const DAY: Duration = Duration::from_secs(24 * 3600);

// ---------------------------------------------------------------------------------------------
// Log capture.
// ---------------------------------------------------------------------------------------------

/// Every log line of this test binary, its message and fields as text.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<String>>>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Captured {
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        struct Fields(String);
        impl tracing::field::Visit for Fields {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                self.0.push_str(&format!(" {}={value:?}", field.name()));
            }
        }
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
// The stand-in drive and restic.
// ---------------------------------------------------------------------------------------------

fn row(args: &[&str], stdout: &[String], exit: i32) -> Value {
    json!({"args_contain": args, "stdout": stdout, "exit": exit})
}

fn summary(id: &str, added: u64) -> String {
    json!({"message_type": "summary", "snapshot_id": id, "data_added": added}).to_string()
}

/// Every call succeeds: `init` reports [`REPO_ID`], a run's two passes their backups.
fn ok_rows() -> Vec<Value> {
    vec![
        row(
            &["init"],
            &[
                json!({"message_type": "initialized", "id": REPO_ID, "repository": "x"})
                    .to_string(),
            ],
            0,
        ),
        row(&["backup", "--parent"], &[summary(SECOND, 20)], 0),
        row(&["backup"], &[summary(FIRST, 100)], 0),
        row(&["forget"], &[], 0),
        row(&["prune"], &[], 0),
        row(&["check"], &[], 0),
        row(&["unlock"], &[], 0),
    ]
}

/// The drive, the stand-in's files and whether the drive is plugged in.
#[derive(Clone)]
struct Drive {
    root: PathBuf,
    script: PathBuf,
    log: PathBuf,
    mounted: Arc<AtomicBool>,
}

impl Drive {
    fn new(env: &TestEnv) -> Drive {
        let root = env.root().join("drive");
        lil_core::store::fsops::ensure_dir(&root).unwrap();
        let d = Drive {
            root,
            script: env.root().join("script.json"),
            log: env.root().join("calls.jsonl"),
            mounted: Arc::new(AtomicBool::new(true)),
        };
        d.script(&[]);
        d
    }

    /// The stand-in's script: `front`, then [`ok_rows`].
    fn script(&self, front: &[Value]) {
        let mut rows = front.to_vec();
        rows.extend(ok_rows());
        let mut used = self.script.clone().into_os_string();
        used.push(".used");
        #[allow(clippy::disallowed_methods)] // the test's own scratch file
        let _ = std::fs::remove_file(PathBuf::from(used));
        write_file(&self.script, Value::Array(rows).to_string().as_bytes());
    }

    fn setup(&self, env: &TestEnv) -> Setup {
        let (root, mounted) = (self.root.clone(), self.mounted.clone());
        Setup {
            facts: Facts {
                volumes: Arc::new(move || {
                    mounted
                        .load(Ordering::SeqCst)
                        .then(|| Volume {
                            guid: GUID.into(),
                            root: root.clone(),
                            label: "BLUE".into(),
                            disks: vec![9],
                            fixed: true,
                            free_bytes: 1 << 40,
                        })
                        .into_iter()
                        .collect()
                }),
                synced_by: Arc::new(|_: &Path| None),
                protected: Arc::new(|_: &Path| (Location::Local, vec![1])),
            },
            restic_exe: ensure_built().test_restic.clone(),
            lil_exe: env.root().join("bin").join("lil.exe"),
            restic_env: SecretEnv::none()
                .with(
                    "LIL_TEST_RESTIC_SCRIPT",
                    Secret::new(self.script.display().to_string()),
                )
                .with(
                    "LIL_TEST_RESTIC_LOG",
                    Secret::new(self.log.display().to_string()),
                ),
            drain_within: Duration::from_secs(30),
            restic_within: DEADLINE,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// An in-process core.
// ---------------------------------------------------------------------------------------------

/// The core's write gate is one per process, and a run's stage waits for every write under it:
/// the tests with a core take turns.
static ONE: Mutex<()> = Mutex::new(());

struct Fx {
    core: Option<CoreThread>,
    clock: Arc<FakeClock>,
    shared: Shared,
    drive: Drive,
    ws: PathBuf,
    env: TestEnv,
    _turn: std::sync::MutexGuard<'static, ()>,
}

impl Fx {
    fn new() -> Fx {
        let turn = ONE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let env = TestEnv::new();
        let ws = env.make_workspace("w");
        env.register_workspace(&ws, true);
        write_file(&ws.join("notes").join("a.txt"), b"a note");
        let drive = Drive::new(&env);
        let clock = FakeClock::new();
        let base = CoreConfig::for_env(env.env.clone()).expect("core config");
        let shared = base.backup.clone();
        let core = start_in_thread(CoreConfig {
            clock: clock.clone(),
            ids: Arc::new(SeqIds::new()),
            test_parent_pid: None,
            trusted: TrustedDirs {
                app_dirs: vec![ensure_built().dir.clone()],
                test_app: true,
                ..base.trusted.clone()
            },
            backup_setup: drive.setup(&env),
            ..base
        });
        Fx {
            core: Some(core),
            clock,
            shared,
            drive,
            ws,
            env,
            _turn: turn,
        }
    }

    fn app(&self) -> TestApp {
        TestApp::start(&self.env, Some(&self.ws), &["backups", "confirmations"])
    }

    fn cli(&self) -> RawPipe {
        let mut pipe = RawPipe::connect(&self.env);
        let hello = pipe.hello(json!({"workspace": self.env.workspace_id(&self.ws)}));
        assert_eq!(hello["result"]["caller_kind"], "cli", "{hello}");
        pipe
    }

    /// Stops the core, so its databases are closed.
    fn stop(&mut self) {
        drop(self.core.take());
    }
}

fn next_key() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("bk-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// Calls `name` from `app` with a confirmation the app approves: the answer of the retry with
/// the same key, and that key.
fn approved(app: &mut TestApp, name: &str, args: Value) -> (Value, String) {
    let key = next_key();
    let first = app.tool(name, args.clone(), Some(&key));
    assert_eq!(first["status"], "pending_confirmation", "{first}");
    let id = first["confirmation_id"].as_str().unwrap().to_string();
    let answered = app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
    (app.tool(name, args, Some(&key)), key)
}

/// The next `backup_changed` on `backups` that `app` gets, every event before it kept in
/// `seen`.
fn next_change(app: &mut TestApp, seen: &mut Vec<Value>) -> Value {
    loop {
        let event = app
            .next_event(DEADLINE)
            .expect("a backup_changed within the deadline");
        seen.push(event.clone());
        if event["topic"] == "backups" && event["data"]["kind"] == "backup_changed" {
            return event["data"].clone();
        }
    }
}

fn add_drive(app: &mut TestApp) -> Value {
    let (added, _) = approved(
        app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID}),
    );
    assert_eq!(added["status"], "ok", "{added}");
    added["structured"].clone()
}

/// Runs a backup from `app` and waits for its job's end: the job.
fn run_backup(app: &mut TestApp) -> Value {
    let submitted = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(submitted["status"], "ok", "{submitted}");
    let id = submitted["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    let waited = app.tool("job.wait", json!({"job_id": id, "timeout_s": 60}), None);
    assert_eq!(waited["status"], "ok", "{waited}");
    waited["structured"]["job"].clone()
}

fn status(app: &mut TestApp) -> Value {
    let out = app.tool("backup.status", json!({}), None);
    assert_eq!(out["status"], "ok", "{out}");
    out["structured"].clone()
}

/// Every file under `dir`, read whole.
fn files_under(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let path = e.path();
        if e.file_type().unwrap().is_dir() {
            files_under(&path, out);
        } else if let Ok(bytes) = std::fs::read(&path) {
            out.push((path, bytes));
        }
    }
}

fn contains(hay: &[u8], needle: &str) -> bool {
    hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

// ---------------------------------------------------------------------------------------------
// Tests over the pipe.
// ---------------------------------------------------------------------------------------------

/// The first drive: its confirmation's facts, its answer with the recovery sheet once, the
/// repository and marker on the drive, `backup_changed`; then that neither the password nor the
/// sheet's words are in any log line, event, answer kept for a retry, confirmation or job
/// record, or any file the suite keeps (its state databases included): only in the password's
/// entry.
#[test] // spec: OPS-050, OPS-078, CORE-109
fn the_first_drive_gives_the_sheet_once_and_nothing_keeps_the_password() {
    let logs = captured();
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();

    let before = status(&mut app);
    assert_eq!(before["state"], "none", "{before}");
    assert_eq!(
        before["line"],
        "No backups yet: your work exists only on this disk"
    );
    assert_eq!(before["destinations"], json!([]), "{before}");
    assert_eq!(before["running"], Value::Null, "{before}");
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    let drive = &listed["structured"]["candidates"][0];
    assert_eq!(drive["volume_guid"], GUID, "{listed}");
    assert_eq!(drive["label"], "BLUE");
    assert_eq!(drive["why_not"], Value::Null, "{listed}");

    // The confirmation's facts: the drive, the label it gets, a new password, a sheet to the
    // panel.
    let key = next_key();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let first = app.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(first["status"], "pending_confirmation", "{first}");
    let id = first["confirmation_id"].as_str().unwrap().to_string();
    let pending = app.call("app/confirmations.list", json!({"state": "pending"}));
    let facts = &pending["result"]["confirmations"][0]["facts"];
    assert_eq!(facts["volume_guid"], GUID, "{pending}");
    assert_eq!(facts["label"], "BLUE");
    assert_eq!(facts["new_password"], true);
    assert_eq!(facts["sheet_to"], "panel");
    let answered = app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
    let added = app.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(added["status"], "ok", "{added}");
    let out = &added["structured"];
    let dst = out["destination"]["id"].as_str().unwrap().to_string();
    assert!(dst.starts_with("dst_"), "{out}");
    assert_eq!(out["destination"]["label"], "BLUE");
    assert_eq!(out["destination"]["kind"], "drive");
    assert_eq!(out["destination"]["repo_id"], REPO_ID);
    assert_eq!(out["destination"]["volume_guid"], GUID);
    assert_eq!(
        out["destination"]["path"],
        format!("{BACKUPS_FOLDER}\\{REPO_ID}")
    );
    let grouped = out["recovery_sheet"]["password"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(grouped.len(), 52 + 12, "{grouped}");
    let text = out["recovery_sheet"]["text"].as_str().unwrap().to_string();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "LILITH backup recovery sheet");
    assert!(lines[1].starts_with("Made "), "{text}");
    assert_eq!(lines[2], format!("Password: {grouped}"));
    assert_eq!(lines.len(), 6, "{text}");

    // The password is the entry's, and the repository and marker are on the drive.
    let password = fx
        .shared
        .secrets
        .get(&entry(&dst))
        .unwrap()
        .expect("the entry");
    assert_eq!(password.expose(), grouped.replace(' ', ""));
    let repo = fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID);
    let marker: Value =
        serde_json::from_slice(&std::fs::read(repo.join(MARKER_FILE)).unwrap()).unwrap();
    assert_eq!(marker["id"], dst.as_str());
    assert_eq!(marker["repo_id"], REPO_ID);
    let left: Vec<_> = std::fs::read_dir(fx.drive.root.join(BACKUPS_FOLDER))
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(left, vec![std::ffi::OsString::from(REPO_ID)]);
    let changed = next_change(&mut app, &mut seen);
    assert_eq!(changed["state"], "none", "{changed}");
    let after = status(&mut app);
    let one = &after["destinations"][0];
    assert_eq!(one["id"], dst.as_str(), "{after}");
    assert_eq!(one["seen"], true);
    assert_eq!(one["pending_copies"], 0);
    assert_eq!(one["monthly_cost"], Value::Null);
    assert_eq!(one["protection"], "this PC");

    // A retry with the key gets the stored answer: no sheet.
    let replay = app.tool("backup.destination_add", args, Some(&key));
    assert_eq!(replay["status"], "ok", "{replay}");
    assert_eq!(
        replay["structured"]["recovery_sheet"],
        Value::Null,
        "{replay}"
    );
    assert_eq!(replay["structured"]["destination"], out["destination"]);

    // Nothing keeps the password or the sheet but the entry.
    let words = [
        password.expose().to_string(),
        grouped.clone(),
        lines[2].to_string(),
    ];
    let history = app.call("app/confirmations.list", json!({"state": "history"}));
    let jobs = app.tool("jobs.list", json!({}), None);
    drop(app);
    fx.stop();
    for line in logs.0.lock().unwrap().iter() {
        for w in &words {
            assert!(
                !line.contains(w.as_str()),
                "a log line holds a secret: {line}"
            );
        }
    }
    for text in seen
        .iter()
        .chain([&history, &jobs, &replay])
        .map(Value::to_string)
    {
        for w in &words {
            assert!(!text.contains(w.as_str()), "a secret in {text}");
        }
    }
    let mut files = Vec::new();
    files_under(fx.env.root(), &mut files);
    assert!(
        files.iter().any(|(p, _)| p.ends_with("state.db")),
        "the search covers the state databases"
    );
    for (path, bytes) in &files {
        for w in &words {
            assert!(!contains(bytes, w), "{} holds a secret", path.display());
        }
    }
}

/// A failed `restic init` leaves nothing: no folder on the drive, no record, no entry.
#[test] // spec: OPS-078
fn a_failed_add_is_undone() {
    let mut fx = Fx::new();
    fx.drive.script(&[row(&["init"], &[], 1)]);
    let mut app = fx.app();
    let (failed, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID, "label": "Blue drive"}),
    );
    assert_eq!(failed["status"], "error", "{failed}");
    assert_eq!(failed["error"]["code"], "backup.tool", "{failed}");
    assert!(!fx.drive.root.join(BACKUPS_FOLDER).exists());
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    assert!(
        fx.shared
            .secrets
            .get(&entry("dst_00000001"))
            .unwrap()
            .is_none()
    );

    // A folder that was there stays, empty or not, with what it holds.
    lil_core::store::fsops::ensure_dir(&fx.drive.root.join(BACKUPS_FOLDER)).unwrap();
    let (failed, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID}),
    );
    assert_eq!(failed["error"]["code"], "backup.tool", "{failed}");
    assert!(fx.drive.root.join(BACKUPS_FOLDER).is_dir());
    write_file(
        &fx.drive.root.join(BACKUPS_FOLDER).join("other").join("x"),
        b"kept",
    );
    let (failed, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID}),
    );
    assert_eq!(failed["error"]["code"], "backup.tool", "{failed}");
    let left: Vec<_> = std::fs::read_dir(fx.drive.root.join(BACKUPS_FOLDER))
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(left, vec![std::ffi::OsString::from("other")]);
    drop(app);
    fx.stop();
}

/// `backup.run` is a job: `backup_changed` when it starts and ends, its phases on the job,
/// the status after it `ok` with the backup's age; 7 days on `warning`, a drive unseen for 7
/// days `warning` with its own line, a failed run `failed`.
#[test] // spec: OPS-078, CORE-058
fn a_run_is_a_job_and_the_status_follows_it() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();
    add_drive(&mut app);
    next_change(&mut app, &mut seen);

    let job = run_backup(&mut app);
    assert_eq!(job["status"], "succeeded", "{job}");
    let started = next_change(&mut app, &mut seen);
    assert_eq!(started["state"], "running", "{started}");
    let mut last = started;
    while last["state"] == "running" {
        last = next_change(&mut app, &mut seen);
    }
    assert_eq!(last["state"], "ok", "{last}");
    assert_eq!(last["line"], "Backed up just now", "{last}");
    let s = status(&mut app);
    assert_eq!(s["state"], "ok", "{s}");
    assert_eq!(s["destinations"][0]["last_run"]["outcome"], "ok", "{s}");
    assert!(s["destinations"][0]["last_ok"].is_string(), "{s}");
    assert_eq!(
        job["result"]["structured"]["results"][0]["backup_id"], SECOND,
        "{job}"
    );

    fx.clock.advance(Duration::from_secs(3 * 3_600));
    assert_eq!(status(&mut app)["line"], "Backed up 3 hours ago");
    fx.clock.advance(8 * DAY);
    let s = status(&mut app);
    assert_eq!(s["state"], "warning", "{s}");
    assert_eq!(s["line"], "Not backed up for 8 days", "{s}");
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.clock.advance(7 * DAY);
    let s = status(&mut app);
    assert_eq!(s["line"], "Backup drive not seen for 7 days", "{s}");
    assert_eq!(s["destinations"][0]["seen"], false, "{s}");

    // A failed run.
    fx.drive.mounted.store(true, Ordering::SeqCst);
    fx.drive.script(&[row(&["backup"], &[], 1)]);
    let job = run_backup(&mut app);
    assert_eq!(job["status"], "failed", "{job}");
    let s = status(&mut app);
    assert_eq!(s["state"], "failed", "{s}");
    assert_eq!(
        s["line"],
        "Last backup failed: open the Backups panel to see why"
    );
    drop(app);
    fx.stop();
}

/// `backup.list` reads the drive's backups, newest first, the workspace from its tag.
#[test] // spec: OPS-078
fn the_list_is_newest_first() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let dst = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let snapshots = json!([
        {"id": "aaaa1111", "time": "2026-12-01T10:00:00.5+01:00", "tags": ["manual", "ws-0123456789abcdef"],
         "summary": {"total_files_processed": 3, "total_bytes_processed": 300}},
        {"id": "bbbb2222", "time": "2026-12-02T10:00:00Z", "tags": ["manual"]}
    ]);
    fx.drive
        .script(&[row(&["snapshots"], &[snapshots.to_string()], 0)]);
    let out = app.tool("backup.list", json!({"destination": dst}), None);
    assert_eq!(out["status"], "ok", "{out}");
    let backups = &out["structured"]["backups"];
    assert_eq!(backups[0]["id"], "bbbb2222", "{out}");
    assert_eq!(backups[1]["id"], "aaaa1111");
    assert_eq!(backups[1]["time"], "2026-12-01T09:00:00Z");
    assert_eq!(backups[1]["workspace"], "0123456789abcdef");
    assert_eq!(backups[1]["files"], 3);
    assert_eq!(backups[1]["bytes"], 300);
    assert_eq!(backups[0]["workspace"], Value::Null);
    let unknown = app.tool("backup.list", json!({"destination": "dst_ffffffff"}), None);
    assert_eq!(unknown["error"]["code"], "params.invalid", "{unknown}");
    fx.drive.mounted.store(false, Ordering::SeqCst);
    let missing = app.tool("backup.list", json!({"destination": dst}), None);
    assert_eq!(
        missing["error"]["code"], "backup.destination_missing",
        "{missing}"
    );
    drop(app);
    fx.stop();
}

/// A `cli` caller adds a drive too, its sheet to the terminal; the remove asks with the
/// destination's id and label, forgets the record and the entry, keeps the backups and sends
/// `backup_changed`.
#[test] // spec: OPS-078, CORE-109
fn the_cli_adds_and_a_remove_keeps_the_backups() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();
    let mut cli = fx.cli();
    let key = next_key();
    let args = json!({"kind": "drive", "volume_guid": GUID, "label": "Blue drive"});
    let first = cli.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(first["status"], "pending_confirmation", "{first}");
    let id = first["confirmation_id"].as_str().unwrap();
    let pending = app.call("app/confirmations.list", json!({"state": "pending"}));
    assert_eq!(
        pending["result"]["confirmations"][0]["facts"]["sheet_to"], "terminal",
        "{pending}"
    );
    let answered = app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
    let added = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(added["status"], "ok", "{added}");
    assert!(added["structured"]["recovery_sheet"]["text"].is_string());
    let dst = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(added["structured"]["destination"]["label"], "Blue drive");
    next_change(&mut app, &mut seen);

    let key = next_key();
    let first = app.tool("backup.destination_remove", json!({"id": dst}), Some(&key));
    let id = first["confirmation_id"].as_str().unwrap().to_string();
    let pending = app.call("app/confirmations.list", json!({"state": "pending"}));
    assert_eq!(
        pending["result"]["confirmations"][0]["facts"],
        json!({"id": dst, "label": "Blue drive"}),
        "{pending}"
    );
    app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    let removed = app.tool("backup.destination_remove", json!({"id": dst}), Some(&key));
    assert_eq!(removed["structured"], json!({"id": dst}), "{removed}");
    let changed = next_change(&mut app, &mut seen);
    assert_eq!(changed["state"], "none", "{changed}");
    assert!(fx.shared.secrets.get(&entry(&dst)).unwrap().is_none());
    assert!(
        fx.drive
            .root
            .join(BACKUPS_FOLDER)
            .join(REPO_ID)
            .join(MARKER_FILE)
            .exists()
    );
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    let run = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(run["error"]["code"], "backup.no_destination", "{run}");
    drop((app, cli));
    fx.stop();
}

// ---------------------------------------------------------------------------------------------
// The agent callers, on a dispatcher built here.
// ---------------------------------------------------------------------------------------------

fn session(caller: CallerKind) -> Arc<Session> {
    Arc::new(Session {
        id: "s_agent".into(),
        caller,
        non_interactive: false,
        workspace: None,
        capabilities: lil_protocol::CAPABILITIES
            .iter()
            .map(|c| (*c).to_string())
            .collect(),
        client_pid: 1,
        profile_id: None,
    })
}

/// Agents read the backup state and never start a backup or change the destinations:
/// `caller.not_allowed` with Appendix L's words, before anything runs or is asked.
#[tokio::test] // spec: CORE-108, OPS-078
async fn agents_read_but_never_start_or_change_backups() {
    let env = TestEnv::new();
    let drive = Drive::new(&env);
    let states = Arc::new(
        StateRegistry::open(&env.env, Arc::new(|what: &str| panic!("fatal: {what}"))).unwrap(),
    );
    let clock = FakeClock::new();
    let dyn_clock: Arc<dyn Clock> = clock.clone();
    let events = Arc::new(lil_core::events::EventBus::new(dyn_clock.clone()));
    let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new());
    let hub = lil_core::workspace::WorkspaceHub::new(
        env.env.clone(),
        states.clone(),
        events.clone(),
        dyn_clock.clone(),
        ids.clone(),
        lil_core::store::FailPoints::none(),
        Arc::new(lil_platform::fs::SystemProbe),
        lil_core::watch::WatchConfig::default(),
    );
    let mut reg = Registry::new();
    let backups = Backups::new(BackupParts {
        env: env.env.clone(),
        shared: Shared::for_env(&env.env),
        setup: drive.setup(&env),
        states: states.clone(),
        clock: dyn_clock.clone(),
        events: events.clone(),
        fp: lil_core::store::FailPoints::none(),
    });
    register_backup_tools(&mut reg, &backups);
    let confirm = Confirm::new(
        states.clone(),
        events.clone(),
        dyn_clock.clone(),
        ids.clone(),
        UiPresence::new(),
        Arc::new(NoNotificationPath),
        Duration::from_secs(30 * 60),
        McpConfirmation::Core,
        lil_core::store::FailPoints::none(),
    );
    confirm.presence().opened();
    let hooks = PipelineHooks {
        confirm: AgentConfirm::new(confirm.clone()),
        ..PipelineHooks::plan2()
    };
    let lifecycle = Lifecycle::new(dyn_clock.clone(), lil_core::lifecycle::IDLE_EXIT_AFTER);
    let dispatcher = Dispatcher::new(reg, hooks, states, events, hub, ids, dyn_clock, lifecycle);
    let call = |s: Arc<Session>, name: &str, args: Value| {
        let Value::Object(arguments) = args else {
            unreachable!()
        };
        dispatcher.call(
            s,
            ToolCallParams {
                name: name.into(),
                arguments,
                idempotency_key: Some(next_key()),
                trace_id: None,
            },
        )
    };
    fn code(out: &Outcome<ToolOutput>) -> (String, String) {
        match out {
            Outcome::Error { error } => (error.code.clone(), error.message.clone()),
            other => panic!("expected an error, got {other:?}"),
        }
    }
    for caller in [CallerKind::Mcp, CallerKind::Assistant] {
        let s = session(caller.clone());
        let read = call(s.clone(), "backup.status", json!({})).await;
        let Outcome::Ok(out) = read else {
            panic!("{caller}: {read:?}")
        };
        assert_eq!(out.structured["state"], "none");
        let read = call(s.clone(), "backup.destinations", json!({})).await;
        assert!(matches!(read, Outcome::Ok(_)), "{caller}: {read:?}");
        for (name, args) in [
            ("backup.run", json!({})),
            (
                "backup.destination_add",
                json!({"kind": "drive", "volume_guid": GUID}),
            ),
            ("backup.destination_remove", json!({"id": "dst_00000001"})),
        ] {
            let refused = call(s.clone(), name, args).await;
            assert_eq!(
                code(&refused),
                ("caller.not_allowed".to_string(), NOT_ALLOWED.to_string()),
                "{caller} {name}"
            );
        }
    }
    assert!(
        confirm
            .list(ListState::Pending, 50)
            .await
            .unwrap()
            .is_empty(),
        "no confirmation was made for an agent"
    );
    assert!(!drive.root.join(BACKUPS_FOLDER).exists());
    // `ui:*` and `cli` get past the caller rule (here to "no destination yet").
    for caller in [CallerKind::Cli, CallerKind::Ui("test".into())] {
        let out = call(session(caller), "backup.run", json!({})).await;
        assert_eq!(code(&out).0, "backup.no_destination");
    }
}

/// While a run is out: its status `running` with its phase and percent, another run or a remove
/// `backup.busy`; a cancelled run ends cancelled, lets the lock go, and the next run starts.
#[test] // spec: OPS-078, CORE-058
fn a_run_holds_the_lock_until_it_ends_or_is_cancelled() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();
    let dst = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    next_change(&mut app, &mut seen);
    let status_line = json!({"message_type": "status", "percent_done": 0.4}).to_string();
    let mut slow = row(
        &["backup"],
        &[
            status_line.clone(),
            status_line.clone(),
            status_line.clone(),
            status_line,
            summary(FIRST, 100),
        ],
        0,
    );
    slow["line_ms"] = json!(1_500);
    slow["times"] = json!(1);
    fx.drive.script(&[slow]);

    let submitted = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(submitted["status"], "ok", "{submitted}");
    let job = submitted["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    // Wait for restic's percent.
    let mut running = Value::Null;
    for _ in 0..100 {
        running = status(&mut app);
        if running["running"]["percent"] == 40 {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(running["state"], "running", "{running}");
    assert_eq!(running["line"], "Backing up… 40%", "{running}");
    assert_eq!(running["running"]["phase"], "backup", "{running}");
    assert_eq!(running["running"]["destination"], dst.as_str());
    let again = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(again["error"]["code"], "backup.busy", "{again}");
    let remove = app.tool(
        "backup.destination_remove",
        json!({"id": dst}),
        Some(&next_key()),
    );
    assert_eq!(remove["error"]["code"], "backup.busy", "{remove}");

    let cancelled = app.tool("job.cancel", json!({"job_id": job}), Some(&next_key()));
    assert_eq!(cancelled["status"], "ok", "{cancelled}");
    let waited = app.tool("job.wait", json!({"job_id": job, "timeout_s": 60}), None);
    assert_eq!(
        waited["structured"]["job"]["status"], "cancelled",
        "{waited}"
    );
    let after = status(&mut app);
    assert_eq!(after["running"], Value::Null, "{after}");
    assert_ne!(after["state"], "running", "{after}");
    let job = run_backup(&mut app);
    assert_eq!(job["status"], "succeeded", "{job}");
    drop(app);
    fx.stop();
}
