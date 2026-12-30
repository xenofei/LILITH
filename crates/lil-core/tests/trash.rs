//! Trash and retention (ARCH-058, CORE-026, CORE-032, CORE-037, CORE-110): trash entries
//! with restore records, restores that refuse an occupied path and re-seal version files, the
//! 30-day purge (read-only payloads included), rejected runs moved to trash 90 days after
//! sign-off unless pinned, the CORE-110 hard-delete scan, the trash tools, and maintenance at
//! workspace open and every 24 hours. Plan 4b (Task 11; CORE-157, CORE-037, ARCH-125): the
//! whole-asset trash, `asset.trash`, which asks every caller and is refused while the asset is
//! in use, and `trash.restore {to}`, through an in-process dispatcher with the confirmations'
//! stage, over the pipe of an in-process core with the `ui:test` app, and a real core killed at
//! the fail point `store.after_asset_trash`.
//!
//! Every test runs on a `FakeClock` (and tokio's paused clock where the store retries), so the
//! 30- and 90-day purges pass without real sleeps (QA-031). Fixture files are made with
//! `lil_testkit::files::write_file`; the one outside step that clears a read-only bit carries
//! its own allowance.
//!
//! The tests are in `trash/`, one file per subject. This file holds the fixtures and the helpers
//! that more than one of them uses.

#[path = "trash/hard_deletes.rs"]
mod hard_deletes;
#[path = "trash/pipe.rs"]
mod pipe;
#[path = "trash/rejected_runs.rs"]
mod rejected_runs;
#[path = "trash/restore.rs"]
mod restore;
#[path = "trash/restore_to.rs"]
mod restore_to;
#[path = "trash/tools.rs"]
mod tools;
#[path = "trash/whole_asset.rs"]
mod whole_asset;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use lil_core::confirm::{
    AgentConfirm, Confirm, ListState, McpConfirmation, NoNotificationPath, UiPresence,
};
use lil_core::events::{EventBus, SnapshotProvider};
use lil_core::identity::TrustedDirs;
use lil_core::index::Scope as IndexScope;
use lil_core::session::Session;
use lil_core::state::{StateDb, StateRegistry, StateScope};
use lil_core::store::{
    ASSET_TRASH_REASON, FailPoints, PurgedAsset, SealRequest, Store, StoreError, TRASH_KEEP_DAYS,
    TrashRecord, Writer, WsPath,
};
use lil_core::tools::{
    AssetServices, AssetSnapshots, AssetUse, Dispatcher, InUse, PipelineHooks, TestGates,
    core_registry,
};
use lil_core::workspace::{OpenWorkspace, WorkspaceHub, WorkspaceRef};
use lil_core::{CoreConfig, Lifecycle, start_in_thread};
use lil_platform::fs::{FileIdentity, Probe, Share, SystemProbe, VolumeInfo};
use lil_platform::{Clock, Env};
use lil_protocol::app::{Answer, ConfirmationAnswerParams};
use lil_protocol::{CallerKind, ErrorBody, Outcome, ToolCallParams, ToolOutput};
use lil_schema::Manifest;
use lil_testkit::files::write_file;
use lil_testkit::{
    CoreFixture, FakeClock, HandleHolder, RawPipe, SeqIds, TestApp, TestEnv, ensure_built,
    sha256_bytes, utc,
};
use serde_json::{Value, json};

// ---------------------------------------------------------------------------------------------
// Fixture.
// ---------------------------------------------------------------------------------------------

const DAY: u64 = 86_400;
const ASSET: &str = "projects/sketchbook/assets/crane";
const MANIFEST: &str = "projects/sketchbook/assets/crane/crane.manifest.json";

struct Ws {
    root: PathBuf,
    state: Arc<StateDb>,
    clock: Arc<FakeClock>,
    /// Last: fields drop in order, and the folder cannot go while `state` holds state.db open.
    _env: TestEnv,
}

fn no_fatal() -> Arc<dyn Fn(&str) + Send + Sync> {
    Arc::new(|what: &str| panic!("unexpected fatal report: {what}"))
}

fn canonical(path: &Path) -> PathBuf {
    let canonical = std::fs::canonicalize(path).unwrap();
    let text = canonical.to_string_lossy().into_owned();
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
}

fn workspace() -> Ws {
    let env = TestEnv::with_label("Ünïcödé space");
    let root = canonical(&env.make_workspace("trash"));
    let db = env.root().join("local-ws").join("state.db");
    let state = Arc::new(StateDb::open(&db, StateScope::Workspace, no_fatal()).expect("state.db"));
    Ws {
        root,
        state,
        clock: FakeClock::new(),
        _env: env,
    }
}

impl Ws {
    fn store(&self) -> Arc<Store> {
        Arc::new(
            Store::new(
                self.root.clone(),
                self.state.clone(),
                FailPoints::none(),
                self.clock.clone(),
                Arc::new(SeqIds::new()),
                Arc::new(SystemProbe),
            )
            .with_machine("testmachine"),
        )
    }

    fn file(&self, rel: &str) -> PathBuf {
        rel.split('/').fold(self.root.clone(), |p, c| p.join(c))
    }

    fn read(&self, rel: &str) -> Vec<u8> {
        std::fs::read(self.file(rel)).unwrap_or_else(|e| panic!("cannot read {rel}: {e}"))
    }

    fn exists(&self, rel: &str) -> bool {
        self.file(rel).exists()
    }

    fn now(&self) -> i64 {
        secs(self.clock.utc_now())
    }

    fn manifest(&self) -> Value {
        serde_json::from_slice(&self.read(MANIFEST)).unwrap()
    }

    /// Moves the clock on by `days` days and returns the new UTC time.
    fn after_days(&self, days: u64) -> i64 {
        self.clock.advance(Duration::from_secs(days * DAY));
        self.now()
    }
}

fn secs(t: std::time::SystemTime) -> i64 {
    i64::try_from(t.duration_since(UNIX_EPOCH).unwrap().as_secs()).unwrap()
}

fn p(rel: &str) -> WsPath {
    WsPath::parse(rel).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

fn read_only(path: &Path) -> bool {
    std::fs::metadata(path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .permissions()
        .readonly()
}

/// The folder of a trash entry: `.trash\<date>\<entry_id>`.
fn entry_dir(ws: &Ws, record: &TrashRecord) -> PathBuf {
    let date = &record.moved_utc[..10];
    ws.file(&format!(".trash/{date}/{}", record.entry_id))
}

/// A run `r_1` of the fixture asset holding `a.png`, sealed as `v1.0.0`.
async fn sealed_version(ws: &Ws, store: &Store) {
    write_file(&ws.file(&format!("{ASSET}/candidates/r_1/a.png")), b"a");
    let mut m = Manifest::new(
        "sketchbook",
        "crane",
        "image",
        "00000000-0000-4000-8000-0000000000aa",
    );
    m.push(
        "candidate_runs",
        json!({"run_id": "r_1", "path": "candidates/r_1/", "status": "open",
               "files": [{"path": "candidates/r_1/a.png", "role": "candidate"}]}),
    )
    .unwrap();
    write_file(&ws.file(MANIFEST), m.to_text().as_bytes());
    let guard = store.version_lock("sketchbook", "crane").lock_owned().await;
    store
        .seal(
            &guard,
            SealRequest {
                project: "sketchbook".to_string(),
                asset_id: "crane".to_string(),
                version: "1.0.0".parse().unwrap(),
                run_id: "r_1".to_string(),
                files: vec!["a.png".to_string()],
                snapshot: m,
                expected: Default::default(),
            },
            Writer::Other,
        )
        .await
        .expect("the seal");
}

/// Clears the read-only bit as an outside program would.
#[allow(clippy::disallowed_methods)]
fn clear_read_only(path: &Path) {
    lil_platform::fs::set_readonly(path, false).unwrap();
}

/// Every file under `dir`, workspace-relative to `dir`, with its bytes.
fn files_of(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(at) = todo.pop() {
        for entry in std::fs::read_dir(&at).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                todo.push(path);
            } else {
                let bytes = std::fs::read(&path).unwrap();
                out.push((path.strip_prefix(dir).unwrap().to_path_buf(), bytes));
            }
        }
    }
    out.sort();
    out
}

/// A junction at `link` to the folder `target` (no privilege needed).
#[allow(clippy::disallowed_methods)]
fn junction(link: &Path, target: &Path) {
    lil_platform::fs::create_junction(link, target)
        .unwrap_or_else(|e| panic!("cannot create a junction at {}: {e}", link.display()));
}

/// Removes an empty folder as an outside program would.
#[allow(clippy::disallowed_methods)]
fn remove_empty_outside(path: &Path) {
    std::fs::remove_dir(path).unwrap();
}

/// Moves a file as an outside program would.
#[allow(clippy::disallowed_methods)]
fn outside_move(from: &Path, to: &Path) {
    std::fs::rename(from, to).unwrap();
}

fn key() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("trash-tools-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// A failure deadline only, never a measurement (QA-031).
const DEADLINE: Duration = Duration::from_secs(30);

// ---------------------------------------------------------------------------------------------
// The whole-asset trash (plan 4b, Task 11; CORE-157, CORE-037, ARCH-125; P4b-R9, P4b-R24,
// P4b-R39): `asset.trash` and `trash.restore {to}`.
// ---------------------------------------------------------------------------------------------

/// The fixture workspace's project and assets (the spec fixture).
const P4: &str = "sketchbook";
const CRANE: &str = "chr_paper_crane";
const LAMP: &str = "prop_signal_lamp";
const ORIGAMI: &str = "chr_origami";
/// The crane's folder as `asset.trash`'s touch names it.
const CRANE_TOUCH: &str = "projects/sketchbook/assets/chr_paper_crane/";

fn tkey() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!(
        "asset-trash-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

fn ws_file(ws: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(ws.to_path_buf(), |p, c| p.join(c))
}

fn asset_path(ws: &Path, asset: &str) -> PathBuf {
    ws_file(ws, &format!("projects/{P4}/assets/{asset}"))
}

fn read_json_file(path: &Path) -> Value {
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// Edits `asset`'s manifest by hand, as an editor would.
fn edit_by_hand(ws: &Path, asset: &str, f: impl FnOnce(&mut Value)) {
    let path = asset_path(ws, asset).join(format!("{asset}.manifest.json"));
    let mut m = read_json_file(&path);
    f(&mut m);
    write_file(&path, serde_json::to_string_pretty(&m).unwrap().as_bytes());
}

/// The path the fixture's crane locks (its manifest's `locks`), workspace-relative.
const CRANE_LOCKED: &str = "projects/sketchbook/assets/chr_paper_crane/prompts/crane.txt";

/// The lamp takes the crane's first version as an input: the crane's one dependent.
fn lamp_uses_crane(ws: &Path) {
    edit_by_hand(ws, LAMP, |m| {
        m["inputs"] = json!([{"ref": format!("{CRANE}@1.0.0"), "role": "reference"}]);
    });
}

/// Every file under `dir`: its path relative to `dir` and its SHA-256.
fn tree(dir: &Path) -> Vec<(String, String)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let rel = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((rel, sha256_bytes(&std::fs::read(&path).unwrap())));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// Renames a folder as Explorer would.
#[allow(clippy::disallowed_methods)]
fn explorer_rename(from: &Path, to: &Path) {
    std::fs::rename(from, to).unwrap_or_else(|e| panic!("cannot rename {}: {e}", from.display()));
}

/// Copies a folder as Explorer would (read-only files stay read-only).
#[allow(clippy::disallowed_methods)]
fn explorer_copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.path().is_dir() {
            explorer_copy(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), &target).unwrap();
        }
    }
}

/// What a fake [`AssetUse`] answers, and how often it was asked.
#[derive(Default)]
struct FakeUse {
    answer: Mutex<Option<Result<Option<InUse>, String>>>,
    calls: AtomicU64,
    /// On this call (1-based) the lamp first takes the crane as an input (0: never).
    dependent_at: AtomicU64,
}

impl FakeUse {
    fn set(&self, answer: Result<Option<InUse>, String>) {
        *self.answer.lock().unwrap() = Some(answer);
    }
}

impl AssetUse for FakeUse {
    fn in_use<'a>(
        &'a self,
        workspace: &'a OpenWorkspace,
        _project: &'a str,
        _asset_id: &'a str,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Option<InUse>, ErrorBody>> + Send + 'a>,
    > {
        Box::pin(async move {
            let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
            if n == self.dependent_at.load(Ordering::SeqCst) {
                lamp_uses_crane(&workspace.ws.path);
                workspace
                    .index
                    .reconcile(IndexScope::Paths(vec![p(&format!(
                        "projects/{P4}/assets/{LAMP}"
                    ))]))
                    .await
                    .unwrap();
            }
            match self.answer.lock().unwrap().clone().unwrap_or(Ok(None)) {
                Ok(answer) => Ok(answer),
                Err(why) => Err(ErrorBody::new(
                    &lil_protocol::codes::STATE_UNAVAILABLE,
                    why,
                    "",
                )),
            }
        })
    }
}

/// An in-process core's dispatcher over a copy of the fixture workspace, with the
/// confirmations' stage (an app is connected, so they can be answered) and the asset services
/// given (QA-031: the fake clock and ids).
struct AssetFx {
    dispatcher: Dispatcher,
    confirm: Arc<Confirm>,
    hub: Arc<WorkspaceHub>,
    events: Arc<EventBus>,
    ws_ref: WorkspaceRef,
    ws: PathBuf,
    states: Arc<StateRegistry>,
    env: TestEnv,
}

impl AssetFx {
    /// With `services` wired (or not) as given.
    async fn with(setup: impl FnOnce(&Path), services: AssetServices) -> AssetFx {
        AssetFx::with_probe(setup, services, Arc::new(SystemProbe), true).await
    }

    /// [`AssetFx::with`], the store and the index seeing the disk through `probe`; `wait_ready`
    /// waits for the index's first run (a gated probe may hold it).
    async fn with_probe(
        setup: impl FnOnce(&Path),
        services: AssetServices,
        probe: Arc<dyn Probe>,
        wait_ready: bool,
    ) -> AssetFx {
        let env = TestEnv::new();
        let ws = env.copy_fixture_workspace("asset-trash");
        setup(&ws);
        env.register_workspace(&ws, true);
        let canonical = std::fs::canonicalize(&ws).expect("canonicalize");
        let text = canonical.to_string_lossy().into_owned();
        let ws_ref = WorkspaceRef {
            id: lil_platform::Env::workspace_hash(&canonical),
            path: PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)),
        };
        let states =
            Arc::new(StateRegistry::open(&env.env, no_fatal()).expect("the suite state.db"));
        let clock: Arc<dyn Clock> = FakeClock::new();
        let events = Arc::new(EventBus::new(clock.clone()));
        let ids: Arc<dyn lil_platform::IdSource> = Arc::new(SeqIds::new());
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
            &services,
        );
        let confirm = Confirm::new(
            states.clone(),
            events.clone(),
            clock.clone(),
            ids.clone(),
            UiPresence::new(),
            Arc::new(NoNotificationPath),
            Duration::from_secs(30 * 60),
            McpConfirmation::Core,
            FailPoints::none(),
        );
        confirm.presence().opened();
        let hooks = PipelineHooks {
            confirm: AgentConfirm::new(confirm.clone()),
            ..PipelineHooks::plan2()
        };
        let lifecycle = Lifecycle::new(clock.clone(), lil_core::lifecycle::IDLE_EXIT_AFTER);
        let dispatcher = Dispatcher::new(
            reg,
            hooks,
            states.clone(),
            events.clone(),
            hub.clone(),
            ids,
            clock,
            lifecycle,
        );
        let fx = AssetFx {
            dispatcher,
            confirm,
            hub,
            events,
            ws_ref,
            ws,
            states,
            env,
        };
        if wait_ready {
            fx.open().await.index.ready().await;
        } else {
            fx.open().await;
        }
        fx
    }

    /// With a fake [`AssetUse`] wired.
    async fn faked(setup: impl FnOnce(&Path)) -> (AssetFx, Arc<FakeUse>) {
        let fake = Arc::new(FakeUse::default());
        let services = AssetServices::unwired();
        let wired: Arc<dyn AssetUse> = fake.clone();
        let _ = services.asset_use.set(wired);
        (AssetFx::with(setup, services).await, fake)
    }

    async fn shutdown(self) {
        let AssetFx {
            dispatcher,
            hub,
            states,
            env,
            confirm,
            ..
        } = self;
        hub.close_all().await;
        states.close();
        drop((dispatcher, hub, states, confirm));
        if let Err(left) = env.close() {
            panic!("the test's folder was left behind: {left:?}");
        }
    }

    async fn open(&self) -> Arc<OpenWorkspace> {
        self.hub
            .open(&self.ws_ref)
            .await
            .expect("the workspace opens")
    }

    async fn reconcile(&self) {
        let open = self.open().await;
        open.index.ready().await;
        open.index
            .reconcile(IndexScope::All)
            .await
            .expect("a reconcile");
    }

    fn session(&self, caller: CallerKind, id: &str) -> Arc<Session> {
        Arc::new(Session {
            id: id.into(),
            caller,
            non_interactive: false,
            workspace: Some(self.ws_ref.clone()),
            capabilities: lil_protocol::CAPABILITIES
                .iter()
                .map(|c| (*c).to_string())
                .collect(),
            client_pid: 1,
            profile_id: None,
        })
    }

    fn app(&self) -> Arc<Session> {
        self.session(CallerKind::Ui("test".into()), "s_app")
    }

    fn cli(&self) -> Arc<Session> {
        self.session(CallerKind::Cli, "s_cli")
    }

    /// `name` called by `s` with `args` and the idempotency key `key` (none for a read).
    async fn call_as(
        &self,
        s: &Arc<Session>,
        name: &str,
        args: Value,
        key: Option<&str>,
    ) -> Outcome<ToolOutput> {
        let Value::Object(arguments) = args else {
            panic!("arguments must be an object");
        };
        self.dispatcher
            .call(
                s.clone(),
                ToolCallParams {
                    name: name.into(),
                    arguments,
                    idempotency_key: key.map(str::to_string),
                    trace_id: None,
                },
            )
            .await
    }

    /// `name` called by the cli session (a fresh key for a tool that isn't `read`).
    async fn call(&self, name: &str, args: Value) -> Outcome<ToolOutput> {
        let read = matches!(
            self.dispatcher
                .registry()
                .get(name)
                .map(|t| t.descriptor().effect),
            Some(lil_protocol::EffectClass::Read)
        );
        let k = (!read).then(tkey);
        self.call_as(&self.cli(), name, args, k.as_deref()).await
    }

    async fn ok(&self, name: &str, args: Value) -> Value {
        ok_of(
            &self.call(name, args.clone()).await,
            &format!("{name} {args}"),
        )
    }

    async fn err(&self, name: &str, args: Value) -> ErrorBody {
        err_of(
            &self.call(name, args.clone()).await,
            &format!("{name} {args}"),
        )
    }

    async fn answer(&self, id: &str, answer: Answer) {
        self.confirm
            .answer(
                &self.app(),
                ConfirmationAnswerParams {
                    confirmation_id: id.into(),
                    answer,
                    toast_token: None,
                    cap: None,
                },
            )
            .await
            .unwrap_or_else(|e| panic!("the answer was refused: {e:?}"));
    }

    /// The pending confirmation `id`, as the app lists it, as JSON.
    async fn pending_view(&self, id: &str) -> Value {
        let row = self
            .confirm
            .list(ListState::Pending, 500)
            .await
            .unwrap()
            .into_iter()
            .find(|r| r.id == id)
            .unwrap_or_else(|| panic!("{id} is not pending"));
        serde_json::to_value(row.view()).unwrap()
    }

    async fn pending_count(&self) -> usize {
        self.confirm
            .list(ListState::Pending, 500)
            .await
            .unwrap()
            .len()
    }

    /// `asset.trash` of `asset` by `s`, approved by the app when it asks: the last outcome.
    async fn trash_approved(&self, s: &Arc<Session>, asset: &str) -> Outcome<ToolOutput> {
        let args = json!({"project": P4, "asset_id": asset});
        let k = tkey();
        let first = self.call_as(s, "asset.trash", args.clone(), Some(&k)).await;
        let Outcome::PendingConfirmation(p) = &first else {
            return first;
        };
        self.answer(&p.confirmation_id, Answer::Approve).await;
        self.call_as(s, "asset.trash", args, Some(&k)).await
    }

    /// The app trashes `asset` (approved): its `entry_id`.
    async fn trash_ok(&self, asset: &str) -> String {
        let out = self.trash_approved(&self.app(), asset).await;
        ok_of(&out, &format!("asset.trash {asset}"))["entry_id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn ws_id(&self) -> String {
        self.ws_ref.id.clone()
    }

    fn sealed(&self, asset: &str) -> String {
        format!("lil://{}/{P4}/{asset}@1.0.0", self.ws_id())
    }

    async fn trash_entries(&self) -> Vec<Value> {
        self.ok("trash.list", json!({"scope": "workspace"})).await["entries"]
            .as_array()
            .unwrap()
            .clone()
    }

    fn redirects(&self) -> Option<String> {
        std::fs::read_to_string(ws_file(&self.ws, "registry/redirects.yaml")).ok()
    }

    async fn status_needs_repair(&self) -> Vec<String> {
        let status = self.ok("project.status", json!({ "project": P4 })).await;
        status["needs_repair"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect()
    }
}

fn ok_of(out: &Outcome<ToolOutput>, what: &str) -> Value {
    match out {
        Outcome::Ok(out) => out.structured.clone(),
        other => panic!("{what}: expected ok, got {other:?}"),
    }
}

fn err_of(out: &Outcome<ToolOutput>, what: &str) -> ErrorBody {
    match out {
        Outcome::Error { error } => error.clone(),
        other => panic!("{what}: expected an error, got {other:?}"),
    }
}

fn pending_of(out: &Outcome<ToolOutput>) -> lil_protocol::PendingConfirmation {
    match out {
        Outcome::PendingConfirmation(p) => p.clone(),
        other => panic!("expected pending_confirmation, got {other:?}"),
    }
}

fn trash_args(asset: &str) -> Value {
    json!({"project": P4, "asset_id": asset})
}

/// An in-process core on `env` that trusts the test app (`lil-test-app.exe`), with `failpoints`.
fn app_core(env: &TestEnv, failpoints: Arc<FailPoints>) -> lil_core::CoreThread {
    let base = CoreConfig::for_env(env.env.clone()).expect("core config");
    start_in_thread(CoreConfig {
        clock: FakeClock::new(),
        ids: Arc::new(SeqIds::new()),
        test_parent_pid: None,
        failpoints,
        trusted: TrustedDirs {
            app_dirs: vec![ensure_built().dir.clone()],
            test_app: true,
            ..base.trusted.clone()
        },
        ..base
    })
}

/// A copy of the fixture workspace registered as `env`'s default.
fn served_workspace(env: &TestEnv, name: &str) -> PathBuf {
    let ws = env.copy_fixture_workspace(name);
    env.register_workspace(&ws, true);
    ws
}

/// A `cli` connection whose hello names `ws`.
fn cli_pipe(env: &TestEnv, ws: &Path) -> RawPipe {
    let mut pipe = RawPipe::connect(env);
    let hello = pipe.hello(json!({"workspace": env.workspace_id(ws)}));
    assert_eq!(hello["result"]["status"], "ok", "{hello}");
    pipe
}

/// The app's `asset.trash` of the crane, approved by the app when it asks: the last outcome.
fn app_trash(app: &mut TestApp) -> Value {
    let k = tkey();
    let first = app.tool("asset.trash", trash_args(CRANE), Some(&k));
    if first["status"] != "pending_confirmation" {
        return first;
    }
    let id = first["confirmation_id"].as_str().unwrap().to_string();
    let answered = app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
    app.tool("asset.trash", trash_args(CRANE), Some(&k))
}

/// Waits (failure deadline only) until `doc.list_open` shows no hold.
fn wait_no_holds(pipe: &mut RawPipe) {
    let until = std::time::Instant::now() + DEADLINE;
    loop {
        let open = pipe.tool_ok("doc.list_open", json!({}), None);
        if open["documents"].as_array().is_some_and(Vec::is_empty) {
            return;
        }
        assert!(std::time::Instant::now() < until, "holds stayed: {open}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The crane's folder renamed in Explorer to `chr_origami`: its manifest keeps its file name,
/// `chr_paper_crane.manifest.json`, and its `locks` (CORE-154's `moved` state).
fn crane_folder_renamed(ws: &Path) {
    explorer_rename(&asset_path(ws, CRANE), &asset_path(ws, ORIGAMI));
}
