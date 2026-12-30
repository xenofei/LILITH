//! The watcher on a real NTFS folder (ARCH-016, ARCH-073, ARCH-079, ARCH-083, ARCH-085,
//! CORE-034, CORE-038): outside edits are recorded as human edits and never overwritten, work
//! files are only indexed, private folders aren't watched, broken manifests need repair, LFS
//! pointers aren't fetched, git pauses writes until its rescan, folder moves reconcile their
//! subtree, unstable and locked files are parked, a human edit is recorded once, removed files
//! are missing until they come back, the suite's own moves wait for their version lock, and a
//! workspace that can't be watched is still served.
//!
//! Tests wait on the watcher with the fence (a `.lilith\fence\<name>` file, then
//! `Watcher::fence`), on published events, or on a condition polled until a failure deadline,
//! never on a sleep before an assertion (QA-031). Fixture files are written with
//! `lil_testkit::files::write_file`; the other outside-writer steps carry their own allowance.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use lil_core::events::{EventBus, Op, PlaceComponent, Reporter};
use lil_core::index::FileState;
use lil_core::pipeline::asset_detail;
use lil_core::state::StateRegistry;
use lil_core::store::{Expect, FailPoints, StoreError, Writer, WsPath};
use lil_core::watch::{CLAIM_WINDOW, WatchConfig, Watcher};
use lil_core::workspace::{OpenWorkspace, WorkspaceHub, WorkspaceRef};
use lil_platform::fs::{Probe, Share, SystemProbe};
use lil_platform::{Clock, Env};
use lil_protocol::CodeSpec;
use lil_testkit::files::write_file;
use lil_testkit::{
    CoreFixture, FakeClock, GitOps, HandleHolder, RawPipe, SeqIds, TestEnv, failpoints,
    sha256_bytes,
};
use serde_json::{Value, json};

/// A failure deadline only, never a measurement.
const DEADLINE: Duration = Duration::from_secs(60);
const CRANE: &str = "chr_paper_crane";
const BASE: &str = "projects/sketchbook/assets/chr_paper_crane";
const SEALED: &str = "projects/sketchbook/assets/chr_paper_crane/v1.0.0/crane_b.png";
const SEALED_SHA256: &str = "aaae4dbdb0e697350dac691b26928d34a69061cf320b175c257c103fcaa32766";
/// A file of the crane's open run.
const CANDIDATE: &str =
    "projects/sketchbook/assets/chr_paper_crane/candidates/r_20261003_1400/crane_c.png";
const CANDIDATE_SHA256: &str = "756151086e8b16ebaf3ccff573e1cad2c2cd958ed19d91ce32b2e30a1ca55f90";
const CRANE_MANIFEST: &str =
    "projects/sketchbook/assets/chr_paper_crane/chr_paper_crane.manifest.json";
const LAMP_MANIFEST: &str =
    "projects/sketchbook/assets/prop_signal_lamp/prop_signal_lamp.manifest.json";
/// `FakeClock`'s UTC date.
const TODAY: &str = "2027-01-15";

// ---------------------------------------------------------------------------------------------
// Fixture.
// ---------------------------------------------------------------------------------------------

fn no_fatal() -> Arc<dyn Fn(&str) + Send + Sync> {
    Arc::new(|what: &str| panic!("unexpected fatal report: {what}"))
}

fn p(rel: &str) -> WsPath {
    WsPath::parse(rel).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn file(ws: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(ws.to_path_buf(), |p, c| p.join(c))
}

fn canonical(path: &Path) -> PathBuf {
    let c = std::fs::canonicalize(path).unwrap();
    let text = c.to_string_lossy().into_owned();
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
}

/// Clears a file's read-only bit and writes it, as an editor would.
#[allow(clippy::disallowed_methods)]
fn edit_outside(path: &Path, bytes: &[u8]) {
    let mut permissions = std::fs::metadata(path).unwrap().permissions();
    #[allow(
        clippy::permissions_set_readonly_false,
        reason = "Windows: this clears FILE_ATTRIBUTE_READONLY, as an editor would"
    )]
    permissions.set_readonly(false);
    std::fs::set_permissions(path, permissions).unwrap();
    write_file(path, bytes);
}

/// Deletes a file as an outside program would (its read-only bit cleared first).
#[allow(clippy::disallowed_methods)]
fn delete_outside(path: &Path) {
    let mut permissions = std::fs::metadata(path).unwrap().permissions();
    #[allow(
        clippy::permissions_set_readonly_false,
        reason = "Windows: this clears FILE_ATTRIBUTE_READONLY, as Explorer would"
    )]
    permissions.set_readonly(false);
    std::fs::set_permissions(path, permissions).unwrap();
    std::fs::remove_file(path).unwrap();
}

/// Moves a file or folder as an outside program would.
#[allow(clippy::disallowed_methods)]
fn move_outside(from: &Path, to: &Path) {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::rename(from, to).unwrap();
}

/// Creates a folder as an outside program would.
#[allow(clippy::disallowed_methods)]
fn make_dir(path: &Path) {
    std::fs::create_dir_all(path).unwrap();
}

/// An in-process hub with one open workspace.
struct Core {
    ws: PathBuf,
    cfg: WatchConfig,
    hub: Arc<WorkspaceHub>,
    events: Arc<EventBus>,
    open: Arc<OpenWorkspace>,
    /// The core's clock (the claim window's time).
    clock: Arc<FakeClock>,
    /// Last: fields drop in order, and the folder cannot go while the hub holds its
    /// databases open.
    env: TestEnv,
}

fn workspace_ref(ws: &Path) -> WorkspaceRef {
    let path = canonical(ws);
    WorkspaceRef {
        id: Env::workspace_hash(&std::fs::canonicalize(ws).unwrap()),
        path,
    }
}

impl Core {
    /// A copy of the spec fixture workspace, opened.
    async fn fixture(cfg: WatchConfig) -> Core {
        let env = TestEnv::with_label("Ünïcödé space");
        let ws = env.copy_fixture_workspace("watch");
        Core::open(env, ws, cfg, FailPoints::none()).await
    }

    async fn open(env: TestEnv, ws: PathBuf, cfg: WatchConfig, fp: Arc<FailPoints>) -> Core {
        let fake = FakeClock::new();
        let clock: Arc<dyn Clock> = fake.clone();
        let events = Arc::new(EventBus::new(clock.clone()));
        let hub = WorkspaceHub::new(
            env.env.clone(),
            Arc::new(StateRegistry::open(&env.env, no_fatal()).expect("the suite state.db")),
            events.clone(),
            clock,
            Arc::new(SeqIds::new()),
            fp,
            Arc::new(SystemProbe) as Arc<dyn Probe>,
            cfg.clone(),
        );
        let open = hub
            .open(&workspace_ref(&ws))
            .await
            .expect("the workspace opens");
        open.index.ready().await;
        Core {
            ws: canonical(&ws),
            cfg,
            hub,
            events,
            open,
            clock: fake,
            env,
        }
    }

    fn watch(&self) -> &Arc<Watcher> {
        self.open
            .watch
            .as_ref()
            .expect("a read-write workspace has a watcher")
    }

    fn path(&self, rel: &str) -> PathBuf {
        file(&self.ws, rel)
    }

    /// The watcher fence: a new `.lilith\fence\<name>`, then `Watcher::fence`.
    async fn fence(&self) {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let name = format!(
            "{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        write_file(
            &self.ws.join(".lilith").join("fence").join(&name),
            name.as_bytes(),
        );
        tokio::time::timeout(DEADLINE, self.watch().fence(&name))
            .await
            .expect("the fence returns");
    }

    /// `asset.get` of a sketchbook asset.
    async fn detail(&self, asset: &str) -> Value {
        let detail = asset_detail(
            &self.open.store,
            &self.open.index,
            &self.open.ws.id,
            "sketchbook",
            asset,
        )
        .await
        .unwrap_or_else(|e| panic!("asset.get {asset}: {e:?}"));
        serde_json::to_value(detail).unwrap()
    }

    /// The `files[].state` of `inside` (asset-relative) in `detail`.
    fn state(detail: &Value, inside: &str) -> String {
        detail["files"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["path"] == inside)
            .and_then(|f| f["state"].as_str())
            .unwrap_or_else(|| panic!("asset.get lists no {inside}: {detail}"))
            .to_string()
    }

    /// The index row's hash and state of `rel`.
    async fn row(&self, rel: &str) -> Option<(Option<String>, FileState)> {
        self.open
            .index
            .files_of_path(&p(rel))
            .await
            .unwrap()
            .map(|r| (r.sha256, r.state))
    }

    fn asset_topic(&self, asset: &str) -> String {
        format!("asset:lil://{}/sketchbook/{asset}", self.open.ws.id)
    }

    /// Every event published on `topic` so far (replayed from its history).
    async fn published(&self, topic: &str) -> Vec<Value> {
        published(&self.events, topic).await
    }

    /// Polls `check` until it is true, failing at the deadline.
    async fn until<F, Fut>(&self, what: &str, mut check: F)
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = bool>,
    {
        let deadline = std::time::Instant::now() + DEADLINE;
        while !check().await {
            assert!(
                std::time::Instant::now() < deadline,
                "{what} didn't happen within {DEADLINE:?}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

async fn published(events: &EventBus, topic: &str) -> Vec<Value> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let client = NEXT.fetch_add(1, Ordering::Relaxed);
    let (tx, mut rx) = tokio::sync::mpsc::channel(4096);
    events.attach(client, tx);
    let since = [(topic.to_string(), 0)].into_iter().collect();
    let states = events.subscribe(client, &[topic.to_string()], &since).await;
    let mut out = Vec::new();
    for _ in 0..states[0].seq {
        let line = tokio::time::timeout(DEADLINE, rx.recv())
            .await
            .expect("a replayed event")
            .expect("an event line");
        let event: Value = serde_json::from_str(&line).unwrap();
        out.push(event["params"]["data"].clone());
    }
    events.drop_client(client);
    out
}

fn kinds(events: &[Value]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| e["kind"].as_str().map(str::to_string))
        .collect()
}

/// The `human_edits` entries of `detail` for `inside`.
fn edits_of(detail: &Value, inside: &str) -> Vec<Value> {
    detail["human_edits"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["path"] == inside)
        .cloned()
        .collect()
}

/// The crane manifest's `human_edits` entries for `inside`, read from disk (while a sealed
/// file is held, `asset.get` can't hash its version folder).
fn crane_edits_on_disk(core: &Core, inside: &str) -> Vec<Value> {
    let text = std::fs::read_to_string(core.path(CRANE_MANIFEST)).unwrap();
    let m: Value = serde_json::from_str(&text).unwrap();
    edits_of(&m, inside)
}

fn fast() -> WatchConfig {
    WatchConfig::default()
}

// ---------------------------------------------------------------------------------------------
// Human edits, work files, private folders, manifests, LFS.
// ---------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")] // spec: CORE-034, ARCH-079
async fn outside_edit_to_candidate_or_sealed_file_is_recorded_never_overwritten() {
    let core = Core::fixture(fast()).await;
    core.fence().await;
    let (sealed, candidate) = (b"an outside edit of v1.0.0", b"an outside candidate edit");
    edit_outside(&core.path(SEALED), sealed);
    edit_outside(&core.path(CANDIDATE), candidate);
    core.fence().await;

    let detail = core.detail(CRANE).await;
    let on_sealed = edits_of(&detail, "v1.0.0/crane_b.png");
    assert_eq!(
        on_sealed,
        [
            json!({"path": "v1.0.0/crane_b.png", "sha256": sha256_bytes(sealed),
                "previous_sha256": SEALED_SHA256, "date": TODAY})
        ],
        "{detail}"
    );
    let on_candidate = edits_of(&detail, "candidates/r_20261003_1400/crane_c.png");
    assert_eq!(on_candidate.len(), 1, "{detail}");
    assert_eq!(on_candidate[0]["sha256"], sha256_bytes(candidate));
    assert_eq!(on_candidate[0]["previous_sha256"], CANDIDATE_SHA256);
    assert_eq!(Core::state(&detail, "v1.0.0/crane_b.png"), "human_edit");
    assert_eq!(
        Core::state(&detail, "candidates/r_20261003_1400/crane_c.png"),
        "human_edit"
    );
    let asset_events = core.published(&core.asset_topic(CRANE)).await;
    assert_eq!(
        kinds(&asset_events)
            .iter()
            .filter(|k| *k == "human_edit")
            .count(),
        2,
        "{asset_events:?}"
    );

    // Never overwritten: the files keep the outside bytes, and a write that expects the
    // recorded content is refused.
    assert_eq!(std::fs::read(core.path(SEALED)).unwrap(), sealed);
    assert_eq!(std::fs::read(core.path(CANDIDATE)).unwrap(), candidate);
    let refused = core
        .open
        .store
        .write(
            &p(CANDIDATE),
            b"the core's".to_vec(),
            Expect::Hash(CANDIDATE_SHA256.into()),
            Writer::Other,
        )
        .await;
    assert!(
        matches!(refused, Err(StoreError::HashConflict { .. })),
        "{refused:?}"
    );
    assert_eq!(std::fs::read(core.path(CANDIDATE)).unwrap(), candidate);
}

#[tokio::test(flavor = "multi_thread")] // spec: ARCH-079
async fn work_folder_edits_are_indexed_not_human_edits() {
    let core = Core::fixture(fast()).await;
    let work = format!("{BASE}/work/sketch.psd");
    write_file(&core.path(&work), b"first draft");
    core.fence().await;
    assert_eq!(
        core.row(&work).await,
        Some((Some(sha256_bytes(b"first draft")), FileState::Ok))
    );
    write_file(&core.path(&work), b"second draft");
    core.fence().await;
    assert_eq!(
        core.row(&work).await,
        Some((Some(sha256_bytes(b"second draft")), FileState::Ok))
    );
    let detail = core.detail(CRANE).await;
    assert_eq!(detail["human_edits"], json!([]), "{detail}");
    assert_eq!(Core::state(&detail, "work/sketch.psd"), "ok");
}

#[tokio::test(flavor = "multi_thread")] // spec: ARCH-079
async fn staging_trash_and_git_internals_are_not_watched() {
    let core = Core::fixture(fast()).await;
    core.fence().await;
    let unwatched = [
        ".lilith/staging/sh_00000000000000a1/a.png",
        ".trash/2027-01-15/te_00000000000000a1/payload/a.txt",
        ".git/objects/ab/cdef0123",
        ".git/index",
        "projects/sketchbook/.git/index.lock",
        "projects/sketchbook/.git/HEAD",
    ];
    for rel in unwatched {
        write_file(&core.path(rel), b"private");
    }
    write_file(&core.path("notes/seen.txt"), b"watched");
    core.fence().await;
    for rel in unwatched {
        assert_eq!(core.row(rel).await, None, "{rel} is not indexed");
    }
    assert!(core.row("notes/seen.txt").await.is_some());
    // Neither a `.git` folder deeper down nor `.git/index` is git working on the workspace.
    let workspace = core.published("workspace").await;
    assert!(
        !kinds(&workspace).contains(&"git_paused".to_string()),
        "{workspace:?}"
    );
    assert!(!core.open.store.git_gate().is_busy());
    // Notifying them changes nothing either.
    let report = core
        .watch()
        .notify(unwatched.iter().map(|r| p(r)).collect(), None)
        .await;
    assert!(report.reconciled.is_empty(), "{report:?}");
    assert_eq!(report.ignored.len(), unwatched.len(), "{report:?}");
}

#[tokio::test(flavor = "multi_thread")] // spec: ARCH-079, ARCH-076
async fn invalid_manifest_is_needs_repair_and_edits_refuse() {
    let core = Core::fixture(fast()).await;
    core.fence().await;
    write_file(&core.path(LAMP_MANIFEST), b"{");
    core.fence().await;

    let detail = core.detail("prop_signal_lamp").await;
    assert_eq!(detail["needs_repair"], true, "{detail}");
    assert_eq!(
        Core::state(&detail, "prop_signal_lamp.manifest.json"),
        "needs_repair"
    );
    let events = core.published(&core.asset_topic("prop_signal_lamp")).await;
    assert!(
        kinds(&events).contains(&"needs_repair".to_string()),
        "{events:?}"
    );
    // Edits refuse it, and nothing rewrites it.
    let refused = core
        .open
        .store
        .edit_manifest(
            &p(LAMP_MANIFEST),
            &|m| {
                m.push("human_edits", json!({"path": "x", "sha256": SEALED_SHA256}))
                    .map_err(|e| StoreError::manifest_edit(&p(LAMP_MANIFEST), &e))
            },
            Writer::Other,
        )
        .await;
    let error = refused
        .map(|_| ())
        .expect_err("an edit of a broken manifest");
    assert_eq!(error.to_error("t").code, "manifest.needs_repair");
    assert_eq!(std::fs::read(core.path(LAMP_MANIFEST)).unwrap(), b"{");
}

#[tokio::test(flavor = "multi_thread")] // spec: ARCH-085
async fn lfs_pointer_with_matching_oid_is_not_fetched() {
    let core = Core::fixture(fast()).await;
    core.fence().await;
    let pointer = |oid: &str| {
        format!("version https://git-lfs.github.com/spec/v1\noid sha256:{oid}\nsize 120\n")
    };
    edit_outside(&core.path(SEALED), pointer(SEALED_SHA256).as_bytes());
    // A pointer to other content than the run recorded is a human edit, by its oid.
    let other = sha256_bytes(b"other content");
    edit_outside(&core.path(CANDIDATE), pointer(&other).as_bytes());
    core.fence().await;

    let detail = core.detail(CRANE).await;
    assert_eq!(Core::state(&detail, "v1.0.0/crane_b.png"), "not_fetched");
    assert!(
        edits_of(&detail, "v1.0.0/crane_b.png").is_empty(),
        "{detail}"
    );
    let edits = edits_of(&detail, "candidates/r_20261003_1400/crane_c.png");
    assert_eq!(edits.len(), 1, "{detail}");
    assert_eq!(edits[0]["sha256"], other);
    assert_eq!(
        std::fs::read(core.path(SEALED)).unwrap(),
        pointer(SEALED_SHA256).as_bytes(),
        "a pointer is never replaced"
    );
}

// ---------------------------------------------------------------------------------------------
// Git.
// ---------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")] // spec: ARCH-083
async fn index_lock_pauses_store_writes_until_the_rescan() {
    let core = Core::fixture(fast()).await;
    core.fence().await;
    let ops = GitOps::begin(&core.ws);
    core.fence().await;
    assert!(kinds(&core.published("workspace").await).contains(&"git_paused".to_string()));
    assert!(core.open.store.git_gate().is_busy());

    let write = {
        let (store, events) = (core.open.store.clone(), core.events.clone());
        tokio::spawn(async move {
            let written = store
                .write(
                    &p("notes/after_git.txt"),
                    b"after git".to_vec(),
                    Expect::New,
                    Writer::Other,
                )
                .await;
            // What was published when the write came back.
            (written, kinds(&published(&events, "workspace").await))
        })
    };
    // A file git changes meanwhile is decided by the rescan after it.
    ops.write("notes/from_git.txt", b"checked out");
    core.fence().await;
    assert!(!write.is_finished(), "the write waits while git works");
    assert!(!core.path("notes/after_git.txt").exists());
    assert_eq!(
        core.row("notes/from_git.txt").await,
        None,
        "deferred to the rescan"
    );

    ops.finish();
    let (written, seen) = tokio::time::timeout(DEADLINE, write)
        .await
        .expect("the write ends once git has finished")
        .unwrap();
    written.expect("the write succeeds after the pause");
    let resumed = seen.iter().position(|k| k == "git_resumed");
    assert!(
        resumed.is_some(),
        "git_resumed before the write's answer: {seen:?}"
    );
    assert_eq!(
        std::fs::read(core.path("notes/after_git.txt")).unwrap(),
        b"after git"
    );
    assert_eq!(
        core.row("notes/from_git.txt").await,
        Some((Some(sha256_bytes(b"checked out")), FileState::Ok)),
        "the post-git rescan indexed it"
    );
    assert!(!core.open.store.git_gate().is_busy());
}

/// A store, an index and a watcher over `ws`, without a hub: no verification or maintenance
/// timers, so tokio's paused clock only moves to the watcher's own (its batch window and the
/// git quiet time) while the test waits for the folder's events.
async fn bare(
    ws: &Path,
) -> (
    Arc<lil_core::store::Store>,
    Arc<lil_core::index::Index>,
    Arc<Watcher>,
    Arc<EventBus>,
    String,
) {
    let root = canonical(ws);
    let ws_id = Env::workspace_hash(&std::fs::canonicalize(ws).unwrap());
    let state = Arc::new(
        lil_core::state::StateDb::open(
            &root.parent().unwrap().join("bare-local").join("state.db"),
            lil_core::state::StateScope::Workspace,
            no_fatal(),
        )
        .unwrap(),
    );
    let clock: Arc<dyn Clock> = FakeClock::new();
    let store = Arc::new(lil_core::store::Store::new(
        root.clone(),
        state,
        FailPoints::none(),
        clock.clone(),
        Arc::new(SeqIds::new()),
        Arc::new(SystemProbe),
    ));
    let index =
        Arc::new(lil_core::index::Index::open_in_memory(&root, Arc::new(SystemProbe)).unwrap());
    store.set_sink(index.clone());
    let events = Arc::new(EventBus::new(clock));
    let watcher = Watcher::start(
        store.clone(),
        index.clone(),
        events.clone(),
        ws_id.clone(),
        WatchConfig::default(),
    )
    .expect("the folder can be watched");
    index.start_first();
    index.ready().await;
    (store, index, watcher, events, ws_id)
}

/// Writes a new fence file and waits for the watcher to pass it (no timeout: on the paused
/// clock a timeout would fire while the folder's events are still on their way).
async fn bare_fence(ws: &Path, watcher: &Watcher) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let name = format!("bare-{}", NEXT.fetch_add(1, Ordering::Relaxed));
    write_file(&ws.join(".lilith").join("fence").join(&name), b"f");
    watcher.fence(&name).await;
}

#[tokio::test(start_paused = true)] // spec: ARCH-083, CORE-034
async fn post_git_human_edit_is_recorded_without_waiting_for_the_gate() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = canonical(&env.copy_fixture_workspace("post-git"));
    let (store, index, watcher, events, ws_id) = bare(&ws).await;
    bare_fence(&ws, &watcher).await;
    let ops = GitOps::begin(&ws);
    bare_fence(&ws, &watcher).await;
    assert!(store.git_gate().is_busy());
    let edited = b"edited while git worked";
    edit_outside(&file(&ws, SEALED), edited);
    bare_fence(&ws, &watcher).await;
    let crane_edits = || async {
        let detail = asset_detail(&store, &index, &ws_id, "sketchbook", CRANE)
            .await
            .unwrap();
        edits_of(&serde_json::to_value(detail).unwrap(), "v1.0.0/crane_b.png")
    };
    assert!(crane_edits().await.is_empty(), "deferred while git works");

    // Live events from here on.
    let (tx, mut rx) = tokio::sync::mpsc::channel(256);
    // The failure deadline runs on the real clock (a tokio timeout would fire on the paused
    // one while the folder's events are still on their way).
    let deadline = tx.clone();
    std::thread::spawn(move || {
        std::thread::sleep(DEADLINE);
        let _ = deadline.blocking_send("deadline".to_string());
    });
    events.attach(9_000, tx);
    let topics = [
        "workspace".to_string(),
        format!("asset:lil://{ws_id}/sketchbook/{CRANE}"),
    ];
    events
        .subscribe(9_000, &topics, &std::collections::BTreeMap::new())
        .await;
    let finished = tokio::time::Instant::now();
    ops.finish();
    let mut order = Vec::new();
    while !order.contains(&"human_edit".to_string()) {
        let line = rx.recv().await.expect("the event stream goes on");
        assert_ne!(
            line, "deadline",
            "no human_edit within {DEADLINE:?}: {order:?}"
        );
        let event: Value = serde_json::from_str(&line).unwrap();
        if let Some(kind) = event["params"]["data"]["kind"].as_str() {
            order.push(kind.to_string());
        }
    }
    let waited = finished.elapsed();
    let resumed = order.iter().position(|k| k == "git_resumed");
    let recorded = order.iter().position(|k| k == "human_edit");
    assert!(
        resumed.is_some() && resumed < recorded,
        "git_resumed comes before the human edit: {order:?}"
    );
    // On the paused clock the gate's 60 s wait would have passed at once and ended in
    // store.git_busy, with no human edit at all.
    assert!(
        waited < lil_core::store::GIT_WAIT / 2,
        "recorded {waited:?} after git finished: well inside the gate's 60 s wait"
    );
    let edits = crane_edits().await;
    assert_eq!(edits.len(), 1, "recorded, not store.git_busy: {edits:?}");
    assert_eq!(edits[0]["sha256"], sha256_bytes(edited));
    watcher.stop();
    // The watcher's loop tasks hold the store, and with it state.db, until they see the stop.
    // Wait for that here (on the real clock: this one is paused): this runtime never polls
    // them again once the test returns, and the TestEnv cannot remove its folder while the
    // file is open.
    let weak = Arc::downgrade(&store);
    drop((store, index, watcher, events));
    let deadline = std::time::Instant::now() + DEADLINE;
    while weak.strong_count() > 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "the watcher's loops still hold the store after {DEADLINE:?}"
        );
        tokio::task::yield_now().await;
    }
}

#[tokio::test(flavor = "multi_thread")] // spec: ARCH-079, ARCH-083, CORE-034
async fn checkout_of_3000_files_overflows_then_rescans_without_false_human_edits() {
    const PLAIN: usize = 2985;
    const ASSETS: usize = 5;
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = env.make_workspace("checkout");
    let asset = |k: usize| format!("projects/sketchbook/assets/asset_{k}");
    let run = "r_20270101_0800";
    let manifest = |k: usize, sealed: &[u8], candidate: &[u8]| {
        json!({
            "schema_version": 1,
            "asset_id": format!("asset_{k}"),
            "project": "sketchbook",
            "status": "candidate",
            "approved_version": "1.0.0",
            "candidate_runs": [{
                "run_id": run, "path": format!("candidates/{run}/"), "status": "open",
                "files": [{"path": format!("candidates/{run}/c.png"), "role": "candidate",
                           "sha256": sha256_bytes(candidate)}],
            }],
            "hashes": {"v1.0.0/s.png": format!("sha256:{}", sha256_bytes(sealed))},
            "human_edits": [],
        })
        .to_string()
    };
    let old = |k: usize, what: &str| format!("old {what} {k}").into_bytes();
    let new = |k: usize, what: &str| format!("new {what} {k}").into_bytes();
    for k in 0..PLAIN {
        write_file(&file(&ws, &format!("notes/n{k:04}.txt")), &old(k, "plain"));
    }
    for k in 0..ASSETS {
        let (s, c) = (old(k, "sealed"), old(k, "candidate"));
        write_file(&file(&ws, &format!("{}/v1.0.0/s.png", asset(k))), &s);
        write_file(
            &file(&ws, &format!("{}/candidates/{run}/c.png", asset(k))),
            &c,
        );
        write_file(
            &file(&ws, &format!("{}/asset_{k}.manifest.json", asset(k))),
            manifest(k, &s, &c).as_bytes(),
        );
    }
    let cfg = WatchConfig {
        buffer_bytes: 4096,
        ..WatchConfig::default()
    };
    let core = Core::open(env, ws, cfg, FailPoints::none()).await;
    core.fence().await;

    let (tx, mut rx) = tokio::sync::mpsc::channel(256);
    core.events.attach(9_001, tx);
    core.events
        .subscribe(
            9_001,
            &["workspace".to_string()],
            &std::collections::BTreeMap::new(),
        )
        .await;
    let ops = GitOps::begin(&core.ws);
    for k in 0..PLAIN {
        ops.write(&format!("notes/n{k:04}.txt"), &new(k, "plain"));
    }
    for k in 0..ASSETS {
        let (s, c) = (new(k, "sealed"), new(k, "candidate"));
        ops.write(&format!("{}/v1.0.0/s.png", asset(k)), &s);
        ops.write(&format!("{}/candidates/{run}/c.png", asset(k)), &c);
        ops.write(
            &format!("{}/asset_{k}.manifest.json", asset(k)),
            manifest(k, &s, &c).as_bytes(),
        );
    }
    ops.finish();
    let mut seen = Vec::new();
    while !seen.contains(&"git_resumed".to_string()) {
        let line = tokio::time::timeout(DEADLINE, rx.recv())
            .await
            .expect("git_resumed within the deadline")
            .expect("an event line");
        let event: Value = serde_json::from_str(&line).unwrap();
        if let Some(kind) = event["params"]["data"]["kind"].as_str() {
            seen.push(kind.to_string());
        }
    }
    core.fence().await;
    let workspace = kinds(&core.published("workspace").await);
    assert!(workspace.contains(&"rescan".to_string()), "{workspace:?}");
    assert!(
        workspace.contains(&"git_resumed".to_string()),
        "{workspace:?}"
    );

    for k in 0..PLAIN {
        let rel = format!("notes/n{k:04}.txt");
        assert_eq!(
            core.row(&rel).await.and_then(|r| r.0),
            Some(sha256_bytes(&new(k, "plain"))),
            "{rel}"
        );
    }
    for k in 0..ASSETS {
        for (rel, what) in [
            (format!("{}/v1.0.0/s.png", asset(k)), "sealed"),
            (format!("{}/candidates/{run}/c.png", asset(k)), "candidate"),
        ] {
            let row = core.row(&rel).await;
            assert_eq!(
                row,
                Some((Some(sha256_bytes(&new(k, what))), FileState::Ok)),
                "{rel}"
            );
        }
        let text = std::fs::read_to_string(file(
            &core.ws,
            &format!("{}/asset_{k}.manifest.json", asset(k)),
        ))
        .unwrap();
        let m: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(m["human_edits"], json!([]), "asset_{k}: {text}");
    }
    core.open
        .store
        .write(
            &p("notes/after.txt"),
            b"after".to_vec(),
            Expect::New,
            Writer::Other,
        )
        .await
        .expect("a write after the checkout");
}

// ---------------------------------------------------------------------------------------------
// Folders, unstable and locked files.
// ---------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")] // spec: ARCH-079
async fn folder_moved_into_the_workspace_is_indexed() {
    let core = Core::fixture(fast()).await;
    core.fence().await;
    let incoming = core.env.root().join("incoming");
    let mut rels = Vec::new();
    for a in 0..4 {
        for b in 0..5 {
            let inside = format!("level {a}/file {b}.txt");
            write_file(
                &inside.split('/').fold(incoming.clone(), |p, c| p.join(c)),
                inside.as_bytes(),
            );
            rels.push(inside);
        }
    }
    move_outside(&incoming, &core.path("notes/incoming"));
    core.fence().await;
    for inside in &rels {
        assert_eq!(
            core.row(&format!("notes/incoming/{inside}")).await,
            Some((Some(sha256_bytes(inside.as_bytes())), FileState::Ok)),
            "{inside}"
        );
    }
    assert_eq!(rels.len(), 20);
}

#[tokio::test(flavor = "multi_thread")] // spec: ARCH-079
#[allow(clippy::disallowed_methods)]
async fn hash_of_a_file_being_written_is_not_a_human_edit() {
    use std::io::Write as _;
    use std::os::windows::fs::OpenOptionsExt as _;

    let core = Core::fixture(fast()).await;
    core.fence().await;
    edit_outside(&core.path(SEALED), b"");
    core.fence().await;
    let before = edits_of(&core.detail(CRANE).await, "v1.0.0/crane_b.png");
    assert_eq!(before.len(), 1, "the emptied file is one edit");

    // A writer that shares nothing appends in chunks: no read is stable meanwhile.
    let mut writer = std::fs::OpenOptions::new()
        .append(true)
        .share_mode(0)
        .open(core.path(SEALED))
        .unwrap();
    writer.write_all(b"first chunk, ").unwrap();
    writer.flush().unwrap();
    core.fence().await;
    assert_eq!(crane_edits_on_disk(&core, "v1.0.0/crane_b.png").len(), 1);
    writer.write_all(b"second chunk").unwrap();
    writer.flush().unwrap();
    core.fence().await;
    assert_eq!(crane_edits_on_disk(&core, "v1.0.0/crane_b.png").len(), 1);
    assert_eq!(
        core.row(SEALED).await,
        Some((Some(sha256_bytes(b"")), FileState::HumanEdit)),
        "the row keeps the last stable read"
    );
    drop(writer);
    core.fence().await;

    let after = edits_of(&core.detail(CRANE).await, "v1.0.0/crane_b.png");
    assert_eq!(
        after.len(),
        2,
        "exactly one more, once the writer finished: {after:?}"
    );
    assert_eq!(
        after[1]["sha256"],
        sha256_bytes(b"first chunk, second chunk")
    );
    assert_eq!(after[1]["previous_sha256"], sha256_bytes(b""));
}

#[tokio::test(flavor = "multi_thread")] // spec: ARCH-079
async fn locked_file_is_parked_not_removed() {
    // A long batch window, so the handle is surely taken before the batch reads the file.
    let core = Core::fixture(WatchConfig {
        batch: Duration::from_secs(1),
        ..WatchConfig::default()
    })
    .await;
    core.fence().await;
    let edited = b"edited, then held";
    edit_outside(&core.path(SEALED), edited);
    let held = HandleHolder::hold(&core.path(SEALED), Share::None);
    core.fence().await;
    // Parked: the row is as it was (neither missing nor a human edit).
    assert_eq!(
        core.row(SEALED).await,
        Some((Some(SEALED_SHA256.to_string()), FileState::Ok))
    );
    assert!(crane_edits_on_disk(&core, "v1.0.0/crane_b.png").is_empty());

    held.release();
    core.fence().await;
    let detail = core.detail(CRANE).await;
    let edits = edits_of(&detail, "v1.0.0/crane_b.png");
    assert_eq!(edits.len(), 1, "{detail}");
    assert_eq!(edits[0]["sha256"], sha256_bytes(edited));
}

// ---------------------------------------------------------------------------------------------
// Once only; missing files; the suite's own moves.
// ---------------------------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread")] // spec: CORE-034, ARCH-079
async fn human_edit_is_recorded_once_across_notify_rescan_and_rebuild() {
    let core = Core::fixture(WatchConfig {
        buffer_bytes: 4096,
        ..WatchConfig::default()
    })
    .await;
    core.fence().await;
    let edited = b"one outside edit";
    edit_outside(&core.path(SEALED), edited);
    core.fence().await;
    let once = |detail: &Value| {
        let edits = edits_of(detail, "v1.0.0/crane_b.png");
        assert_eq!(edits.len(), 1, "{detail}");
        assert_eq!(edits[0]["sha256"], sha256_bytes(edited));
    };
    once(&core.detail(CRANE).await);

    // lil notify.
    let report = core.watch().notify(vec![p(SEALED)], None).await;
    assert_eq!(report.reconciled, [SEALED]);
    once(&core.detail(CRANE).await);

    // An overflow rescan: a burst far larger than the 4 KiB buffer.
    for k in 0..400 {
        write_file(&core.path(&format!("notes/burst/file {k:03}.txt")), b"b");
    }
    core.until("a rescan", || async {
        kinds(&core.published("workspace").await).contains(&"rescan".to_string())
    })
    .await;
    core.fence().await;
    once(&core.detail(CRANE).await);

    // A restart with a damaged index.db: a cold rebuild trusts the manifest's hash, and the
    // background verification finds the file different.
    let index_db = core.open.index.path().expect("an index.db").to_path_buf();
    let core = {
        let ws = core.ws.clone();
        let core = core.reopen_damaged(&index_db).await;
        assert_eq!(core.ws, ws);
        core
    };
    core.until("the verification's decision", || async {
        matches!(core.row(SEALED).await, Some((_, FileState::HumanEdit)))
    })
    .await;
    once(&core.detail(CRANE).await);
    assert_eq!(
        core.row(SEALED).await.and_then(|r| r.0),
        Some(sha256_bytes(edited))
    );
}

impl Core {
    /// Closes the hub, damages `index_db`, and opens the workspace in a new hub.
    async fn reopen_damaged(self, index_db: &Path) -> Core {
        let Core {
            env, ws, cfg, hub, ..
        } = self;
        hub.close_all().await;
        drop(hub);
        write_file(index_db, &[0xAB; 4096]);
        Core::open(env, ws, cfg, FailPoints::none()).await
    }
}

#[tokio::test(flavor = "multi_thread")] // spec: ARCH-079, CORE-038
async fn removed_sealed_file_is_missing_then_recovers() {
    let core = Core::fixture(fast()).await;
    core.fence().await;
    let bytes = std::fs::read(core.path(SEALED)).unwrap();
    delete_outside(&core.path(SEALED));
    core.fence().await;
    let detail = core.detail(CRANE).await;
    assert_eq!(
        Core::state(&detail, "v1.0.0/crane_b.png"),
        "missing",
        "{detail}"
    );
    let events = core.published(&core.asset_topic(CRANE)).await;
    assert!(
        events.contains(&json!({"kind": "missing", "path": "v1.0.0/crane_b.png"})),
        "{events:?}"
    );

    write_file(&core.path(SEALED), &bytes);
    core.fence().await;
    let detail = core.detail(CRANE).await;
    assert_eq!(Core::state(&detail, "v1.0.0/crane_b.png"), "ok", "{detail}");
    assert_eq!(detail["human_edits"], json!([]), "{detail}");
}

#[tokio::test(flavor = "multi_thread")] // spec: ARCH-079, CORE-038
async fn removals_under_a_held_version_lock_wait_for_its_release() {
    let core = Core::fixture(fast()).await;
    let moved = format!("{BASE}/v1.1.0/crane_c.png");
    // The version folder exists first, so the move below is one rename whose two halves come
    // in one batch.
    make_dir(&core.path(&format!("{BASE}/v1.1.0")));
    core.fence().await;
    let guard = core
        .open
        .store
        .version_lock("sketchbook", CRANE)
        .lock_owned()
        .await;
    // What a sign-off does under the lock: first the chosen file into v1.1.0/ (the manifest
    // still lists it in an open run, so on its own the removal would be `missing`) ...
    move_outside(&core.path(CANDIDATE), &core.path(&moved));
    // ... and the batches with that move run while the lock is held (a file written after it,
    // outside the asset, is indexed only once they have): everything in the asset folder waits.
    write_file(&core.path("notes/after the move.txt"), b"marker");
    core.until("the marker indexed", || async {
        core.row("notes/after the move.txt").await.is_some()
    })
    .await;
    assert_eq!(
        core.row(CANDIDATE).await,
        Some((Some(CANDIDATE_SHA256.to_string()), FileState::Ok)),
        "never missing while the sign-off runs"
    );
    assert_eq!(core.row(&moved).await, None, "decided after the sign-off");
    let fence = {
        let core_watch = core.watch().clone();
        let name = "held-lock".to_string();
        write_file(
            &core.ws.join(".lilith").join("fence").join(&name),
            b"held-lock",
        );
        tokio::spawn(async move { core_watch.fence(&name).await })
    };
    // ... then the run selected and the file in `hashes`, still under the lock.
    let text = std::fs::read_to_string(core.path(CRANE_MANIFEST)).unwrap();
    let mut m: Value = serde_json::from_str(&text).unwrap();
    m["candidate_runs"][1]["status"] = json!("selected");
    m["hashes"]["v1.1.0/crane_c.png"] = json!(format!("sha256:{CANDIDATE_SHA256}"));
    write_file(
        &core.path(CRANE_MANIFEST),
        serde_json::to_string_pretty(&m).unwrap().as_bytes(),
    );
    // The removal waits for the lock, so the fence can't return yet.
    assert!(
        !fence.is_finished(),
        "the fence waits for the deferred removal"
    );
    drop(guard);
    tokio::time::timeout(DEADLINE, fence)
        .await
        .expect("the fence returns once the lock is free")
        .unwrap();
    assert_eq!(
        core.row(CANDIDATE).await,
        None,
        "the old path is gone from the index"
    );
    let detail = core.detail(CRANE).await;
    assert_eq!(Core::state(&detail, "v1.1.0/crane_c.png"), "ok", "{detail}");
    let events = core.published(&core.asset_topic(CRANE)).await;
    assert!(
        !kinds(&events).contains(&"missing".to_string()),
        "{events:?}"
    );

    // A removal under an asset whose lock is free is decided at once.
    delete_outside(&core.path(SEALED));
    core.fence().await;
    assert_eq!(
        Core::state(&core.detail(CRANE).await, "v1.0.0/crane_b.png"),
        "missing"
    );
}

// ---------------------------------------------------------------------------------------------
// No watcher.
// ---------------------------------------------------------------------------------------------

#[test] // spec: ARCH-016, ARCH-079, ARCH-083
fn unsupported_watcher_leaves_the_workspace_served() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = env.copy_fixture_workspace("unwatched");
    env.register_workspace(&ws, true);
    let points = failpoints::spec(&[("watch.start", "unsupported")]);
    let _core = CoreFixture::start_with_env(&env, &[(failpoints::ENV, &points)]);
    let mut pipe = RawPipe::connect(&env);
    let hello = pipe.hello(json!({"workspace": env.workspace_id(&ws)}));
    assert_eq!(hello["result"]["status"], "ok", "{hello}");

    let written = pipe.tool_ok(
        "test.store_write",
        json!({"path": "notes/served.txt", "text": "still served", "expect": "new"}),
        Some("unwatched-1"),
    );
    assert_eq!(written["sha256"], sha256_bytes(b"still served"));
    let subscribed = pipe.call(
        "lil/subscribe",
        json!({"topics": ["workspace"], "since_seq": {"workspace": 0}}),
    );
    assert_eq!(subscribed["result"]["status"], "ok", "{subscribed}");
    let unavailable = loop {
        let event = pipe
            .next_event(DEADLINE)
            .expect("a watcher_unavailable event");
        if event["topic"] == "workspace" && event["data"]["kind"] == "watcher_unavailable" {
            break event;
        }
    };
    assert!(
        unavailable["data"]["reason"]
            .as_str()
            .is_some_and(|r| !r.is_empty()),
        "{unavailable}"
    );

    let sealed = file(&ws, SEALED);
    let edited = b"edited without a watcher";
    edit_outside(&sealed, edited);
    let out = env.lil(&["notify", sealed.to_str().unwrap()]);
    assert_eq!(out.code, 0, "{out:?}");
    assert_eq!(out.stdout, "", "{out:?}");
    let detail = pipe.tool_ok(
        "asset.get",
        json!({"project": "sketchbook", "asset_id": CRANE}),
        None,
    );
    let edits = edits_of(&detail, "v1.0.0/crane_b.png");
    assert_eq!(edits.len(), 1, "{detail}");
    assert_eq!(edits[0]["sha256"], sha256_bytes(edited));
}

// ---------------------------------------------------------------------------------------------
// Review fixes: a stale verification, and a lock taken before the open.
// ---------------------------------------------------------------------------------------------

/// The real probe, with one hook: armed on a file, the first `identity` of it after an
/// `open_read` of it (the verification's identity taken after its read) writes `then` there
/// first and answers with the identity from before that write. So the read of the old bytes
/// counts as stable, and the file already holds newer ones when the decision comes.
#[derive(Debug, Default)]
struct SaveAfterRead {
    armed: std::sync::Mutex<Option<(PathBuf, Vec<u8>, bool)>>,
}

impl Probe for SaveAfterRead {
    fn identity(&self, path: &Path) -> std::io::Result<lil_platform::fs::FileIdentity> {
        let before = SystemProbe.identity(path)?;
        let mut armed = self.armed.lock().unwrap();
        if let Some((at, then, read)) = armed.as_ref()
            && *read
            && at == path
        {
            write_file(path, then);
            *armed = None;
        }
        Ok(before)
    }

    fn volume_info(&self, path: &Path) -> std::io::Result<lil_platform::fs::VolumeInfo> {
        SystemProbe.volume_info(path)
    }

    fn open_read(&self, path: &Path) -> std::io::Result<std::fs::File> {
        if let Some((at, _, read)) = self.armed.lock().unwrap().as_mut()
            && at == path
        {
            *read = true;
        }
        SystemProbe.open_read(path)
    }
}

#[tokio::test(flavor = "multi_thread")] // spec: CORE-034, ARCH-079
async fn stale_verification_never_overrides_a_newer_edit() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = canonical(&env.copy_fixture_workspace("stale"));
    let sealed = file(&ws, SEALED);
    // Edit A while no core runs: the cold rebuild trusts the manifest's hash, so the
    // verification reads A and reports it.
    let (a, b) = (
        b"edit A, read by the verification",
        b"edit B, saved right after",
    );
    edit_outside(&sealed, a);

    let probe = Arc::new(SaveAfterRead::default());
    let state = Arc::new(
        lil_core::state::StateDb::open(
            &env.root().join("stale-local").join("state.db"),
            lil_core::state::StateScope::Workspace,
            no_fatal(),
        )
        .unwrap(),
    );
    let clock: Arc<dyn Clock> = FakeClock::new();
    let store = Arc::new(lil_core::store::Store::new(
        ws.clone(),
        state,
        FailPoints::none(),
        clock.clone(),
        Arc::new(SeqIds::new()),
        probe.clone(),
    ));
    let index = Arc::new(lil_core::index::Index::open_in_memory(&ws, probe.clone()).unwrap());
    store.set_sink(index.clone());
    let events = Arc::new(EventBus::new(clock));
    let ws_id = Env::workspace_hash(&std::fs::canonicalize(&ws).unwrap());
    // No folder watch: this test plays the batch itself (`notify`).
    let (_tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let watcher = Watcher::start_from(
        store.clone(),
        index.clone(),
        events,
        ws_id.clone(),
        WatchConfig::default(),
        rx,
    );
    index.start_first();
    index.ready().await;

    *probe.armed.lock().unwrap() = Some((sealed.clone(), b.to_vec(), false));
    let mismatches = index.verify_pending(10_000).await.unwrap();
    let stale: Vec<_> = mismatches
        .iter()
        .filter(|m| m.path.as_str() == SEALED)
        .collect();
    assert_eq!(stale.len(), 1, "{mismatches:?}");
    assert_eq!(stale[0].sha256, sha256_bytes(a), "the verification read A");
    assert_eq!(
        std::fs::read(&sealed).unwrap(),
        b,
        "B was saved after the read"
    );

    // A batch (here `lil notify`) sees B first and records it ...
    watcher.notify(vec![p(SEALED)], None).await;
    // ... then the verification's result about A arrives.
    watcher.mismatches(mismatches).await;

    let detail = asset_detail(&store, &index, &ws_id, "sketchbook", CRANE)
        .await
        .unwrap();
    let detail = serde_json::to_value(detail).unwrap();
    let edits = edits_of(&detail, "v1.0.0/crane_b.png");
    assert_eq!(edits.len(), 1, "only the newer edit: {detail}");
    assert_eq!(edits[0]["sha256"], sha256_bytes(b));
    let row = index.files_of_path(&p(SEALED)).await.unwrap().unwrap();
    assert_eq!(
        row.sha256,
        Some(sha256_bytes(b)),
        "the row holds what the file holds"
    );
    assert_eq!(row.state, FileState::HumanEdit);
    watcher.stop();
}

#[tokio::test(flavor = "multi_thread")] // spec: ARCH-083, CORE-034
async fn index_lock_taken_before_the_open_defers_checkout_writes() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = env.copy_fixture_workspace("lock-first");
    // Git is already working when the workspace opens: no `index.lock` event will come.
    let ops = GitOps::begin(&ws);
    let core = Core::open(env, ws, fast(), FailPoints::none()).await;
    core.fence().await;
    let checked_out = b"v1.0.0 as the checkout writes it";
    ops.write(SEALED, checked_out);
    core.fence().await;
    assert!(
        edits_of(&core.detail(CRANE).await, "v1.0.0/crane_b.png").is_empty(),
        "nothing is decided while git holds index.lock"
    );
    assert!(core.open.store.git_gate().is_busy());

    ops.finish();
    core.until("git_resumed", || async {
        kinds(&core.published("workspace").await).contains(&"git_resumed".to_string())
    })
    .await;
    core.fence().await;
    // The checkout left bytes the manifest doesn't record (the test's checkout didn't update
    // it), so the rescan after git records one human edit, once.
    let edits = edits_of(&core.detail(CRANE).await, "v1.0.0/crane_b.png");
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0]["sha256"], sha256_bytes(checked_out));
    let workspace = kinds(&core.published("workspace").await);
    assert!(
        workspace.contains(&"git_paused".to_string()),
        "{workspace:?}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-031, ARCH-079
async fn a_fence_written_before_the_watch_is_armed_is_handled() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = canonical(&env.make_workspace("early fence"));
    // Written before `Watcher::start`: no event of it ever comes.
    write_file(&ws.join(".lilith").join("fence").join("early"), b"f");
    let (_store, _index, watcher, _events, _ws_id) = bare(&ws).await;
    tokio::time::timeout(Duration::from_secs(30), watcher.fence("early"))
        .await
        .expect("a fence that predates the watch is covered by the first reconcile");
}

// ---------------------------------------------------------------------------------------------
// Ruling Q32: files added to a sealed version.
// ---------------------------------------------------------------------------------------------

/// The crane's v1.0.0 ref, as `asset.get` gives it.
fn crane_ref(detail: &Value) -> String {
    detail["versions"][0]["ref"].as_str().unwrap().to_string()
}

#[tokio::test(flavor = "multi_thread")] // spec: CORE-026, ARCH-042, ARCH-079
async fn os_metadata_in_a_sealed_version_is_ignored() {
    let core = Core::fixture(fast()).await;
    core.fence().await;
    let before = core.detail(CRANE).await;
    for name in ["Thumbs.db", "desktop.ini", ".DS_Store"] {
        write_file(&core.path(&format!("{BASE}/v1.0.0/{name}")), b"os metadata");
    }
    core.fence().await;
    // `lil notify` of them changes nothing either.
    let notified = core
        .watch()
        .notify(vec![p(&format!("{BASE}/v1.0.0/Thumbs.db"))], None)
        .await;
    assert!(notified.ignored.is_empty(), "{notified:?}");

    let after = core.detail(CRANE).await;
    assert_eq!(crane_ref(&after), crane_ref(&before), "{after}");
    assert_eq!(after["human_edits"], before["human_edits"], "{after}");
    assert_eq!(after["files"], before["files"], "never indexed: {after}");
    for name in ["Thumbs.db", "desktop.ini", ".DS_Store"] {
        assert!(
            core.row(&format!("{BASE}/v1.0.0/{name}")).await.is_none(),
            "{name} has an index row"
        );
    }
    let events = core.published(&core.asset_topic(CRANE)).await;
    assert!(
        !kinds(&events).contains(&"human_edit".to_string()),
        "{events:?}"
    );
}

#[tokio::test(flavor = "multi_thread")] // spec: CORE-026, CORE-034, ARCH-042, ARCH-079
async fn a_file_dropped_into_a_sealed_version_is_a_human_edit() {
    let core = Core::fixture(fast()).await;
    core.fence().await;
    let before = core.detail(CRANE).await;
    let extra = format!("{BASE}/v1.0.0/extra.png");
    write_file(&core.path(&extra), b"dropped in by hand");
    core.fence().await;

    let after = core.detail(CRANE).await;
    // The version's identity doesn't move.
    assert_eq!(crane_ref(&after), crane_ref(&before), "{after}");
    assert_eq!(
        edits_of(&after, "v1.0.0/extra.png"),
        [
            json!({"path": "v1.0.0/extra.png", "sha256": sha256_bytes(b"dropped in by hand"),
                "previous_sha256": "", "date": TODAY})
        ],
        "{after}"
    );
    assert_eq!(Core::state(&after, "v1.0.0/extra.png"), "human_edit");
    let events = core.published(&core.asset_topic(CRANE)).await;
    let flagged: Vec<&Value> = events
        .iter()
        .filter(|e| e["kind"] == "human_edit" && e["path"] == "v1.0.0/extra.png")
        .collect();
    assert_eq!(flagged.len(), 1, "{events:?}");
    assert_eq!(flagged[0]["previous_sha256"], "", "{events:?}");
    // Seen again (`lil notify`), it is recorded once; the file itself is never touched.
    core.watch().notify(vec![p(&extra)], None).await;
    let again = core.detail(CRANE).await;
    assert_eq!(edits_of(&again, "v1.0.0/extra.png").len(), 1, "{again}");
    assert_eq!(
        std::fs::read(core.path(&extra)).unwrap(),
        b"dropped in by hand"
    );
    // The snapshot itself is no outside addition.
    assert!(edits_of(&again, "v1.0.0/manifest.snapshot.json").is_empty());
}

#[tokio::test(flavor = "multi_thread")] // spec: CORE-034, ARCH-079
async fn a_metadata_only_change_keeps_the_verifications_result() {
    // The staleness check compares the skip key (size, last write, ChangeTime), not the whole
    // identity: an attribute or file-id difference alone (a FAT volume, Explorer setting the
    // archive bit) never hides the verification's human edit.
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = canonical(&env.copy_fixture_workspace("metadata"));
    let sealed = file(&ws, SEALED);
    let edit = b"edited while no core ran";
    edit_outside(&sealed, edit);
    let state = Arc::new(
        lil_core::state::StateDb::open(
            &env.root().join("metadata-local").join("state.db"),
            lil_core::state::StateScope::Workspace,
            no_fatal(),
        )
        .unwrap(),
    );
    let clock: Arc<dyn Clock> = FakeClock::new();
    let probe: Arc<dyn Probe> = Arc::new(SystemProbe);
    let store = Arc::new(lil_core::store::Store::new(
        ws.clone(),
        state,
        FailPoints::none(),
        clock.clone(),
        Arc::new(SeqIds::new()),
        probe.clone(),
    ));
    let index = Arc::new(lil_core::index::Index::open_in_memory(&ws, probe).unwrap());
    store.set_sink(index.clone());
    let events = Arc::new(EventBus::new(clock));
    let ws_id = Env::workspace_hash(&std::fs::canonicalize(&ws).unwrap());
    let (_tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let watcher = Watcher::start_from(
        store.clone(),
        index.clone(),
        events,
        ws_id.clone(),
        WatchConfig::default(),
        rx,
    );
    index.start_first();
    index.ready().await;

    let mut mismatches = index.verify_pending(10_000).await.unwrap();
    let found = mismatches
        .iter_mut()
        .find(|m| m.path.as_str() == SEALED)
        .unwrap_or_else(|| panic!("{SEALED} isn't reported"));
    assert_eq!(found.sha256, sha256_bytes(edit));
    // What the file reports now differs from the read's identity only outside the skip key.
    found.identity.attributes ^= 0x20;
    found.identity.file_id = Some([7; 16]);
    watcher.mismatches(mismatches).await;

    let detail = asset_detail(&store, &index, &ws_id, "sketchbook", CRANE)
        .await
        .unwrap();
    let detail = serde_json::to_value(detail).unwrap();
    let edits = edits_of(&detail, "v1.0.0/crane_b.png");
    assert_eq!(edits.len(), 1, "the human edit is recorded: {detail}");
    assert_eq!(edits[0]["sha256"], sha256_bytes(edit));
    assert_eq!(edits[0]["previous_sha256"], SEALED_SHA256);
    watcher.stop();
}

#[tokio::test(flavor = "multi_thread")] // spec: ARCH-083
async fn a_gitdir_file_points_the_git_watch_at_the_real_git_folder() {
    // Minor 1 of the plan-2b review: in a linked worktree (or a submodule, or
    // `--separate-git-dir`) `.git` is a `gitdir:` file, and git's `index.lock` and `HEAD` are
    // in the folder it names, outside the workspace's own watch.
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = env.copy_fixture_workspace("worktree");
    let real = canonical(&env.root().join("ws-worktree"))
        .parent()
        .unwrap()
        .join("main-repo")
        .join(".git")
        .join("worktrees")
        .join("ws");
    write_file(&real.join("HEAD"), b"ref: refs/heads/main\n");
    write_file(
        &ws.join(".git"),
        format!("gitdir: {}\n", real.display()).as_bytes(),
    );
    let core = Core::open(env, ws, fast(), FailPoints::none()).await;
    assert_eq!(core.open.store.git_gate().git_dir(), real);
    core.fence().await;
    assert!(!kinds(&core.published("workspace").await).contains(&"git_paused".to_string()));

    // `HEAD` moves in the real git folder (a checkout in the worktree): git is working.
    write_file(&real.join("HEAD"), b"ref: refs/heads/topic\n");
    core.until("git_paused after HEAD moved", || async {
        kinds(&core.published("workspace").await).contains(&"git_paused".to_string())
    })
    .await;
    // Its `index.lock` holds writes back, with or without the watcher's flag.
    write_file(&real.join("index.lock"), b"");
    assert!(core.open.store.git_gate().lock_exists());
    move_outside(&real.join("index.lock"), &real.join("index"));
    core.until("git_resumed once git is quiet", || async {
        kinds(&core.published("workspace").await).contains(&"git_resumed".to_string())
    })
    .await;
    assert!(!core.open.store.git_gate().is_busy());
}

// ---------------------------------------------------------------------------------------------
// Agent edits (CORE-034, ARCH-103; P4b-R16).
// ---------------------------------------------------------------------------------------------

fn actor(kind: lil_schema::ActorKind, session_id: Option<&str>) -> lil_schema::Actor {
    lil_schema::Actor {
        kind,
        task_id: None,
        conversation_id: None,
        session_id: session_id.map(str::to_string),
    }
}

/// An agent's edit the watcher saw first (as a human edit, with no actor) becomes the agent's
/// when the agent reports it; from then on it stays the agent's edit, recorded once, and the
/// file is never overwritten.
#[tokio::test(flavor = "multi_thread")] // spec: CORE-034, ARCH-079, ARCH-103
async fn an_agent_edit_is_never_overwritten() {
    use lil_schema::ActorKind;
    let core = Core::fixture(fast()).await;
    core.fence().await;
    let edited = b"written by an agent's Edit tool";
    edit_outside(&core.path(CANDIDATE), edited);
    core.fence().await;
    let only = |detail: &Value| {
        let edits = edits_of(detail, "candidates/r_20261003_1400/crane_c.png");
        assert_eq!(edits.len(), 1, "{detail}");
        assert_eq!(edits[0]["sha256"], sha256_bytes(edited), "{detail}");
        edits[0].clone()
    };
    let seen = only(&core.detail(CRANE).await);
    assert!(
        seen.get("actor").is_none(),
        "the watcher knows no actor: {seen}"
    );

    // The agent's report (the hook's `lil notify --by claude_code`) names it.
    let agent = actor(ActorKind::ClaudeCode, Some("s1"));
    let report = core
        .watch()
        .notify(vec![p(CANDIDATE)], Some(agent.clone()))
        .await;
    assert_eq!(report.reconciled, [CANDIDATE]);
    let claimed = only(&core.detail(CRANE).await);
    assert_eq!(claimed["actor"], agent.to_value(), "{claimed}");
    assert!(claimed.get("relabelled").is_none(), "{claimed}");
    // Fix round 1, M1: the claim tells the asset's views that its manifest changed.
    let asset_events = core.published(&core.asset_topic(CRANE)).await;
    assert!(
        kinds(&asset_events).contains(&"manifest".to_string()),
        "{asset_events:?}"
    );

    // Reported again as someone's own, or seen again by the watcher: still the agent's.
    core.watch()
        .notify(vec![p(CANDIDATE)], Some(actor(ActorKind::Cli, None)))
        .await;
    core.watch().notify(vec![p(CANDIDATE)], None).await;
    core.fence().await;
    assert_eq!(only(&core.detail(CRANE).await), claimed);
    assert_eq!(
        core.row(CANDIDATE).await,
        Some((Some(sha256_bytes(edited)), FileState::HumanEdit))
    );

    // Never overwritten: a write that expects the recorded content is refused.
    let refused = core
        .open
        .store
        .write(
            &p(CANDIDATE),
            b"the core's".to_vec(),
            Expect::Hash(CANDIDATE_SHA256.into()),
            Writer::Other,
        )
        .await;
    assert!(
        matches!(refused, Err(StoreError::HashConflict { .. })),
        "{refused:?}"
    );
    assert_eq!(std::fs::read(core.path(CANDIDATE)).unwrap(), edited);
}

// ---------------------------------------------------------------------------------------------
// Task 15, fix round 1: a report's actor survives every deferral (I1); a claim is bounded (I2).
// ---------------------------------------------------------------------------------------------

/// The candidate's path inside the crane's folder, as `human_edits` names it.
const CANDIDATE_INSIDE: &str = "candidates/r_20261003_1400/crane_c.png";

impl Core {
    /// The `human_edits` entries of `inside` (crane-relative), read from disk.
    fn crane_edits(&self, inside: &str) -> Vec<Value> {
        crane_edits_on_disk(self, inside)
    }

    /// Waits until `notes/<name>` (written now) is indexed: every batch before it has run.
    async fn marker(&self, name: &str) {
        let rel = format!("notes/{name}");
        write_file(&self.path(&rel), name.as_bytes());
        self.until("the marker indexed", || async {
            self.row(&rel).await.is_some()
        })
        .await;
    }
}

fn agent() -> lil_schema::Actor {
    actor(lil_schema::ActorKind::ClaudeCode, Some("s-agent"))
}

/// I1: an agent's report made while git works (its path deferred to the post-git rescan, as
/// the watcher's own batch is) is recorded with the agent's actor once the pause ends.
#[tokio::test(flavor = "multi_thread")] // spec: CORE-034, ARCH-083, ARCH-103
async fn a_reported_actor_survives_the_git_pause() {
    let core = Core::fixture(fast()).await;
    core.fence().await;
    let ops = GitOps::begin(&core.ws);
    core.fence().await;
    assert!(core.open.store.git_gate().is_busy());
    let edited = b"written by an agent while git works";
    edit_outside(&core.path(CANDIDATE), edited);
    core.fence().await;
    let report = core.watch().notify(vec![p(CANDIDATE)], Some(agent())).await;
    assert_eq!(report.reconciled, [CANDIDATE]);
    assert!(core.crane_edits(CANDIDATE_INSIDE).is_empty(), "deferred");
    ops.finish();
    core.until("git resumed", || async {
        kinds(&core.published("workspace").await).contains(&"git_resumed".to_string())
    })
    .await;
    core.fence().await;
    let edits = core.crane_edits(CANDIDATE_INSIDE);
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0]["sha256"], sha256_bytes(edited));
    assert_eq!(edits[0]["actor"], agent().to_value(), "{edits:?}");
}

/// I1: an agent's report of a path under a held version lock (a sign-off between its seal and
/// its Record stage) is decided after the lock, with the agent's actor.
#[tokio::test(flavor = "multi_thread")] // spec: CORE-034, ARCH-079, ARCH-103
async fn a_reported_actor_survives_a_held_version_lock() {
    let core = Core::fixture(fast()).await;
    core.fence().await;
    let guard = core
        .open
        .store
        .version_lock("sketchbook", CRANE)
        .lock_owned()
        .await;
    let edited = b"written by an agent during a sign-off";
    edit_outside(&core.path(CANDIDATE), edited);
    // The watcher's own batch defers the path too, with no actor.
    core.marker("after the edit.txt").await;
    core.watch().notify(vec![p(CANDIDATE)], Some(agent())).await;
    assert!(core.crane_edits(CANDIDATE_INSIDE).is_empty(), "deferred");
    drop(guard);
    core.fence().await;
    let edits = core.crane_edits(CANDIDATE_INSIDE);
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0]["sha256"], sha256_bytes(edited));
    assert_eq!(edits[0]["actor"], agent().to_value(), "{edits:?}");
}

/// I1: an agent's report of a file still locked by its writer parks the read; the decision
/// once the file is free (by a later batch, with no report) records the agent's actor.
#[tokio::test(flavor = "multi_thread")] // spec: CORE-034, ARCH-079, ARCH-103
async fn a_reported_actor_survives_a_parked_read() {
    // A long batch window, so the handle is surely taken before a batch reads the file.
    let core = Core::fixture(WatchConfig {
        batch: Duration::from_secs(1),
        ..WatchConfig::default()
    })
    .await;
    core.fence().await;
    let edited = b"written by an agent, still held";
    edit_outside(&core.path(CANDIDATE), edited);
    let held = HandleHolder::hold(&core.path(CANDIDATE), Share::None);
    core.watch().notify(vec![p(CANDIDATE)], Some(agent())).await;
    core.fence().await;
    assert!(core.crane_edits(CANDIDATE_INSIDE).is_empty(), "parked");
    held.release();
    core.fence().await;
    let edits = core.crane_edits(CANDIDATE_INSIDE);
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0]["sha256"], sha256_bytes(edited));
    assert_eq!(edits[0]["actor"], agent().to_value(), "{edits:?}");
}

/// I2 (the review's probe 3): your edit of a sealed file, recorded by the watcher, stays yours
/// when an agent reports the path after the claim window; only your click relabels it.
#[tokio::test(flavor = "multi_thread")] // spec: CORE-034, ARCH-103
async fn a_late_agent_report_leaves_a_hand_edit_human() {
    let core = Core::fixture(fast()).await;
    core.fence().await;
    let edited = b"your edit of the sealed file";
    edit_outside(&core.path(SEALED), edited);
    core.fence().await;
    assert!(
        core.crane_edits("v1.0.0/crane_b.png")[0]
            .get("actor")
            .is_none()
    );
    core.clock.advance(CLAIM_WINDOW + Duration::from_secs(1));
    core.watch().notify(vec![p(SEALED)], Some(agent())).await;
    core.fence().await;
    let edits = core.crane_edits("v1.0.0/crane_b.png");
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert!(edits[0].get("actor").is_none(), "still yours: {edits:?}");
}

/// I2: an agent's report inside the claim window claims the edit the watcher recorded first.
#[tokio::test(flavor = "multi_thread")] // spec: CORE-034, ARCH-103
async fn an_agent_report_inside_the_window_claims_the_edit() {
    let core = Core::fixture(fast()).await;
    core.fence().await;
    let edited = b"written by an agent, seen first by the watcher";
    edit_outside(&core.path(CANDIDATE), edited);
    core.fence().await;
    assert!(core.crane_edits(CANDIDATE_INSIDE)[0].get("actor").is_none());
    core.clock.advance(CLAIM_WINDOW - Duration::from_secs(1));
    core.watch().notify(vec![p(CANDIDATE)], Some(agent())).await;
    let edits = core.crane_edits(CANDIDATE_INSIDE);
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0]["actor"], agent().to_value(), "{edits:?}");
}

/// What the route is told of `core.record_failed`: the operation's key, and how it went.
#[derive(Default)]
struct Records(Mutex<Vec<(String, &'static str)>>);

impl Records {
    fn add(&self, code: &CodeSpec, op: Op<'_>, subject: &str, how: &'static str) {
        if code.code == "core.record_failed" {
            self.0.lock().unwrap().push((op.key(subject), how));
        }
    }

    /// How each run of the operation `id` went since the last look, and their keys.
    fn take(&self, id: &str) -> (Vec<&'static str>, Vec<String>) {
        let mut told = self.0.lock().unwrap();
        let (these, rest) = told
            .drain(..)
            .partition(|(key, _)| key.starts_with(&format!("{id}:")));
        *told = rest;
        let these: Vec<(String, &'static str)> = these;
        these.into_iter().map(|(key, how)| (how, key)).unzip()
    }
}

impl Reporter for Records {
    fn report(
        &self,
        code: &CodeSpec,
        _component: PlaceComponent,
        subject: &str,
        op: Op<'_>,
        _message: &str,
        _data: Value,
    ) {
        self.add(code, op, subject, "failed");
    }

    fn pass(&self, code: &CodeSpec, _component: PlaceComponent, subject: &str, op: Op<'_>) {
        self.add(code, op, subject, "ran");
    }

    fn settle(&self, code: &CodeSpec, _component: PlaceComponent, subject: &str, op: Op<'_>) {
        self.add(code, op, subject, "settled");
    }
}

/// An outside edit, or the agent that made it, that can't be written to its asset's manifest is
/// reported, and the edit written later settles the report about that file.
#[tokio::test(flavor = "multi_thread")] // spec: CORE-034, QA-106, QA-114
async fn an_outside_edit_that_cant_be_recorded_is_reported() {
    let (fp, refuse) = (FailPoints::none(), Arc::new(AtomicBool::new(false)));
    let refused = refuse.clone();
    fp.on(
        "store.replace",
        Box::new(move || match refused.load(Ordering::SeqCst) {
            true => Err(std::io::Error::other("fail point store.replace: test")),
            false => Ok(()),
        }),
    );
    let env = TestEnv::new();
    let ws = env.copy_fixture_workspace("watch");
    let core = Core::open(env, ws, fast(), fp).await;
    let records = Arc::new(Records::default());
    core.events
        .set_reporter(&(records.clone() as Arc<dyn Reporter>));
    core.fence().await;

    refuse.store(true, Ordering::SeqCst);
    edit_outside(&core.path(CANDIDATE), b"an edit that can't be written down");
    core.fence().await;
    assert!(core.crane_edits(CANDIDATE_INSIDE).is_empty());
    let (how, failed) = records.take("watch.record_edit");
    assert!(
        !how.is_empty() && how.iter().all(|h| *h == "failed"),
        "{how:?}"
    );

    refuse.store(false, Ordering::SeqCst);
    edit_outside(&core.path(CANDIDATE), b"an edit that can");
    core.fence().await;
    assert_eq!(core.crane_edits(CANDIDATE_INSIDE).len(), 1);
    let (how, settled) = records.take("watch.record_edit");
    assert_eq!(how, ["settled"]);
    assert_eq!(settled[0], failed[0], "the same file's key");

    refuse.store(true, Ordering::SeqCst);
    core.watch().notify(vec![p(CANDIDATE)], Some(agent())).await;
    assert_eq!(records.take("watch.record_author").0, ["failed"]);
    refuse.store(false, Ordering::SeqCst);
    core.watch().notify(vec![p(CANDIDATE)], Some(agent())).await;
    assert_eq!(records.take("watch.record_author").0, ["ran"]);
}

/// I2: a claim needs the entry's hash to be the file's current one: an earlier edit of the file
/// is never claimed by a report of its newer content.
#[tokio::test(flavor = "multi_thread")] // spec: CORE-034, ARCH-103
async fn a_claim_needs_the_current_hash() {
    let core = Core::fixture(fast()).await;
    core.fence().await;
    let (first, second) = (
        b"your edit".as_slice(),
        b"the agent's later edit".as_slice(),
    );
    edit_outside(&core.path(CANDIDATE), first);
    core.fence().await;
    edit_outside(&core.path(CANDIDATE), second);
    core.watch().notify(vec![p(CANDIDATE)], Some(agent())).await;
    core.fence().await;
    let edits = core.crane_edits(CANDIDATE_INSIDE);
    assert_eq!(edits.len(), 2, "{edits:?}");
    assert_eq!(edits[0]["sha256"], sha256_bytes(first));
    assert!(
        edits[0].get("actor").is_none(),
        "yours stays yours: {edits:?}"
    );
    assert_eq!(edits[1]["sha256"], sha256_bytes(second));
    assert_eq!(edits[1]["actor"], agent().to_value(), "{edits:?}");
}

/// I2, M4: a `cli` or app report never claims an entry; inside the window the first agent claim
/// wins, and a later one doesn't change it.
#[tokio::test(flavor = "multi_thread")] // spec: CORE-034, ARCH-103
async fn cli_and_app_reports_never_claim() {
    use lil_schema::ActorKind;
    let core = Core::fixture(fast()).await;
    core.fence().await;
    let edited = b"recorded by the watcher first";
    edit_outside(&core.path(CANDIDATE), edited);
    core.fence().await;
    for kind in [ActorKind::Cli, ActorKind::Owner, ActorKind::Core] {
        core.watch()
            .notify(vec![p(CANDIDATE)], Some(actor(kind.clone(), None)))
            .await;
        let edits = core.crane_edits(CANDIDATE_INSIDE);
        assert!(edits[0].get("actor").is_none(), "{kind:?}: {edits:?}");
    }
    let tether = actor(ActorKind::Tether, None);
    core.watch()
        .notify(vec![p(CANDIDATE)], Some(tether.clone()))
        .await;
    core.watch().notify(vec![p(CANDIDATE)], Some(agent())).await;
    let edits = core.crane_edits(CANDIDATE_INSIDE);
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0]["actor"], tether.to_value(), "{edits:?}");
}

// ---------------------------------------------------------------------------------------------
// Task 15, fix round 2: a deferred claim's window counts to the report (N1); a read parked
// inside a deferred reconcile keeps its reporter (N2).
// ---------------------------------------------------------------------------------------------

/// N1 (the re-review's probe 4): the watcher records an agent's write; git starts; the agent's
/// report comes 1 s later and is deferred; the pause lasts past the window. The claim is
/// measured at the report, so the edit becomes the agent's once the pause ends.
#[tokio::test(flavor = "multi_thread")] // spec: CORE-034, ARCH-083, ARCH-103
async fn a_deferred_claim_counts_the_window_to_the_report() {
    let core = Core::fixture(fast()).await;
    core.fence().await;
    let edited = b"written by an agent just before git started";
    edit_outside(&core.path(CANDIDATE), edited);
    core.fence().await;
    assert!(core.crane_edits(CANDIDATE_INSIDE)[0].get("actor").is_none());
    let ops = GitOps::begin(&core.ws);
    core.fence().await;
    assert!(core.open.store.git_gate().is_busy());
    core.clock.advance(Duration::from_secs(1));
    core.watch().notify(vec![p(CANDIDATE)], Some(agent())).await;
    core.clock.advance(Duration::from_secs(20));
    ops.finish();
    core.until("git resumed", || async {
        kinds(&core.published("workspace").await).contains(&"git_resumed".to_string())
    })
    .await;
    core.fence().await;
    let edits = core.crane_edits(CANDIDATE_INSIDE);
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0]["sha256"], sha256_bytes(edited));
    assert_eq!(edits[0]["actor"], agent().to_value(), "{edits:?}");
}

/// N2: an agent's report waits for a held version lock; when the lock goes, the deferred
/// reconcile finds the file still held by its writer and parks the read. The decision once the
/// file is free still records the agent's actor.
#[tokio::test(flavor = "multi_thread")] // spec: CORE-034, ARCH-079, ARCH-103
async fn a_read_parked_in_a_deferred_reconcile_keeps_its_reporter() {
    let core = Core::fixture(WatchConfig {
        batch: Duration::from_secs(1),
        ..WatchConfig::default()
    })
    .await;
    core.fence().await;
    let guard = core
        .open
        .store
        .version_lock("sketchbook", CRANE)
        .lock_owned()
        .await;
    let edited = b"written by an agent, held through a sign-off";
    edit_outside(&core.path(CANDIDATE), edited);
    let held = HandleHolder::hold(&core.path(CANDIDATE), Share::None);
    core.watch().notify(vec![p(CANDIDATE)], Some(agent())).await;
    core.marker("during the lock.txt").await;
    drop(guard);
    // The deferred reconcile runs (and parks the read) before the fence returns.
    core.fence().await;
    assert!(core.crane_edits(CANDIDATE_INSIDE).is_empty(), "parked");
    held.release();
    core.fence().await;
    let edits = core.crane_edits(CANDIDATE_INSIDE);
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0]["sha256"], sha256_bytes(edited));
    assert_eq!(edits[0]["actor"], agent().to_value(), "{edits:?}");
}

// ---------------------------------------------------------------------------------------------
// Task 15, audit fix round 1: only a file's own report attributes it (M1, L2); a parked read
// the index gives up on loses its reporter (L1).
// ---------------------------------------------------------------------------------------------

/// The crane's asset folder.
const CRANE_FOLDER: &str = "projects/sketchbook/assets/chr_paper_crane";

/// M1, L2 (the audit's probe 3): while git works, the agent reports its file and `lil` reports
/// the asset's folder; after the pause only the file's own reporter counts.
#[tokio::test(flavor = "multi_thread")] // spec: CORE-034, ARCH-083, ARCH-103
async fn after_a_deferral_only_the_files_own_reporter_counts() {
    use lil_schema::ActorKind;
    let core = Core::fixture(fast()).await;
    core.fence().await;
    let ops = GitOps::begin(&core.ws);
    core.fence().await;
    let edited = b"written by an agent while git works, then the folder reported";
    edit_outside(&core.path(CANDIDATE), edited);
    core.fence().await;
    core.watch().notify(vec![p(CANDIDATE)], Some(agent())).await;
    core.watch()
        .notify(vec![p(CRANE_FOLDER)], Some(actor(ActorKind::Cli, None)))
        .await;
    ops.finish();
    core.until("git resumed", || async {
        kinds(&core.published("workspace").await).contains(&"git_resumed".to_string())
    })
    .await;
    core.fence().await;
    let edits = core.crane_edits(CANDIDATE_INSIDE);
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0]["actor"], agent().to_value(), "{edits:?}");
}

/// M1: a folder report deferred by git attributes nothing in the folder once the pause ends.
#[tokio::test(flavor = "multi_thread")] // spec: CORE-034, ARCH-083, ARCH-103
async fn a_git_deferred_folder_report_attributes_nothing() {
    let core = Core::fixture(fast()).await;
    core.fence().await;
    let ops = GitOps::begin(&core.ws);
    core.fence().await;
    let edited = b"your edit while git works";
    edit_outside(&core.path(CANDIDATE), edited);
    core.fence().await;
    core.watch()
        .notify(vec![p(CRANE_FOLDER)], Some(agent()))
        .await;
    ops.finish();
    core.until("git resumed", || async {
        kinds(&core.published("workspace").await).contains(&"git_resumed".to_string())
    })
    .await;
    core.fence().await;
    let edits = core.crane_edits(CANDIDATE_INSIDE);
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0]["sha256"], sha256_bytes(edited));
    assert!(edits[0].get("actor").is_none(), "still yours: {edits:?}");
}

/// L1 (the audit's probe 2): an agent's report parks a read the writer still holds; the index
/// gives up on it after its re-checks; then you edit the file. Your edit stays yours: the
/// reporter went with the given-up read.
#[tokio::test(flavor = "multi_thread")] // spec: CORE-034, ARCH-079
async fn a_given_up_parked_read_drops_its_reporter() {
    // A batch window longer than the test: only the reports below reconcile anything.
    let core = Core::fixture(WatchConfig {
        batch: Duration::from_secs(120),
        ..WatchConfig::default()
    })
    .await;
    edit_outside(&core.path(CANDIDATE), b"written by an agent, held");
    let held = HandleHolder::hold(&core.path(CANDIDATE), Share::None);
    // The report parks the read and re-checks it once.
    core.watch().notify(vec![p(CANDIDATE)], Some(agent())).await;
    // The background tick re-checks it when due, until the index gives up (a batch's
    // re-checks don't count). Times far apart: every re-check is due.
    let parked = core.open.index.now();
    for k in 1..=lil_core::index::PARKED_RETRIES {
        core.watch()
            .retry_parked_due(parked + Duration::from_secs(100 * u64::from(k)))
            .await;
    }
    held.release();
    core.clock.advance(Duration::from_secs(3600));
    let yours = b"your edit, an hour later";
    edit_outside(&core.path(CANDIDATE), yours);
    core.watch().notify(vec![p(CANDIDATE)], None).await;
    let edits = core.crane_edits(CANDIDATE_INSIDE);
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert_eq!(edits[0]["sha256"], sha256_bytes(yours));
    assert!(edits[0].get("actor").is_none(), "still yours: {edits:?}");
}

// ---------------------------------------------------------------------------------------------
// Instruction-file names (CORE-040; P4b-R29).
// ---------------------------------------------------------------------------------------------

/// The `instruction_file` events published on `workspace` so far, as `(path, change)`.
async fn instruction_events(core: &Core) -> Vec<(String, String)> {
    core.published("workspace")
        .await
        .into_iter()
        .filter(|e| e["kind"] == "instruction_file")
        .map(|e| {
            (
                e["path"].as_str().unwrap_or_default().to_string(),
                e["change"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect()
}

/// An outside change to an instruction-named path is published on `workspace` as
/// `{kind: "instruction_file", path, change}`; the suite's own write of one, a path in `.git/`
/// and any other file are not.
#[tokio::test(flavor = "multi_thread")] // spec: CORE-040
async fn the_watcher_reports_an_outside_change_to_one() {
    let core = Core::fixture(fast()).await;
    core.fence().await;
    write_file(&core.path("CLAUDE.md"), b"# outside\n");
    write_file(&core.path("notes/.claude/settings.json"), b"{}\n");
    write_file(&core.path("notes/plain.md"), b"plain\n");
    write_file(&core.path(".git/CLAUDE.md"), b"# git's\n");
    core.fence().await;
    let seen = instruction_events(&core).await;
    for path in ["CLAUDE.md", "notes/.claude/settings.json"] {
        assert!(
            seen.iter().any(|(p, c)| p == path && c == "created"),
            "{path}: {seen:?}"
        );
    }
    assert!(
        seen.iter()
            .all(|(p, _)| p == "CLAUDE.md" || p == "notes/.claude/settings.json"),
        "{seen:?}"
    );

    edit_outside(&core.path("CLAUDE.md"), b"# edited outside\n");
    core.fence().await;
    let seen = instruction_events(&core).await;
    assert!(
        seen.iter()
            .any(|(p, c)| p == "CLAUDE.md" && c == "modified"),
        "{seen:?}"
    );

    delete_outside(&core.path("notes/.claude/settings.json"));
    core.fence().await;
    let seen = instruction_events(&core).await;
    assert!(
        seen.iter()
            .any(|(p, c)| p == "notes/.claude/settings.json" && c == "deleted"),
        "{seen:?}"
    );

    // Your own write through the store is no outside change.
    let before = instruction_events(&core).await.len();
    core.open
        .store
        .write(
            &p("notes/AGENTS.md"),
            b"# mine\n".to_vec(),
            Expect::New,
            lil_core::store::Writer::Owner,
        )
        .await
        .expect("your own write");
    core.fence().await;
    let seen = instruction_events(&core).await;
    assert_eq!(seen.len(), before, "{seen:?}");
}

/// A store write the index hasn't heard of yet (here a store without the index as its sink,
/// as after a restart that recovered a write the index never saw) reaches the watcher's
/// reconcile as a change; the hash the store accepts as its own keeps it from being announced
/// as an instruction-file change (M-3).
#[tokio::test(flavor = "multi_thread")] // spec: CORE-040
async fn an_own_write_the_index_has_not_seen_is_not_announced() {
    let core = Core::fixture(fast()).await;
    core.fence().await;
    let before = instruction_events(&core).await.len();
    let unsunk = lil_core::store::Store::new(
        core.open.store.root().to_path_buf(),
        core.open.state.clone(),
        FailPoints::none(),
        core.clock.clone(),
        Arc::new(SeqIds::new()),
        Arc::new(SystemProbe),
    );
    unsunk
        .write(
            &p("notes/AGENTS.md"),
            b"# mine, unseen\n".to_vec(),
            Expect::New,
            Writer::Owner,
        )
        .await
        .expect("your own write");
    core.fence().await;
    let seen = instruction_events(&core).await;
    assert_eq!(seen.len(), before, "{seen:?}");
    // An outside edit afterwards is announced.
    edit_outside(&core.path("notes/AGENTS.md"), b"# edited outside\n");
    core.fence().await;
    let seen = instruction_events(&core).await;
    assert!(
        seen.iter()
            .any(|(p, c)| p == "notes/AGENTS.md" && c == "modified"),
        "{seen:?}"
    );
}
