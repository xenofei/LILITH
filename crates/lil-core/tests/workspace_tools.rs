//! The workspace tools over the real pipe of an in-process core (ARCH-003, ARCH-090, ARCH-094,
//! ARCH-098, CORE-007, CORE-040, QA-003; owner decisions 1 and 2): `workspace.create`,
//! `workspace.set_default`, `suite.toml` writes and the `workspace.unsupported` hint; the LFS
//! baseline block, the pre-commit hook `workspace.create` installs, and that hook run by real
//! `git` (ARCH-086).
//!
//! Every workspace is under the test's `TestEnv` root, and every `suite.toml` is the test
//! channel's (QA-040). Volumes are faked through the core's `Probe` (Review Focus 4).
//! Wall-clock durations here are failure deadlines only, never measurements (QA-031).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lil_core::events::EventBus;
use lil_core::identity::TrustedDirs;
use lil_core::state::StateRegistry;
use lil_core::store::{FailPoints, StoreError, register_workspace};
use lil_core::tools::workspace_tools::{
    BROKEN_BLOCK_WARNING, LFS_BASELINE_V1, LFS_BEGIN, LFS_END, NETWORK_WARNING,
    NO_FILE_IDS_WARNING, PRE_COMMIT_V1,
};
use lil_core::workspace::{Access, WorkspaceHub, WorkspaceRef};
use lil_core::{CoreConfig, CoreThread, start_in_thread};
use lil_platform::fs::{FileIdentity, Probe, Share, SystemProbe, VolumeInfo};
use lil_platform::{Clock, Env};
use lil_testkit::files::{sha256_file, write_file};
use lil_testkit::{FakeClock, HandleHolder, RawPipe, SeqIds, TestApp, TestEnv, ensure_built};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};

/// A failure deadline only, never a measurement (QA-031).
const DEADLINE: Duration = Duration::from_secs(30);

/// The five `.gitignore` entries (Global Constraints, CORE-040).
const GITIGNORE: [&str; 5] = [
    ".lilith/",
    ".trash/",
    "inbox/*",
    "projects/*/assets/*/candidates/",
    "projects/*/assets/*/work/",
];

/// What the fake volume says.
#[derive(Debug, Clone)]
enum Volume {
    /// The real facts.
    Real,
    /// These facts.
    Facts(VolumeInfo),
    /// The facts can't be read.
    Unreadable,
    /// The real facts, and the folder carries `FILE_ATTRIBUTE_PINNED` (a synced folder).
    Pinned,
}

/// The real probe with a fake volume.
#[derive(Debug)]
struct FakeVolume(Mutex<Volume>);

impl FakeVolume {
    fn new() -> Arc<FakeVolume> {
        Arc::new(FakeVolume(Mutex::new(Volume::Real)))
    }

    fn set(&self, volume: Volume) {
        *self.0.lock().unwrap() = volume;
    }

    fn get(&self) -> Volume {
        self.0.lock().unwrap().clone()
    }
}

impl Probe for FakeVolume {
    fn identity(&self, path: &Path) -> io::Result<FileIdentity> {
        let mut id = SystemProbe.identity(path)?;
        if matches!(self.get(), Volume::Pinned) && path.is_dir() {
            id.attributes |= 0x0008_0000;
        }
        Ok(id)
    }

    fn volume_info(&self, path: &Path) -> io::Result<VolumeInfo> {
        match self.get() {
            Volume::Real | Volume::Pinned => SystemProbe.volume_info(path),
            Volume::Facts(info) => Ok(info),
            Volume::Unreadable => Err(io::Error::from_raw_os_error(1)),
        }
    }

    fn open_read(&self, path: &Path) -> io::Result<std::fs::File> {
        SystemProbe.open_read(path)
    }
}

fn facts(fs_name: &str, remote: bool, cloud_sync_root: bool) -> Volume {
    Volume::Facts(VolumeInfo {
        fs_name: fs_name.to_string(),
        remote,
        cloud_sync_root,
    })
}

/// An in-process core with the fake clock and ids, `probe` and `fp`.
fn core_with(env: &TestEnv, probe: Arc<dyn Probe>, fp: Arc<FailPoints>) -> CoreThread {
    start_in_thread(CoreConfig {
        clock: FakeClock::new(),
        ids: Arc::new(SeqIds::new()),
        test_parent_pid: None,
        probe,
        failpoints: fp,
        ..CoreConfig::for_env(env.env.clone()).expect("core config")
    })
}

fn core(env: &TestEnv) -> CoreThread {
    core_with(env, Arc::new(SystemProbe), FailPoints::none())
}

/// A fresh idempotency key.
fn key() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("ws-tools-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// A connection whose hello names no workspace.
fn none(env: &TestEnv) -> RawPipe {
    let mut pipe = RawPipe::connect(env);
    let hello = pipe.hello(json!({}));
    assert_eq!(hello["result"]["status"], "ok", "{hello}");
    pipe
}

/// A connection whose hello names the workspace `ws`, checked to succeed.
fn session(env: &TestEnv, ws: &Path) -> RawPipe {
    let mut pipe = RawPipe::connect(env);
    let hello = pipe.hello(json!({"workspace": env.workspace_id(ws)}));
    assert_eq!(hello["result"]["status"], "ok", "{hello}");
    pipe
}

fn arg(path: &Path) -> &str {
    path.to_str().expect("a UTF-8 test path")
}

fn create(pipe: &mut RawPipe, args: Value) -> Value {
    pipe.tool("workspace.create", args, Some(&key()))
}

fn canonical(path: &Path) -> PathBuf {
    let c = std::fs::canonicalize(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let text = c.to_string_lossy().into_owned();
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
}

fn same(a: &Path, b: &Path) -> bool {
    a.exists()
        && b.exists()
        && canonical(a)
            .to_string_lossy()
            .eq_ignore_ascii_case(&canonical(b).to_string_lossy())
}

/// Whether `ws` is registered in the test channel's `suite.toml`, and whether it is the
/// default.
fn registration(env: &TestEnv, ws: &Path) -> (bool, bool) {
    let (default, listed) = env.registered();
    (
        listed.iter().any(|p| same(p, ws)),
        default.is_some_and(|d| same(&d, ws)),
    )
}

fn lines(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .lines()
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect()
}

/// The workspace `ws` as the core resolves it.
fn workspace_ref(ws: &Path) -> WorkspaceRef {
    let raw = std::fs::canonicalize(ws).expect("canonicalize");
    WorkspaceRef {
        id: Env::workspace_hash(&raw),
        path: canonical(ws),
    }
}

/// Sends a `tools/call` without waiting for its response.
fn send_call(pipe: &mut RawPipe, id: u64, name: &str, args: Value, key: &str) {
    let request = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": {"name": name, "arguments": args, "idempotency_key": key},
    });
    pipe.send_line(&request.to_string());
}

/// The `result` of the response with `id`, reading past anything else.
fn response_for(pipe: &mut RawPipe, id: u64) -> Value {
    let deadline = Instant::now() + DEADLINE;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let line = pipe
            .read_line(left)
            .unwrap_or_else(|| panic!("no response to request {id} within {DEADLINE:?}"));
        let message: Value =
            serde_json::from_str(&line).unwrap_or_else(|e| panic!("not JSON ({e}): {line}"));
        if message["id"] == json!(id) {
            return message["result"].clone();
        }
    }
}

/// The state of the idempotency row `key` in `db`, read-only; `None` without one.
fn row_state(db: &Path, key: &str) -> Option<String> {
    let conn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    conn.query_row("SELECT state FROM idempotency WHERE key = ?1", [key], |r| {
        r.get(0)
    })
    .ok()
}

/// Waits (a failure deadline) until `db` holds a `running` row for `key`.
fn wait_for_running_row(db: &Path, key: &str) {
    let deadline = Instant::now() + DEADLINE;
    while row_state(db, key).as_deref() != Some("running") {
        assert!(
            Instant::now() < deadline,
            "no running row for {key:?} within {DEADLINE:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Whether another holder could take `ws`'s `core.lock` now.
fn lock_is_free(ws: &Path) -> bool {
    lil_core::store::fsops::lock_exclusive(&ws.join(".lilith").join("core.lock"))
        .unwrap()
        .is_some()
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("a tokio runtime")
}

// ---------------------------------------------------------------------------------------------
// workspace.create
// ---------------------------------------------------------------------------------------------

#[test] // spec: CORE-007, ARCH-098, ARCH-075, CORE-182
fn create_writes_layout_and_registers_last() {
    let env = TestEnv::with_label("Ünïcödé space");
    // `store.suite_toml=io`, once: the next attempt goes through.
    let fp = FailPoints::none();
    let failed = Arc::new(AtomicBool::new(false));
    let once = failed.clone();
    fp.on(
        "store.suite_toml",
        Box::new(move || {
            if once.swap(true, Ordering::SeqCst) {
                Ok(())
            } else {
                Err(io::Error::other("fail point store.suite_toml: io"))
            }
        }),
    );
    let _core = core_with(&env, Arc::new(SystemProbe), fp);
    let ws = env.root().join("Ünïcödé space ws");
    let mut pipe = none(&env);

    let first = create(&mut pipe, json!({"path": arg(&ws)}));
    assert_eq!(first["status"], "error", "{first}");
    assert_eq!(first["error"]["code"], "store.io", "{first}");
    assert!(failed.load(Ordering::SeqCst));
    // The folder has its files, lilith.yaml included, and isn't registered.
    for rel in [
        r"projects\gallery\project.yaml",
        r"projects\gallery\progress.md",
        ".gitignore",
        ".gitattributes",
        "lilith.yaml",
    ] {
        assert!(ws.join(rel).is_file(), "{rel} is missing");
    }
    assert_eq!(registration(&env, &ws), (false, false));
    assert!(
        lock_is_free(&ws),
        "the failed create still holds the workspace's core.lock"
    );
    let progress = std::fs::read_to_string(ws.join(r"projects\gallery\progress.md")).unwrap();
    assert!(progress.starts_with("# Gallery"), "{progress}");
    assert!(progress.contains("## Done"), "{progress}");
    // The default project is a gallery project named "Gallery" (CORE-182).
    let project = lines(&ws.join(r"projects\gallery\project.yaml"));
    for line in ["name: Gallery", "slug: gallery", "type: gallery"] {
        assert!(project.iter().any(|l| l == line), "{line}: {project:?}");
    }
    assert!(project.iter().any(|l| l == "status: active"), "{project:?}");
    let yaml = lines(&ws.join("lilith.yaml"));
    assert!(
        yaml.iter().any(|l| l == "name: Ünïcödé space ws"),
        "{yaml:?}"
    );

    // A retry adopts the folder and registers it, as the default (none is set).
    let yaml_hash = sha256_file(&ws.join("lilith.yaml"));
    let retry = create(&mut pipe, json!({"path": arg(&ws)}));
    assert_eq!(retry["status"], "ok", "{retry}");
    let s = &retry["structured"];
    assert_eq!(s["created"], false, "{retry}");
    assert_eq!(s["default"], true, "{retry}");
    assert_eq!(s["id"], json!(env.workspace_id(&ws)), "{retry}");
    assert_eq!(
        s["path"],
        json!(canonical(&ws).display().to_string()),
        "{retry}"
    );
    assert_eq!(sha256_file(&ws.join("lilith.yaml")), yaml_hash);
    assert_eq!(registration(&env, &ws), (true, true));
}

#[test] // spec: ARCH-003, CORE-007
fn create_adopts_an_existing_workspace_writing_only_its_id() {
    let env = TestEnv::new();
    let ws = env.make_workspace("Ünïcödé adopted");
    let before = std::fs::read_to_string(ws.join("lilith.yaml")).unwrap();
    let _core = core(&env);
    let mut pipe = none(&env);

    let out = create(&mut pipe, json!({"path": arg(&ws), "default": false}));
    assert_eq!(out["status"], "ok", "{out}");
    assert_eq!(out["structured"]["created"], false, "{out}");
    assert_eq!(out["structured"]["default"], false, "{out}");
    // The only write: the workspace id (QA-038), its path's hash, added as a line.
    let id = lil_platform::Env::workspace_hash(&std::fs::canonicalize(&ws).unwrap());
    assert_eq!(
        std::fs::read_to_string(ws.join("lilith.yaml")).unwrap(),
        format!("{before}{}", lil_testkit::workspace::workspace_id_line(&id))
    );
    for absent in [".gitignore", ".gitattributes", "projects", ".lilith"] {
        assert!(!ws.join(absent).exists(), "{absent} was written");
    }
    assert_eq!(registration(&env, &ws), (true, false));
}

#[test] // spec: ARCH-003, CORE-007
fn create_writes_only_lilith_yaml_and_adopts_a_legacy_workspace() {
    use lil_platform::names::{LEGACY_WORKSPACE_DIR, LEGACY_WORKSPACE_FILE, WORKSPACE_FILE};
    let env = TestEnv::new();
    let _core = core(&env);
    let mut pipe = none(&env);

    // A new workspace gets only the new file, and no legacy folder.
    let fresh = env.root().join("fresh");
    let out = create(&mut pipe, json!({"path": arg(&fresh), "default": false}));
    assert_eq!(out["structured"]["created"], true, "{out}");
    assert!(fresh.join(WORKSPACE_FILE).is_file());
    for absent in [LEGACY_WORKSPACE_FILE, LEGACY_WORKSPACE_DIR] {
        assert!(!fresh.join(absent).exists(), "{absent} was written");
    }

    // A legacy workspace is adopted as it is: registered, nothing written or renamed.
    let legacy = env.make_legacy_workspace("legacy");
    let before = sha256_file(&legacy.join(LEGACY_WORKSPACE_FILE));
    let out = create(&mut pipe, json!({"path": arg(&legacy), "default": false}));
    assert_eq!(out["status"], "ok", "{out}");
    assert_eq!(out["structured"]["created"], false, "{out}");
    assert_eq!(sha256_file(&legacy.join(LEGACY_WORKSPACE_FILE)), before);
    for absent in [WORKSPACE_FILE, ".gitignore", "projects", ".lilith"] {
        assert!(!legacy.join(absent).exists(), "{absent} was written");
    }
    assert_eq!(registration(&env, &legacy), (true, false));

    // `workspace.set_default` accepts it too; serving it never creates the legacy folder.
    let out = pipe.tool_ok(
        "workspace.set_default",
        json!({"path": arg(&legacy)}),
        Some(&key()),
    );
    assert_eq!(out["id"], json!(env.workspace_id(&legacy)), "{out}");
    assert_eq!(registration(&env, &legacy), (true, true));
    let mut s = session(&env, &legacy);
    let query = s.tool_ok("assets.query", json!({}), None);
    assert_eq!(query["total"], 0, "{query}");
    assert_eq!(sha256_file(&legacy.join(LEGACY_WORKSPACE_FILE)), before);
    assert!(!legacy.join(WORKSPACE_FILE).exists());
    assert!(!legacy.join(LEGACY_WORKSPACE_DIR).exists());
}

#[test] // spec: ARCH-094, QA-040
fn create_refuses_nested_workspace_and_files() {
    let env = TestEnv::new();
    let outer = env.make_workspace("outer");
    env.register_workspace(&outer, true);
    let file = env.root().join("a file.txt");
    write_file(&file, b"not a folder\n");
    let _core = core(&env);
    let mut pipe = none(&env);

    let inner = outer.join("Ünïcödé inner");
    let nested = create(&mut pipe, json!({"path": arg(&inner)}));
    assert_eq!(nested["status"], "error", "{nested}");
    assert_eq!(
        nested["error"]["code"], "workspace.path_invalid",
        "{nested}"
    );
    assert!(
        nested["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("inside the registered workspace")),
        "{nested}"
    );
    assert!(!inner.exists(), "the nested folder was created");

    let refused = create(&mut pipe, json!({"path": arg(&file)}));
    assert_eq!(refused["status"], "error", "{refused}");
    assert_eq!(
        refused["error"]["code"], "workspace.path_invalid",
        "{refused}"
    );
    assert_eq!(std::fs::read(&file).unwrap(), b"not a folder\n");

    // Neither was registered.
    let (_, listed) = env.registered();
    assert_eq!(listed.len(), 1, "{listed:?}");
}

/// The nested check runs before anything is created, also when the new folder is spelled
/// another way than the registered one (here through a junction; on CI the temp folder's
/// short name `RUNNER~1` did the same): the part that exists is compared canonically.
#[test] // spec: ARCH-094, QA-040
fn create_refuses_a_nested_folder_spelled_through_a_link_without_creating_it() {
    let env = TestEnv::new();
    let outer = env.make_workspace("outer");
    env.register_workspace(&outer, true);
    let link = env.root().join("Ünïcödé link");
    junction(&link, &outer);
    let _core = core(&env);
    let mut pipe = none(&env);

    let inner = link.join("inner").join("deeper");
    let nested = create(&mut pipe, json!({"path": arg(&inner)}));
    assert_eq!(nested["status"], "error", "{nested}");
    assert_eq!(
        nested["error"]["code"], "workspace.path_invalid",
        "{nested}"
    );
    assert!(
        nested["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("inside the registered workspace")),
        "{nested}"
    );
    assert!(
        !outer.join("inner").exists(),
        "the nested folder was created"
    );
    let (_, listed) = env.registered();
    assert_eq!(listed.len(), 1, "{listed:?}");
}

/// A junction at `link` to the folder `target` (no privilege needed).
#[allow(clippy::disallowed_methods)]
fn junction(link: &Path, target: &Path) {
    lil_platform::fs::create_junction(link, target)
        .unwrap_or_else(|e| panic!("cannot create a junction at {}: {e}", link.display()));
}

#[test] // spec: CORE-041, ARCH-089
fn create_warns_on_network_or_cloud_volumes() {
    let env = TestEnv::new();
    let volume = FakeVolume::new();
    let _core = core_with(&env, volume.clone(), FailPoints::none());
    let mut pipe = none(&env);

    for (name, fake) in [
        ("network", facts("NTFS", true, false)),
        ("cloud", facts("NTFS", false, true)),
        ("pinned", Volume::Pinned),
    ] {
        volume.set(fake);
        let ws = env.root().join(name);
        let out = create(&mut pipe, json!({"path": arg(&ws)}));
        assert_eq!(out["status"], "ok", "{name}: {out}");
        let warnings = &out["structured"]["warnings"];
        assert_eq!(warnings, &json!([NETWORK_WARNING]), "{name}: {out}");
        assert!(ws.join("lilith.yaml").is_file(), "{name}");
    }
    // A local NTFS or ReFS folder has no warning.
    volume.set(facts("NTFS", false, false));
    let out = create(&mut pipe, json!({"path": arg(&env.root().join("local"))}));
    assert_eq!(out["structured"]["warnings"], json!([]), "{out}");
}

#[test] // spec: CORE-041, ARCH-089
fn create_on_a_fat_or_usb_volume_warns_and_succeeds() {
    let env = TestEnv::with_label("Ünïcödé space");
    let volume = FakeVolume::new();
    let _core = core_with(&env, volume.clone(), FailPoints::none());
    let mut pipe = none(&env);

    for (name, fake) in [
        ("fat", facts("FAT32", false, false)),
        ("usb", Volume::Unreadable),
    ] {
        volume.set(fake);
        let ws = env.root().join(format!("Ünïcödé {name}"));
        let out = create(&mut pipe, json!({"path": arg(&ws), "default": true}));
        assert_eq!(out["status"], "ok", "{name}: {out}");
        let s = &out["structured"];
        assert_eq!(s["created"], true, "{name}: {out}");
        assert_eq!(s["default"], true, "{name}: {out}");
        assert_eq!(s["warnings"], json!([NO_FILE_IDS_WARNING]), "{name}: {out}");

        // It opens and serves as a workspace without stable IDs.
        let mut a = session(&env, &ws);
        let wrote = a.tool_ok(
            "test.store_write",
            json!({"path": "notes/a.txt", "text": "Ünïcödé", "expect": "new"}),
            Some(&key()),
        );
        assert_eq!(wrote["sha256"].as_str().map(str::len), Some(64), "{wrote}");
        assert!(ws.join(r"notes\a.txt").is_file(), "{name}");
    }
}

#[test] // spec: CORE-040
fn create_writes_gitattributes_and_appends_to_an_existing_one() {
    let env = TestEnv::new();
    let _core = core(&env);
    let mut pipe = none(&env);

    // A folder with its own .gitattributes (CRLF) and .gitignore.
    let ws = env.root().join("has files");
    write_file(&ws.join(".gitattributes"), b"*.png binary\r\n*.psd -text");
    write_file(&ws.join(".gitignore"), b"/build\n.trash/\n");
    let out = create(&mut pipe, json!({"path": arg(&ws)}));
    assert_eq!(out["status"], "ok", "{out}");
    assert_eq!(
        std::fs::read_to_string(ws.join(".gitattributes")).unwrap(),
        format!(
            "*.png binary\r\n*.psd -text\r\nprojects/** -text\r\n{}",
            LFS_BASELINE_V1.replace('\n', "\r\n")
        )
    );
    let ignore = lines(&ws.join(".gitignore"));
    assert_eq!(&ignore[..2], ["/build", ".trash/"], "{ignore:?}");
    for entry in GITIGNORE {
        assert_eq!(
            ignore.iter().filter(|l| *l == entry).count(),
            1,
            "{entry}: {ignore:?}"
        );
    }

    // One that has the entry already keeps a single copy, and a new folder gets one.
    let ws = env.root().join("has entry");
    write_file(&ws.join(".gitattributes"), b"projects/** -text\n");
    let out = create(&mut pipe, json!({"path": arg(&ws)}));
    assert_eq!(out["status"], "ok", "{out}");
    assert_eq!(
        std::fs::read_to_string(ws.join(".gitattributes")).unwrap(),
        format!("projects/** -text\n{LFS_BASELINE_V1}")
    );
    let ws = env.root().join("new");
    create(&mut pipe, json!({"path": arg(&ws)}));
    assert_eq!(lines(&ws.join(".gitattributes"))[0], "projects/** -text");
}

// ---------------------------------------------------------------------------------------------
// workspace.set_default
// ---------------------------------------------------------------------------------------------

#[test] // spec: ARCH-090, CORE-007
fn set_default_registers_and_switches() {
    let env = TestEnv::with_label("Ünïcödé space");
    let a = env.make_workspace("a");
    let b = env.make_workspace("Ünïcödé b");
    env.register_workspace(&a, true);
    let _core = core(&env);
    let mut s_a = session(&env, &a);
    let mut admin = none(&env);
    let sub = admin.call("lil/subscribe", json!({"topics": ["workspace"]}));
    assert_eq!(sub["result"]["status"], "ok", "{sub}");

    // A folder without lilith.yaml is refused.
    let plain = env.root().join("plain");
    write_file(&plain.join("notes.txt"), b"x");
    let refused = admin.tool(
        "workspace.set_default",
        json!({"path": arg(&plain)}),
        Some(&key()),
    );
    assert_eq!(
        refused["error"]["code"], "workspace.path_invalid",
        "{refused}"
    );

    let out = admin.tool_ok(
        "workspace.set_default",
        json!({"path": arg(&b)}),
        Some(&key()),
    );
    assert_eq!(out["id"], json!(env.workspace_id(&b)), "{out}");
    assert_eq!(out["path"], json!(canonical(&b).display().to_string()));
    assert_eq!(registration(&env, &b), (true, true));
    assert_eq!(registration(&env, &a), (true, false));
    let event = admin
        .next_event(DEADLINE)
        .expect("a workspace event within the deadline");
    assert_eq!(event["topic"], "workspace", "{event}");
    assert_eq!(event["data"]["kind"], "default_changed", "{event}");
    assert_eq!(event["data"]["id"], json!(env.workspace_id(&b)), "{event}");

    // The old default's sessions are refused; the new default is served.
    let after = s_a.tool("test.echo", json!({"text": "x"}), None);
    assert_eq!(after["error"]["code"], "workspace.unsupported", "{after}");
    let mut s_b = session(&env, &b);
    s_b.tool_ok(
        "test.store_write",
        json!({"path": "notes/b.txt", "text": "b", "expect": "new"}),
        Some(&key()),
    );

    // Setting the default it already is changes nothing.
    let before = std::fs::read(env.env.suite_toml()).unwrap();
    admin.tool_ok(
        "workspace.set_default",
        json!({"path": arg(&b)}),
        Some(&key()),
    );
    assert_eq!(std::fs::read(env.env.suite_toml()).unwrap(), before);
}

/// `workspace.set_default` runs `workspace.create`'s volume check and returns its warnings,
/// always as a list (Review Focus 4).
#[test] // spec: CORE-041, ARCH-089
fn set_default_warns_on_network_or_cloud_volumes() {
    let env = TestEnv::new();
    let volume = FakeVolume::new();
    let _core = core_with(&env, volume.clone(), FailPoints::none());
    let mut pipe = none(&env);

    for (name, fake) in [
        ("network", facts("NTFS", true, false)),
        ("cloud", facts("NTFS", false, true)),
        ("pinned", Volume::Pinned),
    ] {
        volume.set(fake);
        let ws = env.make_workspace(name);
        let out = pipe.tool_ok(
            "workspace.set_default",
            json!({"path": arg(&ws)}),
            Some(&key()),
        );
        assert_eq!(out["warnings"], json!([NETWORK_WARNING]), "{name}: {out}");
        assert_eq!(registration(&env, &ws), (true, true), "{name}");
    }
    volume.set(facts("FAT32", false, false));
    let fat = env.make_workspace("fat");
    let out = pipe.tool_ok(
        "workspace.set_default",
        json!({"path": arg(&fat)}),
        Some(&key()),
    );
    assert_eq!(out["warnings"], json!([NO_FILE_IDS_WARNING]), "{out}");
    // A local NTFS or ReFS folder has none, and says so with an empty list.
    volume.set(facts("NTFS", false, false));
    let local = env.make_workspace("local");
    let out = pipe.tool_ok(
        "workspace.set_default",
        json!({"path": arg(&local)}),
        Some(&key()),
    );
    assert_eq!(out["warnings"], json!([]), "{out}");
}

#[test] // spec: ARCH-028, ARCH-090
fn set_default_closes_the_old_workspace() {
    let env = TestEnv::new();
    let a = env.make_workspace("a");
    let b = env.make_workspace("b");
    env.register_workspace(&a, true);
    env.register_workspace(&b, false);
    let core = core(&env);
    let db = env.workspace_local_dir(&a).join("state.db");

    // A call in `a` holds it across the switch.
    let mut s_a = session(&env, &a);
    let k = key();
    send_call(&mut s_a, 900, "test.block", json!({"gate": "held"}), &k);
    wait_for_running_row(&db, &k);
    let mut admin = none(&env);
    admin.tool_ok(
        "workspace.set_default",
        json!({"path": arg(&b)}),
        Some(&key()),
    );
    assert!(!lock_is_free(&a), "a call still holds the old workspace");

    // Once that call ends, the old workspace's watcher, index and core.lock are let go of.
    core.core().test_gates().open("held");
    let done = response_for(&mut s_a, 900);
    assert_eq!(done["status"], "ok", "{done}");
    assert_eq!(row_state(&db, &k).as_deref(), Some("done"));

    // A second hub can take the old workspace's core.lock.
    let rt = runtime();
    let states = Arc::new(
        StateRegistry::open(&env.env, Arc::new(|what: &str| panic!("fatal: {what}")))
            .expect("a second state registry"),
    );
    let clock: Arc<dyn Clock> = FakeClock::new();
    let hub = WorkspaceHub::new(
        env.env.clone(),
        states.clone(),
        Arc::new(EventBus::new(clock.clone())),
        clock,
        Arc::new(SeqIds::new()),
        FailPoints::none(),
        Arc::new(SystemProbe),
        lil_core::watch::WatchConfig::default(),
    );
    let open = rt.block_on(hub.open(&workspace_ref(&a))).expect("the open");
    assert_eq!(open.access, Access::ReadWrite);
    drop(open);
    rt.block_on(hub.close_all());
    states.close();
}

/// Two switches at once are told in the order `suite.toml` took them, and the second's workspace
/// ends open and the default. The first is held as its registration is written; the second goes
/// back to the old default, which it would still read as the default, and say nothing, if it
/// didn't wait for the first. A create that makes its workspace the default waits the same way.
#[test] // spec: ARCH-032, ARCH-090
fn switches_at_once_are_told_in_order_and_the_last_one_stays_open() {
    let env = TestEnv::new();
    let (a, b) = (env.make_workspace("a"), env.make_workspace("b"));
    env.register_workspace(&a, true);
    env.register_workspace(&b, false);
    let fp = FailPoints::none();
    let core = core_with(&env, Arc::new(SystemProbe), fp.clone());
    // The hub's own write of a workspace's id into `suite.toml` comes with its open: done first.
    session(&env, &a).tool_ok("test.echo", json!({"text": "x"}), None);
    let hub = core.core().hub().clone();
    let mut watcher = none(&env);
    let sub = watcher.call("lil/subscribe", json!({"topics": ["workspace"]}));
    assert_eq!(sub["result"]["status"], "ok", "{sub}");
    let mut told = || {
        let event = watcher.next_event(DEADLINE).expect("a workspace event");
        assert_eq!(event["data"]["kind"], "default_changed", "{event}");
        event["data"]["path"].as_str().unwrap().to_string()
    };
    let shown = |ws: &Path| canonical(ws).display().to_string();
    let new = env.root().join("new");
    // How many `workspace.set_default` calls have come to where they wait for another switch.
    let waiting = Arc::new(AtomicU64::new(0));
    {
        let waiting = waiting.clone();
        fp.on(
            "workspace.before_switch",
            Box::new(move || {
                waiting.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }),
        );
    }

    for (first, first_args) in [
        ("workspace.set_default", json!({"path": arg(&b)})),
        (
            "workspace.create",
            json!({"path": arg(&new), "default": true}),
        ),
    ] {
        // Only the first write of `suite.toml` from here is held.
        let (held, go) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
        {
            let (held, go) = (held.clone(), go.clone());
            fp.on(
                "store.suite_toml",
                Box::new(move || {
                    if held.fetch_add(1, Ordering::SeqCst) == 0 {
                        tokio::task::block_in_place(|| {
                            let until = Instant::now() + DEADLINE;
                            while go.load(Ordering::SeqCst) == 0 && Instant::now() < until {
                                std::thread::sleep(Duration::from_millis(5));
                            }
                        });
                    }
                    Ok(())
                }),
            );
        }
        let mut one = none(&env);
        send_call(&mut one, 1, first, first_args, &key());
        let until = Instant::now() + DEADLINE;
        while held.load(Ordering::SeqCst) == 0 {
            assert!(Instant::now() < until, "{first}: its registration starts");
            std::thread::sleep(Duration::from_millis(5));
        }
        // The first is past that point, or never comes to it: the next there is the second.
        let before = waiting.load(Ordering::SeqCst);
        let mut two = none(&env);
        send_call(
            &mut two,
            2,
            "workspace.set_default",
            json!({"path": arg(&a)}),
            &key(),
        );
        // From there the second goes straight into the wait, or reads the default if nothing holds
        // it: far less than the first still has to do before `suite.toml` names another one.
        let until = Instant::now() + DEADLINE;
        while waiting.load(Ordering::SeqCst) == before {
            assert!(Instant::now() < until, "{first}: the second call comes");
            std::thread::sleep(Duration::from_millis(5));
        }
        go.store(1, Ordering::SeqCst);
        for (pipe, id) in [(&mut one, 1), (&mut two, 2)] {
            let answer = response_for(pipe, id);
            assert_eq!(answer["status"], "ok", "{first}: {answer}");
        }
        let target = if first == "workspace.create" {
            &new
        } else {
            &b
        };
        assert_eq!([told(), told()], [shown(target), shown(&a)], "{first}");
        assert_eq!(registration(&env, &a), (true, true), "{first}");
        assert_eq!(hub.default_id(), Some(env.workspace_id(&a)), "{first}");
        session(&env, &a).tool_ok("test.echo", json!({"text": "x"}), None);
        let open: Vec<String> = hub.opened().iter().map(|o| o.ws.id.clone()).collect();
        assert_eq!(open, [env.workspace_id(&a)], "{first}: only the default");
    }
}

/// The old default is let go of too when its folder can't be found any more, so that it counts as
/// no default: its `core.lock` is free after the switch.
#[test] // spec: ARCH-028, ARCH-090
fn set_default_closes_an_old_workspace_whose_folder_is_gone() {
    let env = TestEnv::new();
    let (a, b) = (env.make_workspace("a"), env.make_workspace("b"));
    env.register_workspace(&a, true);
    let core = core(&env);
    drop(session(&env, &a));
    let hub = core.core().hub().clone();
    let until = |what: &str, done: &dyn Fn() -> bool| {
        let deadline = Instant::now() + DEADLINE;
        while !done() {
            assert!(Instant::now() < deadline, "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    until("the default opens", &|| !hub.opened().is_empty());
    // An open workspace's folder can't be moved away here, so `suite.toml` names one that isn't.
    env.suite_toml_set(&format!("default_workspace = '{}'", arg(&a.join("gone"))));

    let mut admin = none(&env);
    let args = json!({"path": arg(&b)});
    admin.tool_ok("workspace.set_default", args, Some(&key()));
    // The core's own start may still hold it for a moment.
    until("the old workspace is let go of", &|| lock_is_free(&a));
}

/// Carry (Task 7): a workspace the hub let go of while a call held it, opened again in the
/// same core, is taken back as it is: its running idempotency rows are never released, so a
/// retry of the in-flight call doesn't run it twice.
#[test] // spec: ARCH-028, CORE-016
fn reopening_a_workspace_still_in_use_keeps_its_running_rows() {
    let env = TestEnv::new();
    let a = env.make_workspace("a");
    let b = env.make_workspace("b");
    env.register_workspace(&a, true);
    env.register_workspace(&b, false);
    let core = core(&env);
    let db = env.workspace_local_dir(&a).join("state.db");

    let mut s_a = session(&env, &a);
    let k = key();
    let args = json!({"gate": "reopen"});
    send_call(&mut s_a, 901, "test.block", args.clone(), &k);
    wait_for_running_row(&db, &k);

    // Away and back while the call runs.
    let mut admin = none(&env);
    for ws in [&b, &a] {
        admin.tool_ok(
            "workspace.set_default",
            json!({"path": arg(ws)}),
            Some(&key()),
        );
    }
    // A new session's call opens `a` again in this core.
    let mut s_a2 = session(&env, &a);
    s_a2.tool_ok("test.echo", json!({"text": "reopened"}), None);
    assert_eq!(
        row_state(&db, &k).as_deref(),
        Some("running"),
        "the reopen released this core's own in-flight row"
    );
    let busy = s_a2.tool("test.block", args.clone(), Some(&k));
    assert_eq!(busy["error"]["code"], "idempotency.in_progress", "{busy}");

    core.core().test_gates().open("reopen");
    let done = response_for(&mut s_a, 901);
    assert_eq!(done["structured"]["executions"], 1, "{done}");
    let replay = s_a2.tool_ok("test.block", args, Some(&k));
    assert_eq!(replay["executions"], 1, "the retry ran the tool again");
}

// ---------------------------------------------------------------------------------------------
// suite.toml and the unsupported hint
// ---------------------------------------------------------------------------------------------

#[tokio::test] // spec: CORE-007, ARCH-076
async fn suite_toml_keeps_comments_and_unknown_keys_and_is_hash_checked() {
    let env = TestEnv::with_label("Ünïcödé space");
    let suite = env.env.suite_toml();
    write_file(&suite, b"# my note\n[caps]\nmonthly_usd = 50\n");
    let ws = env.make_workspace("Ünïcödé one");

    // Between the read and the replace another writer adds a table, once.
    let fp = FailPoints::none();
    let (changed, file) = (Arc::new(AtomicBool::new(false)), suite.clone());
    let once = changed.clone();
    fp.on(
        "store.suite_toml",
        Box::new(move || {
            if !once.swap(true, Ordering::SeqCst) {
                let mut text = std::fs::read_to_string(&file)?;
                text.push_str("\n[other]\nkey = \"outside\"\n");
                write_file(&file, text.as_bytes());
            }
            Ok(())
        }),
    );
    let written = register_workspace(&env.env, &canonical(&ws), true, &fp)
        .await
        .expect("register");
    assert!(written);
    assert!(changed.load(Ordering::SeqCst));
    let text = std::fs::read_to_string(&suite).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines.contains(&"# my note"), "{text}");
    assert!(
        lines
            .windows(2)
            .any(|w| w == ["[caps]", "monthly_usd = 50"]),
        "{text}"
    );
    assert!(
        lines
            .windows(2)
            .any(|w| w == ["[other]", "key = \"outside\""]),
        "the outside edit was lost:\n{text}"
    );
    assert_eq!(registration(&env, &ws), (true, true));
    // No temporary or backup file is left beside it.
    let leftovers: Vec<String> = std::fs::read_dir(suite.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(".lil-"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");

    // Registering it again, spelled differently, changes nothing (ruling Q6).
    let upper = PathBuf::from(canonical(&ws).display().to_string().to_uppercase());
    let again = register_workspace(&env.env, &upper, true, &FailPoints::none())
        .await
        .expect("register again");
    assert!(!again);
    assert_eq!(std::fs::read_to_string(&suite).unwrap(), text);

    // A file that keeps changing under every attempt is not written.
    let restless = FailPoints::none();
    let (file, n) = (suite.clone(), Arc::new(AtomicU64::new(0)));
    let count = n.clone();
    restless.on(
        "store.suite_toml",
        Box::new(move || {
            let i = count.fetch_add(1, Ordering::SeqCst);
            let mut text = std::fs::read_to_string(&file)?;
            text.push_str(&format!("# outside {i}\n"));
            write_file(&file, text.as_bytes());
            Ok(())
        }),
    );
    let two = env.make_workspace("two");
    let refused = register_workspace(&env.env, &canonical(&two), false, &restless)
        .await
        .expect_err("a restless suite.toml was written");
    assert!(
        matches!(refused, StoreError::HashConflict { .. }),
        "{refused:?}"
    );
    assert_eq!(n.load(Ordering::SeqCst), 2, "one re-read, no more");
    assert_eq!(registration(&env, &two), (false, false));
    let text = std::fs::read_to_string(&suite).unwrap();
    assert!(text.ends_with("# outside 0\n# outside 1\n"), "{text}");
}

/// A fail point hook that writes `text` to `file` the first time it runs.
fn write_once(file: &Path, text: &'static str) -> Box<dyn Fn() -> io::Result<()> + Send + Sync> {
    let (file, done) = (file.to_path_buf(), AtomicBool::new(false));
    Box::new(move || {
        if !done.swap(true, Ordering::SeqCst) {
            write_file(&file, text.as_bytes());
        }
        Ok(())
    })
}

/// The names in `suite.toml`'s folder that contain `part`.
fn beside(suite: &Path, part: &str) -> Vec<String> {
    std::fs::read_dir(suite.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains(part))
        .collect()
}

/// Two outside saves race one write: X lands after the hash check and before the replace
/// (so the backup holds X and is put back), and Y lands after the replace and before the
/// put-back (so the put-back's second backup holds Y, not this core's bytes). X ends up under
/// the name, and Y is kept beside it as a conflict copy, never deleted (Task 6's C1 rule).
#[tokio::test] // spec: CORE-007, ARCH-074
async fn suite_toml_put_back_keeps_a_second_outside_save() {
    let env = TestEnv::new();
    let suite = env.env.suite_toml();
    write_file(&suite, b"# base\n");
    let ws = env.make_workspace("raced");
    let fp = FailPoints::none();
    fp.on("store.replace", write_once(&suite, "# X\n"));
    fp.on("store.after_replace", write_once(&suite, "# Y\n"));

    let refused = register_workspace(&env.env, &canonical(&ws), true, &fp)
        .await
        .expect_err("the raced write succeeded");
    let StoreError::HashConflict { kept, .. } = &refused else {
        panic!("expected store.hash_conflict, got {refused:?}");
    };
    assert_eq!(std::fs::read_to_string(&suite).unwrap(), "# X\n");
    let copies = beside(&suite, ".lil-conflict-");
    assert_eq!(copies.len(), 1, "{copies:?}");
    assert!(
        copies[0].starts_with("suite.toml.lil-conflict-"),
        "{copies:?}"
    );
    let copy = suite.parent().unwrap().join(&copies[0]);
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), "# Y\n");
    assert_eq!(
        kept.iter()
            .map(|k| k.as_str().to_string())
            .collect::<Vec<_>>(),
        copies
    );
    let error = refused.to_error("t");
    assert_eq!(error.code, "store.hash_conflict");
    assert_eq!(error.data.unwrap()["kept"], json!(copies));
    assert!(beside(&suite, ".lil-tmp-").is_empty());
    assert!(beside(&suite, ".lil-bak-").is_empty());
}

/// A failure after the replace leaves the replaced version in the backup, and the error names
/// that backup (it is never deleted unchecked).
#[tokio::test] // spec: CORE-007, ARCH-074
async fn suite_toml_failure_after_the_replace_names_the_backup() {
    let env = TestEnv::new();
    let suite = env.env.suite_toml();
    write_file(&suite, b"# before\n");
    let ws = env.make_workspace("stopped");
    let fp = FailPoints::none();
    fp.on(
        "store.after_replace",
        Box::new(|| Err(io::Error::other("fail point store.after_replace: io"))),
    );
    let refused = register_workspace(&env.env, &canonical(&ws), true, &fp)
        .await
        .expect_err("the stopped write succeeded");
    let StoreError::Io { path, .. } = &refused else {
        panic!("expected store.io naming the backup, got {refused:?}");
    };
    let backups = beside(&suite, ".lil-bak-");
    assert_eq!(backups.len(), 1, "{backups:?}");
    assert!(path.ends_with(&backups[0]), "{path} vs {backups:?}");
    let backup = suite.parent().unwrap().join(&backups[0]);
    assert_eq!(std::fs::read_to_string(&backup).unwrap(), "# before\n");
    assert_eq!(
        registration(&env, &ws),
        (true, true),
        "the new version is in place"
    );
    let error = refused.to_error("t");
    assert_eq!(error.code, "store.io");
    assert!(error.message.contains(&backups[0]), "{}", error.message);
}

#[tokio::test] // spec: CORE-007
async fn first_suite_toml_is_created_new() {
    let env = TestEnv::new();
    let suite = env.env.suite_toml();
    assert!(!suite.exists());
    let ws = env.make_workspace("first");
    assert!(
        register_workspace(&env.env, &canonical(&ws), false, &FailPoints::none())
            .await
            .unwrap()
    );
    assert_eq!(registration(&env, &ws), (true, false));
}

/// `workspaces.list` (APP-006; Appendix G "Session and listing tools"): the default first, then
/// each registered workspace once in `suite.toml`'s order, a folder that is gone `missing`, the
/// workspace file's `name` when it has one, and `served` on the one this core serves. A session
/// without a workspace may call it, and it writes nothing.
#[test] // spec: APP-006, ARCH-090
fn workspaces_list_marks_the_default_and_the_served_one() {
    let env = TestEnv::with_label("Ünïcödé space");
    let legacy = env.make_legacy_workspace("old");
    let a = env.make_workspace("Ünïcödé a");
    let unnamed = env.root().join("ws-unnamed");
    write_file(&unnamed.join("lilith.yaml"), b"created: 2026-10-01\n");
    let gone = env.root().join("ws-gone");
    env.register_workspace(&legacy, false);
    env.register_workspace(&a, true);
    env.register_workspace(&gone, false);
    // The default again, spelled in another case: still listed once.
    env.register_workspace(&PathBuf::from(arg(&a).to_uppercase()), false);
    env.register_workspace(&unnamed, false);
    let _core = core(&env);
    // A session's first call opens `a`, which records its id in suite.toml (QA-038); the
    // listing itself writes nothing.
    let mut in_a = session(&env, &a);
    in_a.tool_ok("workspaces.list", json!({}), None);
    let before = std::fs::read(env.env.suite_toml()).unwrap();

    let entry = |ws: &Path, name: Option<&str>, default: bool| {
        let mut e = json!({"id": env.workspace_id(ws), "path": canonical(ws).display().to_string(),
                           "default": default, "served": default, "missing": false});
        if let Some(name) = name {
            e["name"] = json!(name);
        }
        e
    };
    let absolute = std::path::absolute(&gone).unwrap();
    let expected = json!({"workspaces": [
        entry(&a, Some("Ünïcödé a"), true),
        entry(&legacy, Some("old"), false),
        {"id": Env::workspace_hash(&absolute), "path": arg(&gone), "default": false,
         "served": false, "missing": true},
        entry(&unnamed, None, false),
    ]});
    for mut pipe in [in_a, none(&env)] {
        let listed = pipe.tool_ok("workspaces.list", json!({}), None);
        assert_eq!(listed, expected);
    }
    assert_eq!(std::fs::read(env.env.suite_toml()).unwrap(), before);

    // A default whose folder is gone is still marked the default, and nothing is served.
    let other = TestEnv::new();
    let gone = other.root().join("ws-gone");
    other.register_workspace(&gone, true);
    let _other_core = core(&other);
    let listed = none(&other).tool_ok("workspaces.list", json!({}), None);
    assert_eq!(
        listed,
        json!({"workspaces": [{"id": Env::workspace_hash(&std::path::absolute(&gone).unwrap()),
                               "path": arg(&gone), "default": true, "served": false,
                               "missing": true}]})
    );

    // Review M5: a file at a registered path is the wrong type, not missing.
    let third = TestEnv::new();
    let file = third.root().join("ws-file");
    write_file(&file, b"not a folder");
    third.register_workspace(&file, false);
    let _third_core = core(&third);
    let listed = none(&third).tool_ok("workspaces.list", json!({}), None);
    assert_eq!(
        listed,
        json!({"workspaces": [{"id": Env::workspace_hash(&std::fs::canonicalize(&file).unwrap()),
                               "path": canonical(&file).display().to_string(),
                               "default": false, "served": false, "missing": false,
                               "problem": "not_a_folder"}]})
    );
    // Review M4: a suite.toml that isn't valid is an error, not an empty list.
    write_file(
        &third.env.suite_toml(),
        b"[[workspaces]
path = ",
    );
    let refused = none(&third).tool("workspaces.list", json!({}), None);
    assert_eq!(refused["error"]["code"], "store.io", "{refused}");
}

// ---------------------------------------------------------------------------------------------
// The workspace id in lilith.yaml and suite.toml (QA-038)
// ---------------------------------------------------------------------------------------------

/// Renames `from` to `to` as an outside program would (moving a workspace folder).
#[allow(clippy::disallowed_methods)]
fn move_outside(from: &Path, to: &Path) {
    std::fs::rename(from, to)
        .unwrap_or_else(|e| panic!("{} -> {}: {e}", from.display(), to.display()));
}

/// A move of the folder `from` to `to` as an outside program tries it, which may fail.
#[allow(clippy::disallowed_methods)] // the test is the outside program
fn try_move(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::rename(from, to)
}

/// The `[[workspaces]]` entries of the test channel's `suite.toml`, as `(path, id)`.
fn entries(env: &TestEnv) -> Vec<(String, Option<String>)> {
    let text = std::fs::read_to_string(env.env.suite_toml()).unwrap();
    lil_schema::SuiteToml::parse(&text)
        .unwrap()
        .workspaces
        .iter()
        .map(|w| (w.path.clone(), w.id().map(str::to_string)))
        .collect()
}

/// The path hash of the folder `ws` (`Env::workspace_hash` of its canonical path).
fn path_hash(ws: &Path) -> String {
    Env::workspace_hash(&std::fs::canonicalize(ws).unwrap())
}

#[test] // spec: QA-038, CORE-007
fn create_writes_the_workspace_id_into_lilith_yaml_and_suite_toml() {
    let env = TestEnv::with_label("Ünïcödé space");
    let _core = core(&env);
    let mut pipe = none(&env);
    let ws = env.root().join("Ünïcödé fresh");
    let out = create(&mut pipe, json!({"path": arg(&ws)}));
    assert_eq!(out["status"], "ok", "{out}");
    let id = path_hash(&ws);
    assert_eq!(out["structured"]["id"], json!(id), "{out}");
    let yaml = std::fs::read_to_string(ws.join("lilith.yaml")).unwrap();
    assert!(
        yaml.contains(&lil_testkit::workspace::workspace_id_line(&id)),
        "{yaml}"
    );
    assert_eq!(env.workspace_id(&ws), id);
    assert_eq!(
        entries(&env),
        [(canonical(&ws).display().to_string(), Some(id))]
    );
}

/// Ruling R4: a workspace moved on its volume keeps its id, its single registration (the
/// default stays the default), its local folder and its sessions; a second move is
/// recognised through the id recorded in `suite.toml`. Every edit of `suite.toml` keeps its
/// comments and other tables byte for byte.
#[test] // spec: QA-038, ARCH-097, CORE-007
fn a_moved_workspace_keeps_its_id_registration_and_local_folder() {
    let env = TestEnv::with_label("Ünïcödé space");
    let caps = "# my suite\n[caps]\n# a hand note\nmonthly = \"40.00\" # cap\n";
    write_file(&env.env.suite_toml(), caps.as_bytes());
    let first = env.make_workspace("Ünïcödé moved");
    let id = path_hash(&first);
    let local = {
        let _core = core(&env);
        let out = create(
            &mut none(&env),
            json!({"path": arg(&first), "default": true}),
        );
        assert_eq!(out["structured"]["id"], json!(id), "{out}");
        // A session writes a note, so the workspace has its state.db in its local folder.
        session(&env, &first).tool_ok(
            "test.store_write",
            json!({"path": "notes/a.txt", "text": "a", "expect": "new"}),
            Some(&key()),
        );
        env.env.workspace_local_dir(&first).unwrap()
    };
    assert!(local.join("state.db").is_file());
    let before = std::fs::read_to_string(env.env.suite_toml()).unwrap();
    assert!(before.contains(caps), "{before}");
    let spelling = |ws: &Path| canonical(ws).display().to_string();
    let old = spelling(&first);
    assert_eq!(entries(&env), [(old.clone(), Some(id.clone()))]);

    // Moved on the same volume (the core stopped, as it holds core.lock while it runs).
    let second = env.root().join("Ünïcödé moved twice").join("here");
    fsops_dir(second.parent().unwrap());
    move_outside(&first, &second);
    {
        let _core = core(&env);
        let out = create(&mut none(&env), json!({"path": arg(&second)}));
        assert_eq!(out["status"], "ok", "{out}");
        assert_eq!(out["structured"]["created"], false, "{out}");
        assert_eq!(out["structured"]["id"], json!(id), "{out}");
        assert_eq!(out["structured"]["default"], true, "{out}");
        assert_eq!(
            std::fs::read_to_string(env.env.suite_toml()).unwrap(),
            before.replace(&old, &spelling(&second)),
            "only the path changed"
        );
        assert_eq!(env.env.workspace_local_dir(&second).unwrap(), local);
        // A hello with the id is the new folder, with the old state.
        let mut pipe = RawPipe::connect(&env);
        let hello = pipe.hello(json!({"workspace": id}));
        assert_eq!(hello["result"]["status"], "ok", "{hello}");
        let path = hello["result"]["workspace"]["path"].as_str().unwrap();
        assert!(same(Path::new(path), &second), "{hello}");
        pipe.tool_ok("test.echo", json!({"text": "x"}), None);
    }

    // A second move: the registered path's hash is no longer the id, the recorded id is.
    let third = env.root().join("Ünïcödé third");
    move_outside(&second, &third);
    let _core = core(&env);
    let out = none(&env).tool_ok(
        "workspace.set_default",
        json!({"path": arg(&third)}),
        Some(&key()),
    );
    assert_eq!(out["id"], json!(id), "{out}");
    assert_eq!(entries(&env), [(spelling(&third), Some(id.clone()))]);
    assert_eq!(registration(&env, &third), (true, true));
    let text = std::fs::read_to_string(env.env.suite_toml()).unwrap();
    assert!(text.contains(caps), "{text}");
    assert_eq!(env.env.workspace_local_dir(&third).unwrap(), local);
}

/// Makes the folder `dir` for a test.
fn fsops_dir(dir: &Path) {
    lil_core::store::fsops::ensure_dir(dir).unwrap();
}

/// Ruling R4 with an entry from before ids were recorded: its id is the hash of its
/// registered path, so a workspace whose `lilith.yaml` carries that id is still recognised.
#[test] // spec: QA-038, CORE-007
fn a_moved_workspace_whose_entry_has_no_id_is_still_recognised() {
    let env = TestEnv::new();
    let old = env.make_workspace("old place");
    let id = path_hash(&old);
    let yaml = old.join("lilith.yaml");
    let text = std::fs::read_to_string(&yaml).unwrap();
    write_file(&yaml, format!("{text}id: {id}\n").as_bytes());
    env.register_workspace(&canonical(&old), true);
    assert_eq!(entries(&env)[0].1, None, "the kit writes no id");
    let new = env.root().join("new place");
    move_outside(&old, &new);

    let _core = core(&env);
    let out = create(&mut none(&env), json!({"path": arg(&new)}));
    assert_eq!(out["status"], "ok", "{out}");
    assert_eq!(out["structured"]["id"], json!(id), "{out}");
    assert_eq!(
        entries(&env),
        [(canonical(&new).display().to_string(), Some(id.clone()))]
    );
    assert_eq!(registration(&env, &new), (true, true));
    session(&env, &new);
}

/// Ruling R5: a copy of a registered workspace whose folder still exists is given its own id
/// (written to its lilith.yaml), with a warning; the original is untouched. Two registered
/// folders that claim one id anyway are refused, naming both.
#[test] // spec: QA-038, CORE-007
fn a_copy_gets_its_own_id_and_two_claims_of_one_id_are_refused() {
    let env = TestEnv::with_label("Ünïcödé space");
    let original = env.make_workspace("Ünïcödé original");
    let _core = core(&env);
    let made = create(
        &mut none(&env),
        json!({"path": arg(&original), "default": true}),
    );
    assert_eq!(made["status"], "ok", "{made}");
    let id = path_hash(&original);
    let original_yaml = std::fs::read(original.join("lilith.yaml")).unwrap();
    assert!(
        String::from_utf8_lossy(&original_yaml)
            .contains(&lil_testkit::workspace::workspace_id_line(&id))
    );

    let copy = env.root().join("Ünïcödé copy");
    write_file(&copy.join("lilith.yaml"), &original_yaml);
    let out = create(
        &mut none(&env),
        json!({"path": arg(&copy), "default": false}),
    );
    assert_eq!(out["status"], "ok", "{out}");
    let own = path_hash(&copy);
    assert_ne!(own, id);
    assert_eq!(out["structured"]["id"], json!(own), "{out}");
    let warnings = out["structured"]["warnings"].as_array().unwrap();
    assert!(
        warnings.iter().any(|w| w
            .as_str()
            .unwrap()
            .contains("is a copy of the registered workspace")),
        "{out}"
    );
    assert_eq!(env.workspace_id(&copy), own);
    assert_eq!(
        std::fs::read_to_string(copy.join("lilith.yaml")).unwrap(),
        String::from_utf8_lossy(&original_yaml).replace(
            &lil_testkit::workspace::workspace_id_line(&id),
            &lil_testkit::workspace::workspace_id_line(&own)
        )
    );
    assert_eq!(
        std::fs::read(original.join("lilith.yaml")).unwrap(),
        original_yaml
    );
    assert_eq!(env.workspace_id(&original), id);

    // Hand edits make two registered folders claim the id: a hello with it is refused.
    write_file(&copy.join("lilith.yaml"), &original_yaml);
    let mut pipe = RawPipe::connect(&env);
    let hello = pipe.hello(json!({"workspace": id}));
    let error = &hello["result"]["error"];
    assert_eq!(error["code"], "workspace.unknown", "{hello}");
    let message = error["message"].as_str().unwrap();
    for ws in [&original, &copy] {
        assert!(
            message.contains(&canonical(ws).display().to_string()),
            "{message}"
        );
    }
}

#[test] // spec: QA-003, ARCH-090
fn unsupported_fix_has_the_agent_hint_and_a_quoted_path() {
    let env = TestEnv::with_label("Ünïcödé space");
    let a = env.make_workspace("Ünïcödé a");
    let b = env.make_workspace("Ünïcödé b");
    env.register_workspace(&a, true);
    env.register_workspace(&b, false);
    let _core = core(&env);

    // At hello: the agent hint names `b`, and the message quotes it.
    let mut pipe = RawPipe::connect(&env);
    let hello = pipe.hello(json!({"workspace": env.workspace_id(&b)}));
    let error = &hello["result"]["error"];
    assert_eq!(error["code"], "workspace.unsupported", "{hello}");
    let hint = &error["fix"]["agent_hint"];
    assert_eq!(hint["tool"], "workspace.set_default", "{hello}");
    let hinted = PathBuf::from(hint["arguments"]["path"].as_str().unwrap());
    assert!(same(&hinted, &b), "{hello}");
    let message = error["message"].as_str().unwrap();
    assert!(
        message.contains(&format!("`lil workspace use \"{}\"`", hinted.display())),
        "{message}"
    );
    // The default as suite.toml names it.
    assert!(
        message.contains(&format!("\"{}\"", a.display())),
        "{message}"
    );

    // Following the hint works: the call it names makes `b` the default.
    let mut admin = none(&env);
    let mut s_a = session(&env, &a);
    let followed = admin.tool(
        hint["tool"].as_str().unwrap(),
        hint["arguments"].clone(),
        Some(&key()),
    );
    assert_eq!(followed["status"], "ok", "{followed}");
    session(&env, &b);

    // In a call: the old default's session gets the hint back to `a`.
    let refused = s_a.tool("test.echo", json!({"text": "x"}), None);
    let error = &refused["error"];
    assert_eq!(error["code"], "workspace.unsupported", "{refused}");
    let path = error["fix"]["agent_hint"]["arguments"]["path"]
        .as_str()
        .unwrap();
    assert!(same(Path::new(path), &a), "{refused}");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains(&format!("`lil workspace use \"{path}\"`")),
        "{refused}"
    );
}

// ---------------------------------------------------------------------------------------------
// A plugin-era workspace and `workspace.doctor`'s legacy-name offer (owner question 1).
// ---------------------------------------------------------------------------------------------

/// A plugin-era workspace: the legacy workspace file, the legacy hint naming the project
/// `kites`, an asset whose manifest's `inputs` hold a legacy ref (a note that only mentions
/// one stays as written), and a sealed, read-only snapshot holding one too.
struct PluginEra {
    ws: PathBuf,
    file: PathBuf,
    hint: PathBuf,
    manifest: PathBuf,
    snapshot: PathBuf,
}

fn plugin_era(env: &TestEnv) -> PluginEra {
    use lil_schema::LEGACY_SCHEME;
    let ws = env.root().join("plugin era");
    let file = ws.join("worldwright.yaml");
    write_file(&file, b"name: plugin era\n");
    let hint = ws.join(".worldwright\\state.json");
    write_file(&hint, br#"{"active_project":"kites","panel":"left"}"#);
    write_file(
        &ws.join("projects").join("kites").join("project.yaml"),
        b"name: Kites\nslug: kites\ntype: media\nstatus: active\nlinks: []\ncreated: 2026-09-01\n",
    );
    let id = env.workspace_id(&ws);
    let asset = ws
        .join("projects")
        .join("kites")
        .join("assets")
        .join("kite_red");
    let manifest = asset.join("kite_red.manifest.json");
    let text = format!(
        "{{\r\n  \"asset_id\": \"kite_red\",\r\n  \"project\": \"kites\",\r\n  \"type\": \
         \"prop_2d\",\r\n  \"version\": \"1.1.0\",\r\n  \"approved_version\": \"1.0.0\",\r\n  \
         \"notes\": \"copied by hand from {LEGACY_SCHEME}{id}/kites/kite_blue@1.0.0\",\r\n  \
         \"inputs\": [\r\n    {{\"ref\": \"ww://{id}/kites/kite_blue@1.0.0\", \"role\": \
         \"reference\"}}\r\n  ]\r\n}}\r\n"
    );
    write_file(&manifest, text.as_bytes());
    let snapshot = asset.join("v1.0.0").join("manifest.snapshot.json");
    write_file(
        &snapshot,
        format!("{{\"inputs\": [{{\"ref\": \"ww://{id}/kites/kite_blue@1.0.0\"}}]}}\n").as_bytes(),
    );
    lil_core::store::fsops::set_readonly(&snapshot, true).unwrap();
    PluginEra {
        ws,
        file,
        hint,
        manifest,
        snapshot,
    }
}

/// The check `id` of a `workspace.doctor` result: its state and detail.
fn doctor_check(out: &Value, id: &str) -> (String, String) {
    let check = out["checks"]
        .as_array()
        .unwrap_or_else(|| panic!("no checks: {out}"))
        .iter()
        .find(|c| c["id"] == id)
        .unwrap_or_else(|| panic!("no {id} check: {out}"));
    (
        check["state"].as_str().unwrap().to_string(),
        check["detail"].as_str().unwrap().to_string(),
    )
}

fn read_bytes(path: &Path) -> Vec<u8> {
    std::fs::read(path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

fn is_read_only(path: &Path) -> bool {
    std::fs::metadata(path).unwrap().permissions().readonly()
}

#[test] // spec: ARCH-002, CORE-004, CORE-026 (owner question 1)
fn legacy_names_are_renamed_only_when_offered_from_an_interactive_session() {
    use lil_platform::names::{LEGACY_WORKSPACE_DIR, WORKSPACE_FILE};
    let env = TestEnv::new();
    let era = plugin_era(&env);
    let _core = core(&env);
    let mut admin = none(&env);
    let out = create(&mut admin, json!({"path": arg(&era.ws)}));
    assert_eq!(
        out["structured"]["created"], false,
        "registered, not made: {out}"
    );
    let (file, hint, manifest, snapshot) = (
        read_bytes(&era.file),
        read_bytes(&era.hint),
        read_bytes(&era.manifest),
        read_bytes(&era.snapshot),
    );
    let new_hint = era.ws.join(".lilith").join("state.json");

    // The core serves it as it is: the legacy hint's project is the active one.
    let mut s = session(&env, &era.ws);
    let status = s.tool_ok("project.status", json!({}), None);
    assert_eq!(status["project"], "kites", "{status}");

    // Reported, never renamed without the offer.
    let out = s.tool_ok("workspace.doctor", json!({"fix": true}), Some(&key()));
    let (state, detail) = doctor_check(&out, "legacy.names");
    assert_eq!(state, "problem", "{out}");
    assert!(detail.starts_with("legacy names"), "{detail}");
    for named in ["worldwright.yaml", "state.json", "kite_red.manifest.json"] {
        assert!(detail.contains(named), "{named}: {detail}");
    }
    assert!(!detail.contains("manifest.snapshot.json"), "{detail}");
    assert_eq!(doctor_check(&out, "legacy.sealed_refs").0, "info", "{out}");
    assert!(!era.ws.join(WORKSPACE_FILE).exists());
    assert!(!new_hint.exists());
    assert_eq!(read_bytes(&era.manifest), manifest);

    // A non-interactive session can't run the offer, whatever it asks.
    let mut quiet = RawPipe::connect(&env);
    let hello =
        quiet.hello(json!({"workspace": env.workspace_id(&era.ws), "non_interactive": true}));
    assert_eq!(hello["result"]["status"], "ok", "{hello}");
    let refused = quiet.tool(
        "workspace.doctor",
        json!({"fix": true, "offers": ["legacy_names"]}),
        Some(&key()),
    );
    assert_eq!(refused["error"]["code"], "caller.not_allowed", "{refused}");
    assert_eq!(read_bytes(&era.file), file);
    assert!(!era.ws.join(WORKSPACE_FILE).exists());

    // Offered (`lil doctor` after a `y`): renamed through the store, nothing deleted.
    let out = s.tool_ok(
        "workspace.doctor",
        json!({"fix": true, "offers": ["legacy_names"]}),
        Some(&key()),
    );
    let (state, detail) = doctor_check(&out, "legacy.names");
    assert_eq!(state, "fixed", "{out}");
    let (state, detail_sealed) = doctor_check(&out, "legacy.sealed_refs");
    assert_eq!(state, "skipped", "{out}");
    assert!(
        detail_sealed.contains("v1.0.0/manifest.snapshot.json"),
        "{detail_sealed}"
    );
    assert_eq!(read_bytes(&era.ws.join(WORKSPACE_FILE)), file, "{detail}");
    assert!(!era.file.exists(), "{detail}");
    assert_eq!(read_bytes(&new_hint), hint, "the hint is copied as it was");
    let rewritten = String::from_utf8(manifest.clone())
        .unwrap()
        .replace("\"ww://", "\"lil://");
    assert_eq!(
        String::from_utf8(read_bytes(&era.manifest)).unwrap(),
        rewritten,
        "only the ref changed"
    );
    assert_eq!(
        read_bytes(&era.snapshot),
        snapshot,
        "the sealed snapshot is never rewritten"
    );
    assert!(is_read_only(&era.snapshot));
    assert_eq!(
        read_bytes(&era.hint),
        hint,
        "the legacy folder stays as it is"
    );
    assert!(era.ws.join(LEGACY_WORKSPACE_DIR).is_dir());

    // Afterwards: nothing to rename, the sealed snapshot is information, and it still reads.
    let out = s.tool_ok("workspace.doctor", json!({"fix": true}), Some(&key()));
    assert_eq!(doctor_check(&out, "legacy.names").0, "ok", "{out}");
    assert_eq!(doctor_check(&out, "legacy.sealed_refs").0, "info", "{out}");
    let status = s.tool_ok("project.status", json!({}), None);
    assert_eq!(status["project"], "kites", "{status}");
}

/// The rename's order (the hint, then the refs, then the workspace file last) means an
/// interruption leaves a plugin-era workspace the core still serves; the next doctor reports
/// what is left and its offer finishes it.
#[test] // spec: ARCH-002, CORE-004 (owner question 1)
fn an_interrupted_legacy_rename_is_finished_by_the_next_offer() {
    use lil_platform::names::WORKSPACE_FILE;
    let env = TestEnv::new();
    let era = plugin_era(&env);
    // Interrupted before the workspace file's move: the hint is copied, the ref rewritten.
    let hint = read_bytes(&era.hint);
    write_file(&era.ws.join(".lilith").join("state.json"), &hint);
    let manifest = String::from_utf8(read_bytes(&era.manifest))
        .unwrap()
        .replace("\"ww://", "\"lil://");
    write_file(&era.manifest, manifest.as_bytes());
    // An asset whose manifest nobody can check is named whatever is found and renamed.
    let broken = era
        .ws
        .join("projects\\kites\\assets\\torn\\torn.manifest.json");
    write_file(&broken, b"{ not json");
    env.register_workspace(&era.ws, true);
    let _core = core(&env);

    let mut s = session(&env, &era.ws);
    assert_eq!(
        s.tool_ok("project.status", json!({}), None)["project"],
        "kites"
    );
    let out = s.tool_ok("workspace.doctor", json!({"fix": false}), Some(&key()));
    let (state, detail) = doctor_check(&out, "legacy.names");
    assert_eq!(state, "problem", "{out}");
    assert!(detail.contains("worldwright.yaml"), "{detail}");
    assert!(
        !detail.contains("state.json") && !detail.contains("kite_red"),
        "{detail}"
    );
    assert!(detail.contains("torn/torn.manifest.json"), "{detail}");

    let out = s.tool_ok(
        "workspace.doctor",
        json!({"fix": false, "offers": ["legacy_names"]}),
        Some(&key()),
    );
    let (state, detail) = doctor_check(&out, "legacy.names");
    assert_eq!(state, "fixed", "{out}");
    assert!(detail.contains("torn/torn.manifest.json"), "{detail}");
    assert!(era.ws.join(WORKSPACE_FILE).is_file() && !era.file.exists());
    assert_eq!(read_bytes(&era.manifest), manifest.as_bytes());
}

/// A manifest whose ref fields hold `scheme` refs, and whose free text (`notes`, a pin's
/// `reason`, a human edit's `note`) is exactly a legacy ref. One `"ref" : ` has a space before
/// its colon.
fn manifest_with_free_text(id: &str, scheme: &str) -> String {
    use lil_schema::LEGACY_SCHEME;
    format!(
        "{{\n  \"asset_id\": \"kite_red\",\n  \"project\": \"kites\",\n  \"notes\": \
         \"{LEGACY_SCHEME}{id}/kites/kite_blue@1.0.0\",\n  \"inputs\": [{{\"ref\" : \
         \"{scheme}{id}/kites/kite_blue@1.0.0\"}}],\n  \"pinned_inputs\": [{{\"ref\": \
         \"{scheme}{id}/kites/kite_green@2.0.0\", \"reason\": \
         \"{LEGACY_SCHEME}{id}/kites/kite_green@2.0.0\"}}],\n  \"human_edits\": [{{\"path\": \
         \"v1.0.0/a.png\", \"note\": \"{LEGACY_SCHEME}{id}/kites/kite_blue@1.0.0\"}}]\n}}\n"
    )
}

/// Only `inputs[].ref` and `pinned_inputs[].ref` are rewritten: free text that is exactly a
/// legacy ref stays byte for byte (the adversarial review's probe).
#[test] // spec: CORE-148 (owner question 1)
fn probe_free_text_equal_to_a_ref_is_left_alone() {
    use lil_schema::LEGACY_SCHEME;
    let env = TestEnv::new();
    let era = plugin_era(&env);
    let id = env.workspace_id(&era.ws);
    write_file(
        &era.manifest,
        manifest_with_free_text(&id, LEGACY_SCHEME).as_bytes(),
    );
    env.register_workspace(&era.ws, true);
    let _core = core(&env);
    let mut s = session(&env, &era.ws);

    let out = s.tool_ok(
        "workspace.doctor",
        json!({"fix": false, "offers": ["legacy_names"]}),
        Some(&key()),
    );
    assert_eq!(doctor_check(&out, "legacy.names").0, "fixed", "{out}");
    assert_eq!(
        String::from_utf8(read_bytes(&era.manifest)).unwrap(),
        manifest_with_free_text(&id, "lil://"),
        "only the ref fields changed"
    );
}

/// The real probe, with one file reported as a cloud-only placeholder (never read).
#[derive(Debug)]
struct CloudOnly(&'static str);

impl Probe for CloudOnly {
    fn identity(&self, path: &Path) -> io::Result<FileIdentity> {
        let mut id = SystemProbe.identity(path)?;
        if path.file_name().is_some_and(|n| n == self.0) {
            id.attributes |= lil_platform::fs::PLACEHOLDER_ATTRIBUTES;
        }
        Ok(id)
    }

    fn volume_info(&self, path: &Path) -> io::Result<VolumeInfo> {
        SystemProbe.volume_info(path)
    }

    fn open_read(&self, path: &Path) -> io::Result<std::fs::File> {
        SystemProbe.open_read(path)
    }
}

/// A cloud-only manifest is listed as skipped, never read or edited, and the rest of the
/// rename goes on.
#[test] // spec: ARCH-074, CORE-004 (owner question 1)
fn a_cloud_only_manifest_is_skipped_and_the_rest_is_renamed() {
    use lil_platform::names::WORKSPACE_FILE;
    let env = TestEnv::new();
    let era = plugin_era(&env);
    let id = env.workspace_id(&era.ws);
    let cloud = era
        .ws
        .join("projects")
        .join("kites")
        .join("assets")
        .join("kite_cloud")
        .join("kite_cloud.manifest.json");
    let cloud_text =
        format!("{{\"inputs\": [{{\"ref\": \"ww://{id}/kites/kite_blue@1.0.0\"}}]}}\n");
    write_file(&cloud, cloud_text.as_bytes());
    env.register_workspace(&era.ws, true);
    let _core = core_with(
        &env,
        Arc::new(CloudOnly("kite_cloud.manifest.json")),
        FailPoints::none(),
    );
    let mut s = session(&env, &era.ws);

    let out = s.tool_ok(
        "workspace.doctor",
        json!({"fix": false, "offers": ["legacy_names"]}),
        Some(&key()),
    );
    assert_eq!(doctor_check(&out, "legacy.names").0, "fixed", "{out}");
    let (state, detail) = doctor_check(&out, "legacy.unreadable");
    assert_eq!(state, "info", "{out}");
    assert!(detail.contains("kite_cloud.manifest.json"), "{detail}");
    assert!(detail.contains("make them available offline"), "{detail}");
    assert_eq!(read_bytes(&cloud), cloud_text.as_bytes(), "never edited");
    assert!(era.ws.join(WORKSPACE_FILE).is_file() && !era.file.exists());
    assert!(era.ws.join(".lilith").join("state.json").is_file());
    let manifest = String::from_utf8(read_bytes(&era.manifest)).unwrap();
    assert!(manifest.contains("\"ref\": \"lil://"), "{manifest}");

    // Every other name is new now, but the old one may still be in the one nobody could read.
    let out = s.tool_ok("workspace.doctor", json!({"fix": false}), Some(&key()));
    let (state, detail) = doctor_check(&out, "legacy.names");
    assert_eq!(state, "skipped", "{out}");
    assert!(detail.contains("1 manifest"), "{detail}");
}

/// Arms `store.replace` to fail while `armed` holds and `when()` is true; the hook runs before
/// the file call it stands for, so the file it guards isn't written yet.
fn fail_replace_when(
    fp: &FailPoints,
    armed: &Arc<AtomicBool>,
    when: impl Fn() -> bool + Send + Sync + 'static,
) {
    let armed = armed.clone();
    fp.on(
        "store.replace",
        Box::new(move || {
            if armed.load(Ordering::SeqCst) && when() {
                Err(io::Error::other("fail point: store.replace"))
            } else {
                Ok(())
            }
        }),
    );
}

/// P2: the rename is cut after the hint, at the manifest's edit. Nothing is lost, the core
/// still serves the workspace, and the next offer finishes the rename.
#[test] // spec: ARCH-074, CORE-004 (owner question 1)
fn a_rename_cut_after_the_hint_is_finished_by_the_next_offer() {
    use lil_platform::names::WORKSPACE_FILE;
    let env = TestEnv::new();
    let era = plugin_era(&env);
    env.register_workspace(&era.ws, true);
    let (file, hint, manifest) = (
        read_bytes(&era.file),
        read_bytes(&era.hint),
        read_bytes(&era.manifest),
    );
    let new_hint = era.ws.join(".lilith").join("state.json");
    let fp = FailPoints::none();
    let armed = Arc::new(AtomicBool::new(true));
    let watched = new_hint.clone();
    fail_replace_when(&fp, &armed, move || watched.exists());
    let _core = core_with(&env, Arc::new(SystemProbe), fp);
    let mut s = session(&env, &era.ws);
    let offer = json!({"fix": false, "offers": ["legacy_names"]});

    let out = s.tool_ok("workspace.doctor", offer.clone(), Some(&key()));
    let (state, detail) = doctor_check(&out, "legacy.names");
    assert_eq!(state, "problem", "{out}");
    assert!(detail.contains("the rename stopped"), "{detail}");
    assert_eq!(read_bytes(&new_hint), hint, "the hint was copied");
    assert_eq!(
        read_bytes(&era.manifest),
        manifest,
        "the cut edit left the manifest"
    );
    assert_eq!(read_bytes(&era.file), file);
    assert!(!era.ws.join(WORKSPACE_FILE).exists());
    assert_eq!(
        s.tool_ok("project.status", json!({}), None)["project"],
        "kites"
    );

    armed.store(false, Ordering::SeqCst);
    let out = s.tool_ok("workspace.doctor", offer, Some(&key()));
    assert_eq!(doctor_check(&out, "legacy.names").0, "fixed", "{out}");
    assert_eq!(read_bytes(&era.ws.join(WORKSPACE_FILE)), file);
    let rewritten = String::from_utf8(manifest)
        .unwrap()
        .replace("\"ww://", "\"lil://");
    assert_eq!(
        String::from_utf8(read_bytes(&era.manifest)).unwrap(),
        rewritten
    );
    assert_eq!(read_bytes(&era.hint), hint, "the legacy hint stays");
    assert_eq!(
        s.tool_ok("project.status", json!({}), None)["project"],
        "kites"
    );
}

/// P3: the workspace file's move fails, and then a new workspace file appears outside the
/// suite. The legacy file is never touched: it is reported as information, nothing is lost,
/// the core still serves, and the next offer has nothing left to do.
#[test] // spec: ARCH-074, CORE-004 (owner question 1)
fn a_failed_move_then_a_new_workspace_file_leaves_the_legacy_one_alone() {
    use lil_platform::names::WORKSPACE_FILE;
    let env = TestEnv::new();
    let era = plugin_era(&env);
    env.register_workspace(&era.ws, true);
    let file = read_bytes(&era.file);
    let new_file = era.ws.join(WORKSPACE_FILE);
    let fp = FailPoints::none();
    let armed = Arc::new(AtomicBool::new(true));
    let (manifest, watched) = (era.manifest.clone(), new_file.clone());
    fail_replace_when(&fp, &armed, move || {
        !watched.exists()
            && std::fs::read_to_string(&manifest).is_ok_and(|t| t.contains("\"lil://"))
    });
    let _core = core_with(&env, Arc::new(SystemProbe), fp);
    let mut s = session(&env, &era.ws);
    let offer = json!({"fix": false, "offers": ["legacy_names"]});

    let out = s.tool_ok("workspace.doctor", offer.clone(), Some(&key()));
    let (state, detail) = doctor_check(&out, "legacy.names");
    assert_eq!(state, "problem", "{out}");
    assert!(detail.contains("the rename stopped"), "{detail}");
    assert_eq!(
        read_bytes(&era.file),
        file,
        "the failed move kept the legacy file"
    );
    assert!(!new_file.exists());

    // Someone writes a new workspace file outside the suite.
    write_file(&new_file, b"name: made by hand\n");
    assert_eq!(
        s.tool_ok("project.status", json!({}), None)["project"],
        "kites"
    );
    let out = s.tool_ok("workspace.doctor", offer, Some(&key()));
    assert_eq!(doctor_check(&out, "legacy.names").0, "ok", "{out}");
    let (state, detail) = doctor_check(&out, "legacy.stray_file");
    assert_eq!(state, "info", "{out}");
    assert!(detail.contains("worldwright.yaml"), "{detail}");
    assert_eq!(
        read_bytes(&era.file),
        file,
        "the legacy file is never touched"
    );
    assert_eq!(read_bytes(&new_file), b"name: made by hand\n");
    armed.store(false, Ordering::SeqCst);
}

// ---------------------------------------------------------------------------------------------
// The LFS baseline and the pre-commit size guard (ARCH-086; P4b-R31)
// ---------------------------------------------------------------------------------------------

/// An in-process core whose `git` runs read the test's git profile only (QA-038).
fn core_with_git(env: &TestEnv) -> CoreThread {
    let base = CoreConfig::for_env(env.env.clone()).expect("core config");
    start_in_thread(CoreConfig {
        clock: FakeClock::new(),
        ids: Arc::new(SeqIds::new()),
        test_parent_pid: None,
        git_env: env.git_env(),
        // `lil-test-app` may say hello as `ui:test`: your own calls (`Writer::Owner`).
        trusted: TrustedDirs {
            app_dirs: vec![ensure_built().dir.clone()],
            test_app: true,
            ..base.trusted.clone()
        },
        ..base
    })
}

/// `workspace.create` as you, from an app (a verified `ui:test` session).
fn ui_create(app: &mut TestApp, args: Value) -> Value {
    app.tool("workspace.create", args, Some(&key()))
}

/// `git <args>` in `ws` with the test's git isolation: no system config, the global config an
/// empty file in the test root, and none of the variables that point git at another
/// repository or identity.
fn git_run(env: &TestEnv, ws: &Path, args: &[&str]) -> std::process::Output {
    let git = lil_platform::process::find_on_path("git").expect("git is on PATH");
    let mut cmd = std::process::Command::new(git);
    isolated(env, &mut cmd);
    cmd.args(args)
        .current_dir(ws)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap_or_else(|e| panic!("cannot run git: {e}"))
}

/// `cmd` with [`git_run`]'s git isolation.
fn isolated(env: &TestEnv, cmd: &mut std::process::Command) {
    for var in lil_platform::process::GIT_REPO_VARS {
        cmd.env_remove(var);
    }
    for var in [
        "GIT_CONFIG_SYSTEM",
        "GIT_AUTHOR_NAME",
        "GIT_AUTHOR_EMAIL",
        "GIT_COMMITTER_NAME",
        "GIT_COMMITTER_EMAIL",
    ] {
        cmd.env_remove(var);
    }
    cmd.envs(env.git_env());
}

/// [`git_run`], which must succeed.
fn git_ok(env: &TestEnv, ws: &Path, args: &[&str]) {
    let out = git_run(env, ws, args);
    assert!(
        out.status.success(),
        "`git {}` failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// `ws` (made) as a new repository with its identity in its own config only.
fn init_repo(env: &TestEnv, ws: &Path) {
    let global = env.git_profile().join(".gitconfig");
    if !global.exists() {
        write_file(&global, b"");
    }
    write_file(&ws.join(".keep"), b"");
    git_ok(env, ws, &["init", "--quiet", "--initial-branch=main"]);
    for (key, value) in [
        ("user.name", "test"),
        ("user.email", "test@example.invalid"),
        ("commit.gpgsign", "false"),
    ] {
        git_ok(env, ws, &["config", "--local", key, value]);
    }
}

/// `git commit -m <message>` (the hook runs): its exit code and stderr.
fn commit(env: &TestEnv, ws: &Path, message: &str) -> (Option<i32>, String) {
    let out = git_run(env, ws, &["commit", "--quiet", "-m", message]);
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// A file of `mib` MiB of zeros (git stores it compressed; its blob has the full size).
fn zeros(path: &Path, mib: usize) {
    write_file(path, &vec![0_u8; mib << 20]);
}

#[test] // spec: ARCH-086, CORE-040
fn workspace_create_appends_the_lfs_block_once() {
    let env = TestEnv::new();
    let _core = core(&env);
    let mut pipe = none(&env);

    // An existing CRLF file keeps its content and its line ending.
    let ws = env.root().join("has attributes");
    write_file(&ws.join(".gitattributes"), b"*.png binary\r\n*.psd -text");
    let out = create(&mut pipe, json!({"path": arg(&ws)}));
    assert_eq!(out["status"], "ok", "{out}");
    let text = std::fs::read_to_string(ws.join(".gitattributes")).unwrap();
    assert_eq!(
        text,
        format!(
            "*.png binary\r\n*.psd -text\r\nprojects/** -text\r\n{}",
            LFS_BASELINE_V1.replace('\n', "\r\n")
        )
    );
    // The reserved rows are active lines, like every row of the block.
    let all = lines(&ws.join(".gitattributes"));
    let begin = all.iter().position(|l| l == LFS_BEGIN).unwrap();
    let end = all.iter().position(|l| l == LFS_END).unwrap();
    for row in &all[begin + 1..end] {
        assert!(
            row.starts_with("projects/**/")
                && row.ends_with(" filter=lfs diff=lfs merge=lfs -text"),
            "{row:?} is not an active LFS row"
        );
    }
    for pattern in [
        "*.glb", "*.USDZ", "*.wav", "*.AIFF", "*.mp4", "*.MKV", "*.ttf", "*.WOFF2", "*.zip",
        "*.7Z", "*.png", "*.KTX2",
    ] {
        let row = format!("projects/**/{pattern} filter=lfs diff=lfs merge=lfs -text");
        assert_eq!(all.iter().filter(|l| **l == row).count(), 1, "{row}");
    }
    for folder in ["chunks", "thumbs"] {
        let row = format!("projects/**/{folder}/** filter=lfs diff=lfs merge=lfs -text");
        assert_eq!(all.iter().filter(|l| **l == row).count(), 1, "{row}");
    }

    // A second run over a file that has the block adds nothing.
    let again = env.root().join("has the block");
    write_file(&again.join(".gitattributes"), text.as_bytes());
    let out = create(&mut pipe, json!({"path": arg(&again)}));
    assert_eq!(out["status"], "ok", "{out}");
    assert_eq!(
        std::fs::read_to_string(again.join(".gitattributes")).unwrap(),
        text
    );

    // A new file is LF.
    let new = env.root().join("new");
    let out = create(&mut pipe, json!({"path": arg(&new)}));
    assert_eq!(out["status"], "ok", "{out}");
    assert_eq!(
        std::fs::read_to_string(new.join(".gitattributes")).unwrap(),
        format!("projects/** -text\n{LFS_BASELINE_V1}")
    );

    // A block with its begin line only is left as it is: the doctor says to repair it.
    let broken = env.root().join("broken block");
    let half = format!("projects/** -text\n{LFS_BEGIN}\nprojects/**/*.png filter=lfs\n");
    write_file(&broken.join(".gitattributes"), half.as_bytes());
    let out = create(&mut pipe, json!({"path": arg(&broken)}));
    assert_eq!(out["status"], "ok", "{out}");
    assert_eq!(
        std::fs::read_to_string(broken.join(".gitattributes")).unwrap(),
        half
    );
}

/// A broken LFS baseline block (one marker line, or the two out of order) is left as it is,
/// and `workspace.create` warns, naming the file and saying to repair it by hand.
#[test] // spec: ARCH-086
fn workspace_create_warns_about_a_broken_block_and_leaves_it() {
    let env = TestEnv::new();
    let _core = core(&env);
    let mut pipe = none(&env);
    assert!(BROKEN_BLOCK_WARNING.starts_with(".gitattributes "));
    assert!(BROKEN_BLOCK_WARNING.contains("Repair the block by hand"));

    let cases = [
        ("begin only", format!("projects/** -text\n{LFS_BEGIN}\n")),
        ("end only", format!("projects/** -text\r\n{LFS_END}\r\n")),
        (
            "out of order",
            format!("projects/** -text\n{LFS_END}\n*.png binary\n{LFS_BEGIN}\n"),
        ),
    ];
    for (name, text) in cases {
        let ws = env.root().join(name);
        write_file(&ws.join(".gitattributes"), text.as_bytes());
        let out = create(&mut pipe, json!({"path": arg(&ws)}));
        assert_eq!(out["status"], "ok", "{name}: {out}");
        assert_eq!(
            out["structured"]["warnings"],
            json!([BROKEN_BLOCK_WARNING]),
            "{name}: {out}"
        );
        assert_eq!(
            std::fs::read_to_string(ws.join(".gitattributes")).unwrap(),
            text,
            "{name}"
        );
    }

    // A file without the block gets it, and no warning.
    let fine = env.root().join("fine");
    write_file(&fine.join(".gitattributes"), b"projects/** -text\n");
    let out = create(&mut pipe, json!({"path": arg(&fine)}));
    assert_eq!(out["structured"]["warnings"], json!([]), "{out}");
}

#[test] // spec: ARCH-086 (P4b-R31)
fn the_hook_is_installed_only_where_none_exists_and_hooks_path_is_unset() {
    let env = TestEnv::new();
    let _core = core_with_git(&env);
    let mut app = TestApp::start(&env, None, &[]);
    let hook = |ws: &Path| ws.join(".git").join("hooks").join("pre-commit");

    // No repository: none is made.
    let plain = env.root().join("no git");
    let out = ui_create(&mut app, json!({"path": arg(&plain)}));
    assert_eq!(out["status"], "ok", "{out}");
    assert!(!plain.join(".git").exists());

    // A repository without a hook gets the suite's, as it is.
    let repo = env.root().join("repo");
    init_repo(&env, &repo);
    let out = ui_create(&mut app, json!({"path": arg(&repo)}));
    assert_eq!(out["status"], "ok", "{out}");
    assert_eq!(out["structured"]["warnings"], json!([]), "{out}");
    assert_eq!(
        std::fs::read(hook(&repo)).unwrap(),
        PRE_COMMIT_V1.as_bytes()
    );

    // Another hook is kept as it is.
    let other = env.root().join("other hook");
    init_repo(&env, &other);
    write_file(&hook(&other), b"#!/bin/sh\necho mine\n");
    let out = ui_create(&mut app, json!({"path": arg(&other)}));
    assert_eq!(out["status"], "ok", "{out}");
    assert_eq!(
        std::fs::read(hook(&other)).unwrap(),
        b"#!/bin/sh\necho mine\n"
    );

    // With core.hooksPath set, git runs the hooks elsewhere: nothing is written.
    let elsewhere = env.root().join("hooks path");
    init_repo(&env, &elsewhere);
    git_ok(
        &env,
        &elsewhere,
        &["config", "--local", "core.hooksPath", ".githooks"],
    );
    let out = ui_create(&mut app, json!({"path": arg(&elsewhere)}));
    assert_eq!(out["status"], "ok", "{out}");
    assert!(!hook(&elsewhere).exists());
    assert!(!elsewhere.join(".githooks").exists());
}

/// A linked worktree (`.git` is a file): its hooks live in the main repository's git folder,
/// so `workspace.create` installs none and doesn't send you to `lil doctor` for one.
#[test] // spec: ARCH-086 (P4b-R31)
fn workspace_create_installs_no_hook_in_a_linked_worktree() {
    let env = TestEnv::new();
    let _core = core_with_git(&env);
    let mut app = TestApp::start(&env, None, &[]);
    let main = env.root().join("main");
    init_repo(&env, &main);
    git_ok(&env, &main, &["add", ".keep"]);
    git_ok(&env, &main, &["commit", "--quiet", "-m", "first"]);
    let linked = env.root().join("linked");
    git_ok(
        &env,
        &main,
        &["worktree", "add", "--quiet", "-b", "side", arg(&linked)],
    );
    assert!(linked.join(".git").is_file());

    let out = ui_create(&mut app, json!({"path": arg(&linked)}));
    assert_eq!(out["status"], "ok", "{out}");
    assert_eq!(out["structured"]["warnings"], json!([]), "{out}");
    assert!(linked.join(".git").is_file());
    assert!(!main.join(".git").join("hooks").join("pre-commit").exists());
}

/// Installing an executable needs your yes: another caller's `workspace.create` (here `lil`
/// or a script, a `cli` session) writes the LFS block but no hook, and `lil doctor` then
/// reports the missing hook with its usual offer (P4b-R31, plan 4b audit).
#[test] // spec: ARCH-086 (P4b-R31)
fn an_agents_workspace_create_installs_no_hook_and_the_doctor_offers_it() {
    let env = TestEnv::new();
    let _core = core_with_git(&env);
    let mut pipe = none(&env);
    let repo = env.root().join("repo");
    init_repo(&env, &repo);

    let out = create(&mut pipe, json!({"path": arg(&repo), "default": true}));
    assert_eq!(out["status"], "ok", "{out}");
    assert_eq!(out["structured"]["warnings"], json!([]), "{out}");
    assert!(!repo.join(".git").join("hooks").join("pre-commit").exists());
    let attributes = lines(&repo.join(".gitattributes"));
    assert!(attributes.iter().any(|l| l == LFS_BEGIN), "{attributes:?}");

    let mut agent = session(&env, &repo);
    let report = agent.tool_ok("workspace.doctor", json!({"fix": false}), Some(&key()));
    let checks = report["checks"].as_array().unwrap();
    let hook = checks
        .iter()
        .find(|c| c["id"] == "git.pre_commit")
        .unwrap_or_else(|| panic!("no git.pre_commit: {report}"));
    assert_eq!(hook["state"], "problem", "{hook}");
    assert_eq!(hook["offer"], "pre_commit", "{hook}");
    assert!(!repo.join(".git").join("hooks").join("pre-commit").exists());
}

#[test] // spec: ARCH-086
fn the_hook_refuses_a_large_staged_blob_whatever_its_attributes() {
    let env = TestEnv::new();
    let ws = env.root().join("guarded");
    init_repo(&env, &ws);
    write_file(
        &ws.join(".git").join("hooks").join("pre-commit"),
        PRE_COMMIT_V1.as_bytes(),
    );

    // 51 MiB is over the default 50 MiB.
    zeros(&ws.join("big.bin"), 51);
    git_ok(&env, &ws, &["add", "big.bin"]);
    let (code, stderr) = commit(&env, &ws, "big");
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("big.bin (51 MiB)"), "{stderr}");
    // The advice works in a clone where git-lfs was never set up: install, track, add.
    assert!(
        stderr.contains(
            "big.bin (51 MiB): git lfs install, then git lfs track \"*.bin\", then git add \
             .gitattributes \"big.bin\""
        ),
        "{stderr}"
    );

    // An LFS attribute without a filter driver (git-lfs not installed or configured): the
    // staged blob is still the whole file, and still refused.
    write_file(
        &ws.join(".gitattributes"),
        b"*.bin filter=lfs diff=lfs merge=lfs -text\n",
    );
    git_ok(&env, &ws, &["add", ".gitattributes", "big.bin"]);
    let (code, stderr) = commit(&env, &ws, "big, tracked");
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("big.bin"), "{stderr}");

    // A value that isn't an integer means 50, neither the clamp's 1 nor its 100: 51 MiB is
    // refused, 2 MiB passes.
    git_ok(
        &env,
        &ws,
        &["config", "--local", "lilith.maxPlainBlobMiB", "lots"],
    );
    let (code, stderr) = commit(&env, &ws, "big, odd limit");
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("big.bin (51 MiB)"), "{stderr}");
    git_ok(&env, &ws, &["rm", "--quiet", "--cached", "big.bin"]);
    zeros(&ws.join("two.bin"), 2);
    git_ok(&env, &ws, &["add", "two.bin"]);
    let (code, stderr) = commit(&env, &ws, "two, odd limit");
    assert_eq!(code, Some(0), "{stderr}");
    git_ok(&env, &ws, &["add", "big.bin"]);

    // 200 is clamped to 100: 51 MiB passes that limit, 101 MiB never does.
    git_ok(
        &env,
        &ws,
        &["config", "--local", "lilith.maxPlainBlobMiB", "200"],
    );
    zeros(&ws.join("huge.bin"), 101);
    git_ok(&env, &ws, &["add", "huge.bin"]);
    let (code, stderr) = commit(&env, &ws, "huge");
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("huge.bin (101 MiB)"), "{stderr}");
    assert!(!stderr.contains("big.bin"), "{stderr}");
    git_ok(&env, &ws, &["rm", "--quiet", "--cached", "huge.bin"]);
    git_ok(
        &env,
        &ws,
        &["config", "--local", "--unset", "lilith.maxPlainBlobMiB"],
    );

    git_ok(
        &env,
        &ws,
        &["commit", "--quiet", "--no-verify", "-m", "big, by choice"],
    );

    // A 51 MiB file staged as git-lfs would stage it, as its pointer (the clean filter's
    // output, staged here by hand), passes: the hook judges the staged blob, not the file.
    let pic = ws.join("pic.png");
    zeros(&pic, 51);
    let pointer = format!(
        "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize {}\n",
        sha256_file(&pic),
        51 << 20
    );
    let pointer_file = env.root().join("pic.pointer");
    write_file(&pointer_file, pointer.as_bytes());
    let oid = git_run(
        &env,
        &ws,
        &["hash-object", "-w", "--no-filters", arg(&pointer_file)],
    );
    assert!(oid.status.success(), "{oid:?}");
    let oid = String::from_utf8(oid.stdout).unwrap();
    let entry = format!("100644,{},pic.png", oid.trim());
    git_ok(&env, &ws, &["update-index", "--add", "--cacheinfo", &entry]);
    let (code, stderr) = commit(&env, &ws, "pointer");
    assert_eq!(code, Some(0), "{stderr}");

    // A large plain file renamed with git mv counts as added.
    git_ok(&env, &ws, &["mv", "big.bin", "moved.bin"]);
    let (code, stderr) = commit(&env, &ws, "moved");
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("moved.bin (51 MiB)"), "{stderr}");

    // A commit that only deletes runs no check on any path (`xargs -r`), and passes.
    git_ok(&env, &ws, &["rm", "--quiet", "--cached", "moved.bin"]);
    let (code, stderr) = commit(&env, &ws, "deleted");
    assert_eq!(code, Some(0), "{stderr}");
    write_file(&ws.join("small.png"), b"not a pointer, but small");
    git_ok(&env, &ws, &["add", "small.png"]);
    let (code, stderr) = commit(&env, &ws, "small");
    assert_eq!(code, Some(0), "{stderr}");
}

/// The hook fails closed: when `git diff --cached` itself fails, it says so and stops the
/// commit. It runs under Git for Windows' own `sh.exe`, with a `git` first on PATH that fails
/// `diff` and passes everything else to the real git (`git commit` puts git's own folders
/// first on a hook's PATH, so a fake `git` can't be put in front of it there).
#[test] // spec: ARCH-086
fn the_hook_stops_the_commit_when_it_cannot_list_the_staged_files() {
    let env = TestEnv::new();
    let ws = env.root().join("guarded");
    init_repo(&env, &ws);
    let hook = ws.join(".git").join("hooks").join("pre-commit");
    write_file(&hook, PRE_COMMIT_V1.as_bytes());
    write_file(&ws.join("small.txt"), b"small");
    git_ok(&env, &ws, &["add", "small.txt"]);

    let exec_path = git_run(&env, &ws, &["--exec-path"]).stdout;
    let exec_path = PathBuf::from(String::from_utf8(exec_path).unwrap().trim());
    let real_git = exec_path.join("git.exe");
    assert!(real_git.is_file(), "{}", real_git.display());
    let sh = exec_path
        .ancestors()
        .map(|p| p.join("usr").join("bin").join("sh.exe"))
        .find(|p| p.is_file())
        .expect("Git for Windows' sh.exe");
    let fake = env.root().join("fake git");
    write_file(
        &fake.join("git"),
        b"#!/bin/sh\nif [ \"$1\" = diff ]; then exit 3; fi\nexec \"$LILITH_TEST_REAL_GIT\" \"$@\"\n",
    );
    let run = |first: Option<&Path>| {
        let mut cmd = std::process::Command::new(&sh);
        isolated(&env, &mut cmd);
        if let Some(first) = first {
            let path = std::env::var_os("PATH").unwrap_or_default();
            let mut paths = vec![first.to_path_buf()];
            paths.extend(std::env::split_paths(&path));
            cmd.env("PATH", std::env::join_paths(paths).unwrap());
        }
        let out = cmd
            .arg(&hook)
            .current_dir(&ws)
            .env("LILITH_TEST_REAL_GIT", &real_git)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap_or_else(|e| panic!("cannot run sh: {e}"));
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };

    // With the real git the same run passes, so the run itself works.
    let (code, stderr) = run(None);
    assert_eq!(code, Some(0), "{stderr}");
    let (code, stderr) = run(Some(&fake));
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        stderr.contains("couldn't list the staged files (git diff --cached failed)"),
        "{stderr}"
    );
    // The staged list's file is removed either way.
    let left: Vec<_> = std::fs::read_dir(ws.join(".git"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with("lilith-pre-commit."))
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

/// A staged submodule (a gitlink, mode 160000) has no blob in this repository: the hook
/// doesn't judge it, so adding one and bumping its pointer both pass, while a large blob staged
/// beside it is still refused.
#[test] // spec: ARCH-086
fn the_hook_passes_a_submodule_added_or_bumped() {
    let env = TestEnv::new();
    let inner = env.root().join("inner");
    init_repo(&env, &inner);
    let mut commits = Vec::new();
    for message in ["one", "two"] {
        git_ok(
            &env,
            &inner,
            &["commit", "--quiet", "--allow-empty", "-m", message],
        );
        let head = git_run(&env, &inner, &["rev-parse", "HEAD"]);
        commits.push(String::from_utf8(head.stdout).unwrap().trim().to_string());
    }
    let ws = env.root().join("guarded");
    init_repo(&env, &ws);
    write_file(
        &ws.join(".git").join("hooks").join("pre-commit"),
        PRE_COMMIT_V1.as_bytes(),
    );
    // The submodule's commits are in its own repository, not in this one.
    let missing = git_run(&env, &ws, &["cat-file", "-e", &commits[0]]);
    assert!(!missing.status.success());

    let added = format!("160000,{},sub", commits[0]);
    git_ok(&env, &ws, &["update-index", "--add", "--cacheinfo", &added]);
    let (code, stderr) = commit(&env, &ws, "add the submodule");
    assert_eq!(code, Some(0), "{stderr}");

    let bumped = format!("160000,{},sub", commits[1]);
    git_ok(&env, &ws, &["update-index", "--cacheinfo", &bumped]);
    zeros(&ws.join("big.bin"), 51);
    git_ok(&env, &ws, &["add", "big.bin"]);
    let (code, stderr) = commit(&env, &ws, "bump, with a big file");
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("big.bin (51 MiB)"), "{stderr}");
    assert!(!stderr.contains("  sub "), "{stderr}");
    git_ok(&env, &ws, &["rm", "--quiet", "--cached", "big.bin"]);
    let (code, stderr) = commit(&env, &ws, "bump the submodule");
    assert_eq!(code, Some(0), "{stderr}");
    let tree = git_run(&env, &ws, &["ls-tree", "HEAD", "sub"]);
    let tree = String::from_utf8(tree.stdout).unwrap();
    assert!(
        tree.starts_with(&format!("160000 commit {}", commits[1])),
        "{tree}"
    );
}

/// A type change (`T`: a link replaced by a large blob under the same name) is judged like an
/// added file (final review B, Task 17b M-1).
#[test] // spec: ARCH-086
fn the_hook_refuses_a_large_blob_that_replaces_a_link() {
    let env = TestEnv::new();
    let ws = env.root().join("guarded");
    init_repo(&env, &ws);
    write_file(
        &ws.join(".git").join("hooks").join("pre-commit"),
        PRE_COMMIT_V1.as_bytes(),
    );
    git_ok(
        &env,
        &ws,
        &["config", "--local", "lilith.maxPlainBlobMiB", "1"],
    );
    let stored = |path: &Path| {
        let oid = git_run(&env, &ws, &["hash-object", "-w", "--no-filters", arg(path)]);
        assert!(oid.status.success(), "{oid:?}");
        String::from_utf8(oid.stdout).unwrap().trim().to_string()
    };
    // A link, staged as git stages one (its blob is the target's name).
    let target = env.root().join("link.target");
    write_file(&target, b"elsewhere.bin");
    let link = format!("120000,{},link", stored(&target));
    git_ok(&env, &ws, &["update-index", "--add", "--cacheinfo", &link]);
    let (code, stderr) = commit(&env, &ws, "a link");
    assert_eq!(code, Some(0), "{stderr}");

    let big = env.root().join("big.blob");
    zeros(&big, 2);
    let blob = format!("100644,{},link", stored(&big));
    git_ok(&env, &ws, &["update-index", "--cacheinfo", &blob]);
    let (code, stderr) = commit(&env, &ws, "the link replaced by a large blob");
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("link (2 MiB)"), "{stderr}");
}

/// A staged regular file whose blob the repository lacks can't be sized, and it isn't a
/// submodule, so the hook refuses it (it fails closed) and names it.
#[test] // spec: ARCH-086
fn the_hook_refuses_a_staged_blob_it_cannot_read() {
    let env = TestEnv::new();
    let ws = env.root().join("guarded");
    init_repo(&env, &ws);
    write_file(
        &ws.join(".git").join("hooks").join("pre-commit"),
        PRE_COMMIT_V1.as_bytes(),
    );
    let ghost = "2".repeat(40);
    let missing = git_run(&env, &ws, &["cat-file", "-e", &ghost]);
    assert!(!missing.status.success(), "{ghost} is in the repository");
    let entry = format!("100644,{ghost},ghost.bin");
    git_ok(&env, &ws, &["update-index", "--add", "--cacheinfo", &entry]);

    let (code, stderr) = commit(&env, &ws, "ghost");
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        stderr.contains("ghost.bin (its staged size could not be read)"),
        "{stderr}"
    );
    assert!(
        stderr.contains("LILITH: this commit is refused."),
        "{stderr}"
    );
    let head = git_run(&env, &ws, &["rev-parse", "--verify", "--quiet", "HEAD"]);
    assert!(!head.status.success(), "nothing was committed");
}

/// `git <args>` in `ws`, which must succeed: its stdout, trimmed.
fn git_out(env: &TestEnv, ws: &Path, args: &[&str]) -> String {
    let out = git_run(env, ws, args);
    assert!(
        out.status.success(),
        "`git {}` failed: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

/// A replace ref doesn't hide the size of the object actually stored: a 51 MiB staged blob
/// "replaced" by a 2-byte one is still refused.
#[test] // spec: ARCH-086
fn the_hook_judges_the_stored_object_not_a_replace_ref() {
    let env = TestEnv::new();
    let ws = env.root().join("guarded");
    init_repo(&env, &ws);
    write_file(
        &ws.join(".git").join("hooks").join("pre-commit"),
        PRE_COMMIT_V1.as_bytes(),
    );
    zeros(&ws.join("big.bin"), 51);
    git_ok(&env, &ws, &["add", "big.bin"]);
    let big = git_out(&env, &ws, &["rev-parse", ":big.bin"]);
    let tiny_file = env.root().join("tiny");
    write_file(&tiny_file, b"hi");
    let tiny = git_out(&env, &ws, &["hash-object", "-w", arg(&tiny_file)]);
    git_ok(&env, &ws, &["replace", "-f", &big, &tiny]);
    assert_eq!(git_out(&env, &ws, &["cat-file", "-s", ":big.bin"]), "2");

    let (code, stderr) = commit(&env, &ws, "replaced");
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("big.bin (51 MiB)"), "{stderr}");
}

/// One git process judges every staged path (plan 4b audit): hundreds of small files pass;
/// one large blob among hundreds is refused and named exactly, with spaces, non-ASCII letters
/// or a newline in its name.
#[test] // spec: ARCH-086
fn the_hook_judges_hundreds_of_staged_files_at_once() {
    let env = TestEnv::new();
    let ws = env.root().join("guarded");
    init_repo(&env, &ws);
    write_file(
        &ws.join(".git").join("hooks").join("pre-commit"),
        PRE_COMMIT_V1.as_bytes(),
    );
    let small = |batch: &str| {
        for i in 0..300 {
            write_file(
                &ws.join(batch).join(format!("f {i:03}.txt")),
                format!("{batch} {i}\n").as_bytes(),
            );
        }
    };

    small("first");
    git_ok(&env, &ws, &["add", "--all"]);
    let (code, stderr) = commit(&env, &ws, "300 small files");
    assert_eq!(code, Some(0), "{stderr}");

    small("second");
    let odd = "Ünï cöde big.bin";
    zeros(&ws.join("second").join(odd), 51);
    git_ok(&env, &ws, &["add", "--all"]);
    let (code, stderr) = commit(&env, &ws, "300 small files and a big one");
    assert_eq!(code, Some(1), "{stderr}");
    assert!(
        stderr.contains(&format!("  second/{odd} (51 MiB): git lfs install")),
        "{stderr}"
    );
    assert_eq!(stderr.matches(" MiB): ").count(), 1, "{stderr}");

    // The same blob staged (in the index only) under a name with a newline.
    let oid = git_out(&env, &ws, &["rev-parse", &format!(":second/{odd}")]);
    git_ok(
        &env,
        &ws,
        &["rm", "--quiet", "--cached", "--", &format!("second/{odd}")],
    );
    let entry = format!("100644,{oid},new\nline.bin");
    git_ok(
        &env,
        &ws,
        &[
            "-c",
            "core.protectNTFS=false",
            "update-index",
            "--add",
            "--cacheinfo",
            &entry,
        ],
    );
    let (code, stderr) = commit(&env, &ws, "a newline in a name");
    assert_eq!(code, Some(1), "{stderr}");
    assert!(stderr.contains("  new\nline.bin (51 MiB): "), "{stderr}");
}

/// Ruling R2-3: a session holds its workspace while the folder would move. Windows refuses
/// the move while a core serves the folder (the open holds `.lilith\core.lock` in it, even once
/// the session has gone), so the folder is never gone under a live cell: the session keeps
/// working on its folder, and a copy registered meanwhile is its own workspace (R5), never
/// written through the held session. Once the core has stopped, the move goes through and the
/// next core, once the moved folder is registered (R4), opens a fresh cell on the new path,
/// with the same id; nothing is written at the old path.
#[test] // spec: QA-038, CORE-005
fn a_held_workspace_cant_move_and_the_next_core_serves_the_moved_folder() {
    let env = TestEnv::new();
    let first = env.make_workspace("held");
    let id = path_hash(&first);
    let moved = env.root().join("moved");
    let write = |pipe: &mut RawPipe, name: &str| {
        pipe.tool_ok(
            "test.store_write",
            json!({"path": format!("notes/{name}.txt"), "text": name, "expect": "new"}),
            Some(&key()),
        );
    };
    {
        let _core = core(&env);
        let out = create(
            &mut none(&env),
            json!({"path": arg(&first), "default": true}),
        );
        assert_eq!(out["status"], "ok", "{out}");
        let mut held = session(&env, &first);
        write(&mut held, "a");
        let refused = try_move(&first, &moved).expect_err("a served folder moved");
        assert_eq!(refused.raw_os_error(), Some(5), "{refused}");

        // A copy registered while the session holds the original: its own id, and the held
        // session still writes into its own folder only.
        let copy = env.root().join("copy");
        // Its workspace file only: the served folder's core.lock can't be copied.
        write_file(
            &copy.join("lilith.yaml"),
            &std::fs::read(first.join("lilith.yaml")).unwrap(),
        );
        let out = create(
            &mut none(&env),
            json!({"path": arg(&copy), "default": false}),
        );
        assert_eq!(out["structured"]["id"], json!(path_hash(&copy)), "{out}");
        write(&mut held, "b");
        assert!(first.join(r"notes\b.txt").is_file());
        assert!(!copy.join(r"notes\b.txt").exists());
        drop(held);
        assert!(
            try_move(&first, &moved).is_err(),
            "the core keeps the folder open after the session"
        );
    }

    // The core stopped: the move goes through, and the next core serves the new folder.
    move_outside(&first, &moved);
    let _core = core(&env);
    // Registered at its new path (R4): the one entry is moved, and it stays the default.
    let out = none(&env).tool_ok(
        "workspace.set_default",
        json!({"path": arg(&moved)}),
        Some(&key()),
    );
    assert_eq!(out["id"], json!(id), "{out}");
    assert_eq!(registration(&env, &moved), (true, true));
    let mut pipe = RawPipe::connect(&env);
    let hello = pipe.hello(json!({"workspace": id}));
    assert_eq!(hello["result"]["status"], "ok", "{hello}");
    let path = hello["result"]["workspace"]["path"].as_str().unwrap();
    assert!(same(Path::new(path), &moved), "{hello}");
    write(&mut pipe, "c");
    assert!(moved.join(r"notes\c.txt").is_file());
    assert!(moved.join(r"notes\a.txt").is_file());
    assert!(!first.exists(), "nothing is written at the old path");
}

/// A restored side folder `<root>\<name>\` (Appendix L "Bringing work back") whose workspace
/// has no local data folder yet: its `workspace\` folder, and its staged local data file.
fn restored(env: &TestEnv, name: &str) -> (PathBuf, PathBuf) {
    use lil_core::backup::restore::{RESTORE_VERSION, RestoreFile, write_restore_file};
    let side = env.root().join(name);
    let made = env.make_workspace(name);
    let ws = side.join("workspace");
    lil_core::store::fsops::ensure_dir(&side).unwrap();
    #[allow(clippy::disallowed_methods)] // the test's own folder, moved into the side folder
    std::fs::rename(&made, &ws).unwrap();
    write_restore_file(
        &side,
        &RestoreFile {
            version: RESTORE_VERSION,
            destination: "dst_0123abcd".into(),
            backup_id: "ab".repeat(32),
            backup_time: "2026-12-19T00:00:00Z".into(),
            workspace_id: None,
            made: "2026-12-19T00:00:00Z".into(),
        },
    )
    .unwrap();
    let staged = side
        .join("local-data")
        .join("workspace")
        .join("snapshots")
        .join("s1");
    write_file(&staged, b"snap");
    (ws, staged)
}

/// `local`'s temporary folder of a fill.
fn filling_of(local: &Path) -> PathBuf {
    local.with_file_name(format!(
        "{}.filling",
        local.file_name().unwrap().to_string_lossy()
    ))
}

/// A failed fill can't remove its temporary folder: another workspace's fill tells nothing of it,
/// and once the workspace's own next fill has removed it, the finding is verified, with no further
/// fill.
#[test] // spec: QA-114, OPS-087
fn a_failed_fills_temporary_folder_is_verified_gone_by_the_next_fill() {
    let env = TestEnv::new();
    let (ws, _) = restored(&env, "beside");
    let local = env.workspace_local_dir(&ws);
    let in_use = Arc::new(Mutex::new(None));
    let fp = FailPoints::none();
    {
        let (in_use, fills) = (in_use.clone(), AtomicU64::new(0));
        let file = filling_of(&local).join("snapshots").join("s1");
        fp.on(
            "restore.before_fill_rename",
            Box::new(move || {
                if fills.fetch_add(1, Ordering::SeqCst) > 0 {
                    return Ok(());
                }
                *in_use.lock().unwrap() = Some(HandleHolder::hold(&file, Share::None));
                Err(io::Error::from(io::ErrorKind::StorageFull))
            }),
        );
    }
    let _core = core_with(&env, Arc::new(SystemProbe), fp);
    let mut pipe = none(&env);
    let out = create(&mut pipe, json!({"path": arg(&ws), "default": false}));
    assert_eq!(out["status"], "ok", "{out}");
    assert!(filling_of(&local).exists(), "it is in use");
    let listed = pipe.tool_ok("diagnostics.findings", json!({}), None);
    let mut found = listed["findings"].as_array().unwrap().iter();
    let id = found
        .find(|f| f["code"] == "core.upkeep_failed")
        .unwrap_or_else(|| panic!("{listed}"))["id"]
        .clone();
    pipe.tool_ok("diagnostics.mark_fixed", json!({"id": id}), Some(&key()));

    let mut fill = |ws: &Path| {
        let args = json!({"path": arg(ws)});
        let out = pipe.tool("workspace.set_default", args, Some(&key()));
        assert_eq!(out["status"], "ok", "{out}");
        assert!(env.workspace_local_dir(ws).exists(), "it was filled");
        let now = pipe.tool_ok("diagnostics.finding", json!({"id": id}), None);
        now["finding"]["state"].clone()
    };
    let (other, _) = restored(&env, "another");
    assert_eq!(fill(&other), "verifying");
    assert!(filling_of(&local).exists(), "it is still there");
    *in_use.lock().unwrap() = None;
    assert_eq!(fill(&ws), "verified_fixed");
    assert!(!filling_of(&local).exists());
}

/// A restored workspace whose local data fill fails part way leaves no local data folder and
/// no temporary one. A `workspace.create` that doesn't open it goes on with a warning; a call
/// that would open it (`workspace.set_default`, a `workspace.create` that makes it the default)
/// is refused, with nothing registered or opened; each call tried again fills it (OPS-087).
#[test] // spec: OPS-087, CORE-110
fn a_failed_fill_of_a_restored_workspace_is_reported_and_tried_again() {
    let env = TestEnv::new();
    let (ws, staged) = restored(&env, "beside");
    // The next `failures` fills fail before their rename, as a full disk part way would.
    let fp = FailPoints::none();
    let failures = Arc::new(AtomicU64::new(2));
    {
        let failures = failures.clone();
        fp.on(
            "restore.before_fill_rename",
            Box::new(move || {
                match failures.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                {
                    Ok(_) => Err(io::Error::from(io::ErrorKind::StorageFull)),
                    Err(_) => Ok(()),
                }
            }),
        );
    }
    let _core = core_with(&env, Arc::new(SystemProbe), fp);
    let mut pipe = none(&env);
    let local = env.workspace_local_dir(&ws);
    let gone = |local: &Path| {
        assert!(!local.exists(), "no local data folder after a failed fill");
        assert!(
            !filling_of(local).exists(),
            "no temporary folder after a failed fill"
        );
    };
    let why = format!("a copy failed: {}", io::ErrorKind::StorageFull);

    // Not opened: a warning.
    let out = create(&mut pipe, json!({"path": arg(&ws), "default": false}));
    assert_eq!(out["status"], "ok", "{out}");
    assert_eq!(
        out["structured"]["warnings"],
        json!([format!(
            "The restored local data couldn't be put in place ({why}). It is tried again when \
             this workspace is next added or made the default."
        )]),
        "{out}"
    );
    gone(&local);
    assert_eq!(registration(&env, &ws), (true, false));

    // Opened: refused, and the default stays as it was.
    let refusal = format!(
        "The restored local data couldn't be put in place ({why}). Check the drive, then try again."
    );
    let out = pipe.tool(
        "workspace.set_default",
        json!({"path": arg(&ws)}),
        Some(&key()),
    );
    assert_eq!(out["status"], "error", "{out}");
    assert_eq!(out["error"]["code"], "store.io", "{out}");
    assert_eq!(out["error"]["message"], refusal.as_str(), "{out}");
    gone(&local);
    assert_eq!(registration(&env, &ws), (true, false));

    // Tried again: filled, and the default.
    let out = pipe.tool(
        "workspace.set_default",
        json!({"path": arg(&ws)}),
        Some(&key()),
    );
    assert_eq!(out["status"], "ok", "{out}");
    assert_eq!(out["structured"]["warnings"], json!([]), "{out}");
    assert_eq!(registration(&env, &ws), (true, true));
    assert_eq!(
        std::fs::read(local.join("snapshots").join("s1")).unwrap(),
        b"snap"
    );
    assert!(!filling_of(&local).exists());
    assert_eq!(
        std::fs::read(&staged).unwrap(),
        b"snap",
        "the side folder keeps it"
    );

    // A create that makes another one the default: refused with nothing registered, then
    // filled when tried again.
    let (other, _) = restored(&env, "other");
    let other_local = env.workspace_local_dir(&other);
    failures.store(1, Ordering::SeqCst);
    let out = create(&mut pipe, json!({"path": arg(&other), "default": true}));
    assert_eq!(out["status"], "error", "{out}");
    assert_eq!(out["error"]["code"], "store.io", "{out}");
    assert_eq!(out["error"]["message"], refusal.as_str(), "{out}");
    gone(&other_local);
    assert_eq!(registration(&env, &other), (false, false));
    assert_eq!(registration(&env, &ws), (true, true));
    let out = create(&mut pipe, json!({"path": arg(&other), "default": true}));
    assert_eq!(out["status"], "ok", "{out}");
    assert_eq!(registration(&env, &other), (true, true));
    assert_eq!(
        std::fs::read(other_local.join("snapshots").join("s1")).unwrap(),
        b"snap"
    );
}
