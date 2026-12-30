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
//!
//! The tests lie in `index/`, one file per subject. This file holds the fixture and the
//! helpers that more than one of them uses.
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
    AssetPage, AssetQuery, Choice, FacetCount, FileState, Index, NotesFilter, Scope, SortDir,
    SortField, decode_cursor, encode_cursor, query_hash,
};
use lil_core::session::Session;
use lil_core::state::{StateDb, StateRegistry, StateScope};
use lil_core::store::{
    ChangeKind, ChangeSink, Expect, FailPoints, Store, StoreEvent, Writer, WsPath,
};
use lil_core::tools::{AssetServices, CallCtx, Registry, Settings, register_asset_read_tools};
use lil_core::workspace::{OpenWorkspace, WorkspaceHub, WorkspaceRef};
use lil_platform::fs::{FileIdentity, Probe, SystemProbe, VolumeInfo};
use lil_platform::{Clock, Env};
use lil_protocol::{CallerKind, ErrorBody, codes};
use lil_testkit::files::write_file;
use lil_testkit::{FakeClock, SeqIds, TestEnv, sha256_bytes};
use rusqlite::Connection;
use serde_json::{Value, json};

#[path = "index/filters.rs"]
mod filters;
#[path = "index/missing.rs"]
mod missing;
#[path = "index/notes.rs"]
mod notes;
#[path = "index/orphans.rs"]
mod orphans;
#[path = "index/parked.rs"]
mod parked;
#[path = "index/read_tools.rs"]
mod read_tools;
#[path = "index/rebuild.rs"]
mod rebuild;
#[path = "index/reconcile.rs"]
mod reconcile;
#[path = "index/stale.rs"]
mod stale;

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
// Helpers that more than one part uses.
// ---------------------------------------------------------------------------------------------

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

const ASSET: &str = "projects/p/assets/a";

/// An open run of the asset `<project>/<asset>` whose one file, `c.png`, has a recorded hash.
fn open_run(project: &str, asset: &str, run_id: &str) -> Value {
    json!({"run_id": run_id, "status": "open", "path": format!("candidates/{run_id}/"),
           "files": [{"path": format!("candidates/{run_id}/c.png"), "role": "candidate",
                      "sha256": sha256_bytes(format!("{project}/{asset}/{run_id}").as_bytes())}]})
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

const TARGET: &str = "projects/p/assets/target/target.manifest.json";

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
