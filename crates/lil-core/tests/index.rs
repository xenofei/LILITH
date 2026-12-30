//! The index and the asset read tools (ARCH-079, ARCH-089, ARCH-096, ARCH-097, CORE-005,
//! CORE-006, CORE-038, CORE-041, CORE-047; APP-025 paging): a disposable `index.db` (WAL,
//! `user_version` 2, rebuilt when damaged), reconciled by size, last write, FileId and
//! ChangeTime where they are stable, cloud-safe, with stable-snapshot hashing, parked reads,
//! `missing` files, manifests parsed first, edges, and `assets.query`/`asset.get`; schema 2's
//! marks, takes, filters, disjunctive facets and duplicates (CORE-152, CORE-168, CORE-170).
//!
//! Fixture files are made with `lil_testkit::files::write_file`; the outside steps (a remove, a
//! junction, a set modification time) carry their own allowance. Time-dependent rules run on a
//! `FakeClock` with fake file times; wall-clock durations here are failure deadlines only
//! (QA-031).
#![allow(
    clippy::result_large_err,
    reason = "the tool calls return the wire ErrorBody, as lil-core's own signatures do"
)]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, UNIX_EPOCH};

use lil_core::events::EventBus;
use lil_core::index::{
    AssetPage, AssetQuery, Choice, DeprecatedFilter, FacetCount, FileKind, FileState, Index,
    IndexError, NotesFilter, OnDisk, PARKED_RETRIES, ReconcileOrder, Scope, SortDir, SortField,
    TAGS_FACET_MAX, asset_folder_on_disk, decode_cursor, encode_cursor, kind_of, query_hash,
};
use lil_core::session::Session;
use lil_core::state::{StateDb, StateRegistry, StateScope};
use lil_core::store::{
    ChangeKind, ChangeSink, Expect, FailPoints, Store, StoreEvent, Writer, WsPath,
};
use lil_core::tools::{
    AssetServices, CallCtx, Dispatcher, PipelineHooks, Registry, Settings, TestGates,
    core_registry, register_asset_read_tools,
};
use lil_core::workspace::{Access, OpenWorkspace, WorkspaceHub, WorkspaceRef};
use lil_platform::fs::{FileIdentity, Probe, SystemProbe, VolumeInfo};
use lil_platform::{Clock, Env, IdSource};
use lil_protocol::{CallerKind, EffectClass, ErrorBody, Outcome, ToolCallParams, codes};
use lil_schema::{Flag, Label};
use lil_testkit::files::write_file;
use lil_testkit::{FakeClock, SeqIds, TestEnv, sha256_bytes};
use rusqlite::Connection;
use serde_json::{Value, json};

/// A failure deadline only, never a measurement (QA-031).
const DEADLINE: Duration = Duration::from_secs(60);
/// The `FakeClock`'s start, in Unix seconds (2027-01-15T08:00:00Z).
const NOW: i64 = 1_800_000_000;
const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;

// ---------------------------------------------------------------------------------------------
// Fixture helpers.
// ---------------------------------------------------------------------------------------------

fn no_fatal() -> Arc<dyn Fn(&str) + Send + Sync> {
    Arc::new(|what: &str| panic!("unexpected fatal report: {what}"))
}

/// Unix seconds as a FILETIME (100 ns intervals since 1601).
fn filetime(unix_secs: i64) -> i64 {
    (unix_secs + 11_644_473_600) * 10_000_000
}

fn canonical(path: &Path) -> PathBuf {
    let canonical = std::fs::canonicalize(path).unwrap();
    let text = canonical.to_string_lossy().into_owned();
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
}

fn p(rel: &str) -> WsPath {
    WsPath::parse(rel).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn native(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(root.to_path_buf(), |p, c| p.join(c))
}

/// Creates a folder as an outside program would.
#[allow(clippy::disallowed_methods)]
fn make_dir(path: &Path) {
    std::fs::create_dir_all(path)
        .unwrap_or_else(|e| panic!("cannot create {}: {e}", path.display()));
}

/// Removes a file as an outside program would.
#[allow(clippy::disallowed_methods)]
fn outside_remove(path: &Path) {
    std::fs::remove_file(path).unwrap_or_else(|e| panic!("cannot remove {}: {e}", path.display()));
}

/// Moves a file as an outside program (or the store) would.
#[allow(clippy::disallowed_methods)]
fn outside_move(from: &Path, to: &Path) {
    std::fs::create_dir_all(to.parent().unwrap()).unwrap();
    std::fs::rename(from, to).unwrap();
}

/// Sets a file's last write time as a copy tool would.
#[allow(clippy::disallowed_methods)]
fn set_mtime(path: &Path, unix_secs: i64) {
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap_or_else(|e| panic!("cannot open {}: {e}", path.display()));
    let at = UNIX_EPOCH + Duration::from_secs(u64::try_from(unix_secs).unwrap());
    file.set_modified(at).unwrap();
}

/// A junction at `link` to the folder `target` (no privilege needed).
#[allow(clippy::disallowed_methods)]
fn junction(link: &Path, target: &Path) {
    lil_platform::fs::create_junction(link, target)
        .unwrap_or_else(|e| panic!("cannot create a junction at {}: {e}", link.display()));
}

/// A manifest of `project`/`asset` with `extra` keys added (made up; I5 shape).
fn manifest_json(project: &str, asset: &str, extra: Value) -> Vec<u8> {
    let mut m = json!({
        "schema_version": 1,
        "asset_id": asset,
        "project": project,
        "creation_uuid": format!("00000000-0000-4000-8000-{:012x}", asset.len()),
        "type": "image",
        "status": "candidate",
    });
    for (k, v) in extra.as_object().cloned().unwrap_or_default() {
        m[k] = v;
    }
    (serde_json::to_string_pretty(&m).unwrap() + "\n").into_bytes()
}

/// A plain workspace folder with a local folder for its index, opened with `probe` on a
/// `FakeClock` (the scan start times of the 2 s rule).
struct Fx {
    _env: TestEnv,
    root: PathBuf,
    db: PathBuf,
    clock: Arc<FakeClock>,
}

fn fx() -> Fx {
    let env = TestEnv::with_label("Ünïcödé space");
    // A bare folder: only the files each test writes.
    let root = env.root().join("ws-index");
    make_dir(&root);
    let root = canonical(&root);
    let db = env.root().join("local-ws").join("index.db");
    Fx {
        _env: env,
        root,
        db,
        clock: FakeClock::new(),
    }
}

impl Fx {
    fn file(&self, rel: &str) -> PathBuf {
        native(&self.root, rel)
    }

    fn write(&self, rel: &str, bytes: &[u8]) {
        write_file(&self.file(rel), bytes);
    }

    fn open(&self, probe: Arc<dyn Probe>) -> Arc<Index> {
        Arc::new(
            Index::open(&self.db, &self.root, probe)
                .expect("the index opens")
                .with_clock(self.clock.clone()),
        )
    }
}

// ---------------------------------------------------------------------------------------------
// The fake probe.
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Volume {
    Real,
    Fs(&'static str),
    Fails,
    /// `volume_info` panics: the reconcile itself fails.
    Panics,
}

/// What the fake probe changes on top of the real one. Files are named by their file name.
#[derive(Debug)]
struct Behaviour {
    volume: Volume,
    /// A new FileId on every identity call, and a new ChangeTime at every [`FakeProbe::next_epoch`].
    churn: bool,
    /// File ids built from the parent folder and the name, as on ReFS.
    refs_ids: bool,
    last_write: HashMap<String, i64>,
    file_ids: HashMap<String, [u8; 16]>,
    placeholders: HashSet<String>,
    /// `open_read` fails with error 32.
    locked: HashSet<String>,
    /// Every identity call reports a later last write.
    unstable: HashSet<String>,
    /// `identity` fails with error 5 (access denied): the path is there, but can't be looked at.
    denied: HashSet<String>,
}

impl Default for Behaviour {
    fn default() -> Self {
        Behaviour {
            volume: Volume::Real,
            churn: false,
            refs_ids: false,
            last_write: HashMap::new(),
            file_ids: HashMap::new(),
            placeholders: HashSet::new(),
            locked: HashSet::new(),
            unstable: HashSet::new(),
            denied: HashSet::new(),
        }
    }
}

type Hook = Box<dyn Fn(&Path) + Send + Sync>;

#[derive(Default)]
struct FakeProbe {
    b: Mutex<Behaviour>,
    n: AtomicU64,
    epoch: AtomicU64,
    reads: Mutex<HashMap<String, usize>>,
    /// The file names `identity` was asked about, in order.
    order: Mutex<Vec<String>>,
    hook: OnceLock<Hook>,
    /// `volume_info` waits while the gate is closed.
    gated: AtomicBool,
    /// How many `volume_info` calls pass a closed gate first: the open's own volume check
    /// (`WorkspaceHub::open` step 5a), which comes before the first reconcile starts.
    passes: AtomicU64,
    open: Mutex<bool>,
    opened: Condvar,
    waiting: Mutex<u32>,
    waited: Condvar,
}

impl std::fmt::Debug for FakeProbe {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeProbe").finish_non_exhaustive()
    }
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

impl FakeProbe {
    fn new() -> Arc<FakeProbe> {
        Arc::new(FakeProbe::default())
    }

    fn with(f: impl FnOnce(&mut Behaviour)) -> Arc<FakeProbe> {
        let probe = FakeProbe::new();
        probe.set(f);
        probe
    }

    fn set(&self, f: impl FnOnce(&mut Behaviour)) {
        f(&mut self.b.lock().unwrap());
    }

    /// A new ChangeTime for every file (with `churn`), as between two scans.
    fn next_epoch(&self) {
        self.epoch.fetch_add(1, Ordering::SeqCst);
    }

    fn reads(&self, name: &str) -> usize {
        self.reads.lock().unwrap().get(name).copied().unwrap_or(0)
    }

    /// The names `identity` was asked about since the last call, in order.
    fn take_order(&self) -> Vec<String> {
        std::mem::take(&mut *self.order.lock().unwrap())
    }

    /// A probe whose gate holds the first reconcile's `volume_info`, after letting the
    /// open's own volume check through.
    fn gated() -> Arc<FakeProbe> {
        let probe = FakeProbe::new();
        probe.gated.store(true, Ordering::SeqCst);
        probe.passes.store(1, Ordering::SeqCst);
        probe
    }

    fn release(&self) {
        *self.open.lock().unwrap() = true;
        self.opened.notify_all();
    }

    /// Blocks until a `volume_info` call waits at the gate, or the deadline passes (`false`).
    fn wait_until_gated(&self) -> bool {
        let waiting = self.waiting.lock().unwrap();
        let (waiting, _) = self
            .waited
            .wait_timeout_while(waiting, DEADLINE, |w| *w == 0)
            .unwrap();
        *waiting > 0
    }
}

impl Probe for FakeProbe {
    fn identity(&self, path: &Path) -> std::io::Result<FileIdentity> {
        let name = name_of(path);
        self.order.lock().unwrap().push(name.clone());
        if let Some(hook) = self.hook.get() {
            hook(path);
        }
        if self.b.lock().unwrap().denied.contains(&name) {
            return Err(std::io::Error::from_raw_os_error(5));
        }
        let mut id = SystemProbe.identity(path)?;
        let b = self.b.lock().unwrap();
        if let Some(lw) = b.last_write.get(&name) {
            id.last_write = *lw;
        }
        if b.unstable.contains(&name) {
            id.last_write += i64::try_from(self.n.fetch_add(1, Ordering::SeqCst)).unwrap() + 1;
        }
        if b.churn {
            let n = self.n.fetch_add(1, Ordering::SeqCst) + 1;
            let mut fid = [0u8; 16];
            fid[..8].copy_from_slice(&n.to_le_bytes());
            fid[15] = 0x5a;
            id.file_id = Some(fid);
            let epoch = self.epoch.load(Ordering::SeqCst);
            id.change_time = Some(filetime(NOW) + i64::try_from(epoch).unwrap() + 1);
        }
        if b.refs_ids {
            let parent = path
                .parent()
                .map(|p| p.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let a = sha256_bytes(parent.as_bytes());
            let c = sha256_bytes(name.as_bytes());
            let mut fid = [0u8; 16];
            fid[..8].copy_from_slice(&a.as_bytes()[..8]);
            fid[8..].copy_from_slice(&c.as_bytes()[..8]);
            id.file_id = Some(fid);
        }
        if let Some(fid) = b.file_ids.get(&name) {
            id.file_id = Some(*fid);
        }
        if b.placeholders.contains(&name) {
            id.attributes |= FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;
        }
        Ok(id)
    }

    fn volume_info(&self, path: &Path) -> std::io::Result<VolumeInfo> {
        let passes = self
            .passes
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .is_ok();
        if self.gated.load(Ordering::SeqCst) && !passes {
            *self.waiting.lock().unwrap() += 1;
            self.waited.notify_all();
            let open = self.open.lock().unwrap();
            let _open = self
                .opened
                .wait_timeout_while(open, DEADLINE, |o| !*o)
                .unwrap();
        }
        let volume = self.b.lock().unwrap().volume;
        match volume {
            Volume::Real => SystemProbe.volume_info(path),
            Volume::Fs(fs_name) => Ok(VolumeInfo {
                fs_name: fs_name.to_string(),
                remote: false,
                cloud_sync_root: false,
            }),
            Volume::Fails => Err(std::io::Error::other("the volume facts can't be read")),
            Volume::Panics => panic!("a volume_info that fails the reconcile"),
        }
    }

    fn open_read(&self, path: &Path) -> std::io::Result<std::fs::File> {
        let name = name_of(path);
        *self.reads.lock().unwrap().entry(name.clone()).or_default() += 1;
        if self.b.lock().unwrap().locked.contains(&name) {
            return Err(std::io::Error::from_raw_os_error(32));
        }
        SystemProbe.open_read(path)
    }
}

// ---------------------------------------------------------------------------------------------
// Hubs and tool calls.
// ---------------------------------------------------------------------------------------------

fn workspace_ref(ws: &Path) -> WorkspaceRef {
    let canonical = std::fs::canonicalize(ws).expect("canonicalize");
    let text = canonical.to_string_lossy().into_owned();
    WorkspaceRef {
        id: Env::workspace_hash(&canonical),
        path: PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)),
    }
}

fn hub(env: &TestEnv, probe: Arc<dyn Probe>) -> Arc<WorkspaceHub> {
    let clock: Arc<dyn Clock> = FakeClock::new();
    WorkspaceHub::new(
        env.env.clone(),
        Arc::new(StateRegistry::open(&env.env, no_fatal()).expect("the suite state.db")),
        Arc::new(EventBus::new(clock.clone())),
        clock,
        Arc::new(SeqIds::new()),
        FailPoints::none(),
        probe,
        lil_core::watch::WatchConfig::default(),
    )
}

fn ctx(open: &Arc<OpenWorkspace>, hub: &Arc<WorkspaceHub>) -> CallCtx {
    let clock: Arc<dyn Clock> = FakeClock::new();
    let events = Arc::new(EventBus::new(clock.clone()));
    let jobs = lil_core::jobs::Jobs::new(
        hub.states().clone(),
        hub.clone(),
        events.clone(),
        clock,
        Arc::new(SeqIds::new()),
        FailPoints::none(),
    );
    CallCtx {
        session: Arc::new(Session {
            id: "s_0000000000000001".into(),
            caller: CallerKind::Cli,
            non_interactive: true,
            workspace: Some(open.ws.clone()),
            capabilities: Vec::new(),
            client_pid: 0,
            profile_id: None,
        }),
        trace_id: "t_index".into(),
        settings: Settings::default(),
        events,
        workspace: Some(open.clone()),
        project: None,
        record: Arc::new(lil_core::pipeline::RecordSlot::new()),
        jobs,
        submitted: Arc::new(lil_core::jobs::SubmittedSlot::new()),
        reservation: None,
        confirmed_via: None,
        idem_key: None,
        call_id: String::new(),
        tool: String::new(),
        arguments: serde_json::Value::Null,
        retry_of: None,
        redispatch: None,
        hold: Default::default(),
    }
}

/// Runs the read tool `name` as the dispatcher would: arguments checked first.
async fn call(ctx: &CallCtx, name: &str, args: Value) -> Result<Value, ErrorBody> {
    let mut reg = Registry::new();
    register_asset_read_tools(&mut reg);
    let tool = reg
        .get(name)
        .unwrap_or_else(|| panic!("{name} is registered"));
    if let Err(why) = tool.validate(&args) {
        return Err(ErrorBody::new(&codes::PARAMS_INVALID, why, "t_index"));
    }
    tool.run(ctx, args).await.map(|out| out.structured)
}

async fn call_ok(ctx: &CallCtx, name: &str, args: Value) -> Value {
    call(ctx, name, args.clone())
        .await
        .unwrap_or_else(|e| panic!("{name} {args}: {e:?}"))
}

fn ids(page: &Value) -> Vec<String> {
    page["assets"]
        .as_array()
        .unwrap_or_else(|| panic!("no assets list: {page}"))
        .iter()
        .map(|a| {
            format!(
                "{}/{}",
                a["project"].as_str().unwrap(),
                a["asset_id"].as_str().unwrap()
            )
        })
        .collect()
}

fn query() -> AssetQuery {
    AssetQuery {
        sort: (SortField::AssetId, SortDir::Asc),
        limit: 200,
        ..AssetQuery::default()
    }
}

// ---------------------------------------------------------------------------------------------
// Open, schema and rebuilds (ARCH-089).
// ---------------------------------------------------------------------------------------------

#[tokio::test] // spec: ARCH-089, CORE-005
async fn fresh_index_is_wal_and_versioned() {
    let fx = fx();
    let index = fx.open(Arc::new(SystemProbe));
    assert!(
        index.needs_rebuild(),
        "a new index.db starts with a cold rebuild"
    );
    index.rebuild().await.unwrap();
    let db = Connection::open(&fx.db).unwrap();
    let mode: String = db
        .pragma_query_value(None, "journal_mode", |r| r.get(0))
        .unwrap();
    assert_eq!(mode.to_ascii_lowercase(), "wal");
    let version: i64 = db
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, lil_core::index::INDEX_SCHEMA_VERSION);
    assert_eq!(version, 6);
    drop(db);
    drop(index);

    // A healthy index.db is kept: the next open reconciles it instead.
    let again = fx.open(Arc::new(SystemProbe));
    assert!(!again.needs_rebuild());
}

/// `projects.list`'s counts come from one grouped count, which agrees with each project's assets;
/// a project without assets isn't in it.
#[tokio::test] // spec: APP-111, ARCH-089
async fn asset_counts_agree_with_each_projects_assets() {
    let fx = fx();
    for (project, asset) in [("p", "a"), ("p", "b"), ("p", "c"), ("q", "d")] {
        fx.write(
            &format!("projects/{project}/assets/{asset}/{asset}.manifest.json"),
            &manifest_json(project, asset, json!({})),
        );
    }
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    let counts = index.asset_counts().await.unwrap();
    assert_eq!(counts.get("p"), Some(&3));
    assert_eq!(counts.get("q"), Some(&1));
    assert_eq!(counts.len(), 2, "{counts:?}");
    for (project, n) in &counts {
        let rows = index.assets_of(project).await.unwrap();
        assert_eq!(u64::try_from(rows.len()).unwrap(), *n, "{project}");
    }
}

/// An index.db with one asset in it, closed.
async fn indexed_once(fx: &Fx) {
    fx.write(
        "projects/p/assets/a/a.manifest.json",
        &manifest_json("p", "a", json!({})),
    );
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    assert!(index.asset("p", "a").await.unwrap().is_some());
}

#[tokio::test] // spec: ARCH-089
async fn version_mismatch_or_failed_quick_check_rebuilds() {
    let fx = fx();

    // Another user_version.
    indexed_once(&fx).await;
    Connection::open(&fx.db)
        .unwrap()
        .pragma_update(None, "user_version", 7)
        .unwrap();
    let index = fx.open(Arc::new(SystemProbe));
    assert!(index.needs_rebuild(), "a user_version mismatch rebuilds");
    assert_eq!(index.asset("p", "a").await.unwrap(), None, "created afresh");
    index.rebuild().await.unwrap();
    assert!(index.asset("p", "a").await.unwrap().is_some());
    drop(index);
    let version: i64 = Connection::open(&fx.db)
        .unwrap()
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, 6);

    // A damaged page: quick_check fails (or SQLite refuses the file).
    {
        let db = Connection::open(&fx.db).unwrap();
        db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
    }
    let mut bytes = std::fs::read(&fx.db).unwrap();
    assert!(bytes.len() > 8192, "{} bytes", bytes.len());
    for b in &mut bytes[4096..8192] {
        *b = 0xAB;
    }
    write_file(&fx.db, &bytes);
    let index = fx.open(Arc::new(SystemProbe));
    assert!(index.needs_rebuild(), "a failed quick_check rebuilds");
    assert_eq!(index.asset("p", "a").await.unwrap(), None);
    drop(index);

    // A file that isn't a database at all.
    write_file(&fx.db, &[0xAB; 4096]);
    let index = fx.open(Arc::new(SystemProbe));
    assert!(index.needs_rebuild());
    index.rebuild().await.unwrap();
    assert!(index.asset("p", "a").await.unwrap().is_some());
}

// ---------------------------------------------------------------------------------------------
// Reconcile (CORE-041).
// ---------------------------------------------------------------------------------------------

#[tokio::test] // spec: CORE-041
async fn reconcile_hashes_only_changed_files() {
    let fx = fx();
    fx.write("notes/a.txt", b"a");
    fx.write("notes/b.txt", b"b");
    fx.write("notes/c.txt", b"c");
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    let first = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(first.hashed, 3, "{first:?}");
    assert_eq!(first.changed.len(), 3, "{first:?}");

    let second = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(second.hashed, 0, "{second:?}");
    assert_eq!(second.unchanged, 3, "{second:?}");
    assert!(second.changed.is_empty());

    fx.write("notes/b.txt", b"bigger b");
    let third = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(third.hashed, 1, "{third:?}");
    assert_eq!(third.changed, [p("notes/b.txt")]);
    let rows = index.files_of_path(&p("notes/b.txt")).await.unwrap();
    assert_eq!(rows.and_then(|r| r.sha256), Some(sha256_bytes(b"bigger b")));
}

/// Files an outside program left under names the store refuses to write (`COM0.png`, a
/// console device's `CONIN$`, a path over the 180-character budget) don't fail the
/// reconcile: they stay indexed, and the report names them in `invalid_names` (plan 4c
/// follow-up 3, concern 5; Appendix E).
#[tokio::test] // spec: CORE-041
async fn reconcile_carries_on_past_a_reserved_file_name() {
    let fx = fx();
    fx.write("notes/a.txt", b"a");
    fx.write("notes/COM0.png", b"com zero");
    // `CONIN$` opens the console unless spelled verbatim.
    let conin = PathBuf::from(format!(
        r"\\?\{}",
        fx.file("notes").join("CONIN$").display()
    ));
    write_file(&conin, b"console in");
    let long = format!("notes/{}.png", "l".repeat(190));
    let verbatim = PathBuf::from(format!(r"\\?\{}", fx.file(&long).display()));
    write_file(&verbatim, b"long");
    let index = fx.open(Arc::new(SystemProbe));
    let report = index
        .reconcile(Scope::All)
        .await
        .expect("the reconcile carries on");
    assert_eq!(report.hashed, 4, "{report:?}");
    assert_eq!(report.changed.len(), 4, "{report:?}");
    assert!(report.changed.contains(&p("notes/a.txt")), "{report:?}");
    let invalid: Vec<&str> = report.invalid_names.iter().map(WsPath::as_str).collect();
    assert_eq!(
        invalid,
        ["notes/COM0.png", "notes/CONIN$", long.as_str()],
        "{report:?}"
    );
    let a = index.files_of_path(&p("notes/a.txt")).await.unwrap();
    assert_eq!(a.and_then(|r| r.sha256), Some(sha256_bytes(b"a")));
    let hashes = index.file_hashes().await.unwrap();
    for bytes in [b"com zero".as_slice(), b"console in"] {
        assert!(
            hashes.contains(&sha256_bytes(bytes)),
            "indexed as an ordinary file"
        );
    }
}

#[tokio::test] // spec: CORE-041, ARCH-075
async fn store_writes_feed_the_index_without_rehashing() {
    let fx = fx();
    let state = Arc::new(
        StateDb::open(
            &fx.root.parent().unwrap().join("local-st").join("state.db"),
            StateScope::Workspace,
            no_fatal(),
        )
        .unwrap(),
    );
    let store = Store::new(
        fx.root.clone(),
        state,
        FailPoints::none(),
        fx.clock.clone(),
        Arc::new(SeqIds::new()),
        Arc::new(SystemProbe),
    );
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    index.rebuild().await.unwrap();
    store.set_sink(index.clone());

    let written = store
        .write(
            &p("notes/new.txt"),
            b"from the store".to_vec(),
            Expect::New,
            Writer::Other,
        )
        .await
        .unwrap();
    assert_eq!(
        probe.reads("new.txt"),
        0,
        "the index never re-read the store's file"
    );
    let row = index
        .files_of_path(&p("notes/new.txt"))
        .await
        .unwrap()
        .expect("a row");
    assert_eq!(row.sha256.as_deref(), Some(written.sha256.as_str()));
    assert_eq!(row.identity, Some(written.identity));
    assert_eq!(row.state, FileState::Ok);

    // A manifest written by the store becomes an asset row.
    let manifest = p("projects/p/assets/a/a.manifest.json");
    store
        .write(
            &manifest,
            manifest_json("p", "a", json!({})),
            Expect::New,
            Writer::Other,
        )
        .await
        .unwrap();
    let asset = index.asset("p", "a").await.unwrap().expect("an asset row");
    assert_eq!(asset.manifest, manifest);
    assert_eq!(asset.status.as_deref(), Some("candidate"));

    // Nothing left to hash at the next reconcile.
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.hashed, 0, "{report:?}");
}

#[tokio::test] // spec: CORE-041, ARCH-089
async fn volume_without_stable_ids_ignores_id_churn() {
    let fx = fx();
    fx.write("notes/a.txt", b"a");
    fx.write("notes/b.txt", b"b");
    let old = filetime(NOW - 3600);
    let probe = FakeProbe::with(|b| {
        b.volume = Volume::Fs("FAT32");
        b.churn = true;
        b.last_write.insert("a.txt".into(), old);
        b.last_write.insert("b.txt".into(), old);
    });
    let index = fx.open(probe.clone());
    index.reconcile(Scope::All).await.unwrap();
    fx.clock.advance(Duration::from_secs(60));
    probe.next_epoch();
    let second = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(
        second.hashed, 0,
        "FileId and ChangeTime churn is ignored: {second:?}"
    );
    assert_eq!(second.unchanged, 2);

    // On a stable volume a FileId change alone is a change.
    probe.set(|b| {
        b.volume = Volume::Fs("NTFS");
        b.churn = false;
    });
    index.reconcile(Scope::All).await.unwrap();
    let settled = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(settled.hashed, 0, "{settled:?}");
    probe.set(|b| {
        b.file_ids.insert("a.txt".into(), [7; 16]);
    });
    let moved = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(moved.hashed, 1, "{moved:?}");
}

#[tokio::test] // spec: CORE-041, ARCH-089
async fn recent_mtime_is_hashed_on_volumes_without_stable_ids() {
    let fx = fx();
    fx.write("notes/recent.txt", b"first");
    fx.write("notes/older.txt", b"first");
    let probe = FakeProbe::with(|b| {
        b.volume = Volume::Fs("FAT32");
        // Written 1 s before the scan, and an hour before it.
        b.last_write.insert("recent.txt".into(), filetime(NOW - 1));
        b.last_write
            .insert("older.txt".into(), filetime(NOW - 3600));
    });
    let index = fx.open(probe.clone());
    index.reconcile(Scope::All).await.unwrap();

    // Rewritten with the same size inside the same 2-second FAT tick: size and last write
    // match the row, but the recent one is hashed anyway.
    fx.write("notes/recent.txt", b"other");
    fx.write("notes/older.txt", b"other");
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.hashed, 1, "{report:?}");
    assert_eq!(report.changed, [p("notes/recent.txt")]);
    let recent = index
        .files_of_path(&p("notes/recent.txt"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(recent.sha256, Some(sha256_bytes(b"other")));
}

#[tokio::test] // spec: CORE-041, ARCH-079
async fn cloud_placeholder_is_indexed_but_never_read() {
    let fx = fx();
    fx.write("notes/cloud.png", b"only in the cloud");
    fx.write("notes/local.png", b"here");
    let probe = FakeProbe::with(|b| {
        b.placeholders.insert("cloud.png".into());
    });
    let index = fx.open(probe.clone());
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.cloud_only, [p("notes/cloud.png")]);
    index.rebuild().await.unwrap();
    index.verify_pending(100).await.unwrap();
    index.reconcile(Scope::All).await.unwrap();
    assert_eq!(
        probe.reads("cloud.png"),
        0,
        "a placeholder is never opened for reading"
    );
    let row = index
        .files_of_path(&p("notes/cloud.png"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.state, FileState::CloudOnly);
    assert_eq!(row.size, 17);
}

#[tokio::test] // spec: CORE-041
async fn refs_cross_folder_move_changes_id_without_a_false_change() {
    let fx = fx();
    let from = "projects/p/assets/a/candidates/r_20270115_0800/x.png";
    let to = "projects/p/assets/a/v1.0.0/x.png";
    fx.write(from, b"chosen");
    let probe = FakeProbe::with(|b| {
        b.volume = Volume::Fs("ReFS");
        b.refs_ids = true;
    });
    let index = fx.open(probe.clone());
    index.reconcile(Scope::All).await.unwrap();
    let before = index.files_of_path(&p(from)).await.unwrap().unwrap();

    // The store moves the file and reports the identity it has after the move.
    outside_move(&fx.file(from), &fx.file(to));
    let identity = probe.identity(&fx.file(to)).unwrap();
    assert_ne!(Some(identity.file_id), before.identity.map(|i| i.file_id));
    index
        .applied(&[StoreEvent {
            path: p(to),
            kind: ChangeKind::MovedFrom(p(from)),
            sha256: Some(sha256_bytes(b"chosen")),
            identity: Some(identity),
        }])
        .await;
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.hashed, 0, "{report:?}");
    assert!(report.changed.is_empty(), "{report:?}");
    assert!(index.files_of_path(&p(from)).await.unwrap().is_none());
}

#[tokio::test] // spec: CORE-041, ARCH-089
async fn volume_info_error_counts_as_no_stable_ids() {
    let fx = fx();
    fx.write("notes/a.txt", b"a");
    let probe = FakeProbe::with(|b| {
        b.volume = Volume::Fails;
        b.churn = true;
        b.last_write.insert("a.txt".into(), filetime(NOW - 3600));
    });
    let index = fx.open(probe.clone());
    assert_eq!(index.reconcile(Scope::All).await.unwrap().hashed, 1);
    probe.next_epoch();
    let second = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(second.hashed, 0, "{second:?}");
    fx.write("notes/a.txt", b"longer a");
    let third = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(third.hashed, 1, "a size change still counts: {third:?}");
}

#[tokio::test] // spec: ARCH-079
async fn unstable_read_is_parked_not_hashed() {
    let fx = fx();
    fx.write("notes/busy.txt", b"old");
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    index.reconcile(Scope::All).await.unwrap();

    fx.write("notes/busy.txt", b"new bytes");
    probe.set(|b| {
        b.unstable.insert("busy.txt".into());
    });
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.parked, [p("notes/busy.txt")], "{report:?}");
    assert_eq!(report.hashed, 0, "{report:?}");
    assert!(report.removed.is_empty() && report.missing.is_empty());
    let row = index
        .files_of_path(&p("notes/busy.txt"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        row.sha256,
        Some(sha256_bytes(b"old")),
        "the old row is kept"
    );

    probe.set(|b| {
        b.unstable.clear();
    });
    let retried = index.retry_parked().await.unwrap();
    assert_eq!(retried.changed, [p("notes/busy.txt")], "{retried:?}");
    assert!(retried.parked.is_empty());
    let row = index
        .files_of_path(&p("notes/busy.txt"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.sha256, Some(sha256_bytes(b"new bytes")));
}

#[tokio::test] // spec: ARCH-079
async fn locked_read_is_parked_not_removed() {
    let fx = fx();
    fx.write("notes/held.txt", b"old");
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    index.reconcile(Scope::All).await.unwrap();
    fx.write("notes/held.txt", b"rewritten");
    probe.set(|b| {
        b.locked.insert("held.txt".into());
    });
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.parked, [p("notes/held.txt")], "{report:?}");
    assert!(report.removed.is_empty(), "{report:?}");
    let row = index
        .files_of_path(&p("notes/held.txt"))
        .await
        .unwrap()
        .expect("never removed");
    assert_eq!(row.sha256, Some(sha256_bytes(b"old")));
    assert_eq!(row.state, FileState::Ok);

    probe.set(|b| {
        b.locked.clear();
    });
    index.retry_parked().await.unwrap();
    let row = index
        .files_of_path(&p("notes/held.txt"))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(row.sha256, Some(sha256_bytes(b"rewritten")));
}

/// The manifest of [`held_after_a_write`].
const HELD: &str = "projects/p/assets/held/held.manifest.json";

/// `held`, with 1.0.0 sealed and no notes, reconciled; then a store write of its manifest with
/// a counted open note, reported while the index's read of the file fails with error 32 (an
/// antivirus scan or a sync client holding the new file). The index, the probe and the
/// manifest's bytes before the write.
async fn held_after_a_write(fx: &Fx) -> (Arc<Index>, Arc<FakeProbe>, Vec<u8>) {
    let before = manifest_json("p", "held", json!({"approved_version": "1.0.0"}));
    fx.write(HELD, &before);
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    index.reconcile(Scope::All).await.unwrap();
    assert_eq!(
        index.asset("p", "held").await.unwrap().unwrap().open_notes,
        0
    );

    let after = manifest_json(
        "p",
        "held",
        json!({"approved_version": "1.0.0",
               "notes": [stored_note(1, json!({"version": "1.0.0"}), "open")], "notes_seq": 1}),
    );
    fx.write(HELD, &after);
    probe.set(|b| {
        b.locked.insert("held.manifest.json".into());
    });
    let identity = probe.identity(&fx.file(HELD)).unwrap();
    index
        .applied(&[StoreEvent {
            path: p(HELD),
            kind: ChangeKind::Written,
            sha256: Some(sha256_bytes(&after)),
            identity: Some(identity),
        }])
        .await;
    (index, probe, before)
}

fn open_notes_query() -> AssetQuery {
    AssetQuery {
        notes: Some(NotesFilter::Open),
        ..query()
    }
}

/// A manifest the index can't read again right after a store write isn't recorded as indexed; the
/// write's own scoped rescan parks it, and once the read works, the retry of the parked paths
/// parses it (no full reconcile).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-079, CORE-180
async fn a_manifest_the_index_cannot_reread_after_a_write_is_parsed_once_it_can() {
    let fx = fx();
    let (index, probe, _) = held_after_a_write(&fx).await;
    probe.set(|b| {
        b.locked.clear();
    });
    index.retry_parked().await.unwrap();
    assert_eq!(
        index.asset("p", "held").await.unwrap().unwrap().open_notes,
        1
    );
    assert_eq!(ids_of(&index, open_notes_query()).await, ["p/held"]);
}

/// The same with the file held for good: the asset keeps its old row, the files row keeps the
/// old bytes' identity, and the manifest stays parked for a retry.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-079, CORE-180
async fn a_manifest_the_index_cannot_reread_stays_parked() {
    let fx = fx();
    let (index, _probe, before) = held_after_a_write(&fx).await;
    // The write's own scoped rescan parked it, before any full reconcile.
    let report = index.retry_parked().await.unwrap();
    assert_eq!(report.parked, [p(HELD)], "{report:?}");
    index.reconcile(Scope::All).await.unwrap();
    let row = index.asset("p", "held").await.unwrap().unwrap();
    assert_eq!(row.open_notes, 0);
    assert!(!row.needs_repair);
    assert!(ids_of(&index, open_notes_query()).await.is_empty());
    let file = index.files_of_path(&p(HELD)).await.unwrap().unwrap();
    assert_eq!(file.sha256, Some(sha256_bytes(&before)));
    let report = index.retry_parked().await.unwrap();
    assert_eq!(report.parked, [p(HELD)], "{report:?}");
}

/// The workspace's background tick re-checks parked paths, so a manifest held at the write is
/// parsed once the hold ends with no further file event, no watcher and no full reconcile.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-079, CORE-180
async fn the_background_tick_retries_a_parked_manifest() {
    let fx = fx();
    let (index, probe, _) = held_after_a_write(&fx).await;
    probe.set(|b| {
        b.locked.clear();
    });
    // The first tick re-check is due 1 s after parking (the index's clock is the fake one).
    fx.clock.advance(Duration::from_secs(1));
    let shut = Arc::new(AtomicBool::new(false));
    lil_core::workspace::spawn_index_ticks(
        &index,
        None,
        shut.clone(),
        fx.root.clone(),
        lil_core::events::PlacedSink::default(),
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let row = index.asset("p", "held").await.unwrap().unwrap();
        if row.open_notes == 1 {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the tick never re-read the parked manifest: {row:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(ids_of(&index, open_notes_query()).await, ["p/held"]);
    shut.store(true, Ordering::SeqCst);
}

/// The held manifest's `open_notes` in the index.
async fn held_open_notes(index: &Index) -> u32 {
    index.asset("p", "held").await.unwrap().unwrap().open_notes
}

/// The tick re-checks a parked path when due, 1, 2, 4, 8 and 16 s apart, and a batch's re-check
/// costs nothing of that budget and doesn't move the due time. A manifest held through four tick
/// re-checks (and many batch re-checks) and released before the fifth is read by the fifth.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-079, CORE-180
async fn a_parked_manifest_held_through_four_tick_rechecks_is_read_by_the_fifth() {
    let fx = fx();
    let (index, probe, _) = held_after_a_write(&fx).await;
    let parked = index.now();
    // Due 1, 3, 7, 15 and 31 s after parking.
    for at in [1, 3, 7, 15] {
        let due = parked + Duration::from_secs(at);
        let early = index
            .retry_parked_due(due - Duration::from_millis(1))
            .await
            .unwrap();
        assert!(early.parked.is_empty(), "not due yet at {at} s: {early:?}");
        let report = index.retry_parked_due(due).await.unwrap();
        assert_eq!(report.parked, [p(HELD)], "{at} s: {report:?}");
        for _ in 0..PARKED_RETRIES {
            let batch = index.retry_parked().await.unwrap();
            assert_eq!(batch.parked, [p(HELD)], "{at} s: {batch:?}");
        }
        assert_eq!(held_open_notes(&index).await, 0);
    }
    probe.set(|b| {
        b.locked.clear();
    });
    let report = index
        .retry_parked_due(parked + Duration::from_secs(31))
        .await
        .unwrap();
    assert!(report.parked.is_empty(), "{report:?}");
    assert_eq!(held_open_notes(&index).await, 1);
}

/// A path still held at the fifth tick re-check leaves the list (no later tick or batch reads it),
/// and a full reconcile then reads it by its changed identity.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-079, CORE-180
async fn a_parked_manifest_held_past_the_fifth_tick_recheck_is_left_for_the_rescan() {
    let fx = fx();
    let (index, probe, _) = held_after_a_write(&fx).await;
    let parked = index.now();
    for at in [1, 3, 7, 15, 31] {
        let report = index
            .retry_parked_due(parked + Duration::from_secs(at))
            .await
            .unwrap();
        assert_eq!(report.parked, [p(HELD)], "{at} s: {report:?}");
    }
    probe.set(|b| {
        b.locked.clear();
    });
    index
        .retry_parked_due(parked + Duration::from_secs(3600))
        .await
        .unwrap();
    index.retry_parked().await.unwrap();
    assert_eq!(held_open_notes(&index).await, 0, "gone from the list");
    index.reconcile(Scope::All).await.unwrap();
    assert_eq!(held_open_notes(&index).await, 1);
}

/// A manifest the store wrote that is read but doesn't parse is told apart from one that can't
/// be read: it isn't parked, its files row takes the new bytes, and the asset keeps its last
/// indexed values, marked as needing repair.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-079, CORE-180
async fn a_manifest_that_stops_parsing_after_a_write_keeps_its_last_values() {
    let fx = fx();
    let before = manifest_json(
        "p",
        "held",
        json!({"approved_version": "1.0.0",
               "notes": [stored_note(1, json!({"version": "1.0.0"}), "open")], "notes_seq": 1}),
    );
    fx.write(HELD, &before);
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    index.reconcile(Scope::All).await.unwrap();
    assert_eq!(
        index.asset("p", "held").await.unwrap().unwrap().open_notes,
        1
    );

    let after = b"{ not json".to_vec();
    fx.write(HELD, &after);
    let identity = probe.identity(&fx.file(HELD)).unwrap();
    index
        .applied(&[StoreEvent {
            path: p(HELD),
            kind: ChangeKind::Written,
            sha256: Some(sha256_bytes(&after)),
            identity: Some(identity),
        }])
        .await;
    let row = index.asset("p", "held").await.unwrap().unwrap();
    assert_eq!(row.open_notes, 1);
    assert!(row.needs_repair);
    let file = index.files_of_path(&p(HELD)).await.unwrap().unwrap();
    assert_eq!(file.sha256, Some(sha256_bytes(&after)));
    assert!(index.retry_parked().await.unwrap().parked.is_empty());
}

const ASSET: &str = "projects/p/assets/a";

#[tokio::test] // spec: ARCH-079, CORE-038
async fn removed_recorded_files_are_missing_and_recover() {
    let fx = fx();
    let sealed = b"sealed bytes";
    let open_file = b"open run file";
    let manifest = manifest_json(
        "p",
        "a",
        json!({
            "hashes": {"v1.0.0/s.png": format!("sha256:{}", sha256_bytes(sealed))},
            "candidate_runs": [
                {"run_id": "r_20270101_0800", "status": "selected", "target_version": "1.0.0",
                 "files": [{"path": "candidates/r_20270101_0800/chosen.png", "role": "candidate",
                            "sha256": sha256_bytes(b"chosen")}]},
                {"run_id": "r_20270102_0800", "status": "rejected", "target_version": "1.0.0",
                 "files": [{"path": "candidates/r_20270102_0800/no.png", "role": "candidate",
                            "sha256": sha256_bytes(b"no")}]},
                {"run_id": "r_20270103_0800", "status": "open", "target_version": "1.1.0",
                 "files": [{"path": "candidates/r_20270103_0800/c.png", "role": "candidate",
                            "sha256": sha256_bytes(open_file)}]},
            ],
        }),
    );
    let paths = [
        format!("{ASSET}/a.manifest.json"),
        format!("{ASSET}/v1.0.0/s.png"),
        format!("{ASSET}/candidates/r_20270103_0800/c.png"),
        format!("{ASSET}/candidates/r_20270101_0800/chosen.png"),
        format!("{ASSET}/candidates/r_20270102_0800/no.png"),
        format!("{ASSET}/work/scratch.txt"),
    ];
    fx.write(&paths[0], &manifest);
    fx.write(&paths[1], sealed);
    fx.write(&paths[2], open_file);
    fx.write(&paths[3], b"chosen");
    fx.write(&paths[4], b"no");
    fx.write(&paths[5], b"scratch");
    let index = fx.open(Arc::new(SystemProbe));
    index.reconcile(Scope::All).await.unwrap();
    for path in &paths {
        outside_remove(&fx.file(path));
    }

    let report = index.reconcile(Scope::All).await.unwrap();
    let mut missing: Vec<&str> = report.missing.iter().map(WsPath::as_str).collect();
    missing.sort_unstable();
    let mut want_missing = vec![paths[0].as_str(), paths[1].as_str(), paths[2].as_str()];
    want_missing.sort_unstable();
    assert_eq!(missing, want_missing, "{report:?}");
    let mut removed: Vec<&str> = report.removed.iter().map(WsPath::as_str).collect();
    removed.sort_unstable();
    let mut want_removed = vec![paths[3].as_str(), paths[4].as_str(), paths[5].as_str()];
    want_removed.sort_unstable();
    assert_eq!(removed, want_removed, "{report:?}");

    let s = index.files_of_path(&p(&paths[1])).await.unwrap().unwrap();
    assert_eq!(s.state, FileState::Missing);
    assert_eq!(
        s.sha256,
        Some(sha256_bytes(sealed)),
        "the last SHA-256 is kept"
    );
    for gone in &paths[3..] {
        assert!(
            index.files_of_path(&p(gone)).await.unwrap().is_none(),
            "{gone}"
        );
    }
    let asset = index.asset("p", "a").await.unwrap();
    assert!(asset.is_some(), "the asset row stays with its last values");
    assert_eq!(asset.unwrap().status.as_deref(), Some("candidate"));

    // The sealed file comes back with the same bytes: `ok` again.
    fx.write(&paths[1], sealed);
    index.reconcile(Scope::All).await.unwrap();
    let s = index.files_of_path(&p(&paths[1])).await.unwrap().unwrap();
    assert_eq!(s.state, FileState::Ok);
    let report = index.reconcile(Scope::All).await.unwrap();
    assert!(
        report.missing.is_empty(),
        "missing is reported once: {report:?}"
    );
}

/// A run with no `status` is open, so a file removed from it is still expected: `missing`, with
/// its last SHA-256, not deleted from the index; a trashed one's is deleted.
#[tokio::test] // spec: ARCH-079, CORE-038, CORE-180
async fn a_removed_file_of_a_run_with_no_status_is_missing() {
    let fx = fx();
    let kept = b"status-less run file";
    let gone = b"trashed run file";
    let manifest = manifest_json(
        "p",
        "a",
        json!({
            "candidate_runs": [
                {"run_id": "r_20270104_0800", "target_version": "1.0.0",
                 "files": [{"path": "candidates/r_20270104_0800/c.png", "role": "candidate",
                            "sha256": sha256_bytes(kept)}]},
                {"run_id": "r_20270105_0800", "target_version": "1.0.0",
                 "trashed_utc": "2027-01-06T08:00:00Z",
                 "files": [{"path": "candidates/r_20270105_0800/t.png", "role": "candidate",
                            "sha256": sha256_bytes(gone)}]},
            ],
        }),
    );
    let paths = [
        format!("{ASSET}/a.manifest.json"),
        format!("{ASSET}/candidates/r_20270104_0800/c.png"),
        format!("{ASSET}/candidates/r_20270105_0800/t.png"),
    ];
    fx.write(&paths[0], &manifest);
    fx.write(&paths[1], kept);
    fx.write(&paths[2], gone);
    let index = fx.open(Arc::new(SystemProbe));
    index.reconcile(Scope::All).await.unwrap();
    outside_remove(&fx.file(&paths[1]));
    outside_remove(&fx.file(&paths[2]));

    let report = index.reconcile(Scope::All).await.unwrap();
    let missing: Vec<&str> = report.missing.iter().map(WsPath::as_str).collect();
    assert_eq!(missing, [paths[1].as_str()], "{report:?}");
    let removed: Vec<&str> = report.removed.iter().map(WsPath::as_str).collect();
    assert_eq!(removed, [paths[2].as_str()], "{report:?}");
    let row = index.files_of_path(&p(&paths[1])).await.unwrap().unwrap();
    assert_eq!(row.state, FileState::Missing);
    assert_eq!(
        row.sha256,
        Some(sha256_bytes(kept)),
        "the last SHA-256 is kept"
    );
    assert!(index.files_of_path(&p(&paths[2])).await.unwrap().is_none());
}

/// An open run of the asset `<project>/<asset>` whose one file, `c.png`, has a recorded hash.
fn open_run(project: &str, asset: &str, run_id: &str) -> Value {
    json!({"run_id": run_id, "status": "open", "path": format!("candidates/{run_id}/"),
           "files": [{"path": format!("candidates/{run_id}/c.png"), "role": "candidate",
                      "sha256": sha256_bytes(format!("{project}/{asset}/{run_id}").as_bytes())}]})
}

/// The paths of a cold rebuild's `missing`, sorted.
async fn rebuilt_missing(index: &Index) -> Vec<String> {
    let report = index.rebuild().await.unwrap();
    let mut missing: Vec<String> = report
        .missing
        .iter()
        .map(|m| m.as_str().to_string())
        .collect();
    missing.sort();
    missing
}

/// Ruling P2b-R28 finds a run's folder from its files' paths: the `candidates` segment of the
/// asset's own layout, the last one before the run (`projects/<p>/assets/<a>/candidates/<run>`),
/// not the first in the path. With a project and an asset both called `candidates`, the first one
/// is `projects/candidates/`, so the "folder" was `projects/candidates/assets`, which is there:
/// the files of a run that was never on this machine were called `missing`.
#[tokio::test] // spec: CORE-038, ARCH-079
async fn run_folder_uses_the_last_candidates_segment() {
    let fx = fx();
    let asset = "projects/candidates/assets/candidates";
    let away = "r_20270101_0800";
    let here = "r_20270102_0800";
    fx.write(
        &format!("{asset}/candidates.manifest.json"),
        &manifest_json(
            "candidates",
            "candidates",
            json!({"candidate_runs": [open_run("candidates", "candidates", away),
                                      open_run("candidates", "candidates", here)]}),
        ),
    );
    // `here`'s folder is on this machine, without its file; `away`'s isn't.
    fx.write(&format!("{asset}/candidates/{here}/other.png"), b"other");
    let index = fx.open(Arc::new(SystemProbe));

    assert_eq!(
        rebuilt_missing(&index).await,
        [format!("{asset}/candidates/{here}/c.png")],
        "only the file gone from a run folder that is there is missing"
    );
}

/// Ruling P2b-R28's exemption needs the run's folder to be confirmed absent (`NotFound`). A run
/// folder that can't be looked at (any other error taking its identity: access denied, …) gets
/// no exemption: its expected files the walk didn't find are listed as `missing`, as anywhere
/// else, instead of being left out of the index.
#[tokio::test] // spec: CORE-038, ARCH-079
async fn runs_elsewhere_exempts_only_absent_run_folders() {
    let fx = fx();
    let (denied, away) = ("r_20270101_0800", "r_20270102_0800");
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json(
            "p",
            "a",
            json!({"candidate_runs": [open_run("p", "a", denied), open_run("p", "a", away)]}),
        ),
    );
    // `denied`'s folder is there, without its file, and can't be looked at; `away`'s isn't there.
    fx.write(&format!("{ASSET}/candidates/{denied}/other.png"), b"other");
    let probe = FakeProbe::with(|b| {
        b.denied.insert(denied.to_string());
    });
    let index = fx.open(probe);

    assert_eq!(
        rebuilt_missing(&index).await,
        [format!("{ASSET}/candidates/{denied}/c.png")],
        "a folder that can't be looked at isn't a folder that is absent"
    );
}

/// A cold rebuild that never commits (the core stopped, or the rebuild failed) is done again in
/// full at the next open, even after a whole reconcile ran in between: until one finishes, a
/// file that a manifest records and that vanished while no core watched is listed `missing`
/// only by a cold rebuild (CORE-038).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-038, ARCH-089
async fn an_interrupted_first_rebuild_is_redone_at_the_next_open() {
    let fx = fx();
    let x = b"sealed x".as_slice();
    fx.write(&format!("{ASSET}/v1.0.0/x.png"), x);
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json(
            "p",
            "a",
            json!({"approved_version": "1.0.0", "hashes": {
                "v1.0.0/x.png": format!("sha256:{}", sha256_bytes(x)),
                "v1.0.0/gone.png": format!("sha256:{}", sha256_bytes(b"gone")),
            }}),
        ),
    );
    {
        // The first rebuild fails before it commits.
        let failing = FakeProbe::with(|b| b.volume = Volume::Panics);
        let index = fx.open(failing.clone());
        assert!(index.needs_rebuild());
        assert!(index.rebuild().await.is_err());
        // A whole reconcile commits meanwhile, but it isn't a rebuild.
        failing.set(|b| b.volume = Volume::Real);
        index.reconcile(Scope::All).await.unwrap();
    }

    let index = fx.open(Arc::new(SystemProbe));
    assert!(index.needs_rebuild(), "no cold rebuild ever finished");
    let report = index.retry_first().await.unwrap();
    assert_eq!(
        report.missing,
        [p(&format!("{ASSET}/v1.0.0/gone.png"))],
        "{report:?}"
    );
    drop(index);
    let index = fx.open(Arc::new(SystemProbe));
    assert!(
        !index.needs_rebuild(),
        "a finished rebuild is warm from then on"
    );
}

/// Every file row, asset and orphan of [`put_asset_a`]'s workspace, as the index has them.
async fn all_rows(index: &Index) -> String {
    let mut files = index.files_of("p", "a").await.unwrap();
    files.extend(index.files_of_path(&p("notes/a.txt")).await.unwrap());
    let assets = index.assets_of("p").await.unwrap();
    let orphans = index.orphans_of("p").await.unwrap();
    format!("{files:#?}\n{assets:#?}\n{orphans:#?}")
}

/// The asset `a` with one sealed file it has and one it lost, a note, and a conflict copy.
fn put_asset_a(fx: &Fx) {
    let sealed = b"sealed bytes";
    fx.write(&format!("{ASSET}/v1.0.0/s.png"), sealed);
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json(
            "p",
            "a",
            json!({"hashes": {
                "v1.0.0/s.png": format!("sha256:{}", sha256_bytes(sealed)),
                "v1.0.0/gone.png": format!("sha256:{}", sha256_bytes(b"gone")),
            }}),
        ),
    );
    fx.write("notes/a.txt", b"a");
    fx.write(
        "projects/p/plan.md.lil-conflict-20270101T080000Z",
        b"a copy",
    );
}

/// A workspace folder that is missing (moved, deleted, on an unplugged drive) isn't an empty
/// one: every scan fails and changes no row, also when the folder goes away while the scan runs.
/// Once it is back, a scan finds nothing changed.
#[tokio::test] // spec: ARCH-079, CORE-038
async fn a_scan_without_the_workspace_folder_fails_and_changes_nothing() {
    let fx = fx();
    put_asset_a(&fx);
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    index.rebuild().await.unwrap();
    let before = all_rows(&index).await;
    assert!(before.contains("s.png") && before.contains("lil-conflict"));

    let away = fx.root.with_file_name("ws-away");
    outside_move(&fx.root, &away);
    for scope in [
        Scope::All,
        Scope::Paths(vec![p("notes/a.txt")]),
        Scope::Paths(vec![p("projects"), p(&format!("{ASSET}/a.manifest.json"))]),
    ] {
        let scanned = index.reconcile(scope.clone()).await;
        assert!(
            matches!(scanned, Err(IndexError::Io(_))),
            "{scope:?}: {scanned:?}"
        );
        assert_eq!(all_rows(&index).await, before, "{scope:?}");
    }
    let rebuilt = index.rebuild().await;
    assert!(matches!(rebuilt, Err(IndexError::Io(_))), "{rebuilt:?}");
    assert_eq!(all_rows(&index).await, before, "a cold rebuild");
    outside_move(&away, &fx.root);

    // The folder goes away once the walk has listed its files, when the first one is looked at.
    let gone = Arc::new(AtomicBool::new(true));
    let (hook_gone, root, to) = (gone.clone(), fx.root.clone(), away.clone());
    let installed = probe.hook.set(Box::new(move |_: &Path| {
        if !hook_gone.swap(true, Ordering::SeqCst) {
            outside_move(&root, &to);
        }
    }));
    assert!(installed.is_ok());
    for scope in [Scope::All, Scope::Paths(vec![p("projects")])] {
        gone.store(false, Ordering::SeqCst);
        let scanned = index.reconcile(scope.clone()).await;
        assert!(
            matches!(&scanned, Err(IndexError::Io(why)) if why.contains("folder is missing")),
            "{scope:?}: {scanned:?}"
        );
        assert_eq!(all_rows(&index).await, before, "{scope:?}, midway");
        outside_move(&away, &fx.root);
    }

    let report = index.reconcile(Scope::All).await.unwrap();
    assert!(
        report.missing.is_empty() && report.removed.is_empty() && report.changed.is_empty(),
        "{report:?}"
    );
    assert_eq!(all_rows(&index).await, before);
}

/// The first build of an index whose workspace folder is missing fails: it isn't taken for the
/// build of an empty workspace. The next try does it once the folder is back, and lists what
/// only a cold rebuild lists.
#[tokio::test] // spec: ARCH-079, ARCH-089, CORE-038
async fn a_first_build_without_the_folder_stays_failed_and_heals() {
    let fx = fx();
    put_asset_a(&fx);
    let away = fx.root.with_file_name("ws-away");
    outside_move(&fx.root, &away);
    let index = fx.open(Arc::new(SystemProbe));
    assert!(index.needs_rebuild());
    index.start_first();
    index.ready().await;
    assert!(index.failed());
    assert!(index.ready_result().await.is_err());
    assert!(index.retry_first().await.is_err());
    assert!(index.failed(), "it stays failed while the folder is away");

    outside_move(&away, &fx.root);
    let report = index.retry_first().await.unwrap();
    assert!(!index.failed());
    index.ready_result().await.unwrap();
    assert_eq!(
        report.missing,
        [p(&format!("{ASSET}/v1.0.0/gone.png"))],
        "{report:?}"
    );
    assert!(index.asset("p", "a").await.unwrap().is_some());
}

/// Nothing can be told of an asset folder while the workspace folder itself is missing, so no
/// asset is taken for one that moved away.
#[test] // spec: ARCH-079, CORE-154
fn an_asset_folder_is_absent_only_in_a_workspace_that_is_there() {
    let fx = fx();
    assert_eq!(asset_folder_on_disk(&fx.root, "p", "a"), OnDisk::Absent);
    let away = fx.root.with_file_name("ws-away");
    assert_eq!(asset_folder_on_disk(&away, "p", "a"), OnDisk::Unknown);
}

/// The asset `a`'s manifest.
const MANIFEST_A: &str = "projects/p/assets/a/a.manifest.json";

/// How a held replace goes on once it is let go.
#[derive(Clone, Copy)]
enum LetGo {
    Finish,
    /// The second rename fails: the name stays free, and the earlier content is in the backup.
    Stop,
}

/// A store write of a file that is held between the fallback's two renames: the file's name is
/// free, and its earlier content stands beside it in a backup.
struct HeldReplace {
    go: std::sync::mpsc::Sender<LetGo>,
    write: tokio::task::JoinHandle<()>,
}

impl HeldReplace {
    /// Starts the write of `bytes` to `rel` through a store of its own, which tells no index what
    /// it does, and returns once the name is free.
    async fn start(fx: &Fx, rel: &'static str, bytes: Vec<u8>) -> HeldReplace {
        let state = StateDb::open(
            &fx.root.with_file_name("local-st").join("state.db"),
            StateScope::Workspace,
            no_fatal(),
        )
        .unwrap();
        let fp = Arc::new(FailPoints::parse("store.replace=unsupported").unwrap());
        let (free, name_is_free) = tokio::sync::oneshot::channel();
        let (go, goes_on) = std::sync::mpsc::channel();
        let (free, goes_on) = (Mutex::new(Some(free)), Mutex::new(goes_on));
        fp.on(
            "store.between_renames",
            Box::new(move || {
                let _ = free.lock().unwrap().take().map(|free| free.send(()));
                match goes_on.lock().unwrap().recv_timeout(DEADLINE) {
                    Ok(LetGo::Finish) => Ok(()),
                    _ => Err(std::io::Error::other("the replace stops here")),
                }
            }),
        );
        let store = Store::new(
            fx.root.clone(),
            Arc::new(state),
            fp,
            fx.clock.clone(),
            Arc::new(SeqIds::new()),
            Arc::new(SystemProbe),
        );
        let old = sha256_bytes(&std::fs::read(fx.file(rel)).unwrap());
        let write = tokio::spawn(async move {
            // Its result is the test's own choice (`LetGo`); what counts is what the disk holds.
            let _ = store
                .write(&p(rel), bytes, Expect::Hash(old), Writer::Other)
                .await;
        });
        tokio::time::timeout(DEADLINE, name_is_free)
            .await
            .expect("the write reaches the point between the renames")
            .unwrap();
        assert!(!fx.file(rel).exists());
        HeldReplace { go, write }
    }

    /// Lets the write go on, and returns once it has ended.
    async fn let_go(self, how: LetGo) {
        self.go.send(how).unwrap();
        tokio::time::timeout(DEADLINE, self.write)
            .await
            .expect("the write ends")
            .unwrap();
    }
}

/// A recorded file whose name is free only because the store is replacing it is parked by every
/// scan, never `missing` and never dropped; once the replace has ended, a re-check reads it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-079, CORE-038
async fn a_record_being_replaced_is_never_missing() {
    let fx = fx();
    put_asset_a(&fx);
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    let before = all_rows(&index).await;
    let new = manifest_json("p", "a", json!({"status": "in_review"}));
    let held = HeldReplace::start(&fx, MANIFEST_A, new.clone()).await;
    for scope in [
        Scope::Paths(vec![p(MANIFEST_A)]),
        Scope::Paths(vec![p("projects")]),
        Scope::All,
    ] {
        let report = index.reconcile(scope.clone()).await.unwrap();
        assert_eq!(report.parked, [p(MANIFEST_A)], "{scope:?}: {report:?}");
        assert!(report.missing.is_empty(), "{scope:?}: {report:?}");
        assert_eq!(all_rows(&index).await, before, "{scope:?}");
    }
    held.let_go(LetGo::Finish).await;

    let report = index.retry_parked().await.unwrap();
    assert_eq!(report.changed, [p(MANIFEST_A)], "{report:?}");
    let row = index.files_of_path(&p(MANIFEST_A)).await.unwrap().unwrap();
    assert_eq!(row.state, FileState::Ok);
    assert_eq!(row.sha256, Some(sha256_bytes(&new)));
    assert!(index.retry_parked().await.unwrap().parked.is_empty());

    // A file that no manifest records keeps its row too.
    let held = HeldReplace::start(&fx, "notes/a.txt", b"b".to_vec()).await;
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.parked, [p("notes/a.txt")], "{report:?}");
    assert!(!report.removed.contains(&p("notes/a.txt")), "{report:?}");
    held.let_go(LetGo::Finish).await;
}

/// The replace ends after the scan found the name free and before the scan settles what is gone:
/// nothing stands beside the file any more, but the file is there, so it is parked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-079, CORE-038
async fn a_replace_that_ends_during_the_scan_makes_nothing_missing() {
    let fx = fx();
    put_asset_a(&fx);
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    index.rebuild().await.unwrap();
    let held = HeldReplace::start(&fx, MANIFEST_A, manifest_json("p", "a", json!({}))).await;
    // The scan looks at the note after its walk, which found no manifest.
    let held = Mutex::new(Some(held));
    let handle = tokio::runtime::Handle::current();
    let installed = probe.hook.set(Box::new(move |path: &Path| {
        if name_of(path) == "a.txt"
            && let Some(held) = held.lock().unwrap().take()
        {
            handle.block_on(held.let_go(LetGo::Finish));
        }
    }));
    assert!(installed.is_ok());
    let report = index.reconcile(Scope::All).await.unwrap();
    assert!(report.missing.is_empty(), "{report:?}");
    assert_eq!(report.parked, [p(MANIFEST_A)], "{report:?}");
    let report = index.retry_parked().await.unwrap();
    assert_eq!(report.changed, [p(MANIFEST_A)], "{report:?}");
}

/// A replace that stopped leaves its backup beside the free name. It no longer runs, so it holds
/// nothing back: the record is `missing` at the next re-check, and no longer parked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-079, CORE-038
async fn a_record_whose_replace_stopped_is_missing() {
    let fx = fx();
    put_asset_a(&fx);
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    let held = HeldReplace::start(&fx, MANIFEST_A, manifest_json("p", "a", json!({}))).await;
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.parked, [p(MANIFEST_A)], "{report:?}");
    held.let_go(LetGo::Stop).await;
    let left = std::fs::read_dir(fx.file(ASSET))
        .unwrap()
        .filter(|e| {
            let name = e.as_ref().unwrap().file_name();
            name.to_string_lossy().contains(".lil-bak-")
        })
        .count();
    assert_eq!(left, 1, "the backup stays for recovery");

    let report = index.retry_parked().await.unwrap();
    assert_eq!(report.missing, [p(MANIFEST_A)], "{report:?}");
    assert!(report.parked.is_empty(), "{report:?}");
}

/// What another running program's id stands on can't be told from its replace, so the record is
/// parked, but not for good: it is taken for gone at the last re-check. (Process 4 is Windows'
/// own, which always runs: here it stands for a program that got a dead core's id.)
#[tokio::test] // spec: ARCH-079, CORE-038
async fn a_record_beside_a_strangers_leftover_is_missing_after_the_last_recheck() {
    let fx = fx();
    put_asset_a(&fx);
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    fx.write(&format!("{ASSET}/.a.manifest.json.lil-tmp-4-1"), b"{}");
    outside_remove(&fx.file(MANIFEST_A));
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.parked, [p(MANIFEST_A)], "{report:?}");
    let parked = index.now();
    for at in [1, 3, 7, 15] {
        let due = parked + Duration::from_secs(at);
        let report = index.retry_parked_due(due).await.unwrap();
        assert_eq!(report.parked, [p(MANIFEST_A)], "{at} s: {report:?}");
    }
    let last = parked + Duration::from_secs(31);
    let report = index.retry_parked_due(last).await.unwrap();
    assert_eq!(report.missing, [p(MANIFEST_A)], "{report:?}");
    assert!(report.parked.is_empty(), "{report:?}");
    let report = index.reconcile(Scope::All).await.unwrap();
    assert!(report.parked.is_empty(), "a later scan: {report:?}");
    let row = index.files_of_path(&p(MANIFEST_A)).await.unwrap().unwrap();
    assert_eq!(row.state, FileState::Missing);
}

/// A cold rebuild lists a recorded file it doesn't find as `missing`, but not one that is being
/// replaced: that one is parked, and `missing` only once the replace has ended without it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-079, CORE-038
async fn a_cold_rebuild_during_a_replace_parks_the_recorded_file() {
    const RUN_FILE: &str = "projects/p/assets/a/candidates/r_20270104_0800/c.png";
    let fx = fx();
    fx.write(RUN_FILE, b"a run's file");
    fx.write(
        MANIFEST_A,
        &manifest_json(
            "p",
            "a",
            json!({"candidate_runs": [open_run("p", "a", "r_20270104_0800")]}),
        ),
    );
    let index = fx.open(Arc::new(SystemProbe));
    let held = HeldReplace::start(&fx, RUN_FILE, b"other bytes".to_vec()).await;
    let report = index.rebuild().await.unwrap();
    assert!(report.missing.is_empty(), "{report:?}");
    assert_eq!(report.parked, [p(RUN_FILE)], "{report:?}");
    let row = index.files_of_path(&p(RUN_FILE)).await.unwrap().unwrap();
    assert_eq!(row.state, FileState::Ok);
    held.let_go(LetGo::Stop).await;
    let report = index.retry_parked().await.unwrap();
    assert_eq!(report.missing, [p(RUN_FILE)], "{report:?}");
}

/// An `index.db` of schema 2 (a core from before orphans came from the index) is rebuilt, so
/// neither core writes rows the other doesn't fill.
#[tokio::test] // spec: ARCH-089
async fn a_schema_2_index_db_is_rebuilt() {
    let fx = fx();
    indexed_once(&fx).await;
    Connection::open(&fx.db)
        .unwrap()
        .pragma_update(None, "user_version", 2)
        .unwrap();
    let index = fx.open(Arc::new(SystemProbe));
    assert!(index.needs_rebuild(), "a schema-2 index.db is rebuilt");
}

/// A removal the store applies while a reconcile's walk runs isn't undone for the conflict
/// copies the walk saw: the reconcile writes them whole, then applies the removal once more.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-038
async fn a_store_removal_during_a_reconcile_keeps_its_conflict_copies_out() {
    let fx = fx();
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json("p", "a", json!({})),
    );
    fx.write(
        &format!("{ASSET}/work/s.blend.lil-conflict-20270101T080000Z"),
        b"an outside save",
    );
    fx.write("projects/p/assets/z/zz.txt", b"z");
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    index.rebuild().await.unwrap();
    assert_eq!(index.orphans_of("p").await.unwrap().len(), 1);

    // While the next reconcile looks at zz.txt (the walk has listed the copy), the store moves
    // asset `a` to the trash and says so.
    let fired = Arc::new(AtomicBool::new(false));
    // Weak: the index holds the probe, which holds this hook.
    let (hook_index, root) = (Arc::downgrade(&index), fx.root.clone());
    let handle = tokio::runtime::Handle::current();
    let installed = probe.hook.set(Box::new(move |path: &Path| {
        if name_of(path) != "zz.txt" || fired.swap(true, Ordering::SeqCst) {
            return;
        }
        let Some(hook_index) = hook_index.upgrade() else {
            return;
        };
        outside_move(
            &native(&root, ASSET),
            &native(&root, ".trash/e_1/payload/a"),
        );
        handle.block_on(hook_index.applied(&[StoreEvent {
            path: p(ASSET),
            kind: ChangeKind::Removed,
            sha256: None,
            identity: None,
        }]));
    }));
    assert!(installed.is_ok());
    index.reconcile(Scope::All).await.unwrap();

    assert_eq!(index.files_of("p", "a").await.unwrap(), Vec::new());
    assert_eq!(index.orphans_of("p").await.unwrap(), Vec::<WsPath>::new());
}

/// A removal the store reports (an asset folder moved to the trash, a run moved away) takes
/// the conflict copies under it out of the orphans at once, as it takes the file rows: no
/// reconcile has to see them gone first.
#[tokio::test] // spec: CORE-038
async fn store_removal_clears_its_conflict_copies() {
    let fx = fx();
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json("p", "a", json!({})),
    );
    let copy = format!("{ASSET}/work/s.blend.lil-conflict-20270101T080000Z");
    fx.write(&copy, b"an outside save");
    fx.write(&format!("{ASSET}/work/s.blend"), b"the core's");
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    assert_eq!(index.orphans_of("p").await.unwrap(), [p(&copy)]);

    outside_move(&fx.file(ASSET), &fx.file(".trash/e_1/payload/a"));
    index
        .applied(&[StoreEvent {
            path: p(ASSET),
            kind: ChangeKind::Removed,
            sha256: None,
            identity: None,
        }])
        .await;
    assert_eq!(index.orphans_of("p").await.unwrap(), Vec::<WsPath>::new());
}

/// After a folder is renamed only in case (the project's or the asset's), a manifest that stops
/// parsing (a merge conflict, say) keeps the asset's expected files: a recorded file deleted
/// afterwards is listed as `missing`, never forgotten.
#[tokio::test] // spec: CORE-038, ARCH-079
async fn a_case_only_rename_then_a_broken_manifest_keeps_its_expected_files() {
    for (from, to) in [("projects/p", "projects/P"), (ASSET, "projects/p/assets/A")] {
        let fx = fx();
        let x = b"sealed x".as_slice();
        fx.write(&format!("{ASSET}/v1.0.0/x.png"), x);
        fx.write(
            &format!("{ASSET}/a.manifest.json"),
            &manifest_json(
                "p",
                "a",
                json!({"approved_version": "1.0.0",
                       "hashes": {"v1.0.0/x.png": format!("sha256:{}", sha256_bytes(x))}}),
            ),
        );
        let index = fx.open(Arc::new(SystemProbe));
        index.rebuild().await.unwrap();

        outside_move(&fx.file(from), &fx.file(to));
        index.reconcile(Scope::All).await.unwrap();
        let asset = if from == ASSET {
            to.to_string()
        } else {
            format!("{to}/assets/a")
        };
        fx.write(
            &format!("{asset}/a.manifest.json"),
            b"{not json <<<<<<< HEAD",
        );
        index.reconcile(Scope::All).await.unwrap();
        let sealed = format!("{asset}/v1.0.0/x.png");
        outside_remove(&fx.file(&sealed));
        let report = index.reconcile(Scope::All).await.unwrap();
        let missing: Vec<String> = report
            .missing
            .iter()
            .map(|m| m.as_str().to_lowercase())
            .collect();
        assert_eq!(
            missing,
            [sealed.to_lowercase()],
            "{from} renamed to {to}: {report:?}"
        );
    }
}

/// After a project folder is renamed only in case, a manifest change read with the folder's new
/// spelling (a run and a version added) leaves one asset row for the folder, not a second one
/// beside the stale row, so nothing it records is called an orphan.
#[tokio::test] // spec: CORE-038, CORE-047
async fn a_case_only_rename_then_a_manifest_change_keeps_one_asset_row() {
    let fx = fx();
    let (r1, r2) = ("r_20270101_0800", "r_20270102_0800");
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json(
            "p",
            "a",
            json!({"candidate_runs": [open_run("p", "a", r1)]}),
        ),
    );
    fx.write(&format!("{ASSET}/candidates/{r1}/c.png"), b"r1");
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    assert_eq!(index.orphans_of("p").await.unwrap(), Vec::<WsPath>::new());

    outside_move(&fx.file("projects/p"), &fx.file("projects/P"));
    index.reconcile(Scope::All).await.unwrap();
    assert_eq!(index.orphans_of("p").await.unwrap(), Vec::<WsPath>::new());

    // The manifest records a second run and a sealed version, written the new way.
    let signed = json!({"by": "user", "date": "2027-01-02", "version": "1.0.0"});
    let mut second = open_run("p", "a", r2);
    second["status"] = json!("selected");
    second["signed_off"] = signed;
    fx.write(
        "projects/P/assets/a/a.manifest.json",
        &manifest_json(
            "p",
            "a",
            json!({"approved_version": "1.0.0",
                   "candidate_runs": [open_run("p", "a", r1), second]}),
        ),
    );
    fx.write(&format!("projects/P/assets/a/candidates/{r2}/c.png"), b"r2");
    fx.write("projects/P/assets/a/v1.0.0/manifest.snapshot.json", b"{}");
    index.reconcile(Scope::All).await.unwrap();

    assert_eq!(index.orphans_of("p").await.unwrap(), Vec::<WsPath>::new());
    let rows =
        index.assets_of("p").await.unwrap().len() + index.assets_of("P").await.unwrap().len();
    assert_eq!(rows, 1, "one asset row for the folder");
}

/// `project.status`'s orphans (CORE-038) come from the index's rows, not from a walk of the disk:
/// the `candidates/<run>` folders holding an indexed file whose run the asset's manifest doesn't
/// list, and the `v<semver>` folders holding an indexed `manifest.snapshot.json` whose version is
/// neither the manifest's `approved_version` nor a run's `signed_off.version`. An asset folder
/// without a manifest records nothing; one whose manifest doesn't parse is skipped. Conflict
/// copies (`*.lil-conflict-*`) under the project's folder are listed too. Run ids and the
/// project compare without regard to case. The disk changing unseen changes nothing until the
/// index hears of it.
#[tokio::test] // spec: CORE-038, ARCH-075
async fn orphans_come_from_index_rows() {
    let fx = fx();
    let signed = json!({"by": "user", "date": "2027-01-01", "version": "1.1.0"});
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json(
            "p",
            "a",
            json!({
                "approved_version": "1.0.0",
                "candidate_runs": [
                    {"run_id": "r_20270101_0800", "status": "selected", "signed_off": signed,
                     "files": [{"path": "candidates/r_20270101_0800/chosen.png",
                                "role": "candidate"}]},
                    open_run("p", "a", "r_20270102_0800"),
                ],
            }),
        ),
    );
    let on_disk = [
        // Recorded: the approved version, the signed-off one, and both runs (one folder spelled
        // in other capitals).
        "a/v1.0.0/manifest.snapshot.json",
        "a/v1.0.0/s.png",
        "a/v1.1.0/manifest.snapshot.json",
        "a/candidates/r_20270101_0800/rest.png",
        "a/candidates/R_20270102_0800/c.png",
        // Orphans: a run and a version the manifest doesn't list.
        "a/candidates/r_20270103_0800/left.png",
        "a/candidates/r_20270103_0800/sub/deeper.png",
        "a/v2.0.0/manifest.snapshot.json",
        "a/v2.0.0/s.png",
        // Not a sealed version: no snapshot.
        "a/v3.0.0/s.png",
        // An asset folder without a manifest: everything in it is an orphan.
        "b/candidates/r_20270101_0800/x.png",
        "b/v1.0.0/manifest.snapshot.json",
        // A manifest that doesn't parse: its folders aren't judged.
        "c/c.manifest.json",
        "c/candidates/r_20270101_0800/x.png",
        "c/v1.0.0/manifest.snapshot.json",
        // A conflict copy (never indexed as a file) is an orphan wherever it is.
        "a/work/scene.blend.lil-conflict-20270101T080000Z",
    ];
    for rel in on_disk {
        let bytes: &[u8] = if rel.ends_with("c.manifest.json") {
            b"{not json"
        } else {
            rel.as_bytes()
        };
        fx.write(&format!("projects/p/assets/{rel}"), bytes);
    }
    // Other projects' folders, one whose name starts with this one's.
    fx.write(
        "projects/pp/assets/d/candidates/r_20270101_0800/x.png",
        b"pp",
    );
    fx.write("projects/q/assets/d/v1.0.0/manifest.snapshot.json", b"q");
    fx.write(
        "projects/p/notes.txt.lil-conflict-20270101T080000Z",
        b"notes",
    );
    fx.write("projects/q/notes.txt.lil-conflict-20270101T080000Z", b"q");
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();

    let want = [
        "projects/p/assets/a/candidates/r_20270103_0800",
        "projects/p/assets/a/v2.0.0",
        "projects/p/assets/a/work/scene.blend.lil-conflict-20270101T080000Z",
        "projects/p/assets/b/candidates/r_20270101_0800",
        "projects/p/assets/b/v1.0.0",
        "projects/p/notes.txt.lil-conflict-20270101T080000Z",
    ];
    let orphans = |project: &'static str| {
        let index = index.clone();
        async move {
            index
                .orphans_of(project)
                .await
                .unwrap()
                .iter()
                .map(|o| o.as_str().to_string())
                .collect::<Vec<String>>()
        }
    };
    assert_eq!(orphans("p").await, want);
    assert_eq!(orphans("P").await, want, "the project in any case");
    assert_eq!(
        orphans("pp").await,
        ["projects/pp/assets/d/candidates/r_20270101_0800"]
    );

    // From the rows: what changes on disk unseen changes nothing until the index hears of it.
    outside_remove(&fx.file("projects/p/assets/a/v2.0.0/manifest.snapshot.json"));
    let late = "projects/p/assets/b/work/b.txt.lil-conflict-20270102T080000Z";
    fx.write(late, b"late");
    assert_eq!(orphans("p").await, want);
    // A scoped reconcile that names the new conflict copy lists it.
    index.reconcile(Scope::Paths(vec![p(late)])).await.unwrap();
    let mut with_late: Vec<&str> = want.to_vec();
    with_late.push(late);
    with_late.sort_unstable();
    assert_eq!(orphans("p").await, with_late);
    // A whole one sees the snapshot gone: no sealed version there any more.
    index.reconcile(Scope::All).await.unwrap();
    with_late.retain(|o| *o != want[1]);
    assert_eq!(orphans("p").await, with_late);
    // A conflict copy removed is gone at the next reconcile of its path.
    outside_remove(&fx.file(late));
    index.reconcile(Scope::Paths(vec![p(late)])).await.unwrap();
    with_late.retain(|o| *o != late);
    assert_eq!(orphans("p").await, with_late);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-097, CORE-005, ARCH-028
async fn read_only_workspace_uses_an_in_memory_index_and_leaves_index_db_alone() {
    let env = TestEnv::new();
    let ws = workspace_ref(&env.copy_fixture_workspace("ro"));
    let index_db = env.workspace_local_dir(&ws.path).join("index.db");
    let wal = index_db.with_file_name("index.db-wal");

    let rw_hub = hub(&env, Arc::new(SystemProbe));
    let rw = rw_hub.open(&ws).await.unwrap();
    assert_eq!(rw.access, Access::ReadWrite);
    rw.index.ready().await;
    assert!(rw.index.verify_pending(10_000).await.unwrap().is_empty());
    {
        let db = Connection::open(&index_db).unwrap();
        db.pragma_update(None, "user_version", 99).unwrap();
        db.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")
            .unwrap();
    }
    let snapshot = || {
        let mtime = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        (
            std::fs::read(&index_db).unwrap(),
            std::fs::read(&wal).ok(),
            mtime(&index_db),
            mtime(&wal),
        )
    };
    let before = snapshot();

    let ro_hub = hub(&env, Arc::new(SystemProbe));
    let ro = ro_hub.open(&ws).await.unwrap();
    assert_eq!(ro.access, Access::ReadOnly);
    let page = call_ok(&ctx(&ro, &ro_hub), "assets.query", json!({})).await;
    assert_eq!(page["total"], 2, "{page}");
    assert_eq!(
        ids(&page),
        ["sketchbook/chr_paper_crane", "sketchbook/prop_signal_lamp"]
    );
    ro.index.verify_pending(10_000).await.unwrap();
    assert!(
        before == snapshot(),
        "the read-only core changed index.db or its -wal"
    );

    drop(ro);
    ro_hub.close_all().await;
    drop(rw);
    rw_hub.close_all().await;
}

#[tokio::test] // spec: CORE-041, ARCH-079
async fn cold_rebuild_reads_hashes_with_or_without_prefix() {
    let fx = fx();
    let (x, y) = (b"x bytes".as_slice(), b"y bytes".as_slice());
    fx.write(&format!("{ASSET}/v1.0.0/x.png"), x);
    fx.write(&format!("{ASSET}/v1.0.0/y.png"), y);
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json(
            "p",
            "a",
            json!({"hashes": {
                "v1.0.0/x.png": format!("sha256:{}", sha256_bytes(x)),
                "v1.0.0/y.png": sha256_bytes(y),
            }}),
        ),
    );
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    assert!(index.verify_pending(100).await.unwrap().is_empty());
}

#[tokio::test] // spec: CORE-047, ARCH-079
async fn manifest_disagreeing_with_its_folder_is_needs_repair() {
    let env = TestEnv::new();
    let ws = canonical(&env.copy_fixture_workspace("copy"));
    let assets = ws.join("projects").join("sketchbook").join("assets");
    let original = assets
        .join("chr_paper_crane")
        .join("chr_paper_crane.manifest.json");
    let copy = assets
        .join("chr_paper_crane_copy")
        .join("chr_paper_crane.manifest.json");
    let bytes = std::fs::read(&original).unwrap();
    write_file(&copy, &bytes);
    let index = Arc::new(
        Index::open(
            &env.root().join("local").join("index.db"),
            &ws,
            Arc::new(SystemProbe),
        )
        .unwrap(),
    );
    let report = index.rebuild().await.unwrap();
    assert_eq!(
        report.needs_repair,
        [p(
            "projects/sketchbook/assets/chr_paper_crane_copy/chr_paper_crane.manifest.json"
        )]
    );
    let first = index
        .asset("sketchbook", "chr_paper_crane")
        .await
        .unwrap()
        .unwrap();
    let second = index
        .asset("sketchbook", "chr_paper_crane_copy")
        .await
        .unwrap()
        .unwrap();
    // The copy is the folder whose manifest disagrees; the original shares its creation UUID,
    // so it needs repair too until one of them is made independent (CORE-154).
    assert!(first.needs_repair);
    assert!(second.needs_repair);
    assert_eq!(
        first.repair,
        Some(
            serde_json::json!({"kind": "duplicate_uuid", "other": "sketchbook/chr_paper_crane_copy"})
        )
    );
    assert_eq!(
        second.repair,
        Some(serde_json::json!({"kind": "copy", "other": "sketchbook/chr_paper_crane"}))
    );
    let uuid = Some("6f1c2a3e-8b4d-4c5e-9a7b-1d2e3f405162".to_string());
    assert_eq!(first.creation_uuid, uuid);
    assert_eq!(second.creation_uuid, uuid);
    assert_eq!(std::fs::read(&original).unwrap(), bytes, "never rewritten");
    assert_eq!(std::fs::read(&copy).unwrap(), bytes, "never rewritten");
}

#[tokio::test] // spec: CORE-041
async fn reconcile_never_follows_a_junction() {
    let fx = fx();
    fx.write("notes/a.txt", b"a");
    let outside = fx.root.parent().unwrap().join("outside");
    write_file(&outside.join("secret.txt"), b"outside the workspace");
    write_file(&outside.join("deeper").join("x.txt"), b"x");
    junction(&fx.file("notes/link"), &outside);
    let index = fx.open(Arc::new(SystemProbe));
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.changed, [p("notes/a.txt")], "{report:?}");
    let report = index
        .reconcile(Scope::Paths(vec![p("notes/link")]))
        .await
        .unwrap();
    assert!(report.changed.is_empty(), "{report:?}");
    assert!(
        index
            .files_of_path(&p("notes/link/secret.txt"))
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-041, ARCH-079
async fn manifests_first_reconcile_judges_files_against_the_new_manifest() {
    let fx = fx();
    let run = "candidates/r_20270115_0800";
    let candidate = format!("{ASSET}/{run}/c.png");
    let with_hash = |bytes: &[u8]| {
        manifest_json(
            "p",
            "a",
            json!({"candidate_runs": [{"run_id": "r_20270115_0800", "status": "open",
                "target_version": "1.0.0",
                "files": [{"path": format!("{run}/c.png"), "role": "candidate",
                           "sha256": sha256_bytes(bytes)}]}]}),
        )
    };
    fx.write(&candidate, b"first");
    fx.write(&format!("{ASSET}/a.manifest.json"), &with_hash(b"first"));
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    index.reconcile(Scope::All).await.unwrap();
    assert_eq!(
        index.recorded_hash(&p(&candidate)).await.unwrap(),
        Some(sha256_bytes(b"first"))
    );

    // The candidate and its manifest change together. When the candidate is looked at, the
    // index already records the new manifest's hash for it.
    let seen = Arc::new(Mutex::new(None));
    // Weak: the index holds the probe, which holds this hook, so a strong reference would be a
    // cycle that keeps index.db open after the test.
    let (hook_index, hook_seen, target) =
        (Arc::downgrade(&index), seen.clone(), fx.file(&candidate));
    let handle = tokio::runtime::Handle::current();
    let installed = probe.hook.set(Box::new(move |path: &Path| {
        if path == target {
            let Some(hook_index) = hook_index.upgrade() else {
                return;
            };
            let recorded = handle
                .block_on(hook_index.recorded_hash(&WsPath::parse(&candidate).unwrap()))
                .unwrap();
            *hook_seen.lock().unwrap() = Some(recorded);
        }
    }));
    assert!(installed.is_ok());
    fx.write(&format!("{ASSET}/{run}/c.png"), b"second!");
    fx.write(&format!("{ASSET}/a.manifest.json"), &with_hash(b"second!"));
    probe.order.lock().unwrap().clear();
    index
        .reconcile_ordered(Scope::All, ReconcileOrder::ManifestsFirst)
        .await
        .unwrap();
    assert_eq!(
        *seen.lock().unwrap(),
        Some(Some(sha256_bytes(b"second!"))),
        "the candidate was judged against the old manifest"
    );
    let order = probe.order.lock().unwrap().clone();
    let first_other = order.iter().position(|n| !n.ends_with(".manifest.json"));
    let last_manifest = order.iter().rposition(|n| n.ends_with(".manifest.json"));
    assert!(last_manifest < first_other, "manifests first: {order:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-089, CORE-041
async fn read_tools_wait_for_the_first_reconcile() {
    let env = TestEnv::new();
    let ws = workspace_ref(&env.copy_fixture_workspace("gate"));
    let probe = FakeProbe::gated();
    let hub = hub(&env, probe.clone());
    let open = tokio::time::timeout(DEADLINE, hub.open(&ws))
        .await
        .expect("the open never waits for the first reconcile")
        .unwrap();
    let gate = probe.clone();
    assert!(
        tokio::task::spawn_blocking(move || gate.wait_until_gated())
            .await
            .unwrap(),
        "the first reconcile never started"
    );

    let call_ctx = ctx(&open, &hub);
    let pending = tokio::spawn(async move { call(&call_ctx, "assets.query", json!({})).await });
    // The index itself answers meanwhile; the tool waits.
    let direct = open.index.assets(query()).await.unwrap();
    assert_eq!(direct.total, 0);
    for _ in 0..100 {
        tokio::task::yield_now().await;
    }
    assert!(
        !pending.is_finished(),
        "assets.query answered before the first reconcile"
    );

    probe.release();
    let page = tokio::time::timeout(DEADLINE, pending)
        .await
        .expect("assets.query never answered")
        .unwrap()
        .unwrap();
    assert_eq!(page["total"], 2, "{page}");
    assert_eq!(
        ids(&page),
        ["sketchbook/chr_paper_crane", "sketchbook/prop_signal_lamp"]
    );
    drop(open);
    hub.close_all().await;
}

/// The same-bytes check's bound on its wait for the first reconcile (`asset_tools`'
/// `SAME_BYTES_WAIT`).
const SAME_BYTES_WAIT: Duration = Duration::from_secs(5);

// Tokio's clock is paused, and the test moves it: no real 5 s pass.
#[tokio::test(start_paused = true)] // spec: CORE-168, ARCH-089
async fn import_waits_for_the_first_reconcile_only_so_long() {
    let env = TestEnv::new();
    let ws = workspace_ref(&env.copy_fixture_workspace("gate"));
    let probe = FakeProbe::gated();
    let hub = hub(&env, probe.clone());
    let open = hub.open(&ws).await.unwrap();
    let gate = probe.clone();
    assert!(
        tokio::task::spawn_blocking(move || gate.wait_until_gated())
            .await
            .unwrap(),
        "the first reconcile never started"
    );

    // The import is made while the first reconcile is held: once the bound has passed,
    // whether its bytes are new isn't checked, and it says so.
    let source = env.root().join("import-src").join("kite.png");
    write_file(&source, b"kite one");
    let mut reg = Registry::new();
    lil_core::tools::register_asset_tools(&mut reg, &lil_core::tools::AssetServices::unwired());
    let call_ctx = ctx(&open, &hub);
    let args = json!({"project": "sketchbook", "asset_id": "prop_kite", "type": "image",
                      "files": [source.to_string_lossy()], "mode": "copy"});
    let started = tokio::time::Instant::now();
    let running = tokio::spawn(async move {
        let import = reg.get("asset.import").expect("asset.import is registered");
        import.run(&call_ctx, args).await
    });
    // The held reconcile is a blocking task, so the paused clock never moves on its own: the
    // test moves it 100 ms at a time, giving the import's own file work, on blocking threads, a
    // real millisecond between steps. The loop ends on a real-time deadline, not a step count,
    // so a loaded machine can't run out of steps before the import reaches its bound.
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while !running.is_finished() && std::time::Instant::now() < deadline {
        tokio::time::advance(Duration::from_millis(100)).await;
        std::thread::sleep(Duration::from_millis(1));
        tokio::task::yield_now().await;
    }
    assert!(
        running.is_finished(),
        "the import was still waiting for the first reconcile after 30 s of real time"
    );
    let out = running.await.unwrap().unwrap();
    assert!(started.elapsed() >= SAME_BYTES_WAIT, "it waited first");
    let warnings = &out.structured["warnings"];
    assert_eq!(
        warnings,
        &json!([
            "whether the workspace already has these files' bytes wasn't checked: the \
             workspace is still being indexed"
        ]),
        "{warnings}"
    );

    probe.release();
    drop(open);
    hub.close_all().await;
}

// Tokio's clock is paused, and the test moves it, as above.
#[tokio::test(start_paused = true)] // spec: CORE-168, ARCH-089
async fn the_wait_for_the_first_reconcile_leaves_the_version_lock_free() {
    let env = TestEnv::new();
    let ws = workspace_ref(&env.copy_fixture_workspace("gate"));
    let probe = FakeProbe::gated();
    let hub = hub(&env, probe.clone());
    let open = hub.open(&ws).await.unwrap();
    let gate = probe.clone();
    assert!(
        tokio::task::spawn_blocking(move || gate.wait_until_gated())
            .await
            .unwrap(),
        "the first reconcile never started"
    );

    let source = env.root().join("import-src").join("kite.png");
    write_file(&source, b"kite one");
    let mut reg = Registry::new();
    lil_core::tools::register_asset_tools(&mut reg, &lil_core::tools::AssetServices::unwired());
    let call_ctx = ctx(&open, &hub);
    let args = json!({"project": "sketchbook", "asset_id": "prop_kite", "type": "image",
                      "files": [source.to_string_lossy()], "mode": "copy"});
    let started = tokio::time::Instant::now();
    let running = tokio::spawn(async move {
        let import = reg.get("asset.import").expect("asset.import is registered");
        import.run(&call_ctx, args).await
    });
    // While the import waits for the first reconcile, a sign-off, a trash or another import
    // of the asset can take its version lock.
    let lock = open.store.version_lock("sketchbook", "prop_kite");
    let mut checked = 0;
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    while !running.is_finished() && std::time::Instant::now() < deadline {
        if started.elapsed() < SAME_BYTES_WAIT - Duration::from_millis(200) {
            assert!(
                lock.try_lock().is_ok(),
                "the version lock is held {:?} into the wait",
                started.elapsed()
            );
            checked += 1;
        }
        tokio::time::advance(Duration::from_millis(100)).await;
        std::thread::sleep(Duration::from_millis(1));
        tokio::task::yield_now().await;
    }
    assert!(checked > 0, "the lock was never checked");
    assert!(
        running.is_finished(),
        "the import was still waiting for the first reconcile after 30 s of real time"
    );
    running.await.unwrap().unwrap();

    probe.release();
    drop(open);
    hub.close_all().await;
}

#[tokio::test] // spec: CORE-041
async fn cold_rebuild_trusts_manifest_hashes_then_verifies() {
    let fx = fx();
    let (x, y) = (b"x bytes".as_slice(), b"y bytes".as_slice());
    fx.write(&format!("{ASSET}/v1.0.0/x.png"), x);
    fx.write(&format!("{ASSET}/v1.0.0/y.png"), y);
    fx.write(&format!("{ASSET}/notes.txt"), b"not in the manifest");
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json(
            "p",
            "a",
            json!({"hashes": {
                "v1.0.0/x.png": format!("sha256:{}", sha256_bytes(x)),
                "v1.0.0/y.png": format!("sha256:{}", sha256_bytes(y)),
            }}),
        ),
    );
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    let report = index.rebuild().await.unwrap();
    assert_eq!(
        probe.reads("x.png") + probe.reads("y.png"),
        0,
        "trusted, not read"
    );
    assert_eq!(
        report.hashed, 2,
        "the manifest and the unlisted file: {report:?}"
    );
    let x_row = index
        .files_of_path(&p(&format!("{ASSET}/v1.0.0/x.png")))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(x_row.sha256, Some(sha256_bytes(x)));

    // y changed before the background check: it is reported, and stays unverified.
    fx.write(&format!("{ASSET}/v1.0.0/y.png"), b"edited y");
    let mismatches = index.verify_pending(200).await.unwrap();
    assert_eq!(mismatches.len(), 1, "{mismatches:?}");
    assert_eq!(mismatches[0].path, p(&format!("{ASSET}/v1.0.0/y.png")));
    assert_eq!(mismatches[0].sha256, sha256_bytes(b"edited y"));
    assert_eq!(mismatches[0].recorded, sha256_bytes(y));
    assert_eq!(probe.reads("x.png"), 1);
    assert_eq!(probe.reads("y.png"), 1);
    // x is verified now and is not read again.
    index.verify_pending(200).await.unwrap();
    assert_eq!(probe.reads("x.png"), 1);
}

#[tokio::test] // spec: CORE-010, CORE-047
async fn manifest_inputs_become_edges_and_dependents() {
    let fx = fx();
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json(
            "p",
            "a",
            json!({
                "inputs": [
                    {"ref": "b@1.0.0", "role": "reference"},
                    {"ref": "proj:other/c@2.1.0", "role": "reference"},
                ],
                "pinned_inputs": [{"ref": "lib:shared_d@1.0.0", "reason": "kept"}],
            }),
        ),
    );
    fx.write(
        "projects/p/assets/b/b.manifest.json",
        &manifest_json("p", "b", json!({})),
    );
    let index = fx.open(Arc::new(SystemProbe));
    index.reconcile(Scope::All).await.unwrap();
    let a = ("p".to_string(), "a".to_string());
    assert_eq!(
        index.dependents("p", "b").await.unwrap(),
        std::slice::from_ref(&a)
    );
    assert_eq!(
        index.dependents("other", "c").await.unwrap(),
        std::slice::from_ref(&a)
    );
    assert!(index.dependents("p", "a").await.unwrap().is_empty());

    // An edit that drops the input drops the edge.
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json("p", "a", json!({"inputs": [{"ref": "proj:other/c@2.1.0"}]})),
    );
    index.reconcile(Scope::All).await.unwrap();
    assert!(index.dependents("p", "b").await.unwrap().is_empty());
    assert_eq!(index.dependents("other", "c").await.unwrap(), [a]);
}

// ---------------------------------------------------------------------------------------------
// The derived `stale` flag (CORE-048, I6).
// ---------------------------------------------------------------------------------------------

const TARGET: &str = "projects/p/assets/target/target.manifest.json";
const DEP: &str = "projects/p/assets/dep/dep.manifest.json";

/// An approved manifest of `project/asset` at `approved`, with these inputs and pins (refs).
fn approved_json(
    project: &str,
    asset: &str,
    approved: &str,
    inputs: &[&str],
    pins: &[&str],
) -> Vec<u8> {
    let inputs: Vec<Value> = inputs
        .iter()
        .map(|r| json!({"ref": r, "role": "reference"}))
        .collect();
    let pins: Vec<Value> = pins
        .iter()
        .map(|r| json!({"ref": r, "reason": "kept"}))
        .collect();
    manifest_json(
        project,
        asset,
        json!({
            // One UUID per asset, so no two are duplicates (CORE-154).
            "creation_uuid": format!("00000000-0000-4000-8000-{}", &sha256_bytes(asset.as_bytes())[..12]),
            "status": "approved",
            "approved_version": approved,
            "inputs": inputs,
            "pinned_inputs": pins,
        }),
    )
}

/// `p/<asset>`, approved at 1.0.0, with these inputs and pins.
fn put_dependent(fx: &Fx, asset: &str, inputs: &[&str], pins: &[&str]) {
    fx.write(
        &format!("projects/p/assets/{asset}/{asset}.manifest.json"),
        &approved_json("p", asset, "1.0.0", inputs, pins),
    );
}

/// The derived `stale` of `p/<asset>`.
async fn stale_of(index: &Index, asset: &str) -> bool {
    index
        .asset("p", asset)
        .await
        .unwrap()
        .unwrap_or_else(|| panic!("no p/{asset}"))
        .stale
}

/// `p/target` approved at 2.0.0 (and `p/t10` at 10.0.0), and dependents: `behind` names
/// `target@1.0.0`; `pinned` too, and pins it; `current` names `target@2.0.0`; `semver` names
/// `t10@9.0.0` (older by semver, newer as text); `unindexed` names only assets the index
/// doesn't hold, and a style.
fn put_stale_assets(fx: &Fx) {
    fx.write(TARGET, &approved_json("p", "target", "2.0.0", &[], &[]));
    fx.write(
        "projects/p/assets/t10/t10.manifest.json",
        &approved_json("p", "t10", "10.0.0", &[], &[]),
    );
    put_dependent(fx, "behind", &["target@1.0.0"], &[]);
    put_dependent(fx, "pinned", &["target@1.0.0"], &["target@1.0.0"]);
    put_dependent(fx, "current", &["target@2.0.0"], &[]);
    put_dependent(fx, "semver", &["t10@9.0.0"], &[]);
    put_dependent(
        fx,
        "unindexed",
        &[
            "gone@1.0.0",
            "proj:other/x@1.0.0",
            "lib:item@1.0.0",
            "style@1",
        ],
        &[],
    );
}

/// The derived flag: an input behind its target's approved version (by semver), unless pinned;
/// a target the index doesn't hold makes nothing stale; the stored status is left alone.
#[tokio::test] // spec: CORE-048
async fn derived_stale_follows_inputs_pins_and_indexed_targets() {
    let fx = fx();
    put_stale_assets(&fx);
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    let behind = index.asset("p", "behind").await.unwrap().unwrap();
    assert!(
        behind.stale,
        "an input behind the target's approved version"
    );
    assert_eq!(
        behind.status.as_deref(),
        Some("approved"),
        "the stored status is the manifest's"
    );
    assert!(!stale_of(&index, "pinned").await, "a pinned target");
    assert!(
        !stale_of(&index, "current").await,
        "the input names the approved version"
    );
    assert!(stale_of(&index, "semver").await, "9.0.0 < 10.0.0 by semver");
    assert!(
        !stale_of(&index, "unindexed").await,
        "targets the index doesn't hold"
    );
    assert!(!stale_of(&index, "target").await);
}

/// A newer approved version of the target flips its dependent at the next reconcile or store
/// change, with no write to the dependent's manifest; an input written up to it clears it.
#[tokio::test] // spec: CORE-048
async fn a_newer_approved_target_makes_its_dependent_stale_without_writing_it() {
    let fx = fx();
    fx.write(TARGET, &approved_json("p", "target", "1.0.0", &[], &[]));
    put_dependent(&fx, "dep", &["target@1.0.0"], &[]);
    let state = Arc::new(
        StateDb::open(
            &fx.root.parent().unwrap().join("local-st").join("state.db"),
            StateScope::Workspace,
            no_fatal(),
        )
        .unwrap(),
    );
    let store = Store::new(
        fx.root.clone(),
        state,
        FailPoints::none(),
        fx.clock.clone(),
        Arc::new(SeqIds::new()),
        Arc::new(SystemProbe),
    );
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    store.set_sink(index.clone());
    assert!(!stale_of(&index, "dep").await);
    let dep_bytes = std::fs::read(fx.file(DEP)).unwrap();

    // An edit outside the suite approves 2.0.0; a reconcile of the target's manifest alone flips
    // the dependent.
    fx.write(
        TARGET,
        &manifest_json(
            "p",
            "target",
            json!({"status": "approved", "approved_version": "2.0.0", "description": "again"}),
        ),
    );
    index
        .reconcile(Scope::Paths(vec![p(TARGET)]))
        .await
        .unwrap();
    assert!(stale_of(&index, "dep").await);
    let dep = index.asset("p", "dep").await.unwrap().unwrap();
    assert_eq!(dep.status.as_deref(), Some("approved"));
    assert_eq!(
        std::fs::read(fx.file(DEP)).unwrap(),
        dep_bytes,
        "the dependent's manifest isn't written"
    );

    // The store writes the dependent's input up to 2.0.0: not stale.
    store
        .write(
            &p(DEP),
            approved_json("p", "dep", "1.0.0", &["target@2.0.0"], &[]),
            Expect::Hash(sha256_bytes(&dep_bytes)),
            Writer::Other,
        )
        .await
        .unwrap();
    assert!(!stale_of(&index, "dep").await);

    // The store approves the target at 3.0.0: stale again, the dependent untouched.
    let dep_bytes = std::fs::read(fx.file(DEP)).unwrap();
    let target_bytes = std::fs::read(fx.file(TARGET)).unwrap();
    store
        .write(
            &p(TARGET),
            approved_json("p", "target", "3.0.0", &[], &[]),
            Expect::Hash(sha256_bytes(&target_bytes)),
            Writer::Other,
        )
        .await
        .unwrap();
    assert!(stale_of(&index, "dep").await);
    assert_eq!(std::fs::read(fx.file(DEP)).unwrap(), dep_bytes);
}

/// `stale` filters `true` and `false`, by AND with the other filters; absent, the query hash is
/// as before, and given, it is another query's.
#[tokio::test] // spec: CORE-048, APP-025
async fn assets_query_filters_by_derived_stale() {
    let fx = fx();
    put_stale_assets(&fx);
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    let with = |stale: Option<bool>| AssetQuery { stale, ..query() };
    assert_eq!(
        ids_of(&index, with(Some(true))).await,
        ["p/behind", "p/semver"]
    );
    assert_eq!(
        ids_of(&index, with(Some(false))).await,
        ["p/current", "p/pinned", "p/t10", "p/target", "p/unindexed"]
    );
    assert_eq!(ids_of(&index, with(None)).await.len(), 7);
    let and = AssetQuery {
        text: Some("behind".into()),
        ..with(Some(true))
    };
    assert_eq!(ids_of(&index, and).await, ["p/behind"]);
    let none = AssetQuery {
        text: Some("behind".into()),
        ..with(Some(false))
    };
    assert!(ids_of(&index, none).await.is_empty());

    assert_eq!(query_hash(&with(None)), "c78b31294f700b74", "as before");
    let (yes, no) = (
        query_hash(&with(Some(true))),
        query_hash(&with(Some(false))),
    );
    assert_ne!(yes, "c78b31294f700b74");
    assert_ne!(no, "c78b31294f700b74");
    assert_ne!(yes, no);
    let k = lil_core::index::Keyset {
        sort_value: json!("behind"),
        project: "p".into(),
        asset_id: "behind".into(),
    };
    let plain = encode_cursor(&with(None), &k);
    assert!(decode_cursor(&with(Some(true)), &plain).is_err());
    let stale = encode_cursor(&with(Some(true)), &k);
    assert_eq!(decode_cursor(&with(Some(true)), &stale), Ok(k));
    assert!(decode_cursor(&with(Some(false)), &stale).is_err());
}

/// Through the tools: `AssetSummary.stale` on `assets.query` and `asset.get`, the `stale`
/// argument, and a cursor of a query without it refused with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-048, APP-025
async fn the_tools_report_and_filter_derived_stale() {
    let env = TestEnv::new();
    let ws = env.make_workspace("stale");
    for (asset, bytes) in [
        (
            "target",
            approved_json("sketchbook", "target", "2.0.0", &[], &[]),
        ),
        (
            "behind",
            approved_json("sketchbook", "behind", "1.0.0", &["target@1.0.0"], &[]),
        ),
        (
            "current",
            approved_json("sketchbook", "current", "1.0.0", &["target@2.0.0"], &[]),
        ),
    ] {
        write_file(
            &native(
                &ws,
                &format!("projects/sketchbook/assets/{asset}/{asset}.manifest.json"),
            ),
            &bytes,
        );
    }
    let ws = workspace_ref(&ws);
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    let c = ctx(&open, &hub);
    let page = call_ok(&c, "assets.query", json!({"stale": true})).await;
    assert_eq!(ids(&page), ["sketchbook/behind"]);
    assert_eq!(page["assets"][0]["stale"], true, "{page}");
    assert_eq!(page["assets"][0]["status"], "approved", "{page}");
    let page = call_ok(&c, "assets.query", json!({"stale": false})).await;
    assert_eq!(ids(&page), ["sketchbook/current", "sketchbook/target"]);
    assert!(
        page["assets"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["stale"] == false),
        "{page}"
    );
    let behind = call_ok(
        &c,
        "asset.get",
        json!({"project": "sketchbook", "asset_id": "behind"}),
    )
    .await;
    assert_eq!(behind["stale"], true, "{behind}");
    // `runs_waiting` (CORE-023): none of these has a run, so the facet lists no count.
    let page = call_ok(
        &c,
        "assets.query",
        json!({"runs_waiting": false, "facets": true}),
    )
    .await;
    assert_eq!(page["total"], 3, "{page}");
    assert_eq!(page["facets"]["runs_waiting"], json!([]), "{page}");
    let page = call_ok(&c, "assets.query", json!({"runs_waiting": true})).await;
    assert_eq!(page["total"], 0, "{page}");

    let plain = call_ok(&c, "assets.query", json!({"limit": 1})).await;
    let cursor = plain["next_cursor"].as_str().expect("a cursor").to_string();
    let next = call_ok(&c, "assets.query", json!({"limit": 1, "cursor": cursor})).await;
    assert_eq!(ids(&next), ["sketchbook/current"]);
    let refused = call(
        &c,
        "assets.query",
        json!({"stale": false, "limit": 1, "cursor": cursor}),
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code, "params.invalid", "{refused:?}");
    drop(open);
    hub.close_all().await;
}

/// `registry/redirects.yaml` with one entry, `p/<from>` to `p/<to>`.
fn one_redirect(from: &str, to: &str) -> Vec<u8> {
    format!(
        "redirects:\n  - from: p/{from}\n    to: p/{to}\n    moved_utc: 2026-11-01T10:00:00Z\n    by: cli\n"
    )
    .into_bytes()
}

/// The background verification reads the redirects file a store change left unverified: when it
/// takes the file's new content, the redirects the index follows are that content's, at once
/// and after the next reconcile (which finds the file unchanged).
#[tokio::test] // spec: CORE-048, ARCH-125, CORE-047
async fn verify_takes_the_redirects_it_reads() {
    const REDIRECTS: &str = "registry/redirects.yaml";
    let fx = fx();
    fx.write(TARGET, &approved_json("p", "target", "2.0.0", &[], &[]));
    fx.write(
        "projects/p/assets/older/older.manifest.json",
        &approved_json("p", "older", "1.0.0", &[], &[]),
    );
    put_dependent(&fx, "dep", &["gone@1.0.0"], &[]);
    let probe = Arc::new(SystemProbe);
    let index = fx.open(probe.clone());
    index.rebuild().await.unwrap();
    assert!(!stale_of(&index, "dep").await);

    // The store writes the file and reports it without a hash: its row stays unverified.
    fx.write(REDIRECTS, &one_redirect("gone", "older"));
    index
        .applied(&[StoreEvent {
            path: p(REDIRECTS),
            kind: ChangeKind::Written,
            sha256: None,
            identity: Some(probe.identity(&fx.file(REDIRECTS)).unwrap()),
        }])
        .await;
    assert!(!stale_of(&index, "dep").await, "older is at 1.0.0");

    // The file changes with no event; the verification reads it.
    fx.write(REDIRECTS, &one_redirect("gone", "target"));
    assert!(index.verify_pending(100).await.unwrap().is_empty());
    assert!(stale_of(&index, "dep").await, "after the verification");
    index.reconcile(Scope::All).await.unwrap();
    assert!(stale_of(&index, "dep").await, "after the next reconcile");
}

/// An `index.db` of schema 5 (before the derived `stale` flag) is rebuilt from the manifests,
/// not migrated, and then answers `stale`.
#[tokio::test] // spec: ARCH-089, CORE-048
async fn a_schema_5_index_db_is_rebuilt_with_the_stale_flag() {
    let fx = fx();
    put_stale_assets(&fx);
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    drop(index);
    {
        let db = Connection::open(&fx.db).unwrap();
        db.execute_batch("ALTER TABLE assets DROP COLUMN stale;")
            .unwrap();
        db.pragma_update(None, "user_version", 5).unwrap();
    }
    let index = fx.open(Arc::new(SystemProbe));
    assert!(index.needs_rebuild(), "a schema-5 index.db is rebuilt");
    assert_eq!(index.asset("p", "behind").await.unwrap(), None, "afresh");
    index.rebuild().await.unwrap();
    assert!(stale_of(&index, "behind").await);
    drop(index);
    let version: i64 = Connection::open(&fx.db)
        .unwrap()
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, 6);
}

#[tokio::test] // spec: ARCH-079
async fn invalid_manifest_marks_needs_repair() {
    let fx = fx();
    let manifest = format!("{ASSET}/a.manifest.json");
    fx.write(&manifest, &manifest_json("p", "a", json!({})));
    let index = fx.open(Arc::new(SystemProbe));
    index.reconcile(Scope::All).await.unwrap();
    assert!(!index.asset("p", "a").await.unwrap().unwrap().needs_repair);

    fx.write(&manifest, b"{");
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.needs_repair, [p(&manifest)]);
    let row = index.asset("p", "a").await.unwrap().unwrap();
    assert!(row.needs_repair);
    assert_eq!(
        row.status.as_deref(),
        Some("candidate"),
        "the last values stay"
    );
    let file = index.files_of_path(&p(&manifest)).await.unwrap().unwrap();
    assert_eq!(file.state, FileState::NeedsRepair);
    assert_eq!(
        std::fs::read(fx.file(&manifest)).unwrap(),
        b"{",
        "never rewritten"
    );
}

/// Every file under `dir` whose name contains `.db`.
fn db_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            db_files(&path, out);
        } else if path.to_string_lossy().contains(".db") {
            out.push(path);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-096, CORE-005, CORE-006
async fn machine_local_files_never_land_in_the_workspace() {
    let env = TestEnv::new();
    let ws = workspace_ref(&env.copy_fixture_workspace("local"));
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    open.index.ready().await;
    open.store
        .write(&p("notes/a.txt"), b"a".to_vec(), Expect::New, Writer::Other)
        .await
        .unwrap();
    open.index.reconcile(Scope::All).await.unwrap();
    open.index.verify_pending(1000).await.unwrap();
    let mut found = Vec::new();
    db_files(&ws.path, &mut found);
    assert!(
        found.is_empty(),
        "machine-local files in the workspace: {found:?}"
    );
    let local = env.workspace_local_dir(&ws.path);
    assert!(local.join("index.db").is_file(), "{}", local.display());
    assert!(!local.starts_with(&ws.path));
    drop(open);
    hub.close_all().await;
}

// ---------------------------------------------------------------------------------------------
// The read tools.
// ---------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-033, CORE-027, CORE-047
async fn asset_get_reports_legacy_versions_and_next_versions() {
    let env = TestEnv::new();
    let ws = workspace_ref(&env.copy_fixture_workspace("get"));
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    let mut c = ctx(&open, &hub);
    // As the dispatcher resolves an omitted project: the workspace's default project, here an
    // older workspace's `sketchbook` (CORE-182).
    c.project = Some(lil_core::projects::default_project(&open.store).await);

    let lamp = call_ok(
        &c,
        "asset.get",
        json!({"project": "sketchbook", "asset_id": "prop_signal_lamp"}),
    )
    .await;
    assert_eq!(lamp["asset_id"], "prop_signal_lamp", "{lamp}");
    assert_eq!(lamp["needs_repair"], false, "{lamp}");
    let versions = lamp["versions"].as_array().expect("versions");
    assert_eq!(versions.len(), 1, "{lamp}");
    assert_eq!(versions[0]["version"], "1.0.0");
    assert_eq!(versions[0]["legacy"], true);
    assert!(
        versions[0]["ref"].as_str().unwrap().starts_with(&format!(
            "lil://{}/sketchbook/prop_signal_lamp@1.0.0#sha256=",
            ws.id
        )),
        "{lamp}"
    );
    // No approved version: every next version is 1.0.0.
    assert_eq!(
        lamp["next_versions"],
        json!({"major": "1.0.0", "minor": "1.0.0", "patch": "1.0.0"})
    );

    let crane = call_ok(&c, "asset.get", json!({"asset_id": "chr_paper_crane"})).await;
    assert_eq!(
        crane["project"], "sketchbook",
        "an omitted project is the workspace's default project"
    );
    assert_eq!(crane["versions"][0]["legacy"], false, "{crane}");
    assert_eq!(
        crane["next_versions"],
        json!({"major": "2.0.0", "minor": "1.1.0", "patch": "1.0.1"})
    );
    assert_eq!(crane["proposed_bump"], "minor");
    assert_eq!(crane["approved_version"], "1.0.0");
    assert_eq!(crane["type"], "image");
    assert_eq!(crane["status"], "candidate");
    assert!(crane["updated"].as_str().unwrap().ends_with('Z'), "{crane}");
    assert_eq!(crane["candidate_runs"].as_array().unwrap().len(), 2);
    assert_eq!(crane["human_edits"], json!([]));
    let sealed = "projects/sketchbook/assets/chr_paper_crane/v1.0.0/crane_b.png";
    let state_of = |detail: &Value, file: &str| {
        detail["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["path"] == file)
            .map(|f| f["state"].clone())
    };
    assert_eq!(
        state_of(&crane, "v1.0.0/crane_b.png"),
        Some(json!("ok")),
        "{crane}"
    );

    // A needs_repair file state is `needs_repair` on the wire.
    open.index
        .set_state(&p(sealed), FileState::NeedsRepair)
        .await
        .unwrap();
    let crane = call_ok(&c, "asset.get", json!({"asset_id": "chr_paper_crane"})).await;
    assert_eq!(
        state_of(&crane, "v1.0.0/crane_b.png"),
        Some(json!("needs_repair"))
    );

    // An unknown asset, and a missing manifest.
    let unknown = call(&c, "asset.get", json!({"asset_id": "no_such_asset"}))
        .await
        .unwrap_err();
    assert_eq!(unknown.code, "asset.unknown", "{unknown:?}");
    let manifest = "projects/sketchbook/assets/prop_signal_lamp/prop_signal_lamp.manifest.json";
    outside_remove(&native(&ws.path, manifest));
    open.index.reconcile(Scope::All).await.unwrap();
    let missing = call(&c, "asset.get", json!({"asset_id": "prop_signal_lamp"}))
        .await
        .unwrap_err();
    assert_eq!(missing.code, "manifest.needs_repair", "{missing:?}");
    assert_eq!(missing.data.unwrap()["missing"], manifest);
    let page = call_ok(&c, "assets.query", json!({})).await;
    assert_eq!(page["total"], 2, "the asset stays listed: {page}");
    drop(open);
    hub.close_all().await;
}

/// An asset of [`small_workspace`]: (project, asset, status, type, notes).
type Spec<'a> = (&'a str, &'a str, Option<&'a str>, Option<&'a str>, &'a str);

/// A workspace with these assets.
fn small_workspace(env: &TestEnv, assets: &[Spec<'_>]) -> WorkspaceRef {
    let ws = env.make_workspace("query");
    for (project, asset, status, kind, notes) in assets {
        let mut m = json!({"asset_id": asset, "project": project, "notes": notes});
        if let Some(status) = status {
            m["status"] = json!(status);
        }
        if let Some(kind) = kind {
            m["type"] = json!(kind);
        }
        write_file(
            &native(
                &ws,
                &format!("projects/{project}/assets/{asset}/{asset}.manifest.json"),
            ),
            serde_json::to_string_pretty(&m).unwrap().as_bytes(),
        );
    }
    workspace_ref(&ws)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: APP-025, CORE-047
async fn assets_query_filters_by_project_status_type_and_text() {
    let env = TestEnv::new();
    let ws = small_workspace(
        &env,
        &[
            (
                "alpha",
                "chr_paper_crane",
                Some("candidate"),
                Some("image"),
                "origami bird",
            ),
            (
                "alpha",
                "prop_lamp",
                Some("approved"),
                Some("prop_2d"),
                "signal light",
            ),
            (
                "beta",
                "chr_knight",
                Some("candidate"),
                Some("image"),
                "Ünïcödé space armour",
            ),
            ("beta", "env_wall", None, None, "harbor stones"),
        ],
    );
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    let c = ctx(&open, &hub);
    let q = |args: Value| {
        let c = c.clone();
        async move { ids(&call_ok(&c, "assets.query", args).await) }
    };
    assert_eq!(
        q(json!({})).await,
        [
            "beta/chr_knight",
            "alpha/chr_paper_crane",
            "beta/env_wall",
            "alpha/prop_lamp"
        ]
    );
    assert_eq!(
        q(json!({"project": "alpha"})).await,
        ["alpha/chr_paper_crane", "alpha/prop_lamp"]
    );
    assert_eq!(
        q(json!({"status": "candidate"})).await,
        ["beta/chr_knight", "alpha/chr_paper_crane"]
    );
    assert_eq!(q(json!({"type": "prop_2d"})).await, ["alpha/prop_lamp"]);
    assert_eq!(q(json!({"text": "crane"})).await, ["alpha/chr_paper_crane"]);
    assert_eq!(
        q(json!({"text": "harb"})).await,
        ["beta/env_wall"],
        "prefix match"
    );
    assert_eq!(q(json!({"text": "ünïcödé"})).await, ["beta/chr_knight"]);
    assert_eq!(
        q(json!({"project": "beta", "status": "candidate", "type": "image", "text": "knight"}))
            .await,
        ["beta/chr_knight"]
    );
    assert!(q(json!({"project": "gamma"})).await.is_empty());
    assert!(
        q(json!({"text": "- \""})).await.is_empty(),
        "punctuation matches nothing"
    );
    assert_eq!(
        q(json!({"text": "  "})).await.len(),
        4,
        "blank text is no filter"
    );
    let page = call_ok(&c, "assets.query", json!({"status": "candidate"})).await;
    assert_eq!(page["total"], 2);
    assert_eq!(page["next_cursor"], Value::Null);
    let crane = &page["assets"][1];
    assert_eq!(
        crane["ref"],
        format!("lil://{}/alpha/chr_paper_crane", ws.id)
    );
    assert_eq!(crane["needs_repair"], false);
    for bad in [
        json!({"limit": 0}),
        json!({"limit": 1001}),
        json!({"extra": 1}),
        json!({"sort": {"field": "size", "dir": "asc"}}),
    ] {
        let refused = call(&c, "assets.query", bad.clone()).await.unwrap_err();
        assert_eq!(refused.code, "params.invalid", "{bad}: {refused:?}");
    }
    drop(open);
    hub.close_all().await;
}

/// Appendix J: the text search reads a string `notes_text` where it read
/// a string `notes`; note text itself is not part of `assets.query`'s
/// `text` search.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-180
async fn text_search_reads_notes_text_but_not_note_text() {
    let env = TestEnv::new();
    let ws = env.make_workspace("query");
    let manifests = [
        (
            "chr_paper_crane",
            json!({"asset_id": "chr_paper_crane", "project": "alpha",
                   "notes_text": "folded quillwort paper"}),
        ),
        (
            "prop_lamp",
            json!({"asset_id": "prop_lamp", "project": "alpha", "notes_seq": 1,
                   "notes": [{"id": "n_00000001", "target": {"version": "1.0.0"},
                              "text": "brighter zanthoxyl glow", "state": "open",
                              "by": {"kind": "owner"}, "utc": "2026-12-01T00:00:00Z"}]}),
        ),
    ];
    for (asset, m) in &manifests {
        write_file(
            &native(
                &ws,
                &format!("projects/alpha/assets/{asset}/{asset}.manifest.json"),
            ),
            serde_json::to_string_pretty(m).unwrap().as_bytes(),
        );
    }
    let ws = workspace_ref(&ws);
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    let c = ctx(&open, &hub);
    let q = |args: Value| {
        let c = c.clone();
        async move { ids(&call_ok(&c, "assets.query", args).await) }
    };
    assert_eq!(q(json!({})).await.len(), 2, "both assets are indexed");
    assert_eq!(
        q(json!({"text": "quillwort"})).await,
        ["alpha/chr_paper_crane"],
        "a string notes_text is searched"
    );
    assert!(
        q(json!({"text": "zanthoxyl"})).await.is_empty(),
        "a region note's text is not searched"
    );
    drop(open);
    hub.close_all().await;
}

const STATUSES: [&str; 5] = [
    "planned",
    "in_progress",
    "candidate",
    "in_review",
    "approved",
];
const TYPES: [&str; 4] = ["image", "prop_2d", "audio", "model_3d"];

#[derive(Debug, Clone, PartialEq)]
struct Row {
    project: String,
    asset: String,
    status: Option<String>,
    kind: Option<String>,
    updated: i64,
}

impl Row {
    fn sort_value(&self, field: SortField) -> Value {
        match field {
            SortField::AssetId => json!(self.asset),
            SortField::Updated => json!(self.updated),
            SortField::Status => json!(self.status.clone().unwrap_or_default()),
            SortField::Type => json!(self.kind.clone().unwrap_or_default()),
        }
    }
}

fn cmp_values(a: &Value, b: &Value) -> std::cmp::Ordering {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_i64().cmp(&y.as_i64()),
        _ => a.as_str().unwrap().cmp(b.as_str().unwrap()),
    }
}

#[tokio::test] // spec: APP-025, APP-138
async fn assets_query_pages_every_asset_exactly_once_in_order() {
    let fx = fx();
    let projects = ["alpha", "beta", "gamma"];
    let (mut no_status, mut no_type) = (0, 0);
    let mut rows = Vec::new();
    for i in 0..2500_usize {
        let project = projects[i % 3];
        let asset = format!("a{:04}", i / 3);
        let status = if i % 7 == 0 && no_status < 40 {
            no_status += 1;
            None
        } else {
            Some(STATUSES[i % 5])
        };
        let kind = if i % 11 == 1 && no_type < 40 {
            no_type += 1;
            None
        } else {
            Some(TYPES[(i / 3) % 4])
        };
        let updated = 1_700_000_000 + i64::try_from(i % 13).unwrap();
        let mut m = json!({"asset_id": asset, "project": project});
        if let Some(s) = status {
            m["status"] = json!(s);
        }
        if let Some(t) = kind {
            m["type"] = json!(t);
        }
        let rel = format!("projects/{project}/assets/{asset}/{asset}.manifest.json");
        fx.write(&rel, m.to_string().as_bytes());
        set_mtime(&fx.file(&rel), updated);
        rows.push(Row {
            project: project.into(),
            asset,
            status: status.map(str::to_string),
            kind: kind.map(str::to_string),
            updated,
        });
    }
    assert_eq!((no_status, no_type), (40, 40));
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();

    for field in [
        SortField::AssetId,
        SortField::Updated,
        SortField::Status,
        SortField::Type,
    ] {
        for dir in [SortDir::Asc, SortDir::Desc] {
            let mut want = rows.clone();
            want.sort_by(|a, b| {
                let by_value = cmp_values(&a.sort_value(field), &b.sort_value(field));
                let by_value = if dir == SortDir::Desc {
                    by_value.reverse()
                } else {
                    by_value
                };
                by_value
                    .then_with(|| a.project.cmp(&b.project))
                    .then_with(|| a.asset.cmp(&b.asset))
            });
            let want: Vec<(String, String)> =
                want.into_iter().map(|r| (r.project, r.asset)).collect();

            let mut q = query();
            q.sort = (field, dir);
            q.limit = 97;
            let mut got: Vec<(String, String)> = Vec::new();
            let mut cursor: Option<String> = None;
            let mut pages = 0;
            loop {
                q.after = cursor.as_deref().map(|c| decode_cursor(&q, c).unwrap());
                let page = index.assets(q.clone()).await.unwrap();
                assert_eq!(page.total, 2500, "{field:?} {dir:?}");
                assert!(page.rows.len() <= 97);
                got.extend(
                    page.rows
                        .iter()
                        .map(|r| (r.project.clone(), r.asset_id.clone())),
                );
                pages += 1;
                match page.next {
                    Some(k) => cursor = Some(encode_cursor(&q, &k)),
                    None => break,
                }
            }
            assert_eq!(pages, 26, "{field:?} {dir:?}");
            let unique: HashSet<&(String, String)> = got.iter().collect();
            assert_eq!(unique.len(), got.len(), "repeats for {field:?} {dir:?}");
            assert!(
                got == want,
                "{field:?} {dir:?}: the pages differ from the sorted list"
            );
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: APP-025
async fn assets_query_cursor_allows_a_new_limit() {
    let env = TestEnv::new();
    let list: Vec<(String, String)> = (0..300)
        .map(|i| ("p".to_string(), format!("a{i:03}")))
        .collect();
    let specs: Vec<Spec<'_>> = list
        .iter()
        .map(|(p, a)| (p.as_str(), a.as_str(), Some("planned"), Some("image"), ""))
        .collect();
    let ws = small_workspace(&env, &specs);
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    let c = ctx(&open, &hub);
    let first = call_ok(&c, "assets.query", json!({"limit": 97})).await;
    assert_eq!(ids(&first).len(), 97);
    assert_eq!(first["total"], 300);
    let cursor = first["next_cursor"].as_str().expect("a cursor").to_string();
    let second = call_ok(&c, "assets.query", json!({"limit": 50, "cursor": cursor})).await;
    let want: Vec<String> = (97..147).map(|i| format!("p/a{i:03}")).collect();
    assert_eq!(ids(&second), want);
    let rest = call_ok(
        &c,
        "assets.query",
        json!({"limit": 1000, "cursor": second["next_cursor"]}),
    )
    .await;
    assert_eq!(ids(&rest).len(), 153);
    assert_eq!(
        rest["next_cursor"],
        Value::Null,
        "the last page has no cursor"
    );
    drop(open);
    hub.close_all().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: APP-025, ARCH-089
async fn assets_query_cursor_survives_an_unrelated_write() {
    let env = TestEnv::new();
    let names: Vec<String> = (0..10).map(|i| format!("a{i:02}")).collect();
    let specs: Vec<Spec<'_>> = names
        .iter()
        .map(|a| ("p", a.as_str(), Some("planned"), Some("image"), ""))
        .collect();
    let ws = small_workspace(&env, &specs);
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    let c = ctx(&open, &hub);
    let all = call_ok(&c, "assets.query", json!({"limit": 8})).await;
    let want: Vec<String> = ids(&all)[4..8].to_vec();
    let first = call_ok(&c, "assets.query", json!({"limit": 4})).await;
    let cursor = first["next_cursor"].as_str().unwrap().to_string();

    // A write to an asset already returned, a manifest edit that keeps the sort value, and a
    // rebuild of the whole index.
    open.store
        .write(
            &p("projects/p/assets/a01/notes.txt"),
            b"n".to_vec(),
            Expect::New,
            Writer::Other,
        )
        .await
        .unwrap();
    open.store
        .edit_manifest(
            &p("projects/p/assets/a05/a05.manifest.json"),
            &|m| {
                m.set("status", json!("in_progress"));
                Ok(())
            },
            Writer::Other,
        )
        .await
        .unwrap();
    open.index.rebuild().await.unwrap();
    let second = call_ok(&c, "assets.query", json!({"limit": 4, "cursor": cursor})).await;
    assert_eq!(ids(&second), want);
    assert_eq!(second["total"], 10);
    drop(open);
    hub.close_all().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: APP-025
async fn assets_query_cursor_of_another_query_is_params_invalid() {
    let env = TestEnv::new();
    let ws = workspace_ref(&env.copy_fixture_workspace("cursor"));
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    let c = ctx(&open, &hub);
    let first = call_ok(
        &c,
        "assets.query",
        json!({"status": "candidate", "limit": 1}),
    )
    .await;
    let cursor = first["next_cursor"].as_str().expect("a cursor").to_string();
    let ok = call_ok(
        &c,
        "assets.query",
        json!({"status": "candidate", "limit": 1, "cursor": cursor}),
    )
    .await;
    assert_eq!(ids(&ok), ["sketchbook/prop_signal_lamp"]);

    let truncated = &cursor[..cursor.len() - 4];
    for args in [
        json!({"status": "planned", "cursor": cursor}),
        json!({"status": "candidate", "sort": {"field": "updated", "dir": "asc"}, "cursor": cursor}),
        json!({"status": "candidate", "cursor": truncated}),
        json!({"status": "candidate", "cursor": "not a cursor"}),
    ] {
        let refused = call(&c, "assets.query", args.clone()).await.unwrap_err();
        assert_eq!(refused.code, "params.invalid", "{args}: {refused:?}");
    }
    // The pure check agrees.
    let mut q = query();
    q.status = Some(Choice::One("candidate".into()));
    assert!(decode_cursor(&q, &cursor).is_ok());
    q.status = Some(Choice::One("planned".into()));
    assert!(decode_cursor(&q, &cursor).is_err());
    drop(open);
    hub.close_all().await;
}

#[test] // spec: CORE-010, CORE-041
fn kind_of_reads_the_path_alone() {
    let cases = [
        ("projects/p/assets/a/a.manifest.json", FileKind::Manifest),
        (
            "projects/p/assets/a/other.manifest.json",
            FileKind::Manifest,
        ),
        (
            "projects/p/assets/a/candidates/r_20270101_0800/x.png",
            FileKind::Candidate,
        ),
        ("projects/p/assets/a/v1.0.0/x.png", FileKind::Sealed),
        ("projects/p/assets/a/V2.1.0/sub/x.png", FileKind::Sealed),
        ("projects/p/assets/a/work/x.psd", FileKind::Work),
        ("projects/p/assets/a/prompts/x.txt", FileKind::Other),
        ("projects/p/project.yaml", FileKind::Other),
        ("notes/a.manifest.json", FileKind::Other),
    ];
    for (path, want) in cases {
        assert_eq!(kind_of(&p(path)), want, "{path}");
    }
}

#[test] // spec: APP-025
fn cursor_round_trips_and_is_bound_to_the_query() {
    let mut q = query();
    q.sort = (SortField::Updated, SortDir::Desc);
    let k = lil_core::index::Keyset {
        sort_value: json!(1_700_000_005),
        project: "p".into(),
        asset_id: "a".into(),
    };
    let cursor = encode_cursor(&q, &k);
    assert!(
        cursor
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    );
    assert_eq!(decode_cursor(&q, &cursor), Ok(k.clone()));
    let mut other = q.clone();
    other.limit = 5;
    assert_eq!(
        decode_cursor(&other, &cursor),
        Ok(k),
        "limit isn't part of it"
    );
    other.text = Some("x".into());
    assert!(decode_cursor(&other, &cursor).is_err());
}

// ---------------------------------------------------------------------------------------------
// Concurrent store changes, closed-core edits, failed first reconciles.
// ---------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-089, ARCH-075
async fn store_changes_during_a_cold_rebuild_are_kept() {
    let fx = fx();
    fx.write("notes/a.txt", b"a");
    fx.write("notes/b.txt", b"b");
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    index.rebuild().await.unwrap();

    // While the next rebuild looks at b.txt (it has already looked at a.txt), the store
    // writes a file and a manifest, and moves a.txt away.
    let fired = Arc::new(AtomicBool::new(false));
    // Weak: the index holds the probe, which holds this hook, so a strong reference would be a
    // cycle that keeps index.db open after the test.
    let (hook_index, root) = (Arc::downgrade(&index), fx.root.clone());
    let handle = tokio::runtime::Handle::current();
    let installed = probe.hook.set(Box::new(move |path: &Path| {
        if name_of(path) != "b.txt" || fired.swap(true, Ordering::SeqCst) {
            return;
        }
        let Some(hook_index) = hook_index.upgrade() else {
            return;
        };
        let new = native(&root, "notes/new.txt");
        write_file(&new, b"from the store");
        let manifest = native(&root, "projects/p/assets/m/m.manifest.json");
        let manifest_bytes = manifest_json("p", "m", json!({}));
        write_file(&manifest, &manifest_bytes);
        outside_remove(&native(&root, "notes/a.txt"));
        let events = [
            StoreEvent {
                path: p("notes/new.txt"),
                kind: ChangeKind::Created,
                sha256: Some(sha256_bytes(b"from the store")),
                identity: Some(SystemProbe.identity(&new).unwrap()),
            },
            StoreEvent {
                path: p("projects/p/assets/m/m.manifest.json"),
                kind: ChangeKind::Created,
                sha256: Some(sha256_bytes(&manifest_bytes)),
                identity: Some(SystemProbe.identity(&manifest).unwrap()),
            },
            StoreEvent {
                path: p("notes/a.txt"),
                kind: ChangeKind::Removed,
                sha256: None,
                identity: None,
            },
        ];
        handle.block_on(hook_index.applied(&events));
    }));
    assert!(installed.is_ok());
    index.rebuild().await.unwrap();

    let new = index
        .files_of_path(&p("notes/new.txt"))
        .await
        .unwrap()
        .expect("the store's new file is kept");
    assert_eq!(new.sha256, Some(sha256_bytes(b"from the store")));
    assert!(
        index.asset("p", "m").await.unwrap().is_some(),
        "the store's new manifest is kept"
    );
    assert!(
        index
            .files_of_path(&p("notes/a.txt"))
            .await
            .unwrap()
            .is_none(),
        "the store's removal is kept"
    );
}

#[tokio::test] // spec: ARCH-079, CORE-034
async fn outside_edit_while_the_core_was_closed_is_surfaced() {
    let fx = fx();
    let sealed = b"sealed bytes";
    let path = format!("{ASSET}/v1.0.0/s.png");
    fx.write(&path, sealed);
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json(
            "p",
            "a",
            json!({"hashes": {"v1.0.0/s.png": format!("sha256:{}", sha256_bytes(sealed))}}),
        ),
    );
    {
        let index = fx.open(Arc::new(SystemProbe));
        index.rebuild().await.unwrap();
        assert!(index.verify_pending(100).await.unwrap().is_empty());
    }

    // No core runs while the sealed file is edited outside.
    fx.write(&path, b"edited while closed");
    let index = fx.open(Arc::new(SystemProbe));
    assert!(!index.needs_rebuild());
    index.start_first();
    index.ready().await;
    let row = index.files_of_path(&p(&path)).await.unwrap().unwrap();
    assert_eq!(row.sha256, Some(sha256_bytes(b"edited while closed")));
    let mismatches = index.verify_pending(100).await.unwrap();
    assert_eq!(mismatches.len(), 1, "{mismatches:?}");
    assert_eq!(mismatches[0].path, p(&path));
    assert_eq!(mismatches[0].sha256, sha256_bytes(b"edited while closed"));
    assert_eq!(mismatches[0].recorded, sha256_bytes(sealed));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-089
async fn read_tools_answer_store_io_until_a_whole_reconcile_succeeds() {
    let env = TestEnv::new();
    let ws = workspace_ref(&env.copy_fixture_workspace("failed"));
    let probe = FakeProbe::with(|b| b.volume = Volume::Panics);
    let hub = hub(&env, probe.clone());
    let open = hub.open(&ws).await.unwrap();
    let c = ctx(&open, &hub);
    let refused = tokio::time::timeout(DEADLINE, call(&c, "assets.query", json!({})))
        .await
        .expect("the query answered")
        .unwrap_err();
    assert_eq!(refused.code, "store.io", "{refused:?}");
    let refused = call(&c, "asset.get", json!({"asset_id": "chr_paper_crane"}))
        .await
        .unwrap_err();
    assert_eq!(refused.code, "store.io", "{refused:?}");

    probe.set(|b| b.volume = Volume::Real);
    open.index.rebuild().await.unwrap();
    let page = call_ok(&c, "assets.query", json!({})).await;
    assert_eq!(page["total"], 2, "{page}");
    drop(open);
    hub.close_all().await;
}

#[tokio::test] // spec: CORE-041
async fn scoped_reconciles_keep_the_scan_start() {
    let fx = fx();
    fx.write("notes/recent.txt", b"first");
    fx.write("notes/other.txt", b"other");
    let probe = FakeProbe::with(|b| {
        b.volume = Volume::Fs("FAT32");
        b.last_write.insert("recent.txt".into(), filetime(NOW - 1));
        b.last_write
            .insert("other.txt".into(), filetime(NOW - 3600));
    });
    let index = fx.open(probe.clone());
    index.reconcile(Scope::All).await.unwrap();

    // Rewritten in the same FAT tick; then, later, a scoped re-check of another file.
    fx.write("notes/recent.txt", b"again");
    fx.clock.advance(Duration::from_secs(60));
    index
        .reconcile(Scope::Paths(vec![p("notes/other.txt")]))
        .await
        .unwrap();
    // The scoped run didn't move the scan start: the whole scan still hashes the file.
    let report = index.reconcile(Scope::All).await.unwrap();
    assert_eq!(report.changed, [p("notes/recent.txt")], "{report:?}");
}

/// `verify_pending` examines at most `max_files` rows per call, in key order from where the last
/// call stopped, and a row it skips (a mismatch already reported, unchanged since) counts too.
/// The files each call looks at are asserted, not only what it returns: before the bound counted
/// every examined row, the second call looked at `x` again (skipping it) and then read `y`, and
/// returned the same results.
#[tokio::test] // spec: CORE-041
async fn verify_pending_max_files_fails_on_the_old_code() {
    let fx = fx();
    let (x, y) = (b"x bytes".as_slice(), b"y bytes".as_slice());
    fx.write(&format!("{ASSET}/v1.0.0/x.png"), x);
    fx.write(&format!("{ASSET}/v1.0.0/y.png"), y);
    fx.write(
        &format!("{ASSET}/a.manifest.json"),
        &manifest_json(
            "p",
            "a",
            json!({"hashes": {
                "v1.0.0/x.png": format!("sha256:{}", sha256_bytes(x)),
                "v1.0.0/y.png": format!("sha256:{}", sha256_bytes(y)),
            }}),
        ),
    );
    let probe = FakeProbe::new();
    let index = fx.open(probe.clone());
    index.rebuild().await.unwrap();
    fx.write(&format!("{ASSET}/v1.0.0/x.png"), b"edited x");
    probe.take_order();

    // Each read takes the identity before and after it.
    let read = |name: &str| vec![name.to_string(), name.to_string()];
    // 1. x: read, a mismatch, reported.
    let first = index.verify_pending(1).await.unwrap();
    assert_eq!(first.len(), 1, "{first:?}");
    assert_eq!(probe.take_order(), read("x.png"), "only x is looked at");
    // 2. y, after x: read and verified; x isn't looked at again.
    assert!(index.verify_pending(1).await.unwrap().is_empty());
    assert_eq!(probe.take_order(), read("y.png"), "only y is looked at");
    // 3. Nothing after y: an empty batch, and the next call starts from the first row.
    assert!(index.verify_pending(1).await.unwrap().is_empty());
    assert_eq!(probe.take_order(), Vec::<String>::new());
    // 4. x again: its identity is taken, it hasn't changed since it was reported, so it isn't
    // read; that counts as the call's one row.
    assert!(index.verify_pending(1).await.unwrap().is_empty());
    assert_eq!(probe.take_order(), ["x.png"]);
    assert_eq!(
        (probe.reads("x.png"), probe.reads("y.png")),
        (1, 1),
        "the reported file isn't read again, and y is verified"
    );
}

// ---------------------------------------------------------------------------------------------
// Schema 2 (plan 4b): marks, takes, filters, facets, duplicates (CORE-152, CORE-168, CORE-170,
// APP-147; P4b-R10, P4b-R11, P4b-R40).
// ---------------------------------------------------------------------------------------------

/// A run of `files` (`[{path, role, take?, primary?, flag?, rating?}]`, each `path` a name in
/// `candidates/<id>/`).
fn run_json(id: &str, status: &str, files: &[Value], trashed: bool) -> Value {
    let files: Vec<Value> = files
        .iter()
        .map(|f| {
            let mut f = f.clone();
            f["path"] = json!(format!("candidates/{id}/{}", f["path"].as_str().unwrap()));
            f
        })
        .collect();
    let mut run = json!({"run_id": id, "path": format!("candidates/{id}/"), "status": status,
                         "created": "2026-10-01T00:00:00Z", "files": files});
    if trashed {
        run["trashed_utc"] = json!("2026-10-02T00:00:00Z");
    }
    run
}

/// Writes `projects/<project>/assets/<asset>/<asset>.manifest.json` with `extra`.
fn put_manifest(fx: &Fx, project: &str, asset: &str, extra: Value) {
    fx.write(
        &format!("projects/{project}/assets/{asset}/{asset}.manifest.json"),
        &manifest_json(project, asset, extra),
    );
}

/// The `project/asset` ids of a page.
fn page_ids(page: &AssetPage) -> Vec<String> {
    page.rows
        .iter()
        .map(|r| format!("{}/{}", r.project, r.asset_id))
        .collect()
}

async fn ids_of(index: &Index, q: AssetQuery) -> Vec<String> {
    page_ids(&index.assets(q).await.unwrap())
}

/// The count of `value` in a facet, 0 when it isn't listed.
fn count_of(facet: &[FacetCount], value: &Value) -> u64 {
    facet
        .iter()
        .find(|f| &f.value == value)
        .map_or(0, |f| f.count)
}

#[tokio::test] // spec: ARCH-089, CORE-005
async fn schema_1_index_is_rebuilt_as_2() {
    let fx = fx();
    indexed_once(&fx).await;
    // An index.db of schema 1: user_version 1, without the new tables.
    {
        let db = Connection::open(&fx.db).unwrap();
        db.execute_batch("DROP TABLE asset_tags; DROP TABLE take_marks;")
            .unwrap();
        db.pragma_update(None, "user_version", 1).unwrap();
    }
    let index = fx.open(Arc::new(SystemProbe));
    assert!(index.needs_rebuild(), "a schema-1 index.db is rebuilt");
    index.rebuild().await.unwrap();
    assert!(index.asset("p", "a").await.unwrap().is_some());
    let db = Connection::open(&fx.db).unwrap();
    let version: i64 = db
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, 6);
    for table in ["asset_tags", "take_marks"] {
        db.prepare(&format!("SELECT * FROM {table} LIMIT 0"))
            .unwrap_or_else(|e| panic!("{table}: {e}"));
    }
    let kind: String = db
        .query_row(
            "SELECT kind FROM files WHERE path = 'projects/p/assets/a/a.manifest.json'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(kind, "other");
}

#[tokio::test] // spec: CORE-152, CORE-023
async fn marks_and_takes_are_mirrored() {
    let fx = fx();
    let runs = json!([
        run_json(
            "r_open",
            "open",
            &[
                json!({"path": "one.png", "role": "candidate", "take": 1, "primary": true,
                       "flag": "pick", "rating": 3}),
                json!({"path": "one_mask.png", "role": "derived", "take": 1}),
                json!({"path": "two.png", "role": "candidate", "take": 2, "primary": true,
                       "flag": "reject"}),
            ],
            false
        ),
        // A closed run, read by the legacy rule (each candidate its own take).
        run_json(
            "r_closed",
            "selected",
            &[json!({"path": "old.png", "role": "candidate", "flag": "pick"})],
            false
        ),
        run_json(
            "r_trashed",
            "open",
            &[json!({"path": "gone.png", "role": "candidate", "flag": "pick"})],
            true
        ),
    ]);
    put_manifest(
        &fx,
        "p",
        "a",
        json!({"tags": ["Tree", "oak", "TREE"], "rating": 4, "label": "red",
               "candidate_runs": runs}),
    );
    let index = fx.open(Arc::new(SystemProbe));
    index.reconcile(Scope::All).await.unwrap();

    let db = Connection::open(&fx.db).unwrap();
    let tags = |db: &Connection| -> Vec<(String, String)> {
        let mut stmt = db
            .prepare(
                "SELECT tag, tag_fold FROM asset_tags WHERE project = 'p' AND asset_id = 'a' \
                 ORDER BY tag_fold",
            )
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let takes = |db: &Connection| -> Vec<(String, i64, Option<String>, i64)> {
        let mut stmt = db
            .prepare(
                "SELECT run_id, take, flag, rating FROM take_marks \
                 WHERE project = 'p' AND asset_id = 'a' ORDER BY run_id, take",
            )
            .unwrap();
        stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    };
    let s = |v: &str| v.to_string();
    assert_eq!(
        tags(&db),
        [(s("oak"), s("oak")), (s("Tree"), s("tree"))],
        "a case-insensitive duplicate keeps the first spelling"
    );
    assert_eq!(
        takes(&db),
        [
            (s("r_closed"), 1, Some(s("pick")), 0),
            (s("r_open"), 1, Some(s("pick")), 3),
            (s("r_open"), 2, Some(s("reject")), 0),
        ],
        "every run's takes but the trashed run's"
    );
    let row = index.asset("p", "a").await.unwrap().unwrap();
    assert_eq!(row.rating, 4);
    assert_eq!(row.label.as_deref(), Some("red"));
    assert_eq!(
        row.tags,
        ["Tree", "oak"],
        "manifest order, one spelling per fold"
    );
    assert_eq!(row.runs_waiting, 1, "the trashed open run doesn't count");

    // A manifest edit replaces the mirror.
    put_manifest(
        &fx,
        "p",
        "a",
        json!({"tags": ["zebra", "apple"], "candidate_runs": [run_json(
            "r_open",
            "open",
            &[json!({"path": "one.png", "role": "candidate", "take": 1, "primary": true})],
            false
        )]}),
    );
    index.reconcile(Scope::All).await.unwrap();
    assert_eq!(
        tags(&db),
        [(s("apple"), s("apple")), (s("zebra"), s("zebra"))]
    );
    assert_eq!(takes(&db), [(s("r_open"), 1, None, 0)]);
    let row = index.asset("p", "a").await.unwrap().unwrap();
    assert_eq!(
        row.tags,
        ["zebra", "apple"],
        "the manifest's order, not the fold's"
    );
    let page = index.assets(query()).await.unwrap();
    assert_eq!(page.rows[0].tags, ["zebra", "apple"]);
    assert_eq!((row.rating, row.label.as_deref()), (0, None));

    // The store moving the folder away takes its tags and takes along.
    remove_tree(&fx.file("projects/p/assets/a"));
    index
        .applied(&[StoreEvent {
            path: p("projects/p/assets/a"),
            kind: ChangeKind::Removed,
            sha256: None,
            identity: None,
        }])
        .await;
    assert!(index.asset("p", "a").await.unwrap().is_none());
    assert!(tags(&db).is_empty());
    assert!(takes(&db).is_empty());
}

/// Removes a folder as an outside program would.
#[allow(clippy::disallowed_methods)]
fn remove_tree(path: &Path) {
    std::fs::remove_dir_all(path)
        .unwrap_or_else(|e| panic!("cannot remove {}: {e}", path.display()));
}

/// An asset of [`marked_index`]: (asset, status, type, tags, rating, label).
type Marked<'a> = (
    &'a str,
    &'a str,
    &'a str,
    &'a [&'a str],
    u8,
    Option<&'a str>,
);

/// The assets of the filter tests. The rock's tag is hand-written untrimmed.
const MARKED: [Marked<'static>; 5] = [
    (
        "crane",
        "candidate",
        "image",
        &["Tree", "paper"],
        4,
        Some("red"),
    ),
    (
        "lamp",
        "approved",
        "image",
        &["tree", "light"],
        2,
        Some("blue"),
    ),
    ("kite", "candidate", "image", &["Birch"], 5, None),
    ("wall", "in_review", "prop_2d", &[], 0, Some("red")),
    ("rock", "approved", "audio", &[" stone"], 3, None),
];

async fn marked_index(fx: &Fx) -> Arc<Index> {
    for (asset, status, kind, tags, rating, label) in MARKED {
        let mut extra = json!({"status": status, "type": kind, "tags": tags, "rating": rating});
        if let Some(label) = label {
            extra["label"] = json!(label);
        }
        put_manifest(fx, "p", asset, extra);
    }
    let index = fx.open(Arc::new(SystemProbe));
    index.reconcile(Scope::All).await.unwrap();
    index
}

#[tokio::test] // spec: CORE-152
async fn tag_filter_is_case_insensitive_any_of() {
    let fx = fx();
    let index = marked_index(&fx).await;
    let tags = |t: &[&str]| AssetQuery {
        tags: Some(t.iter().map(|s| (*s).to_string()).collect()),
        ..query()
    };
    assert_eq!(ids_of(&index, tags(&["TREE"])).await, ["p/crane", "p/lamp"]);
    assert_eq!(
        ids_of(&index, tags(&["tree", "BIRCH"])).await,
        ["p/crane", "p/kite", "p/lamp"],
        "any of"
    );
    assert_eq!(ids_of(&index, tags(&[" Stone "])).await, ["p/rock"]);
    // The hand-written `" stone"` is found by the value its facet shows, and by `stone`.
    assert_eq!(ids_of(&index, tags(&[" stone"])).await, ["p/rock"]);
    assert_eq!(ids_of(&index, tags(&["stone"])).await, ["p/rock"]);
    let rock = index.assets(tags(&["stone"])).await.unwrap();
    assert_eq!(rock.rows[0].tags, [" stone"], "kept as written");
    assert!(ids_of(&index, tags(&["oak"])).await.is_empty());
    assert_eq!(
        ids_of(&index, tags(&[])).await.len(),
        5,
        "an empty list is no filter"
    );
    // The row carries the tags as written.
    let page = index.assets(tags(&["paper"])).await.unwrap();
    let mut written = page.rows[0].tags.clone();
    written.sort();
    assert_eq!(written, ["Tree", "paper"]);
}

#[tokio::test] // spec: CORE-152
async fn filters_combine_with_and() {
    let fx = fx();
    let index = marked_index(&fx).await;
    let both = AssetQuery {
        rating_min: Some(4),
        label: Some(vec![Some(Label::Red)]),
        ..query()
    };
    let page = index.assets(both).await.unwrap();
    assert_eq!(page_ids(&page), ["p/crane"]);
    assert_eq!(page.total, 1);
    let three = AssetQuery {
        status: Some(Choice::AnyOf(vec!["candidate".into(), "approved".into()])),
        tags: Some(vec!["tree".into(), "stone".into()]),
        rating_min: Some(3),
        ..query()
    };
    assert_eq!(ids_of(&index, three).await, ["p/crane", "p/rock"]);
    let none = AssetQuery {
        status: Some(Choice::One("in_review".into())),
        rating_min: Some(1),
        ..query()
    };
    assert!(ids_of(&index, none).await.is_empty());
}

#[tokio::test] // spec: CORE-152
async fn label_none_matches_unlabelled() {
    let fx = fx();
    let index = marked_index(&fx).await;
    let labels = |l: Vec<Option<Label>>| AssetQuery {
        label: Some(l),
        ..query()
    };
    assert_eq!(
        ids_of(&index, labels(vec![None])).await,
        ["p/kite", "p/rock"]
    );
    assert_eq!(
        ids_of(&index, labels(vec![None, Some(Label::Blue)])).await,
        ["p/kite", "p/lamp", "p/rock"]
    );
    assert_eq!(
        ids_of(&index, labels(vec![Some(Label::Red)])).await,
        ["p/crane", "p/wall"]
    );
}

#[tokio::test] // spec: CORE-152, CORE-023
async fn flag_filter_counts_every_run_not_trashed() {
    let fx = fx();
    let flagged = |flag: &str| json!({"path": "a.png", "role": "candidate", "flag": flag});
    let runs = |status: &str, flag: &str, trashed: bool| json!({"candidate_runs": [run_json("r1", status, &[flagged(flag)], trashed)]});
    put_manifest(&fx, "p", "open_pick", runs("open", "pick", false));
    put_manifest(&fx, "p", "closed_pick", runs("selected", "pick", false));
    put_manifest(&fx, "p", "trashed_pick", runs("open", "pick", true));
    put_manifest(&fx, "p", "reject", runs("rejected", "reject", false));
    put_manifest(&fx, "p", "unflagged", json!({}));
    let index = fx.open(Arc::new(SystemProbe));
    index.reconcile(Scope::All).await.unwrap();
    let flags = |f: Vec<Flag>| AssetQuery {
        flag: Some(f),
        facets: true,
        ..query()
    };
    let picked = index.assets(flags(vec![Flag::Pick])).await.unwrap();
    assert_eq!(page_ids(&picked), ["p/closed_pick", "p/open_pick"]);
    assert_eq!(
        ids_of(&index, flags(vec![Flag::Pick, Flag::Reject])).await,
        ["p/closed_pick", "p/open_pick", "p/reject"]
    );
    // The flag facet ignores the flag filter and counts the same runs.
    let facets = picked.facets.unwrap();
    assert_eq!(
        count_of(&facets.flag, &json!("pick")),
        2,
        "{:?}",
        facets.flag
    );
    assert_eq!(count_of(&facets.flag, &json!("reject")), 1);
    assert_eq!(
        count_of(&facets.flag, &Value::Null),
        2,
        "the trashed pick and the unflagged asset: {:?}",
        facets.flag
    );
}

/// Checks a page's facets against its own total and rows: with no filter on a facet's key,
/// every asset is counted once in it.
fn assert_facets_add_up(page: &AssetPage) {
    let f = page.facets.as_ref().expect("facets");
    let sum = |facet: &[FacetCount]| facet.iter().map(|c| c.count).sum::<u64>();
    for (name, facet) in [
        ("status", &f.status),
        ("type", &f.asset_type),
        ("rating", &f.rating),
        ("label", &f.label),
    ] {
        assert_eq!(sum(facet), page.total, "{name}: {facet:?}");
    }
    assert_eq!(
        count_of(&f.flag, &Value::Null),
        page.total,
        "no asset here has a flagged take: {:?}",
        f.flag
    );
    assert_eq!(
        u64::try_from(page.rows.len()).unwrap(),
        page.total,
        "the page holds every asset"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-152, APP-147
async fn facets_are_disjunctive_and_in_the_page_transaction() {
    let fx = fx();
    let index = marked_index(&fx).await;
    let with_facets = |q: AssetQuery| AssetQuery { facets: true, ..q };

    let all = index.assets(with_facets(query())).await.unwrap();
    assert_facets_add_up(&all);
    let f = all.facets.as_ref().unwrap();
    assert_eq!(count_of(&f.label, &json!("red")), 2);
    assert_eq!(count_of(&f.label, &Value::Null), 2, "none is null");
    assert_eq!(count_of(&f.tags, &json!("Tree")), 2, "{:?}", f.tags);
    assert_eq!(count_of(&f.rating, &json!(0)), 1);
    assert_eq!(count_of(&f.status, &json!("approved")), 2);
    assert_eq!(count_of(&f.asset_type, &json!("image")), 3);
    assert!(!f.tags_more);
    assert!(
        f.tags.windows(2).all(|w| w[0].count >= w[1].count),
        "largest first: {:?}",
        f.tags
    );

    // A later page (after a cursor) has the first page's facets and total: the cursor narrows
    // the page only.
    for first_q in [
        query(),
        AssetQuery {
            status: Some(Choice::AnyOf(vec!["candidate".into(), "approved".into()])),
            ..query()
        },
    ] {
        let first = index
            .assets(with_facets(AssetQuery {
                limit: 2,
                ..first_q.clone()
            }))
            .await
            .unwrap();
        let second = index
            .assets(with_facets(AssetQuery {
                limit: 2,
                after: first.next.clone(),
                ..first_q
            }))
            .await
            .unwrap();
        assert!(first.next.is_some());
        assert_ne!(page_ids(&first), page_ids(&second));
        assert_eq!(second.total, first.total);
        assert_eq!(second.facets, first.facets);
    }

    // Disjunctive: the label facet ignores the label filter; every other facet, the page and
    // the total use it.
    let red = index
        .assets(with_facets(AssetQuery {
            label: Some(vec![Some(Label::Red)]),
            ..query()
        }))
        .await
        .unwrap();
    assert_eq!(page_ids(&red), ["p/crane", "p/wall"]);
    assert_eq!(red.total, 2);
    let f = red.facets.as_ref().unwrap();
    assert_eq!(count_of(&f.label, &json!("red")), 2);
    assert_eq!(count_of(&f.label, &json!("blue")), 1);
    assert_eq!(count_of(&f.label, &Value::Null), 2);
    assert_eq!(count_of(&f.status, &json!("approved")), 0, "{:?}", f.status);
    assert_eq!(count_of(&f.status, &json!("in_review")), 1);
    assert_eq!(count_of(&f.tags, &json!("Tree")), 1);
    assert_eq!(count_of(&f.tags, &json!("light")), 0);

    // Two filters: each facet leaves out only its own.
    let both = index
        .assets(with_facets(AssetQuery {
            label: Some(vec![Some(Label::Red)]),
            status: Some(Choice::One("candidate".into())),
            ..query()
        }))
        .await
        .unwrap();
    assert_eq!(page_ids(&both), ["p/crane"]);
    let f = both.facets.as_ref().unwrap();
    assert_eq!(count_of(&f.status, &json!("candidate")), 1);
    assert_eq!(
        count_of(&f.status, &json!("in_review")),
        1,
        "{:?}",
        f.status
    );
    assert_eq!(count_of(&f.label, &json!("red")), 1);
    assert_eq!(
        count_of(&f.label, &Value::Null),
        1,
        "the kite: {:?}",
        f.label
    );

    // The rating facet leaves out `rating_min`; the other facets use it.
    let rated = index
        .assets(with_facets(AssetQuery {
            rating_min: Some(4),
            ..query()
        }))
        .await
        .unwrap();
    assert_eq!(page_ids(&rated), ["p/crane", "p/kite"]);
    let f = rated.facets.as_ref().unwrap();
    for (rating, n) in [(0, 1), (2, 1), (3, 1), (4, 1), (5, 1)] {
        assert_eq!(count_of(&f.rating, &json!(rating)), n, "{:?}", f.rating);
    }
    assert_eq!(count_of(&f.label, &json!("blue")), 0, "{:?}", f.label);
    assert_eq!(count_of(&f.asset_type, &json!("audio")), 0);

    // The type facet leaves out `type`; the other facets use it.
    let images = index
        .assets(with_facets(AssetQuery {
            asset_type: Some(Choice::One("image".into())),
            ..query()
        }))
        .await
        .unwrap();
    assert_eq!(page_ids(&images), ["p/crane", "p/kite", "p/lamp"]);
    let f = images.facets.as_ref().unwrap();
    assert_eq!(count_of(&f.asset_type, &json!("image")), 3);
    assert_eq!(
        count_of(&f.asset_type, &json!("prop_2d")),
        1,
        "{:?}",
        f.asset_type
    );
    assert_eq!(count_of(&f.asset_type, &json!("audio")), 1);
    assert_eq!(
        count_of(&f.label, &json!("red")),
        1,
        "the wall isn't an image"
    );
    assert_eq!(count_of(&f.rating, &json!(3)), 0, "the rock isn't an image");

    // While assets are added, every answer's facets agree with its own total and rows: a
    // write between the page and its facets can't show, since all are read in one
    // transaction.
    let writer = {
        let index = index.clone();
        let root = fx.root.clone();
        tokio::spawn(async move {
            for i in 0..40 {
                let asset = format!("new_{i:02}");
                let label = ["red", "blue", "green"][i % 3];
                write_file(
                    &native(
                        &root,
                        &format!("projects/p/assets/{asset}/{asset}.manifest.json"),
                    ),
                    &manifest_json(
                        "p",
                        &asset,
                        json!({"label": label, "rating": i % 6, "tags": [format!("t{}", i % 4)]}),
                    ),
                );
                index
                    .reconcile(Scope::Paths(vec![p(&format!("projects/p/assets/{asset}"))]))
                    .await
                    .unwrap();
            }
        })
    };
    let everything = || {
        with_facets(AssetQuery {
            limit: 1000,
            ..query()
        })
    };
    let mut answers = 0;
    // This catches the facets moving to a separate index call only when a reconcile happens
    // to run between the two; it can't see a missing `transaction()` on the one connection.
    while !writer.is_finished() {
        assert_facets_add_up(&index.assets(everything()).await.unwrap());
        answers += 1;
    }
    writer.await.unwrap();
    let last = index.assets(everything()).await.unwrap();
    assert_facets_add_up(&last);
    assert_eq!(last.total, 45);
    assert!(answers > 0);
}

#[tokio::test] // spec: CORE-152, APP-147
async fn tags_facet_is_capped_at_100_with_more() {
    let fx = fx();
    // 102 assets, each with its own tag and the shared `every`; project `few` holds 3 of them,
    // and its first also has `apple` and `Zeta` (a fold order and a value order that differ).
    let tags_of = |i: usize| {
        let mut tags = vec![format!("t{i:03}"), "every".to_string()];
        if i == 0 {
            tags.extend(["apple".to_string(), "Zeta".to_string()]);
        }
        tags
    };
    for i in 0..102 {
        let project = if i < 3 { "few" } else { "many" };
        put_manifest(
            &fx,
            project,
            &format!("a{i:03}"),
            json!({"tags": tags_of(i)}),
        );
    }
    let index = fx.open(Arc::new(SystemProbe));
    index.reconcile(Scope::All).await.unwrap();
    let facets = |q: AssetQuery| {
        let index = index.clone();
        async move {
            index
                .assets(AssetQuery { facets: true, ..q })
                .await
                .unwrap()
                .facets
                .unwrap()
        }
    };
    let all = facets(query()).await;
    assert_eq!(all.tags.len(), TAGS_FACET_MAX);
    assert!(all.tags_more);
    assert_eq!(
        all.tags[0],
        FacetCount {
            value: json!("every"),
            count: 102
        }
    );
    // Ties by value, in byte order: `Zeta`, `apple`, then t000 … t096.
    assert_eq!(all.tags[1].value, json!("Zeta"));
    assert_eq!(all.tags[2].value, json!("apple"));
    assert_eq!(all.tags[3].value, json!("t000"));
    assert_eq!(all.tags[99].value, json!("t096"));
    // The tags filter doesn't narrow its own facet.
    let one = facets(AssetQuery {
        tags: Some(vec!["t101".into()]),
        ..query()
    })
    .await;
    assert!(one.tags_more);
    // Another filter does.
    let few = facets(AssetQuery {
        project: Some("few".into()),
        ..query()
    })
    .await;
    assert_eq!(few.tags.len(), 6, "{:?}", few.tags);
    assert!(!few.tags_more);
}

#[tokio::test] // spec: CORE-168
async fn duplicates_ignore_work_files() {
    let fx = fx();
    let shared = b"the same bytes".as_slice();
    // Sealed in a, a candidate in b: both are duplicates.
    fx.write("projects/p/assets/a/v1.0.0/x.png", shared);
    put_manifest(&fx, "p", "a", json!({}));
    fx.write("projects/p/assets/b/candidates/r1/y.png", shared);
    // b's open run lists it, so when it vanishes its row stays as `missing`.
    put_manifest(
        &fx,
        "p",
        "b",
        json!({"candidate_runs": [run_json(
            "r1",
            "open",
            &[json!({"path": "y.png", "role": "candidate"})],
            false
        )]}),
    );
    // A working document with the bytes doesn't count.
    fx.write("projects/p/assets/c/work/doc.png", shared);
    put_manifest(&fx, "p", "c", json!({}));
    // Two files with the same bytes inside one asset aren't a duplicate.
    fx.write("projects/p/assets/d/v1.0.0/one.png", b"d bytes");
    fx.write("projects/p/assets/d/v1.0.0/two.png", b"d bytes");
    put_manifest(&fx, "p", "d", json!({}));
    // Outside any asset: not counted.
    fx.write("notes/copy.png", shared);
    let index = fx.open(Arc::new(SystemProbe));
    index.reconcile(Scope::All).await.unwrap();
    let dup = |d: bool| AssetQuery {
        duplicates: Some(d),
        ..query()
    };
    assert_eq!(ids_of(&index, dup(true)).await, ["p/a", "p/b"]);
    assert_eq!(
        ids_of(&index, dup(false)).await.len(),
        4,
        "false is no filter"
    );
    let db = Connection::open(&fx.db).unwrap();
    let kind = |path: &str| -> String {
        db.query_row("SELECT kind FROM files WHERE path = ?1", [path], |r| {
            r.get(0)
        })
        .unwrap()
    };
    assert_eq!(kind("projects/p/assets/a/v1.0.0/x.png"), "sealed");
    assert_eq!(kind("projects/p/assets/b/candidates/r1/y.png"), "candidate");
    assert_eq!(kind("projects/p/assets/c/work/doc.png"), "work");
    assert_eq!(kind("notes/copy.png"), "other");

    // The candidate goes missing (its row keeps its hash): a shares its bytes with no other
    // asset any more.
    outside_remove(&fx.file("projects/p/assets/b/candidates/r1/y.png"));
    index.reconcile(Scope::All).await.unwrap();
    let state: String = db
        .query_row(
            "SELECT state FROM files WHERE path = 'projects/p/assets/b/candidates/r1/y.png'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(state, "missing");
    assert!(ids_of(&index, dup(true)).await.is_empty());
}

#[tokio::test] // spec: CORE-168
async fn duplicates_ignore_source_and_empty_files() {
    let fx = fx();
    // The same workflow under each version's `source/`, different deliverables.
    for (asset, bytes) in [("a", b"a deliverable".as_slice()), ("b", b"b deliverable")] {
        fx.write(&format!("projects/p/assets/{asset}/v1.0.0/x.png"), bytes);
        fx.write(
            &format!("projects/p/assets/{asset}/v1.0.0/source/workflow.json"),
            b"{\"nodes\": []}",
        );
        // An empty sealed file in each.
        fx.write(&format!("projects/p/assets/{asset}/v1.0.0/empty.txt"), b"");
        // And an open run each, whose `source/` holds the same document chunk.
        fx.write(
            &format!("projects/p/assets/{asset}/candidates/r1/{asset}_take.png"),
            bytes,
        );
        fx.write(
            &format!("projects/p/assets/{asset}/candidates/r1/source/chunk.bin"),
            b"the same layer chunk",
        );
        put_manifest(
            &fx,
            "p",
            asset,
            json!({"candidate_runs": [run_json(
                "r1",
                "open",
                &[
                    json!({"path": format!("{asset}_take.png"), "role": "candidate"}),
                    json!({"path": "source/chunk.bin", "role": "derived",
                           "from": format!("{asset}_take.png")}),
                ],
                false
            )]}),
        );
    }
    // A deliverable named like a source folder elsewhere still counts.
    fx.write("projects/p/assets/c/v1.0.0/x.png", b"shared deliverable");
    fx.write(
        "projects/p/assets/d/v1.0.0/art/source/x.png",
        b"shared deliverable",
    );
    put_manifest(&fx, "p", "c", json!({}));
    put_manifest(&fx, "p", "d", json!({}));
    let index = fx.open(Arc::new(SystemProbe));
    index.reconcile(Scope::All).await.unwrap();
    let dup = AssetQuery {
        duplicates: Some(true),
        ..query()
    };
    assert_eq!(ids_of(&index, dup).await, ["p/c", "p/d"]);
    let db = Connection::open(&fx.db).unwrap();
    let kind: String = db
        .query_row(
            "SELECT kind FROM files WHERE path = 'projects/p/assets/a/candidates/r1/source/chunk.bin'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        kind, "candidate",
        "excluded as a run's source, not by its kind"
    );
}

#[tokio::test] // spec: CORE-170
async fn deprecated_hide_show_only() {
    let fx = fx();
    put_manifest(&fx, "p", "old", json!({"status": "deprecated"}));
    put_manifest(&fx, "p", "live", json!({"status": "approved"}));
    let mut bare: Value = serde_json::from_slice(&manifest_json("p", "bare", json!({}))).unwrap();
    lil_schema::remove_key(bare.as_object_mut().unwrap(), "status");
    fx.write(
        "projects/p/assets/bare/bare.manifest.json",
        bare.to_string().as_bytes(),
    );
    let index = fx.open(Arc::new(SystemProbe));
    index.reconcile(Scope::All).await.unwrap();
    let with = |d: Option<DeprecatedFilter>| AssetQuery {
        deprecated: d,
        ..query()
    };
    assert_eq!(
        ids_of(&index, with(None)).await,
        ["p/bare", "p/live", "p/old"]
    );
    assert_eq!(
        ids_of(&index, with(Some(DeprecatedFilter::Show))).await,
        ["p/bare", "p/live", "p/old"]
    );
    assert_eq!(
        ids_of(&index, with(Some(DeprecatedFilter::Hide))).await,
        ["p/bare", "p/live"],
        "an asset without a status isn't deprecated"
    );
    assert_eq!(
        ids_of(&index, with(Some(DeprecatedFilter::Only))).await,
        ["p/old"]
    );
    // The status facet follows the deprecated filter.
    let hidden = index
        .assets(AssetQuery {
            deprecated: Some(DeprecatedFilter::Hide),
            facets: true,
            ..query()
        })
        .await
        .unwrap();
    let f = hidden.facets.unwrap();
    assert_eq!(
        count_of(&f.status, &json!("deprecated")),
        0,
        "{:?}",
        f.status
    );
    assert_eq!(count_of(&f.status, &Value::Null), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: APP-025, CORE-152
async fn cursor_without_new_keys_matches_the_old_hash() {
    // The hashes a plan-2b core gave these queries (the spec fixture's old cursors).
    let mut q = query();
    assert_eq!(query_hash(&q), "c78b31294f700b74");
    q.status = Some(Choice::One("candidate".into()));
    assert_eq!(query_hash(&q), "4509fce6140511b0");
    // A list, or a new key that is present, is another query.
    let mut list = q.clone();
    list.status = Some(Choice::AnyOf(vec!["candidate".into()]));
    assert_ne!(query_hash(&list), "4509fce6140511b0");
    let mut shown = q.clone();
    shown.deprecated = Some(DeprecatedFilter::Show);
    assert_ne!(query_hash(&shown), "4509fce6140511b0");
    // `facets` and `limit` aren't part of it.
    let mut faceted = q.clone();
    faceted.facets = true;
    faceted.limit = 7;
    assert_eq!(query_hash(&faceted), "4509fce6140511b0");

    // A literal cursor in plan 2b's form (`{v, q, k}` as lowercase hex) pages on.
    let old = r#"{"v":1,"q":"4509fce6140511b0","k":{"s":"crane","p":"alpha","a":"crane"}}"#;
    let cursor: String = old.bytes().map(|b| format!("{b:02x}")).collect();
    let env = TestEnv::new();
    let ws = small_workspace(
        &env,
        &[
            ("alpha", "crane", Some("candidate"), Some("image"), ""),
            ("alpha", "lamp", Some("candidate"), Some("image"), ""),
            ("alpha", "wall", Some("approved"), Some("image"), ""),
        ],
    );
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    let c = ctx(&open, &hub);
    let next = call_ok(
        &c,
        "assets.query",
        json!({"status": "candidate", "limit": 1, "cursor": cursor}),
    )
    .await;
    assert_eq!(ids(&next), ["alpha/lamp"], "{next}");
    let refused = call(
        &c,
        "assets.query",
        json!({"status": ["candidate"], "limit": 1, "cursor": cursor}),
    )
    .await
    .unwrap_err();
    assert_eq!(refused.code, "params.invalid");
    drop(open);
    hub.close_all().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-152, APP-025
async fn status_and_type_take_lists() {
    let env = TestEnv::new();
    let ws = small_workspace(
        &env,
        &[
            ("alpha", "crane", Some("candidate"), Some("image"), ""),
            ("alpha", "lamp", Some("approved"), Some("prop_2d"), ""),
            ("beta", "knight", Some("in_review"), Some("image"), ""),
            ("beta", "wall", None, None, ""),
        ],
    );
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    let c = ctx(&open, &hub);
    let q = |args: Value| {
        let c = c.clone();
        async move { ids(&call_ok(&c, "assets.query", args).await) }
    };
    assert_eq!(
        q(json!({"status": ["candidate", "in_review"]})).await,
        ["alpha/crane", "beta/knight"]
    );
    assert_eq!(q(json!({"status": "candidate"})).await, ["alpha/crane"]);
    assert_eq!(
        q(json!({"type": ["prop_2d", "image"], "status": ["approved", "in_review"]})).await,
        ["beta/knight", "alpha/lamp"]
    );
    assert_eq!(q(json!({"type": "prop_2d"})).await, ["alpha/lamp"]);
    assert_eq!(
        q(json!({"status": []})).await.len(),
        4,
        "an empty list is no filter"
    );
    // A list query pages with its own cursor.
    let first = call_ok(
        &c,
        "assets.query",
        json!({"status": ["candidate", "in_review"], "limit": 1}),
    )
    .await;
    assert_eq!(ids(&first), ["alpha/crane"]);
    let next = call_ok(
        &c,
        "assets.query",
        json!({"status": ["candidate", "in_review"], "limit": 1,
               "cursor": first["next_cursor"]}),
    )
    .await;
    assert_eq!(ids(&next), ["beta/knight"]);
    // The facets of a list query; `tags_more` sits beside `facets`, not in it.
    let faceted = call_ok(
        &c,
        "assets.query",
        json!({"status": ["candidate"], "facets": true}),
    )
    .await;
    assert_eq!(faceted["tags_more"], false, "{faceted}");
    assert!(faceted["facets"].get("tags_more").is_none(), "{faceted}");
    assert_eq!(
        faceted["facets"]["status"].as_array().unwrap().len(),
        4,
        "the status facet leaves out the status filter: {faceted}"
    );
    for name in ["type", "tags", "rating", "label", "flag"] {
        assert!(faceted["facets"][name].is_array(), "{name}: {faceted}");
    }
    let plain = call_ok(&c, "assets.query", json!({})).await;
    assert!(
        plain.get("facets").is_none() && plain.get("tags_more").is_none(),
        "{plain}"
    );
    for bad in [
        json!({"status": 3}),
        json!({"status": [1]}),
        json!({"rating_min": 6}),
        json!({"label": ["pink"]}),
        json!({"flag": ["keep"]}),
        json!({"deprecated": "maybe"}),
    ] {
        let refused = call(&c, "assets.query", bad.clone()).await.unwrap_err();
        assert_eq!(refused.code, "params.invalid", "{bad}: {refused:?}");
    }
    // Each list argument takes at most 256 values.
    let many = |v: Value| vec![v; 257];
    for (name, values) in [
        ("status", many(json!("candidate"))),
        ("type", many(json!("image"))),
        ("tags", many(json!("tree"))),
        ("label", many(json!("red"))),
        ("flag", many(json!("pick"))),
    ] {
        let mut ok = json!({});
        ok[name] = json!(values[..256]);
        call_ok(&c, "assets.query", ok).await;
        let mut bad = json!({});
        bad[name] = json!(values);
        let refused = call(&c, "assets.query", bad.clone()).await.unwrap_err();
        assert_eq!(refused.code, "params.invalid", "{name}: {refused:?}");
    }
    // The published input schema says `rating_min` is at most 5.
    let mut reg = Registry::new();
    register_asset_read_tools(&mut reg);
    let tool = reg.get("assets.query").unwrap();
    let schema = &tool.descriptor().input_schema;
    assert_eq!(
        schema["properties"]["rating_min"]["maximum"], 5,
        "{}",
        schema["properties"]["rating_min"]
    );
    drop(open);
    hub.close_all().await;
}

// ---------------------------------------------------------------------------------------------
// Region notes in the index (CORE-180; Appendix J "Notes in results"; P4c-R6, P4c-R34): each
// asset's counted open notes and whether it has a counted note, the `notes` filter and facet,
// and `open_notes` on the summary.
// ---------------------------------------------------------------------------------------------

/// A note as a manifest holds it, yours, in `state` on `target`.
fn stored_note(n: u32, target: Value, state: &str) -> Value {
    let mut note = json!({"id": format!("n_{n:08x}"), "target": target,
                          "text": format!("note {n}"), "state": state, "by": {"kind": "owner"},
                          "utc": "2026-12-01T10:00:00Z"});
    if state == "resolved" {
        note["resolved"] = json!({"by": {"kind": "owner"}, "utc": "2026-12-02T10:00:00Z"});
    }
    note
}

/// Four assets of `p`, each with 1.0.0 sealed: `a_open` (two counted open notes and a resolved
/// one), `b_resolved` (`approved`; one counted note, resolved), `c_uncounted` (open notes on a
/// selected run's file and on a version it never sealed) and `d_none` (an older free-text
/// `notes`). The others are `candidate`. `a_open`'s `notes_seq` isn't a whole number, which
/// refuses only `note.add`: its notes are still read and counted.
fn put_note_assets(fx: &Fx) {
    let v1 = || json!({"version": "1.0.0"});
    let sealed = |extra: Value| {
        let mut m = json!({"approved_version": "1.0.0"});
        for (k, v) in extra.as_object().cloned().unwrap_or_default() {
            m[k] = v;
        }
        m
    };
    put_manifest(
        fx,
        "p",
        "a_open",
        sealed(json!({"notes": [
            stored_note(1, v1(), "open"),
            stored_note(2, json!({"version": "1.0.0", "file": "b.png"}), "open"),
            stored_note(3, v1(), "resolved"),
        ], "notes_seq": 2.5})),
    );
    put_manifest(
        fx,
        "p",
        "b_resolved",
        sealed(json!({"status": "approved", "notes": [stored_note(1, v1(), "resolved")]})),
    );
    put_manifest(
        fx,
        "p",
        "c_uncounted",
        sealed(json!({
            "candidate_runs": [run_json(
                "r_closed",
                "selected",
                &[json!({"path": "take.png", "role": "candidate"})],
                false,
            )],
            "notes": [
                stored_note(1, json!({"run_id": "r_closed", "file": "take.png"}), "open"),
                stored_note(2, json!({"version": "9.0.0"}), "open"),
            ],
        })),
    );
    put_manifest(
        fx,
        "p",
        "d_none",
        sealed(json!({"notes": "an older free-text note"})),
    );
}

fn with_notes(n: NotesFilter) -> AssetQuery {
    AssetQuery {
        notes: Some(n),
        ..query()
    }
}

/// P4c-R6: `open` is at least one counted open note, `any` at least one counted note, `none` no
/// counted note; the asset row keeps the count.
#[tokio::test] // spec: CORE-180
async fn notes_filter_open_any_none() {
    let fx = fx();
    put_note_assets(&fx);
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    assert_eq!(
        ids_of(&index, with_notes(NotesFilter::Open)).await,
        ["p/a_open"]
    );
    assert_eq!(
        ids_of(&index, with_notes(NotesFilter::Any)).await,
        ["p/a_open", "p/b_resolved"]
    );
    assert_eq!(
        ids_of(&index, with_notes(NotesFilter::None)).await,
        ["p/c_uncounted", "p/d_none"]
    );
    let none = index.assets(with_notes(NotesFilter::None)).await.unwrap();
    assert_eq!(none.total, 2);
    for (asset, open, any) in [
        ("a_open", 2, true),
        ("b_resolved", 0, true),
        ("c_uncounted", 0, false),
        ("d_none", 0, false),
    ] {
        let row = index.asset("p", asset).await.unwrap().unwrap();
        assert_eq!((row.open_notes, row.notes_any), (open, any), "{asset}");
    }
}

/// P4c-R6: `facets.notes` is `[{value: "open", count}]` over every filter but `notes`, and lists
/// no zero count; the `notes` filter narrows the other facets.
#[tokio::test] // spec: CORE-180, CORE-152
async fn notes_facet_counts_over_the_other_filters() {
    let fx = fx();
    put_note_assets(&fx);
    // `e_open`: approved, a counted open note on an open run's file.
    put_manifest(
        &fx,
        "p",
        "e_open",
        json!({
            "status": "approved",
            "candidate_runs": [run_json(
                "r_open",
                "open",
                &[json!({"path": "take.png", "role": "candidate"})],
                false,
            )],
            "notes": [stored_note(1, json!({"run_id": "r_open", "file": "take.png"}), "open")],
        }),
    );
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    let page = |q: AssetQuery| {
        let index = index.clone();
        async move {
            index
                .assets(AssetQuery { facets: true, ..q })
                .await
                .unwrap()
        }
    };
    let open = |n: u64| {
        vec![FacetCount {
            value: json!("open"),
            count: n,
        }]
    };
    let status = |s: &str| Some(Choice::One(s.into()));

    let all = page(query()).await;
    assert_eq!(all.facets.unwrap().notes, open(2));
    let candidate = page(AssetQuery {
        status: status("candidate"),
        ..query()
    })
    .await;
    assert_eq!(
        candidate.facets.unwrap().notes,
        open(1),
        "the status filter counts"
    );
    for (notes, ids) in [
        (NotesFilter::None, vec!["p/c_uncounted", "p/d_none"]),
        (NotesFilter::Open, vec!["p/a_open"]),
        (NotesFilter::Any, vec!["p/a_open"]),
    ] {
        let filtered = page(AssetQuery {
            status: status("candidate"),
            notes: Some(notes),
            ..query()
        })
        .await;
        assert_eq!(page_ids(&filtered), ids, "{notes:?}");
        assert_eq!(
            filtered.facets.unwrap().notes,
            open(1),
            "{notes:?}: the notes facet leaves its own filter out"
        );
    }
    // The other facets count with `notes`.
    let with_open = page(with_notes(NotesFilter::Open)).await;
    let facets = with_open.facets.unwrap();
    assert_eq!(count_of(&facets.status, &json!("candidate")), 1);
    assert_eq!(count_of(&facets.status, &json!("approved")), 1);
    assert_eq!(facets.status.len(), 2, "{:?}", facets.status);
    // No zero count is listed.
    let in_review = page(AssetQuery {
        status: status("in_review"),
        ..query()
    })
    .await;
    assert_eq!(in_review.facets.unwrap().notes, []);
}

/// CORE-023: `runs_waiting` filters on the derived count of open runs not trashed (`true`: at
/// least one, `false`: none), by AND with the other filters, and is in the cursor's query hash
/// only when given; `facets.runs_waiting` is `[{value: true, count}]` over every filter but its
/// own, with no zero count listed.
#[tokio::test] // spec: CORE-023, CORE-152
async fn runs_waiting_filters_and_counts_as_a_facet() {
    let fx = fx();
    let run = |id: &str, status: &str, trashed: bool| {
        run_json(
            id,
            status,
            &[json!({"path": "a.png", "role": "candidate"})],
            trashed,
        )
    };
    // Approved with a repair run waiting: still approved (CORE-023), and waiting.
    put_manifest(
        &fx,
        "p",
        "a_repair",
        json!({"status": "approved", "approved_version": "1.0.0",
               "candidate_runs": [run("r1", "selected", false), run("r2", "open", false)]}),
    );
    put_manifest(
        &fx,
        "p",
        "b_candidate",
        json!({"status": "candidate", "candidate_runs": [run("r1", "open", false)]}),
    );
    put_manifest(
        &fx,
        "p",
        "c_trashed_run",
        json!({"status": "approved", "approved_version": "1.0.0",
               "candidate_runs": [run("r1", "open", true)]}),
    );
    put_manifest(&fx, "p", "d_plain", json!({"status": "approved"}));
    let index = fx.open(Arc::new(SystemProbe));
    index.rebuild().await.unwrap();
    let with = |runs_waiting: Option<bool>| AssetQuery {
        runs_waiting,
        ..query()
    };
    assert_eq!(
        ids_of(&index, with(Some(true))).await,
        ["p/a_repair", "p/b_candidate"]
    );
    assert_eq!(
        ids_of(&index, with(Some(false))).await,
        ["p/c_trashed_run", "p/d_plain"]
    );
    assert_eq!(ids_of(&index, with(None)).await.len(), 4);
    let approved_waiting = AssetQuery {
        status: Some(Choice::One("approved".into())),
        ..with(Some(true))
    };
    assert_eq!(ids_of(&index, approved_waiting).await, ["p/a_repair"]);

    let facets = |q: AssetQuery| {
        let index = index.clone();
        async move {
            index
                .assets(AssetQuery { facets: true, ..q })
                .await
                .unwrap()
                .facets
                .unwrap()
        }
    };
    let waiting = |n: u64| {
        vec![FacetCount {
            value: json!(true),
            count: n,
        }]
    };
    assert_eq!(facets(query()).await.runs_waiting, waiting(2));
    assert_eq!(
        facets(with(Some(false))).await.runs_waiting,
        waiting(2),
        "the facet leaves its own filter out"
    );
    let approved = facets(AssetQuery {
        status: Some(Choice::One("approved".into())),
        ..query()
    })
    .await;
    assert_eq!(approved.runs_waiting, waiting(1), "the other filters count");
    let none = facets(AssetQuery {
        status: Some(Choice::One("planned".into())),
        ..query()
    })
    .await;
    assert_eq!(none.runs_waiting, [], "no zero count");
    // The other facets count with `runs_waiting`.
    let narrowed = facets(with(Some(true))).await;
    assert_eq!(count_of(&narrowed.status, &json!("approved")), 1);
    assert_eq!(count_of(&narrowed.status, &json!("candidate")), 1);

    let plain = query_hash(&with(None));
    assert_ne!(query_hash(&with(Some(true))), plain);
    assert_ne!(
        query_hash(&with(Some(true))),
        query_hash(&with(Some(false)))
    );
    assert_eq!(plain, query_hash(&query()), "absent, the hash is as before");
}

/// P4c-R34: an index.db of schema 3 or 4 is rebuilt, not migrated, and then answers `notes`:
/// by its version alone, since these files keep both note columns; and a schema-5 file without
/// the two columns is rebuilt too.
#[tokio::test] // spec: ARCH-089, CORE-180
async fn schema_3_and_4_indexes_are_rebuilt() {
    for (old, version, drop_columns) in [
        ("schema 3", 3, false),
        ("schema 4", 4, false),
        ("schema 5 without the columns", 5, true),
    ] {
        let fx = fx();
        put_note_assets(&fx);
        let index = fx.open(Arc::new(SystemProbe));
        index.rebuild().await.unwrap();
        drop(index);
        {
            let db = Connection::open(&fx.db).unwrap();
            if drop_columns {
                db.execute_batch(
                    "ALTER TABLE assets DROP COLUMN open_notes;
                     ALTER TABLE assets DROP COLUMN notes_any;",
                )
                .unwrap();
            }
            db.pragma_update(None, "user_version", version).unwrap();
        }
        let index = fx.open(Arc::new(SystemProbe));
        assert!(index.needs_rebuild(), "{old}: rebuilt");
        assert_eq!(
            index.asset("p", "a_open").await.unwrap(),
            None,
            "{old}: afresh"
        );
        index.rebuild().await.unwrap();
        assert_eq!(
            ids_of(&index, with_notes(NotesFilter::Open)).await,
            ["p/a_open"],
            "{old}"
        );
        drop(index);
        let found: i64 = Connection::open(&fx.db)
            .unwrap()
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .unwrap();
        assert_eq!(found, 6, "{old}");
    }
}

/// Three assets of `sketchbook` with 1.0.0 sealed, two of them with a counted open note, and a
/// saved search whose rule is `{notes: open}` ([`NOTES_SEARCH`]).
fn notes_workspace(env: &TestEnv) -> WorkspaceRef {
    let ws = env.make_workspace("notes");
    for (asset, notes) in [
        (
            "a_crane",
            json!([stored_note(1, json!({"version": "1.0.0"}), "open")]),
        ),
        ("b_kite", json!([])),
        (
            "c_moth",
            json!([stored_note(1, json!({"version": "1.0.0"}), "open")]),
        ),
    ] {
        write_file(
            &native(
                &ws,
                &format!("projects/sketchbook/assets/{asset}/{asset}.manifest.json"),
            ),
            &manifest_json(
                "sketchbook",
                asset,
                json!({"approved_version": "1.0.0", "notes": notes}),
            ),
        );
    }
    write_file(
        &native(&ws, "registry/collections.yaml"),
        format!("collections:\n  - id: {NOTES_SEARCH}\n    name: Open notes\n    rule: {{notes: open}}\n")
            .as_bytes(),
    );
    workspace_ref(&ws)
}

const NOTES_SEARCH: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";

/// Appendix J: `notes` joins the cursor's query hash, so a cursor from another `notes` value (or
/// from none) is `params.invalid`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-180, APP-025
async fn a_cursor_from_another_notes_value_is_refused() {
    let env = TestEnv::new();
    let ws = notes_workspace(&env);
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    let c = ctx(&open, &hub);
    let first = call_ok(&c, "assets.query", json!({"notes": "open", "limit": 1})).await;
    assert_eq!(ids(&first), ["sketchbook/a_crane"]);
    let cursor = first["next_cursor"].as_str().expect("a cursor").to_string();
    let next = call_ok(
        &c,
        "assets.query",
        json!({"notes": "open", "limit": 1, "cursor": cursor}),
    )
    .await;
    assert_eq!(ids(&next), ["sketchbook/c_moth"]);
    let plain = call_ok(&c, "assets.query", json!({"limit": 1})).await;
    let plain_cursor = plain["next_cursor"].as_str().expect("a cursor").to_string();
    for args in [
        json!({"notes": "any", "limit": 1, "cursor": cursor}),
        json!({"notes": "none", "limit": 1, "cursor": cursor}),
        json!({"limit": 1, "cursor": cursor}),
        json!({"notes": "open", "limit": 1, "cursor": plain_cursor}),
    ] {
        let refused = call(&c, "assets.query", args.clone()).await.unwrap_err();
        assert_eq!(refused.code, "params.invalid", "{args}: {refused:?}");
        assert_eq!(
            refused.category,
            lil_protocol::ErrorCategory::UserFixable,
            "{args}"
        );
    }
    let mut q = query();
    q.notes = Some(NotesFilter::Open);
    assert!(decode_cursor(&q, &cursor).is_ok());
    q.notes = Some(NotesFilter::Any);
    assert!(decode_cursor(&q, &cursor).is_err());
    drop(open);
    hub.close_all().await;
}

/// P4c-R6: a saved search's `rule` takes `notes`, and lists what `assets.query {notes}` lists.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-180, CORE-155
async fn a_saved_search_with_notes_open_lists_the_same_assets() {
    let env = TestEnv::new();
    let ws = notes_workspace(&env);
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    let c = ctx(&open, &hub);
    let by_filter = call_ok(&c, "assets.query", json!({"notes": "open"})).await;
    let by_search = call_ok(&c, "assets.query", json!({"collection": NOTES_SEARCH})).await;
    assert_eq!(ids(&by_filter), ["sketchbook/a_crane", "sketchbook/c_moth"]);
    assert_eq!(ids(&by_search), ids(&by_filter), "{by_search}");
    drop(open);
    hub.close_all().await;
}

/// An in-process core's dispatcher over a copy of the spec fixture workspace (the default), for
/// the note tools, the sign-off and the read tools as a caller makes them.
struct Core {
    dispatcher: Dispatcher,
    hub: Arc<WorkspaceHub>,
    ws_ref: WorkspaceRef,
    ws: PathBuf,
    states: Arc<StateRegistry>,
    /// Last: the folder cannot go while the dispatcher holds state.db open.
    env: TestEnv,
}

const SKETCHBOOK: &str = "sketchbook";
const CRANE: &str = "chr_paper_crane";
/// The crane's open run: `crane_c.png` and its derived `crane_c_cutout.png`.
const CRANE_OPEN: &str = "r_20261003_1400";

impl Core {
    /// The fixture workspace after `setup` wrote into it.
    fn new(setup: impl FnOnce(&Path)) -> Core {
        let env = TestEnv::new();
        let ws = env.copy_fixture_workspace("notes");
        setup(&ws);
        env.register_workspace(&ws, true);
        let probe: Arc<dyn Probe> = Arc::new(SystemProbe);
        let states =
            Arc::new(StateRegistry::open(&env.env, no_fatal()).expect("the suite state.db"));
        let clock: Arc<dyn Clock> = FakeClock::new();
        let events = Arc::new(EventBus::new(clock.clone()));
        let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new());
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
        let reg = core_registry(
            true,
            &Arc::new(TestGates::new()),
            &states,
            &hub,
            &env.env,
            &probe,
            Arc::default(),
            &AssetServices::unwired(),
        );
        let lifecycle =
            lil_core::Lifecycle::new(clock.clone(), lil_core::lifecycle::IDLE_EXIT_AFTER);
        let dispatcher = Dispatcher::new(
            reg,
            PipelineHooks::plan2(),
            states.clone(),
            events,
            hub.clone(),
            ids,
            clock,
            lifecycle,
        );
        Core {
            dispatcher,
            hub,
            ws_ref: workspace_ref(&ws),
            ws,
            states,
            env,
        }
    }

    async fn shutdown(self) {
        let Core {
            dispatcher,
            hub,
            states,
            env,
            ..
        } = self;
        hub.close_all().await;
        states.close();
        drop((dispatcher, hub, states));
        if let Err(left) = env.close() {
            panic!("the test's folder was left behind: {left:?}");
        }
    }

    /// `name` called by `caller`, with an idempotency key for a tool that isn't a read.
    async fn ok(&self, caller: CallerKind, name: &str, args: Value) -> Value {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let write = !matches!(
            self.dispatcher
                .registry()
                .get(name)
                .map(|t| t.descriptor().effect),
            Some(EffectClass::Read)
        );
        let Value::Object(arguments) = args.clone() else {
            panic!("arguments must be an object");
        };
        let session = Arc::new(Session {
            id: "s_index_notes".into(),
            caller,
            non_interactive: false,
            workspace: Some(self.ws_ref.clone()),
            capabilities: lil_protocol::CAPABILITIES
                .iter()
                .map(|c| (*c).to_string())
                .collect(),
            client_pid: 1,
            profile_id: None,
        });
        let params = ToolCallParams {
            name: name.into(),
            arguments,
            idempotency_key: write
                .then(|| format!("index-notes-{}", NEXT.fetch_add(1, Ordering::Relaxed))),
            trace_id: None,
        };
        match self.dispatcher.call(session, params).await {
            Outcome::Ok(out) => out.structured,
            other => panic!("{name} {args}: {other:?}"),
        }
    }

    /// A note tool's call by you on the crane: its answer.
    async fn note(&self, tool: &str, extra: Value) -> Value {
        let mut args = json!({"project": SKETCHBOOK, "asset_id": CRANE});
        for (k, v) in extra.as_object().into_iter().flatten() {
            args[k] = v.clone();
        }
        self.ok(CallerKind::Ui("test".into()), tool, args).await
    }

    /// `note.add` of a whole-file note by you on the crane: its id and `open_notes`.
    async fn add(&self, target: Value) -> (String, Value) {
        let r = self
            .note("note.add", json!({"target": target, "text": "A note"}))
            .await;
        (
            r["id"].as_str().expect("an id").to_string(),
            r["open_notes"].clone(),
        )
    }

    /// The crane's `AssetSummary` from `assets.query`, with no reconcile or rebuild between.
    async fn crane(&self) -> Value {
        let page = self
            .ok(
                CallerKind::Cli,
                "assets.query",
                json!({"project": SKETCHBOOK}),
            )
            .await;
        page["assets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["asset_id"] == CRANE)
            .cloned()
            .unwrap_or_else(|| panic!("no crane: {page}"))
    }

    /// The asset ids `assets.query {notes}` lists.
    async fn listed(&self, notes: &str) -> Vec<Value> {
        let page = self
            .ok(
                CallerKind::Cli,
                "assets.query",
                json!({"project": SKETCHBOOK, "notes": notes}),
            )
            .await;
        page["assets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["asset_id"].clone())
            .collect()
    }

    fn manifest(&self) -> Value {
        let path = native(
            &self.ws,
            &format!("projects/{SKETCHBOOK}/assets/{CRANE}/{CRANE}.manifest.json"),
        );
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }
}

/// `open_notes` on the summary follows every note change as it is written, with no rebuild:
/// `note.add`, `note.update {state}`, `note.remove`, a sign-off (which moves the notes of the
/// files it seals, a derived file's included, and leaves a rejected run's uncounted) and the
/// purge of the rejected run. Each tool's `open_notes` is the summary's.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-180, CORE-031, CORE-032
async fn open_notes_follows_the_note_tools_and_signoff() {
    let core = Core::new(|_| {});
    assert_eq!(core.crane().await["open_notes"], 0);
    assert_eq!(
        core.listed("none").await,
        [json!(CRANE), json!("prop_signal_lamp")]
    );

    let (first, n) = core.add(json!({"version": "1.0.0"})).await;
    assert_eq!(n, 1);
    assert_eq!(core.crane().await["open_notes"], n);
    let (_, n) = core
        .add(json!({"run_id": CRANE_OPEN, "file": "crane_c.png"}))
        .await;
    assert_eq!(n, 2);
    assert_eq!(core.crane().await["open_notes"], n);
    let (cutout, n) = core
        .add(json!({"run_id": CRANE_OPEN, "file": "crane_c_cutout.png"}))
        .await;
    assert_eq!(n, 3);
    assert_eq!(core.crane().await["open_notes"], n);

    let resolved = core
        .note("note.update", json!({"id": first, "state": "resolved"}))
        .await;
    assert_eq!(resolved["open_notes"], 2);
    assert_eq!(core.crane().await["open_notes"], 2);
    assert_eq!(core.listed("open").await, [json!(CRANE)]);

    let (gone, n) = core.add(json!({"version": "1.0.0"})).await;
    assert_eq!(n, 3);
    let removed = core.note("note.remove", json!({"id": gone})).await;
    assert_eq!(removed["open_notes"], 2);
    assert_eq!(core.crane().await["open_notes"], 2);

    // A second open run with a note: the sign-off rejects it.
    let src = core.env.root().join("import-src").join("crane_d.png");
    write_file(&src, b"crane d");
    let imported = core
        .ok(
            CallerKind::Cli,
            "asset.import",
            json!({"project": SKETCHBOOK, "asset_id": CRANE, "type": "image",
                   "files": [src.to_string_lossy()], "mode": "copy"}),
        )
        .await;
    let second = imported["run_id"].as_str().expect("a run id").to_string();
    let (_, n) = core
        .add(json!({"run_id": second, "file": "crane_d.png"}))
        .await;
    assert_eq!(n, 3);
    assert_eq!(core.crane().await["open_notes"], 3);

    let signed = core
        .ok(
            CallerKind::Cli,
            "asset.signoff",
            json!({"project": SKETCHBOOK, "asset_id": CRANE, "run_id": CRANE_OPEN,
                   "files": ["crane_c.png"]}),
        )
        .await;
    let version = signed["version"].as_str().expect("a version").to_string();
    // The chosen file's note and its cutout's are on the version now; the rejected run's isn't
    // counted.
    let cutout_note = core.manifest()["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["id"] == cutout.as_str())
        .cloned()
        .unwrap();
    assert_eq!(
        cutout_note["target"],
        json!({"version": version, "file": "crane_c_cutout.png"}),
        "{cutout_note}"
    );
    assert_eq!(core.crane().await["open_notes"], 2);
    assert_eq!(core.listed("open").await, [json!(CRANE)]);

    // The purge of the rejected run drops its note; the count, already without it, stays.
    let store = core.hub.open(&core.ws_ref).await.unwrap().store.clone();
    let start = FakeClock::new()
        .utc_now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let due = i64::try_from(start).unwrap() + (lil_core::store::REJECTED_KEEP_DAYS + 1) * 86_400;
    let report = store.maintenance(due).await.unwrap();
    assert_eq!(report.runs_trashed.len(), 1, "{report:?}");
    assert_eq!(core.manifest()["notes"].as_array().unwrap().len(), 3);
    assert_eq!(core.crane().await["open_notes"], 2);
    assert_eq!(core.listed("any").await, [json!(CRANE)]);

    // A restore of 1.0.0 seals a new version from a fresh run, with no notes of its own, and
    // leaves the other open runs open (CORE-177): the note on the third run still counts, and
    // so do the two on 1.1.0, which stays sealed.
    let src = core.env.root().join("import-src").join("crane_e.png");
    write_file(&src, b"crane e");
    let imported = core
        .ok(
            CallerKind::Cli,
            "asset.import",
            json!({"project": SKETCHBOOK, "asset_id": CRANE, "type": "image",
                   "files": [src.to_string_lossy()], "mode": "copy"}),
        )
        .await;
    let third = imported["run_id"].as_str().expect("a run id").to_string();
    let (_, n) = core
        .add(json!({"run_id": third, "file": "crane_e.png"}))
        .await;
    assert_eq!(n, 3);
    let restored = core
        .ok(
            CallerKind::Cli,
            "asset.restore_version",
            json!({"project": SKETCHBOOK, "asset_id": CRANE, "version": "1.0.0"}),
        )
        .await;
    let crane = core.crane().await;
    assert_eq!(
        crane["approved_version"], restored["version"],
        "the index took the restore's manifest edit: {crane}"
    );
    assert_eq!(crane["open_notes"], 3, "{crane}");
    assert_eq!(core.listed("open").await, [json!(CRANE)]);
    core.shutdown().await;
}

/// Decision: the index counts with the notes module's reading of "open", where a run with no
/// `status` is open, so a note on its file counts, as `note.add` answered.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-180
async fn open_notes_counts_a_note_on_a_run_with_no_status() {
    let core = Core::new(|ws| {
        let path = native(
            ws,
            &format!("projects/{SKETCHBOOK}/assets/{CRANE}/{CRANE}.manifest.json"),
        );
        let mut m: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let run = m["candidate_runs"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|r| r["run_id"] == CRANE_OPEN)
            .unwrap();
        run.as_object_mut().unwrap().shift_remove("status");
        write_file(&path, serde_json::to_string_pretty(&m).unwrap().as_bytes());
    });
    let (_, n) = core
        .add(json!({"run_id": CRANE_OPEN, "file": "crane_c.png"}))
        .await;
    assert_eq!(n, 1);
    assert_eq!(core.crane().await["open_notes"], n);
    assert_eq!(core.listed("open").await, [json!(CRANE)]);
    core.shutdown().await;
}

/// `open_notes` after a reopen and after a text-only update; and an asset whose only counted
/// note is resolved, so `notes: "any"` and `notes: "open"` list different assets.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-180
async fn open_notes_follows_a_reopen_and_a_text_update() {
    let core = Core::new(|_| {});
    let (id, n) = core.add(json!({"version": "1.0.0"})).await;
    assert_eq!(n, 1);
    let resolved = core
        .note("note.update", json!({"id": id, "state": "resolved"}))
        .await;
    assert_eq!(resolved["open_notes"], 0);
    assert_eq!(core.crane().await["open_notes"], 0);
    assert_eq!(core.listed("any").await, [json!(CRANE)]);
    assert!(core.listed("open").await.is_empty());
    assert_eq!(core.listed("none").await, [json!("prop_signal_lamp")]);

    let reopened = core
        .note("note.update", json!({"id": id, "state": "open"}))
        .await;
    assert_eq!(reopened["open_notes"], 1);
    assert_eq!(core.crane().await["open_notes"], 1);
    assert_eq!(core.listed("open").await, [json!(CRANE)]);

    let edited = core
        .note("note.update", json!({"id": id, "text": "Another text"}))
        .await;
    assert_eq!(edited["open_notes"], 1);
    assert_eq!(core.crane().await["open_notes"], 1);
    assert_eq!(core.listed("open").await, [json!(CRANE)]);
    core.shutdown().await;
}

/// A trashed open run's notes stop counting in the index, and count again when the run is
/// untrashed (OD-20), each through a reconcile of the edited manifest.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-180
async fn a_trashed_runs_notes_stop_counting_in_the_index_until_it_is_untrashed() {
    let core = Core::new(|_| {});
    let (_, n) = core
        .add(json!({"run_id": CRANE_OPEN, "file": "crane_c.png"}))
        .await;
    assert_eq!(n, 1);
    let open = core.hub.open(&core.ws_ref).await.unwrap();
    let path = native(
        &core.ws,
        &format!("projects/{SKETCHBOOK}/assets/{CRANE}/{CRANE}.manifest.json"),
    );
    let set_trashed = |trashed: bool| {
        let mut m = core.manifest();
        let run = m["candidate_runs"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|r| r["run_id"] == CRANE_OPEN)
            .unwrap()
            .as_object_mut()
            .unwrap();
        if trashed {
            run.insert("trashed_utc".into(), json!("2026-12-01T00:00:00Z"));
        } else {
            run.shift_remove("trashed_utc");
        }
        write_file(&path, serde_json::to_string_pretty(&m).unwrap().as_bytes());
    };

    set_trashed(true);
    open.index.reconcile(Scope::All).await.unwrap();
    assert_eq!(core.crane().await["open_notes"], 0);
    assert!(core.listed("any").await.is_empty());
    set_trashed(false);
    open.index.reconcile(Scope::All).await.unwrap();
    assert_eq!(core.crane().await["open_notes"], 1);
    assert_eq!(core.listed("open").await, [json!(CRANE)]);
    drop(open);
    core.shutdown().await;
}

/// `assets.query`'s `notes` takes only `"open"`, `"any"` and `"none"`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-180
async fn a_bad_notes_value_is_params_invalid() {
    let env = TestEnv::new();
    let ws = notes_workspace(&env);
    let hub = hub(&env, Arc::new(SystemProbe));
    let open = hub.open(&ws).await.unwrap();
    let c = ctx(&open, &hub);
    for bad in [json!("OPEN"), json!(""), json!(5), json!(["open"])] {
        let refused = call(&c, "assets.query", json!({"notes": bad}))
            .await
            .unwrap_err();
        assert_eq!(refused.code, "params.invalid", "{bad}: {refused:?}");
    }
    drop(open);
    hub.close_all().await;
}

// ---------------------------------------------------------------------------------------------
// `orphans_of` and `missing` against the disk (CORE-038), over random sequences of changes.
// ---------------------------------------------------------------------------------------------

/// The runs whose `c.png` each asset of [`orphans_follow_the_disk`] can hold:
/// `r_2027010<run>_0800`, `run` in `1..=RUNS`.
const RUNS: usize = 3;

/// One step of [`orphans_follow_the_disk`]. `asset` picks `a` or `b`; every step tells the
/// index of its change the way the suite would: a reconcile (whole, or scoped to what changed)
/// for an outside change, the store's `Removed` event for the store's own move.
#[derive(Debug, Clone)]
enum OrphanOp {
    /// A conflict copy appears, in the asset's `work/` or at the project's root.
    Conflict {
        asset: usize,
        name: usize,
        root: bool,
    },
    /// A conflict copy is removed (if it is there).
    RemoveConflict {
        asset: usize,
        name: usize,
        root: bool,
    },
    /// `candidates/r_2027010<run>_0800/c.png` is written.
    RunFile { asset: usize, run: usize },
    /// `v<ver>.0.0/manifest.snapshot.json`.
    Snapshot { asset: usize, ver: usize },
    /// The manifest is rewritten: open runs from the `runs` bit mask (each one records its
    /// `c.png`), versions from the `versions` one (the first approved, the others signed off), or
    /// text that doesn't parse.
    Manifest {
        asset: usize,
        runs: u8,
        versions: u8,
        parses: bool,
        whole: bool,
    },
    /// The project folder is renamed in case only (`p` ↔ `P`).
    RenameProject { whole: bool },
    /// The asset folder is renamed in case only (`a` ↔ `A`).
    RenameAsset { asset: usize, whole: bool },
    /// The store moves the asset folder (or one of its run folders) away and says so.
    StoreRemove { asset: usize, run: Option<usize> },
    /// A run's `c.png` is deleted outside the suite (if it is there), then a whole reconcile.
    DeleteFile { asset: usize, run: usize },
    /// A whole reconcile.
    Reconcile,
}

fn orphan_op() -> impl proptest::strategy::Strategy<Value = OrphanOp> {
    use proptest::prelude::*;
    let asset = || 0..2usize;
    let run = || 1..=RUNS;
    prop_oneof![
        1 => (asset(), 0..2usize, any::<bool>())
            .prop_map(|(asset, name, root)| OrphanOp::Conflict { asset, name, root }),
        1 => (asset(), 0..2usize, any::<bool>())
            .prop_map(|(asset, name, root)| OrphanOp::RemoveConflict { asset, name, root }),
        2 => (asset(), run()).prop_map(|(asset, run)| OrphanOp::RunFile { asset, run }),
        1 => (asset(), 1..4usize).prop_map(|(asset, ver)| OrphanOp::Snapshot { asset, ver }),
        3 => (asset(), 0..8u8, 0..8u8, prop::bool::weighted(0.5), any::<bool>()).prop_map(
            |(asset, runs, versions, parses, whole)| OrphanOp::Manifest {
                asset,
                runs,
                versions,
                parses,
                whole
            }
        ),
        2 => any::<bool>().prop_map(|whole| OrphanOp::RenameProject { whole }),
        2 => (asset(), any::<bool>())
            .prop_map(|(asset, whole)| OrphanOp::RenameAsset { asset, whole }),
        1 => (asset(), proptest::option::of(run()))
            .prop_map(|(asset, run)| OrphanOp::StoreRemove { asset, run }),
        3 => (asset(), run()).prop_map(|(asset, run)| OrphanOp::DeleteFile { asset, run }),
        1 => Just(OrphanOp::Reconcile),
    ]
}

/// The model of [`orphans_follow_the_disk`]: the spellings of the project and asset folders as
/// they are now, and, for the `missing` oracle, what the index was last told each manifest
/// records and which run files it has a row for.
struct OrphanDisk {
    project: &'static str,
    assets: [&'static str; 2],
    trashed: usize,
    /// The open runs (bit `run - 1`) of each asset's last manifest that parsed; `None` while the
    /// asset has no row (the store removed it) or only a row that never parsed.
    recorded: [Option<u8>; 2],
    /// Whether the index has a row for each asset's run file (`[asset][run - 1]`).
    rows: [[bool; RUNS]; 2],
}

impl OrphanDisk {
    fn asset(&self, asset: usize) -> String {
        format!("projects/{}/assets/{}", self.project, self.assets[asset])
    }

    fn run_file(&self, asset: usize, run: usize) -> String {
        format!("{}/candidates/r_2027010{run}_0800/c.png", self.asset(asset))
    }

    fn conflict(&self, asset: usize, name: usize, root: bool) -> String {
        let file = format!("n{name}.txt.lil-conflict-20270101T080000Z");
        if root {
            format!("projects/{}/{file}", self.project)
        } else {
            format!("{}/work/{file}", self.asset(asset))
        }
    }

    fn expects(&self, asset: usize, run: usize) -> bool {
        self.recorded[asset].is_some_and(|runs| runs & (1 << (run - 1)) != 0)
    }

    /// A reconcile that covered `asset`'s run files: the row of a file that is gone and no
    /// longer expected is dropped (one still expected stays, as `missing`).
    fn settle(&mut self, fx: &Fx, asset: usize) {
        for run in 1..=RUNS {
            if !fx.file(&self.run_file(asset, run)).is_file() && !self.expects(asset, run) {
                self.rows[asset][run - 1] = false;
            }
        }
    }

    fn settle_all(&mut self, fx: &Fx) {
        self.settle(fx, 0);
        self.settle(fx, 1);
    }

    /// The `missing` files of project `p` after a whole reconcile: each run file the index has
    /// a row for, the last manifest that parsed still expects, and that is gone; case-folded and
    /// sorted.
    fn missing(&self, fx: &Fx) -> Vec<String> {
        let mut out = Vec::new();
        for asset in 0..2 {
            for run in 1..=RUNS {
                let rel = self.run_file(asset, run);
                if self.rows[asset][run - 1] && self.expects(asset, run) && !fx.file(&rel).is_file()
                {
                    out.push(rel.to_lowercase());
                }
            }
        }
        out.sort();
        out
    }
}

/// `project.status`'s orphans of project `p`, from a walk of the disk (the rules of
/// `Index::orphans_of`, with the manifest read now), case-folded and sorted.
#[allow(clippy::disallowed_methods)]
fn walked_orphans(root: &Path) -> Vec<String> {
    fn entries(dir: &Path) -> Vec<(String, PathBuf, bool)> {
        std::fs::read_dir(dir)
            .map(|rd| {
                rd.map(|e| {
                    let e = e.unwrap();
                    let name = e.file_name().to_string_lossy().into_owned();
                    (name, e.path(), e.file_type().unwrap().is_dir())
                })
                .collect()
            })
            .unwrap_or_default()
    }
    fn conflicts(dir: &Path, rel: &str, out: &mut Vec<String>) {
        for (name, path, is_dir) in entries(dir) {
            let rel = format!("{rel}/{name}");
            if is_dir {
                conflicts(&path, &rel, out);
            } else if name.contains(".lil-conflict-") {
                out.push(rel);
            }
        }
    }
    let mut out = Vec::new();
    for (project, project_dir, _) in entries(&root.join("projects"))
        .into_iter()
        .filter(|(n, _, d)| *d && n.eq_ignore_ascii_case("p"))
    {
        conflicts(&project_dir, &format!("projects/{project}"), &mut out);
        for (asset, asset_dir, _) in entries(&project_dir.join("assets"))
            .into_iter()
            .filter(|e| e.2)
        {
            let base = format!("projects/{project}/assets/{asset}");
            let manifest = entries(&asset_dir)
                .into_iter()
                .find(|(n, _, d)| !d && n.eq_ignore_ascii_case(&format!("{asset}.manifest.json")));
            // `None`: the manifest doesn't parse, nothing is judged.
            let recorded: Option<(Vec<String>, Vec<String>)> = match manifest {
                None => Some((Vec::new(), Vec::new())),
                Some((_, path, _)) => {
                    serde_json::from_slice::<Value>(&std::fs::read(path).unwrap())
                        .ok()
                        .map(|m| {
                            let runs = m["candidate_runs"].as_array().cloned().unwrap_or_default();
                            let mut versions: Vec<String> = m["approved_version"]
                                .as_str()
                                .map(str::to_string)
                                .into_iter()
                                .collect();
                            versions.extend(runs.iter().filter_map(|r| {
                                r["signed_off"]["version"].as_str().map(str::to_string)
                            }));
                            let runs = runs
                                .iter()
                                .filter_map(|r| r["run_id"].as_str().map(str::to_lowercase))
                                .collect();
                            (runs, versions)
                        })
                }
            };
            let Some((runs, versions)) = recorded else {
                continue;
            };
            for (run, run_dir, is_dir) in entries(&asset_dir.join("candidates")) {
                if is_dir && !entries(&run_dir).is_empty() && !runs.contains(&run.to_lowercase()) {
                    out.push(format!("{base}/candidates/{run}"));
                }
            }
            for (folder, folder_dir, is_dir) in entries(&asset_dir) {
                let Some(version) = folder.strip_prefix(['v', 'V']) else {
                    continue;
                };
                if is_dir
                    && folder_dir.join("manifest.snapshot.json").is_file()
                    && !versions.iter().any(|v| v == version)
                {
                    out.push(format!("{base}/{folder}"));
                }
            }
        }
    }
    let mut out: Vec<String> = out.iter().map(|o| o.to_lowercase()).collect();
    out.sort();
    out
}

/// The manifest of asset `id` with the open runs of the `runs` bit mask and the versions of the
/// `versions` one (the first approved, each other one signed off from a run of its own).
fn orphan_manifest(id: &str, runs: u8, versions: u8) -> Vec<u8> {
    let chosen: Vec<String> = (1..4usize)
        .filter(|v| versions & (1 << (v - 1)) != 0)
        .map(|v| format!("{v}.0.0"))
        .collect();
    let mut list: Vec<Value> = (1..=RUNS)
        .filter(|r| runs & (1 << (r - 1)) != 0)
        .map(|r| open_run("p", id, &format!("r_2027010{r}_0800")))
        .collect();
    for (k, version) in chosen.iter().enumerate().skip(1) {
        let mut run = open_run("p", id, &format!("r_2027020{k}_0800"));
        run["status"] = json!("selected");
        run["signed_off"] = json!({"by": "user", "date": "2027-02-01", "version": version});
        list.push(run);
    }
    let mut extra = json!({"candidate_runs": list});
    if let Some(first) = chosen.first() {
        extra["approved_version"] = json!(first);
    }
    manifest_json("p", id, extra)
}

/// Applies `op` to the disk, tells the index of it, and keeps the model up to date. Returns
/// whether the step ended with a whole reconcile (then `missing` is checked too).
async fn apply_orphan_op(fx: &Fx, index: &Index, disk: &mut OrphanDisk, op: &OrphanOp) -> bool {
    let scoped = |rel: String| Scope::Paths(vec![p(&rel)]);
    match *op {
        OrphanOp::Conflict { asset, name, root } => {
            let rel = disk.conflict(asset, name, root);
            fx.write(&rel, b"an outside save");
            index.reconcile(scoped(rel)).await.unwrap();
            false
        }
        OrphanOp::RemoveConflict { asset, name, root } => {
            let rel = disk.conflict(asset, name, root);
            if fx.file(&rel).is_file() {
                outside_remove(&fx.file(&rel));
            }
            index.reconcile(scoped(rel)).await.unwrap();
            false
        }
        OrphanOp::RunFile { asset, run } => {
            fx.write(&disk.run_file(asset, run), b"take");
            index.reconcile(scoped(disk.asset(asset))).await.unwrap();
            disk.rows[asset][run - 1] = true;
            disk.settle(fx, asset);
            false
        }
        OrphanOp::Snapshot { asset, ver } => {
            let rel = format!("{}/v{ver}.0.0/manifest.snapshot.json", disk.asset(asset));
            fx.write(&rel, b"{}");
            index.reconcile(scoped(disk.asset(asset))).await.unwrap();
            disk.settle(fx, asset);
            false
        }
        OrphanOp::Manifest {
            asset,
            runs,
            versions,
            parses,
            whole,
        } => {
            let id = ["a", "b"][asset];
            let rel = format!("{}/{id}.manifest.json", disk.asset(asset));
            if parses {
                fx.write(&rel, &orphan_manifest(id, runs, versions));
                disk.recorded[asset] = Some(runs);
            } else {
                // A manifest that doesn't parse keeps what the last one recorded.
                fx.write(&rel, b"{not json <<<<<<< HEAD");
            }
            if whole {
                index.reconcile(Scope::All).await.unwrap();
                disk.settle_all(fx);
            } else {
                index.reconcile(scoped(rel)).await.unwrap();
            }
            whole
        }
        OrphanOp::RenameProject { whole } => {
            let to = if disk.project == "p" { "P" } else { "p" };
            let from = format!("projects/{}", disk.project);
            if fx.file(&from).is_dir() {
                outside_move(&fx.file(&from), &fx.file(&format!("projects/{to}")));
                disk.project = to;
            }
            let scope = if whole {
                Scope::All
            } else {
                scoped(format!("projects/{}", disk.project))
            };
            index.reconcile(scope).await.unwrap();
            disk.settle_all(fx);
            whole
        }
        OrphanOp::RenameAsset { asset, whole } => {
            let names = [["a", "A"], ["b", "B"]][asset];
            let to = if disk.assets[asset] == names[0] {
                names[1]
            } else {
                names[0]
            };
            let from = disk.asset(asset);
            if fx.file(&from).is_dir() {
                outside_move(
                    &fx.file(&from),
                    &fx.file(&format!("projects/{}/assets/{to}", disk.project)),
                );
                disk.assets[asset] = to;
            }
            if whole {
                index.reconcile(Scope::All).await.unwrap();
                disk.settle_all(fx);
            } else {
                index.reconcile(scoped(disk.asset(asset))).await.unwrap();
                disk.settle(fx, asset);
            }
            whole
        }
        OrphanOp::StoreRemove { asset, run } => {
            let rel = match run {
                Some(run) => format!("{}/candidates/r_2027010{run}_0800", disk.asset(asset)),
                None => disk.asset(asset),
            };
            if fx.file(&rel).is_dir() {
                disk.trashed += 1;
                outside_move(
                    &fx.file(&rel),
                    &fx.file(&format!(".trash/e_{}/payload/x", disk.trashed)),
                );
                // The store names the path with the slug's spelling.
                let ids = ["a", "b"];
                let said = match run {
                    Some(run) => format!(
                        "projects/p/assets/{}/candidates/r_2027010{run}_0800",
                        ids[asset]
                    ),
                    None => format!("projects/p/assets/{}", ids[asset]),
                };
                index
                    .applied(&[StoreEvent {
                        path: p(&said),
                        kind: ChangeKind::Removed,
                        sha256: None,
                        identity: None,
                    }])
                    .await;
                // The suite's own move: never `missing`, and the rows under it go.
                match run {
                    Some(run) => disk.rows[asset][run - 1] = false,
                    None => {
                        disk.rows[asset] = [false; RUNS];
                        disk.recorded[asset] = None;
                    }
                }
            }
            false
        }
        OrphanOp::DeleteFile { asset, run } => {
            let rel = disk.run_file(asset, run);
            if fx.file(&rel).is_file() {
                outside_remove(&fx.file(&rel));
            }
            index.reconcile(Scope::All).await.unwrap();
            disk.settle_all(fx);
            true
        }
        OrphanOp::Reconcile => {
            index.reconcile(Scope::All).await.unwrap();
            disk.settle_all(fx);
            true
        }
    }
}

/// The `missing` files of project `p` the index lists (rows spelled `p` or `P`), case-folded
/// and sorted.
async fn indexed_missing(index: &Index) -> Vec<String> {
    let mut out = Vec::new();
    for project in ["p", "P"] {
        for row in index
            .files_in_states(project, &[FileState::Missing])
            .await
            .unwrap()
        {
            out.push(row.path.as_str().to_lowercase());
        }
    }
    out.sort();
    out
}

/// How many sequences [`orphans_follow_the_disk`] runs: each one works on real files and a
/// real `index.db`, so far fewer than `[proptest] cases`; the seed is fixed, so every run
/// (CI's too) tries the same sequences.
const ORPHAN_CASES: u32 = 64;

/// After every step of a random sequence (conflict copies made and removed, case-only renames
/// of the project and asset folders, manifests that add or drop runs and versions or stop
/// parsing, run files and sealed snapshots appearing, recorded files deleted, the store's
/// removals, scoped and whole reconciles), `orphans_of` agrees with a walk of the disk, and
/// after every whole reconcile the `missing` files agree with a model of what the manifests
/// last recorded: a recorded file that is gone is never forgotten.
#[test] // spec: CORE-038, CORE-041
fn orphans_follow_the_disk() {
    use proptest::test_runner::{Config, RngAlgorithm, TestCaseError, TestRng, TestRunner};
    let config = Config {
        cases: ORPHAN_CASES,
        failure_persistence: None,
        ..Config::default()
    };
    let mut runner =
        TestRunner::new_with_rng(config, TestRng::from_seed(RngAlgorithm::ChaCha, &[21; 32]));
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let result = runner.run(&proptest::collection::vec(orphan_op(), 1..13), |ops| {
        rt.block_on(async {
            let fx = fx();
            // Both assets start with every run recorded and its file on disk, and a conflict copy.
            let all = u8::try_from((1 << RUNS) - 1).unwrap();
            let mut disk = OrphanDisk {
                project: "p",
                assets: ["a", "b"],
                trashed: 0,
                recorded: [Some(all); 2],
                rows: [[true; RUNS]; 2],
            };
            for (asset, id) in ["a", "b"].into_iter().enumerate() {
                fx.write(
                    &format!("projects/p/assets/{id}/{id}.manifest.json"),
                    &orphan_manifest(id, all, 0),
                );
                for run in 1..=RUNS {
                    fx.write(&disk.run_file(asset, run), b"take");
                }
                // A conflict copy in each asset's `work/`, so a store removal of the asset has
                // one to take with it.
                fx.write(&disk.conflict(asset, 0, false), b"an outside save");
            }
            let index = fx.open(Arc::new(SystemProbe));
            index.rebuild().await.unwrap();
            for (step, op) in ops.iter().enumerate() {
                let whole = apply_orphan_op(&fx, &index, &mut disk, op).await;
                let mut got: Vec<String> = index
                    .orphans_of("p")
                    .await
                    .unwrap()
                    .iter()
                    .map(|o| o.as_str().to_lowercase())
                    .collect();
                got.sort();
                let want = walked_orphans(&fx.root);
                if got != want {
                    return Err(TestCaseError::fail(format!(
                        "after step {step} ({op:?}): orphans: index {got:?}, disk {want:?}"
                    )));
                }
                if whole {
                    let (got, want) = (indexed_missing(&index).await, disk.missing(&fx));
                    if got != want {
                        return Err(TestCaseError::fail(format!(
                            "after step {step} ({op:?}): missing: index {got:?}, model {want:?}"
                        )));
                    }
                }
            }
            Ok(())
        })
    });
    if let Err(e) = result {
        panic!("{e}");
    }
}
