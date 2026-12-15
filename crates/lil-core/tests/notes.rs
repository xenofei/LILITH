//! Region notes (CORE-180; spec Appendix J "Notes in the manifest", "Note tools", "Notes in
//! results", "Events", "Sign-off and maintenance"; P4c-R3, P4c-R4, P4c-R6, P4c-R7, P4c-R10,
//! P4c-R40): `note.add`, `note.update` and `note.remove`, their answers and errors, whose note a
//! caller may edit, `asset.get`'s `notes` with `counted` and the untrusted tag, `notes_changed`
//! on the asset's and the project's topics, sign-off moving the chosen files' notes (a plain
//! sign-off, a restore and a retried restore that adopts its leftover run), the snapshot without
//! notes, and the purge of a rejected run dropping its notes. Driven through the dispatcher of an
//! in-process core with the fake clock and ids (QA-031), on a copy of the spec fixture workspace,
//! with your confirmation stage wired so `asset.trash` can be approved.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use lil_core::confirm::{AgentConfirm, Confirm, McpConfirmation, NoNotificationPath, UiPresence};
use lil_core::events::{EventBus, SnapshotProvider};
use lil_core::index::Scope;
use lil_core::session::Session;
use lil_core::state::StateRegistry;
use lil_core::store::FailPoints;
use lil_core::tools::{
    AssetServices, AssetSnapshots, AssetUse, Dispatcher, InUse, PipelineHooks, TestGates,
    core_registry,
};
use lil_core::workspace::{OpenWorkspace, WorkspaceHub, WorkspaceRef};
use lil_platform::fs::{Probe, SystemProbe};
use lil_platform::{Clock, IdSource};
use lil_protocol::app::{Answer, ConfirmationAnswerParams};
use lil_protocol::{CallerKind, EffectClass, ErrorBody, Outcome, ToolCallParams, ToolOutput};
use lil_testkit::files::{sha256_bytes, write_file};
use lil_testkit::{FakeClock, SeqIds, TestEnv};
use serde_json::{Value, json};

/// A failure deadline only, never a measurement (QA-031).
const DEADLINE: Duration = Duration::from_secs(30);
const P: &str = "sketchbook";
const CRANE: &str = "chr_paper_crane";
/// The crane's open run (`crane_c.png`, `crane_c_cutout.png`).
const CRANE_OPEN: &str = "r_20261003_1400";
/// The crane's selected run, which signed off 1.0.0 (`crane_b.png`; `crane_a.png` left out).
const CRANE_SELECTED: &str = "r_20261002_0915";
const KITE: &str = "prop_kite";
const ORIGAMI: &str = "chr_origami";

fn key() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("notes-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn file(ws: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(ws.to_path_buf(), |p, c| p.join(c))
}

fn asset_dir(ws: &Path, asset: &str) -> PathBuf {
    file(ws, &format!("projects/{P}/assets/{asset}"))
}

fn manifest_file(ws: &Path, asset: &str) -> PathBuf {
    asset_dir(ws, asset).join(format!("{asset}.manifest.json"))
}

fn read_json(path: &Path) -> Value {
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{} is not JSON: {e}", path.display()))
}

/// Rewrites the manifest of `asset` with `edit`, as a hand edit would.
fn edit_manifest(ws: &Path, asset: &str, edit: impl FnOnce(&mut Value)) {
    let path = manifest_file(ws, asset);
    let mut m = read_json(&path);
    edit(&mut m);
    write_file(&path, serde_json::to_string_pretty(&m).unwrap().as_bytes());
}

/// Renames a folder as an outside program (Explorer) would.
#[allow(clippy::disallowed_methods)]
fn outside_rename(from: &Path, to: &Path) {
    std::fs::rename(from, to).unwrap_or_else(|e| panic!("cannot rename {}: {e}", from.display()));
}

fn ws_ref(ws: &Path) -> WorkspaceRef {
    let canonical = std::fs::canonicalize(ws).expect("canonicalize");
    let text = canonical.to_string_lossy().into_owned();
    WorkspaceRef {
        id: lil_platform::Env::workspace_hash(&canonical),
        path: PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)),
    }
}

/// You, in an app.
fn you() -> CallerKind {
    CallerKind::Ui("test".into())
}

/// An agent: Claude Code through `lil-mcp`.
fn agent() -> CallerKind {
    CallerKind::Mcp
}

/// A note as an older or hand-written manifest holds it: open, yours.
fn written(n: u32, target: Value) -> Value {
    json!({"id": format!("n_{n:08x}"), "target": target, "text": format!("note {n}"),
           "state": "open", "by": {"kind": "owner"}, "utc": "2026-12-01T10:00:00Z"})
}

fn v1() -> Value {
    json!({"version": "1.0.0"})
}

/// Nothing is ever in use.
struct NeverInUse;

impl AssetUse for NeverInUse {
    fn in_use<'a>(
        &'a self,
        _workspace: &'a OpenWorkspace,
        _project: &'a str,
        _asset_id: &'a str,
    ) -> std::pin::Pin<
        Box<dyn std::future::Future<Output = Result<Option<InUse>, ErrorBody>> + Send + 'a>,
    > {
        Box::pin(std::future::ready(Ok(None)))
    }
}

/// An in-process core's dispatcher over a copy of the fixture workspace.
struct Fx {
    dispatcher: Dispatcher,
    confirm: Arc<Confirm>,
    hub: Arc<WorkspaceHub>,
    events: Arc<EventBus>,
    ws_ref: WorkspaceRef,
    ws: PathBuf,
    _states: Arc<StateRegistry>,
    /// Last: the folder cannot go while the dispatcher holds state.db open.
    env: TestEnv,
}

impl Fx {
    fn new() -> Fx {
        Fx::with(|_| {}, FailPoints::none())
    }

    /// The fixture workspace after `setup` wrote into it, with the store's fail points `fp`.
    fn with(setup: impl FnOnce(&Path), fp: Arc<FailPoints>) -> Fx {
        let env = TestEnv::new();
        let ws = env.copy_fixture_workspace("notes");
        setup(&ws);
        env.register_workspace(&ws, true);
        let probe: Arc<dyn Probe> = Arc::new(SystemProbe);
        let states = Arc::new(
            StateRegistry::open(
                &env.env,
                Arc::new(|what: &str| panic!("unexpected fatal report: {what}")),
            )
            .expect("the suite state.db"),
        );
        let clock: Arc<dyn Clock> = FakeClock::new();
        let events = Arc::new(EventBus::new(clock.clone()));
        let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new());
        let hub = WorkspaceHub::new(
            env.env.clone(),
            states.clone(),
            events.clone(),
            clock.clone(),
            ids.clone(),
            fp,
            probe.clone(),
            lil_core::watch::WatchConfig::default(),
        );
        let services = AssetServices::unwired();
        let never: Arc<dyn AssetUse> = Arc::new(NeverInUse);
        let _ = services.asset_use.set(never);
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
        let lifecycle =
            lil_core::Lifecycle::new(clock.clone(), lil_core::lifecycle::IDLE_EXIT_AFTER);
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
        Fx {
            dispatcher,
            confirm,
            hub,
            events,
            ws_ref: ws_ref(&ws),
            ws,
            _states: states,
            env,
        }
    }

    async fn shutdown(self) {
        let Fx {
            dispatcher,
            confirm,
            hub,
            _states: states,
            env,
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

    fn session(&self, caller: CallerKind) -> Arc<Session> {
        Arc::new(Session {
            id: "s_notes".into(),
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

    async fn call_with(
        &self,
        caller: CallerKind,
        name: &str,
        args: Value,
        idem: Option<String>,
    ) -> Outcome<ToolOutput> {
        let Value::Object(arguments) = args else {
            panic!("arguments must be an object");
        };
        let params = ToolCallParams {
            name: name.into(),
            arguments,
            idempotency_key: idem,
            trace_id: None,
        };
        self.dispatcher.call(self.session(caller), params).await
    }

    async fn call(&self, caller: CallerKind, name: &str, args: Value) -> Outcome<ToolOutput> {
        let write = !matches!(
            self.dispatcher
                .registry()
                .get(name)
                .map(|t| t.descriptor().effect),
            Some(EffectClass::Read)
        );
        self.call_with(caller, name, args, write.then(key)).await
    }

    async fn ok(&self, caller: CallerKind, name: &str, args: Value) -> Value {
        match self.call(caller, name, args.clone()).await {
            Outcome::Ok(out) => out.structured,
            other => panic!("{name} {args}: {other:?}"),
        }
    }

    async fn err(&self, caller: CallerKind, name: &str, args: Value) -> ErrorBody {
        match self.call(caller, name, args.clone()).await {
            Outcome::Error { error } => error,
            other => panic!("{name} {args} should fail: {other:?}"),
        }
    }

    /// `note.add` by `caller` on `asset`: its answer.
    async fn add_as(&self, caller: CallerKind, asset: &str, extra: Value) -> Value {
        self.ok(caller, "note.add", with_asset(asset, extra)).await
    }

    /// `note.add` of a whole-file note by you: its id.
    async fn add(&self, asset: &str, target: Value, text: &str) -> String {
        let r = self
            .add_as(you(), asset, json!({"target": target, "text": text}))
            .await;
        r["id"].as_str().expect("an id").to_string()
    }

    /// `asset.get`'s `notes` of `asset`.
    async fn notes(&self, asset: &str) -> Vec<Value> {
        let detail = self
            .ok(
                CallerKind::Cli,
                "asset.get",
                json!({"project": P, "asset_id": asset}),
            )
            .await;
        detail["notes"]
            .as_array()
            .unwrap_or_else(|| panic!("asset.get has no notes list: {detail}"))
            .clone()
    }

    /// The note `id` in `asset.get`.
    async fn note(&self, asset: &str, id: &str) -> Value {
        let all = self.notes(asset).await;
        all.iter()
            .find(|n| n["id"] == id)
            .cloned()
            .unwrap_or_else(|| panic!("asset.get lists no note {id}: {all:?}"))
    }

    fn manifest(&self, asset: &str) -> Value {
        read_json(&manifest_file(&self.ws, asset))
    }

    fn asset_topic(&self, asset: &str) -> String {
        format!("asset:lil://{}/{P}/{asset}", self.ws_ref.id)
    }

    /// A listener on connection `conn` of `asset`'s topic, `project:sketchbook` and `workspace`.
    async fn listen(&self, conn: u64, asset: &str) -> Listener {
        let (tx, rx) = tokio::sync::mpsc::channel(1024);
        self.events.attach(conn, tx);
        let topics = [
            self.asset_topic(asset),
            format!("project:{P}"),
            "workspace".to_string(),
        ];
        self.events
            .subscribe(conn, &topics, &Default::default())
            .await;
        Listener {
            rx,
            asset_topic: self.asset_topic(asset),
        }
    }

    /// `asset.import` (copy) of the outside files `files` into `asset`: the run id.
    async fn import(&self, asset: &str, files: &[(&str, &[u8])]) -> String {
        let paths: Vec<String> = files
            .iter()
            .map(|(n, b)| {
                let path = self.env.root().join("import-src").join(n);
                write_file(&path, b);
                path.to_string_lossy().into_owned()
            })
            .collect();
        let r = self
            .ok(
                CallerKind::Cli,
                "asset.import",
                json!({"project": P, "asset_id": asset, "type": "image", "files": paths,
                       "mode": "copy"}),
            )
            .await;
        r["run_id"].as_str().expect("a run id").to_string()
    }

    async fn signoff(&self, asset: &str, run: &str, files: &[&str]) -> Value {
        self.ok(
            CallerKind::Cli,
            "asset.signoff",
            json!({"project": P, "asset_id": asset, "run_id": run, "files": files}),
        )
        .await
    }

    /// `asset.trash` of `asset` by you, approved when it asks: its `entry_id`.
    async fn trash(&self, asset: &str) -> String {
        let args = json!({"project": P, "asset_id": asset});
        let k = key();
        let first = self
            .call_with(you(), "asset.trash", args.clone(), Some(k.clone()))
            .await;
        let out = match first {
            Outcome::PendingConfirmation(p) => {
                self.confirm
                    .answer(
                        &self.session(you()),
                        ConfirmationAnswerParams {
                            confirmation_id: p.confirmation_id.clone(),
                            answer: Answer::Approve,
                            toast_token: None,
                            cap: None,
                        },
                    )
                    .await
                    .unwrap_or_else(|e| panic!("the answer was refused: {e:?}"));
                self.call_with(you(), "asset.trash", args, Some(k)).await
            }
            other => other,
        };
        match out {
            Outcome::Ok(out) => out.structured["entry_id"].as_str().unwrap().to_string(),
            other => panic!("asset.trash {asset}: {other:?}"),
        }
    }
}

/// `{project, asset_id}` of `asset` plus the members of `extra`.
fn with_asset(asset: &str, extra: Value) -> Value {
    let mut all = json!({"project": P, "asset_id": asset});
    for (k, v) in extra.as_object().into_iter().flatten() {
        all[k] = v.clone();
    }
    all
}

/// Whether `v` has no member `key`.
fn absent(v: &Value, key: &str) -> bool {
    v.get(key).is_none()
}

/// The events of one connection, as `(topic, data)`.
struct Listener {
    rx: tokio::sync::mpsc::Receiver<String>,
    asset_topic: String,
}

impl Listener {
    /// The events through the first one `last` matches, in order ([`DEADLINE`] at most).
    async fn through(
        &mut self,
        mut last: impl FnMut(&str, &Value) -> bool,
    ) -> Vec<(String, Value)> {
        let deadline = tokio::time::Instant::now() + DEADLINE;
        let mut seen = Vec::new();
        while tokio::time::Instant::now() < deadline {
            while let Ok(line) = self.rx.try_recv() {
                let v: Value = serde_json::from_str(&line).unwrap();
                let topic = v["params"]["topic"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string();
                let data = v["params"]["data"].clone();
                let done = last(&topic, &data);
                seen.push((topic, data));
                if done {
                    return seen;
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("the awaited event didn't come within {DEADLINE:?}: {seen:#?}");
    }

    /// The events through the `n`th `asset_changed` announcement of a `change` of the asset.
    async fn through_announced(&mut self, change: &str, n: usize) -> Vec<(String, Value)> {
        let mut count = 0;
        self.through(|topic, data| {
            if topic == "workspace" && data["kind"] == "asset_changed" && data["change"] == change {
                count += 1;
            }
            count == n
        })
        .await
    }

    /// The events through the `n`th event of `kind` on `project:sketchbook`, which a tool
    /// publishes last (after the asset's event and its announcement).
    async fn through_on_project(&mut self, kind: &str, n: usize) -> Vec<(String, Value)> {
        let mut count = 0;
        let project = format!("project:{P}");
        self.through(|topic, data| {
            if topic == project && data["kind"] == kind {
                count += 1;
            }
            count == n
        })
        .await
    }

    /// The events through the `notes_changed` of the note `fence` on `project:sketchbook`: a
    /// real change made after the calls under test, so every event they published has come.
    async fn through_fence(&mut self, fence: &str) -> Vec<(String, Value)> {
        let project = format!("project:{P}");
        self.through(|t, d| t == project && d["kind"] == "notes_changed" && d["id"] == fence)
            .await
    }

    /// The `notes_changed` events on the asset's topic and on the project's, in order.
    fn notes_changed(&self, events: &[(String, Value)]) -> (Vec<Value>, Vec<Value>) {
        let on = |t: &str| -> Vec<Value> {
            events
                .iter()
                .filter(|(topic, d)| topic == t && d["kind"] == "notes_changed")
                .map(|(_, d)| d.clone())
                .collect()
        };
        (on(&self.asset_topic), on(&format!("project:{P}")))
    }
}

// ---------------------------------------------------------------------------------------------
// The tools.
// ---------------------------------------------------------------------------------------------

#[tokio::test] // spec: CORE-180
async fn add_update_remove_answer_as_named() {
    let fx = Fx::new();
    let point = json!({"kind": "point", "x": 0.25, "y": 0.5});
    let added = fx
        .add_as(
            you(),
            CRANE,
            json!({"target": v1(), "region": point, "text": "  Fix the wing \n"}),
        )
        .await;
    assert_eq!(added, json!({"id": "n_00000001", "open_notes": 1}));
    let added = fx
        .add_as(
            you(),
            CRANE,
            json!({"target": {"run_id": CRANE_OPEN, "file": "crane_c.png"}, "text": "Darker"}),
        )
        .await;
    assert_eq!(added, json!({"id": "n_00000002", "open_notes": 2}));

    let stored = fx.note(CRANE, "n_00000001").await;
    assert_eq!(stored["text"], "Fix the wing", "{stored}");
    assert_eq!(stored["region"], point, "{stored}");
    assert_eq!(stored["target"], v1(), "{stored}");

    // `region: null` makes it a whole-file note.
    let updated = fx
        .ok(
            you(),
            "note.update",
            with_asset(
                CRANE,
                json!({"id": "n_00000001", "text": "Fix the left wing", "region": null}),
            ),
        )
        .await;
    assert_eq!(updated["open_notes"], 2, "{updated}");
    assert_eq!(
        updated.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["note", "open_notes"],
        "{updated}"
    );
    let note = &updated["note"];
    assert_eq!(note["id"], "n_00000001", "{updated}");
    assert_eq!(note["text"], "Fix the left wing", "{updated}");
    assert!(absent(note, "region"), "{updated}");
    assert_eq!(note["counted"], true, "{updated}");

    let removed = fx
        .ok(
            you(),
            "note.remove",
            with_asset(CRANE, json!({"id": "n_00000002"})),
        )
        .await;
    assert_eq!(removed, json!({"open_notes": 1}));
    let left: Vec<Value> = fx
        .notes(CRANE)
        .await
        .iter()
        .map(|n| n["id"].clone())
        .collect();
    assert_eq!(left, [json!("n_00000001")]);
    let m = fx.manifest(CRANE);
    assert_eq!(m["notes_seq"], 2, "{m}");
    fx.shutdown().await;
}

#[tokio::test] // spec: CORE-180, ARCH-032, ARCH-044
async fn each_change_publishes_notes_changed_on_both_topics() {
    let fx = Fx::new();
    let mut listener = fx.listen(9, CRANE).await;
    let id = fx.add(CRANE, v1(), "Fix the wing").await;
    fx.ok(
        you(),
        "note.update",
        with_asset(CRANE, json!({"id": id, "state": "resolved"})),
    )
    .await;
    fx.ok(you(), "note.remove", with_asset(CRANE, json!({"id": id})))
        .await;
    let events = listener.through_on_project("notes_changed", 3).await;

    let (on_asset, on_project) = listener.notes_changed(&events);
    let expect = |change: &str, open: u64| json!({"kind": "notes_changed", "id": id, "change": change, "open_notes": open});
    assert_eq!(
        on_asset,
        [
            expect("added", 1),
            expect("updated", 0),
            expect("removed", 0)
        ]
    );
    let with_id: Vec<Value> = on_asset
        .iter()
        .map(|e| {
            let mut e = e.clone();
            e["asset_id"] = json!(CRANE);
            e
        })
        .collect();
    assert_eq!(on_project, with_id);
    // No `previous`, and no event carries the note's text.
    for (_, data) in &events {
        assert!(absent(data, "previous"), "{data}");
        assert!(!data.to_string().contains("Fix the wing"), "{data}");
    }
    // Exactly one `asset_changed` announcement per note change (Task 3's bus adds it).
    let announced = events
        .iter()
        .filter(|(t, d)| t == "workspace" && d["kind"] == "asset_changed")
        .count();
    assert_eq!(announced, 3, "{events:#?}");
    for (t, d) in events.iter().filter(|(t, _)| t == "workspace") {
        assert_eq!(
            d,
            &json!({"kind": "asset_changed", "project": P, "asset_id": CRANE,
                    "change": "notes_changed"}),
            "{t}"
        );
    }
    fx.shutdown().await;
}

#[tokio::test] // spec: CORE-180
async fn the_errors() {
    let fx = Fx::with(
        |ws| {
            // The lamp (a legacy asset) holds 500 counted notes, on its version 1.0.0.
            edit_manifest(ws, "prop_signal_lamp", |m| {
                let held: Vec<Value> = (1..=500).map(|n| written(n, v1())).collect();
                m["notes"] = Value::from(held);
            });
        },
        FailPoints::none(),
    );
    let id = fx.add(CRANE, v1(), "Here").await;

    for (tool, extra) in [
        (
            "note.update",
            json!({"id": "n_000000ff", "state": "resolved"}),
        ),
        ("note.remove", json!({"id": "n_000000ff"})),
    ] {
        let e = fx.err(you(), tool, with_asset(CRANE, extra)).await;
        assert_eq!(e.code, "note.unknown", "{tool}: {e:?}");
        assert_eq!(e.data, Some(json!({"id": "n_000000ff"})), "{tool}: {e:?}");
    }

    let e = fx
        .err(
            you(),
            "note.add",
            with_asset(
                "prop_signal_lamp",
                json!({"target": v1(), "text": "One more"}),
            ),
        )
        .await;
    assert_eq!(e.code, "note.limit", "{e:?}");
    assert_eq!(e.data, Some(json!({"limit": 500})), "{e:?}");

    // A target that is neither a sealed version nor a file of an open run.
    for target in [
        json!({"version": "9.9.9"}),
        json!({"version": "1.0.0", "file": "crane_a.png"}),
        json!({"run_id": CRANE_SELECTED, "file": "crane_a.png"}),
        json!({"run_id": "r_20990101_0000", "file": "crane_c.png"}),
        json!({"run_id": CRANE_OPEN, "file": "crane_z.png"}),
        json!({"run_id": CRANE_OPEN}),
        json!({}),
    ] {
        let e = fx
            .err(
                you(),
                "note.add",
                with_asset(CRANE, json!({"target": target, "text": "Here"})),
            )
            .await;
        assert_eq!(e.code, "params.invalid", "{target}: {e:?}");
    }
    // Regions and text.
    for extra in [
        json!({"region": {"kind": "rect", "x": 0.5, "y": 0.0, "w": 0.6, "h": 0.1}}),
        json!({"region": {"kind": "point", "x": 0.5, "y": -0.1}}),
        // A point carries no extent.
        json!({"region": {"kind": "point", "x": 0.5, "y": 0.5, "w": 0.1}}),
        json!({"region": {"kind": "point", "x": 0.5, "y": 0.5, "h": 0.1}}),
        json!({"text": " \n "}),
        json!({"text": "x".repeat(2001)}),
    ] {
        let mut args = json!({"target": v1(), "text": "Here"});
        for (k, v) in extra.as_object().unwrap() {
            args[k] = v.clone();
        }
        let e = fx
            .err(you(), "note.add", with_asset(CRANE, args.clone()))
            .await;
        assert_eq!(e.code, "params.invalid", "{args}: {e:?}");
        let mut change = extra.clone();
        change["id"] = json!(id);
        let e = fx
            .err(you(), "note.update", with_asset(CRANE, change.clone()))
            .await;
        assert_eq!(e.code, "params.invalid", "{change}: {e:?}");
    }
    // An unknown asset.
    let e = fx
        .err(
            you(),
            "note.add",
            with_asset("prop_nothing", json!({"target": v1(), "text": "Here"})),
        )
        .await;
    assert_eq!(e.code, "asset.unknown", "{e:?}");
    // Nothing was written by a refusal.
    let m = fx.manifest(CRANE);
    assert_eq!(m["notes"].as_array().unwrap().len(), 1, "{m}");
    assert_eq!(m["notes_seq"], 1, "{m}");
    fx.shutdown().await;
}

const LAMP: &str = "prop_signal_lamp";

/// The fixture, with the lamp (a legacy asset) holding 500 counted notes on its version 1.0.0.
fn lamp_at_the_limit() -> Fx {
    Fx::with(
        |ws| {
            edit_manifest(ws, LAMP, |m| {
                let held: Vec<Value> = (1..=500).map(|n| written(n, v1())).collect();
                m["notes"] = Value::from(held);
            });
        },
        FailPoints::none(),
    )
}

#[tokio::test] // spec: CORE-180, ARCH-032
async fn a_refused_call_publishes_nothing() {
    let fx = lamp_at_the_limit();
    let id = fx.add(CRANE, v1(), "Here").await;
    let mut listener = fx.listen(9, CRANE).await;
    let refused = [
        (
            "note.update",
            with_asset(CRANE, json!({"id": "n_000000ff", "state": "resolved"})),
            "note.unknown",
        ),
        (
            "note.remove",
            with_asset(CRANE, json!({"id": "n_000000ff"})),
            "note.unknown",
        ),
        (
            "note.add",
            with_asset(LAMP, json!({"target": v1(), "text": "One more"})),
            "note.limit",
        ),
        (
            "note.add",
            with_asset(
                CRANE,
                json!({"target": {"version": "9.9.9"}, "text": "Nowhere"}),
            ),
            "params.invalid",
        ),
        (
            "note.update",
            with_asset(CRANE, json!({"id": id, "text": " "})),
            "params.invalid",
        ),
    ];
    for (tool, args, code) in refused {
        let e = fx.err(you(), tool, args.clone()).await;
        assert_eq!(e.code, code, "{tool} {args}: {e:?}");
    }
    let fence = fx.add(CRANE, v1(), "Fence").await;
    let events = listener.through_fence(&fence).await;
    let kinds: Vec<(&str, &Value)> = events
        .iter()
        .map(|(t, d)| (t.as_str(), &d["kind"]))
        .collect();
    // Only the fence's three: its event, the announcement, its project copy.
    assert_eq!(events.len(), 3, "{kinds:?}");
    for (_, data) in &events {
        assert!(
            data["id"] == fence.as_str() || data["kind"] == "asset_changed",
            "{data}"
        );
    }
    fx.shutdown().await;
}

#[tokio::test] // spec: CORE-180
async fn update_and_remove_work_at_the_limit() {
    let fx = lamp_at_the_limit();
    let r = fx
        .ok(
            you(),
            "note.update",
            with_asset(
                LAMP,
                json!({"id": "n_00000001", "text": "Edited at the limit"}),
            ),
        )
        .await;
    assert_eq!(r["open_notes"], 500, "{r}");
    let r = fx
        .ok(
            you(),
            "note.update",
            with_asset(LAMP, json!({"id": "n_00000002", "state": "resolved"})),
        )
        .await;
    assert_eq!(r["open_notes"], 499, "{r}");
    // Resolved notes still count toward the 500.
    let e = fx
        .err(
            you(),
            "note.add",
            with_asset(LAMP, json!({"target": v1(), "text": "One more"})),
        )
        .await;
    assert_eq!(e.code, "note.limit", "{e:?}");
    let r = fx
        .ok(
            you(),
            "note.remove",
            with_asset(LAMP, json!({"id": "n_00000003"})),
        )
        .await;
    assert_eq!(r, json!({"open_notes": 498}));
    assert_eq!(fx.notes(LAMP).await.len(), 499);
    fx.shutdown().await;
}

#[tokio::test] // spec: CORE-180, ARCH-060
async fn an_agent_can_resolve_but_not_edit_or_remove_another_kinds_note() {
    let fx = Fx::new();
    let yours = fx
        .add_as(
            you(),
            CRANE,
            json!({"target": v1(), "region": {"kind": "point", "x": 0.5, "y": 0.5},
                   "text": "Yours"}),
        )
        .await["id"]
        .clone();
    let theirs = fx
        .add_as(
            agent(),
            CRANE,
            json!({"target": v1(), "text": "An agent's"}),
        )
        .await["id"]
        .clone();
    for (caller, id) in [(agent(), &yours), (CallerKind::Cli, &theirs)] {
        for change in [
            json!({"text": "Changed"}),
            json!({"region": null}),
            json!({"region": {"kind": "point", "x": 0.1, "y": 0.1}}),
            json!({"text": "Changed", "state": "resolved"}),
        ] {
            let mut args = change.clone();
            args["id"] = id.clone();
            let e = fx
                .err(caller.clone(), "note.update", with_asset(CRANE, args))
                .await;
            assert_eq!(e.code, "caller.not_allowed", "{caller:?} {change}: {e:?}");
        }
        let e = fx
            .err(
                caller.clone(),
                "note.remove",
                with_asset(CRANE, json!({ "id": id })),
            )
            .await;
        assert_eq!(e.code, "caller.not_allowed", "{caller:?}: {e:?}");
    }
    let kept = fx.note(CRANE, yours.as_str().unwrap()).await;
    assert_eq!(kept["text"], "Yours", "{kept}");
    assert_eq!(kept["state"], "open", "{kept}");

    // It may resolve and reopen your note.
    let resolved = fx
        .ok(
            agent(),
            "note.update",
            with_asset(CRANE, json!({"id": yours, "state": "resolved"})),
        )
        .await;
    assert_eq!(resolved["note"]["state"], "resolved", "{resolved}");
    assert_eq!(
        resolved["note"]["resolved"]["by"]["kind"], "claude_code",
        "{resolved}"
    );
    let reopened = fx
        .ok(
            agent(),
            "note.update",
            with_asset(CRANE, json!({"id": yours, "state": "open"})),
        )
        .await;
    assert_eq!(reopened["note"]["state"], "open", "{reopened}");
    assert!(absent(&reopened["note"], "resolved"), "{reopened}");
    // And edit and remove its own.
    fx.ok(
        agent(),
        "note.update",
        with_asset(CRANE, json!({"id": theirs, "text": "Edited"})),
    )
    .await;
    fx.ok(
        agent(),
        "note.remove",
        with_asset(CRANE, json!({ "id": theirs })),
    )
    .await;
    fx.shutdown().await;
}

#[tokio::test] // spec: CORE-180
async fn you_can_edit_an_agents_note() {
    let fx = Fx::new();
    let theirs = fx
        .add_as(
            agent(),
            CRANE,
            json!({"target": v1(), "text": "An agent's"}),
        )
        .await["id"]
        .clone();
    let changed = fx
        .ok(
            you(),
            "note.update",
            with_asset(
                CRANE,
                json!({"id": theirs, "text": "Yours now",
                       "region": {"kind": "rect", "x": 0, "y": 0, "w": 1, "h": 1}}),
            ),
        )
        .await;
    assert_eq!(changed["note"]["text"], "Yours now", "{changed}");
    assert_eq!(
        changed["note"]["region"],
        json!({"kind": "rect", "x": 0, "y": 0, "w": 1, "h": 1}),
        "{changed}"
    );
    // Still the agent's note: `by` is who wrote it.
    assert_eq!(changed["note"]["by"]["kind"], "claude_code", "{changed}");
    fx.ok(
        you(),
        "note.update",
        with_asset(CRANE, json!({"id": theirs, "state": "resolved"})),
    )
    .await;
    fx.ok(
        you(),
        "note.remove",
        with_asset(CRANE, json!({ "id": theirs })),
    )
    .await;
    assert!(fx.notes(CRANE).await.is_empty());
    fx.shutdown().await;
}

#[tokio::test] // spec: CORE-180, ARCH-060
async fn asset_get_tags_agent_notes_untrusted_and_says_counted() {
    let fx = Fx::with(
        |ws| {
            // A note on the selected run's file it left out: stored and listed, not counted.
            edit_manifest(ws, CRANE, |m| {
                m["notes"] = json!([written(
                    7,
                    json!({"run_id": CRANE_SELECTED, "file": "crane_a.png"})
                )]);
            });
        },
        FailPoints::none(),
    );
    let yours = fx.add(CRANE, v1(), "Yours").await;
    let theirs = fx
        .add_as(
            agent(),
            CRANE,
            json!({"target": {"run_id": CRANE_OPEN, "file": "crane_c.png"}, "text": "Theirs"}),
        )
        .await;
    assert_eq!(theirs["open_notes"], 2, "{theirs}");
    let theirs = theirs["id"].as_str().unwrap().to_string();
    let by_cli = fx
        .add_as(
            CallerKind::Cli,
            CRANE,
            json!({"target": v1(), "text": "A script's"}),
        )
        .await["id"]
        .as_str()
        .unwrap()
        .to_string();

    let mine = fx.note(CRANE, &yours).await;
    assert!(absent(&mine, "untrusted"), "{mine}");
    assert_eq!(mine["counted"], true, "{mine}");
    for id in [&theirs, &by_cli] {
        let other = fx.note(CRANE, id).await;
        assert_eq!(other["untrusted"], true, "{other}");
        assert_eq!(other["counted"], true, "{other}");
    }
    let left_out = fx.note(CRANE, "n_00000007").await;
    assert_eq!(left_out["counted"], false, "{left_out}");
    // The manifest holds no tag and no `counted`: they are the result's.
    let m = fx.manifest(CRANE);
    for n in m["notes"].as_array().unwrap() {
        assert!(absent(n, "untrusted") && absent(n, "counted"), "{n}");
    }
    fx.shutdown().await;
}

#[tokio::test] // spec: CORE-180, ARCH-044, ARCH-060
async fn the_asset_snapshot_carries_the_notes() {
    let fx = Fx::new();
    let id = fx
        .add_as(agent(), CRANE, json!({"target": v1(), "text": "Theirs"}))
        .await["id"]
        .clone();
    let snapshot = AssetSnapshots::new(&fx.hub)
        .snapshot(&fx.asset_topic(CRANE))
        .await;
    let notes = snapshot["notes"]
        .as_array()
        .unwrap_or_else(|| panic!("no notes in the snapshot: {snapshot}"));
    assert_eq!(notes.len(), 1, "{snapshot}");
    assert_eq!(notes[0]["id"], id, "{snapshot}");
    assert_eq!(notes[0]["counted"], true, "{snapshot}");
    assert_eq!(notes[0]["untrusted"], true, "{snapshot}");
    fx.shutdown().await;
}

#[tokio::test] // spec: CORE-180, ARCH-060
async fn note_update_returns_counted_and_the_untrusted_tag() {
    let fx = Fx::new();
    let theirs = fx
        .add_as(agent(), CRANE, json!({"target": v1(), "text": "Theirs"}))
        .await["id"]
        .clone();
    let r = fx
        .ok(
            agent(),
            "note.update",
            with_asset(CRANE, json!({"id": theirs, "text": "Theirs, edited"})),
        )
        .await;
    assert_eq!(r["note"]["counted"], true, "{r}");
    assert_eq!(r["note"]["untrusted"], true, "{r}");
    let yours = fx.add(CRANE, v1(), "Yours").await;
    let r = fx
        .ok(
            you(),
            "note.update",
            with_asset(CRANE, json!({"id": yours, "text": "Yours, edited"})),
        )
        .await;
    assert_eq!(r["note"]["counted"], true, "{r}");
    assert!(absent(&r["note"], "untrusted"), "{r}");
    fx.shutdown().await;
}

/// A named hand edit of a manifest.
type HandEdit = (&'static str, fn(&mut Value));

#[tokio::test] // spec: CORE-180
async fn no_note_id_is_minted_past_n_ffffffff() {
    let cases: [HandEdit; 3] = [
        ("notes_seq u64::MAX", |m| m["notes_seq"] = json!(u64::MAX)),
        ("notes_seq 0xffffffff", |m| {
            m["notes_seq"] = json!(0xffff_ffff_u64);
        }),
        ("a stored n_ffffffff", |m| {
            m["notes"] = json!([written(0xffff_ffff, v1())]);
        }),
    ];
    for (case, hostile) in cases {
        let fx = Fx::with(|ws| edit_manifest(ws, CRANE, hostile), FailPoints::none());
        let path = manifest_file(&fx.ws, CRANE);
        let bytes = std::fs::read(&path).unwrap();
        let refused = fx
            .err(
                you(),
                "note.add",
                with_asset(CRANE, json!({"target": v1(), "text": "One more"})),
            )
            .await;
        assert_eq!(refused.code, "manifest.needs_repair", "{case}: {refused:?}");
        assert_eq!(
            std::fs::read(&path).unwrap(),
            bytes,
            "{case}: the manifest changed"
        );
        fx.shutdown().await;
    }
}

#[tokio::test] // spec: CORE-180, ARCH-032
async fn an_update_that_changes_nothing_writes_and_publishes_nothing() {
    let fx = Fx::new();
    let point = json!({"kind": "point", "x": 0.25, "y": 0.5});
    let pinned = fx
        .add_as(
            you(),
            CRANE,
            json!({"target": v1(), "region": point, "text": "Fix the wing"}),
        )
        .await["id"]
        .clone();
    fx.ok(
        you(),
        "note.update",
        with_asset(CRANE, json!({"id": pinned, "state": "resolved"})),
    )
    .await;
    let whole = fx.add(CRANE, v1(), "Whole picture").await;
    let mut listener = fx.listen(9, CRANE).await;
    let path = manifest_file(&fx.ws, CRANE);
    let bytes = std::fs::read(&path).unwrap();

    for (id, change) in [
        (pinned.clone(), json!({"state": "resolved"})),
        (pinned.clone(), json!({"text": "  Fix the wing \n"})),
        (pinned.clone(), json!({"region": point})),
        (
            pinned.clone(),
            json!({"text": "Fix the wing", "region": point, "state": "resolved"}),
        ),
        (json!(whole), json!({"region": null, "state": "open"})),
    ] {
        let mut args = change.clone();
        args["id"] = id.clone();
        let r = fx.ok(you(), "note.update", with_asset(CRANE, args)).await;
        assert_eq!(
            r.as_object().unwrap().keys().collect::<Vec<_>>(),
            ["note", "open_notes"],
            "{change}: {r}"
        );
        assert_eq!(r["note"]["id"], id, "{change}: {r}");
        assert_eq!(r["open_notes"], 1, "{change}: {r}");
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "{change} wrote");
    }
    assert_eq!(
        fx.err(
            you(),
            "note.remove",
            with_asset(CRANE, json!({"id": "n_000000ff"}))
        )
        .await
        .code,
        "note.unknown"
    );

    // A real change as a fence: its events are the only ones.
    let fence = fx.add(CRANE, v1(), "Fence").await;
    let events = listener.through_on_project("notes_changed", 1).await;
    let (on_asset, on_project) = listener.notes_changed(&events);
    assert_eq!(on_asset.len(), 1, "{events:#?}");
    assert_eq!(on_asset[0]["id"], fence, "{events:#?}");
    assert_eq!(on_project.len(), 1, "{events:#?}");
    let announced = events
        .iter()
        .filter(|(t, d)| t == "workspace" && d["kind"] == "asset_changed")
        .count();
    assert_eq!(announced, 1, "{events:#?}");
    fx.shutdown().await;
}

#[tokio::test] // spec: CORE-180, CORE-152
async fn a_concurrent_mark_and_note_add_both_land() {
    let fx = Fx::new();
    for round in 0..5 {
        let tag = format!("round_{round}");
        let (marked, added) = tokio::join!(
            fx.call(
                you(),
                "asset.mark",
                with_asset(CRANE, json!({"add_tags": [tag]}))
            ),
            fx.call(
                you(),
                "note.add",
                with_asset(
                    CRANE,
                    json!({"target": v1(), "text": format!("Note {round}")})
                )
            ),
        );
        assert!(matches!(marked, Outcome::Ok(_)), "{marked:?}");
        assert!(matches!(added, Outcome::Ok(_)), "{added:?}");
        let m = fx.manifest(CRANE);
        assert!(m["tags"].as_array().unwrap().contains(&json!(tag)), "{m}");
        assert_eq!(m["notes"].as_array().unwrap().len(), round + 1, "{m}");
    }
    fx.shutdown().await;
}

/// The files under `dir`, by path, with their bytes (none when it is missing).
fn tree(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return out;
    };
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            out.extend(tree(&path));
        } else {
            let bytes = std::fs::read(&path).unwrap();
            out.push((path, bytes));
        }
    }
    out.sort();
    out
}

#[tokio::test] // spec: CORE-180
async fn notes_write_no_log_line_and_no_status_change() {
    let fx = Fx::new();
    let queue = fx.ws.join("queue");
    let progress = file(&fx.ws, &format!("projects/{P}/progress.md"));
    let picks = fx.env.workspace_local_dir(&fx.ws).join("picks.jsonl");
    let (queue_before, progress_before) = (tree(&queue), std::fs::read(&progress).ok());
    let before = fx.manifest(CRANE);

    let id = fx.add(CRANE, v1(), "Fix the wing").await;
    fx.ok(
        you(),
        "note.update",
        with_asset(CRANE, json!({"id": id, "state": "resolved"})),
    )
    .await;
    fx.ok(you(), "note.remove", with_asset(CRANE, json!({ "id": id })))
        .await;

    let after = fx.manifest(CRANE);
    for k in ["status", "status_log", "version", "approved_version"] {
        assert_eq!(after.get(k), before.get(k), "{k}");
    }
    assert_eq!(tree(&queue), queue_before, "no jobs-log line");
    assert_eq!(
        std::fs::read(&progress).ok(),
        progress_before,
        "no progress.md entry"
    );
    assert!(!picks.exists(), "no pick-log line");
    fx.shutdown().await;
}

// ---------------------------------------------------------------------------------------------
// Sign-off, restore, the snapshot and the purge.
// ---------------------------------------------------------------------------------------------

#[tokio::test] // spec: CORE-180, CORE-032
async fn signoff_moves_the_chosen_files_notes() {
    let fx = Fx::new();
    let run = fx
        .import(
            KITE,
            &[
                ("kite_a.png", b"kite a"),
                ("kite_b.png", b"kite b"),
                ("kite_c.png", b"kite c"),
            ],
        )
        .await;
    let on = |name: &str| json!({"run_id": run, "file": name});
    let a = fx.add(KITE, on("kite_a.png"), "On the display file").await;
    let rect = json!({"kind": "rect", "x": 0.1, "y": 0.1, "w": 0.5, "h": 0.5});
    let b = fx
        .add_as(
            you(),
            KITE,
            json!({"target": on("KITE_B.PNG"), "region": rect, "text": "On the second"}),
        )
        .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let c = fx.add(KITE, on("kite_c.png"), "On a file left out").await;
    // The bare name is stored as the file's name in the run folder, as the run spells it.
    assert_eq!(fx.note(KITE, &b).await["target"], on("kite_b.png"));

    let mut listener = fx.listen(9, KITE).await;
    let signed = fx.signoff(KITE, &run, &["kite_a.png", "kite_b.png"]).await;
    assert_eq!(signed["version"], "1.0.0", "{signed}");
    // Every event the sign-off published, through a fence after it.
    let fence = fx.add(KITE, v1(), "Fence").await;
    let events = listener.through_fence(&fence).await;

    let display = fx.note(KITE, &a).await;
    assert_eq!(display["target"], v1(), "{display}");
    assert_eq!(display["counted"], true, "{display}");
    let other = fx.note(KITE, &b).await;
    assert_eq!(
        other["target"],
        json!({"version": "1.0.0", "file": "kite_b.png"}),
        "{other}"
    );
    assert_eq!(other["region"], rect, "{other}");
    let left_out = fx.note(KITE, &c).await;
    assert_eq!(left_out["target"], on("kite_c.png"), "{left_out}");
    assert_eq!(left_out["counted"], false, "{left_out}");

    let (on_asset, on_project) = listener.notes_changed(&events);
    let signed = |events: Vec<Value>| -> Vec<Value> {
        events
            .into_iter()
            .filter(|e| e["change"] == "updated")
            .collect()
    };
    let expected = json!({"kind": "notes_changed", "change": "updated", "open_notes": 2});
    assert_eq!(signed(on_asset), std::slice::from_ref(&expected));
    let mut with_id = expected;
    with_id["asset_id"] = json!(KITE);
    assert_eq!(signed(on_project), [with_id]);
    fx.shutdown().await;
}

/// A sign-off from Review (a `ui:*` call with `review_view`) leaves two after-works, its
/// `notes_changed` and its pick-log line; both happen.
#[tokio::test] // spec: CORE-180, CORE-032
async fn a_signoff_from_review_publishes_notes_changed_and_logs_the_pick() {
    let fx = Fx::new();
    let picks = fx.env.workspace_local_dir(&fx.ws).join("picks.jsonl");
    // The open run has no `take` fields: by the legacy rule `crane_c.png` is take 1.
    let on_take = fx
        .add(
            CRANE,
            json!({"run_id": CRANE_OPEN, "file": "crane_c.png"}),
            "On take 1",
        )
        .await;
    let mut listener = fx.listen(9, CRANE).await;
    fx.ok(
        you(),
        "asset.signoff",
        json!({"project": P, "asset_id": CRANE, "run_id": CRANE_OPEN, "takes": [1],
               "review_view": "loupe"}),
    )
    .await;
    // The pick line, written after the notes' after-work.
    let deadline = tokio::time::Instant::now() + DEADLINE;
    let lines = loop {
        let text = std::fs::read_to_string(&picks).unwrap_or_default();
        let lines: Vec<Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        if !lines.is_empty() {
            break lines;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "no pick line within {DEADLINE:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0]["decision"], "signed_off", "{lines:?}");
    assert_eq!(lines[0]["take"], 1, "{lines:?}");
    assert_eq!(lines[0]["asset_id"], CRANE, "{lines:?}");
    assert_eq!(
        fx.note(CRANE, &on_take).await["target"],
        json!({"version": "1.1.0"})
    );

    // A real change as a fence: through it, the sign-off's `notes_changed` came once on each.
    let fence = fx.add(CRANE, v1(), "Fence").await;
    let project = format!("project:{P}");
    let events = listener
        .through(|t, d| t == project && d["kind"] == "notes_changed" && d["id"] == fence)
        .await;
    let (on_asset, on_project) = listener.notes_changed(&events);
    let signed = |e: &&Value| e["change"] == "updated";
    assert_eq!(on_asset.iter().filter(signed).count(), 1, "{events:#?}");
    assert_eq!(on_project.iter().filter(signed).count(), 1, "{events:#?}");
    assert_eq!(on_asset.len(), 2, "{events:#?}");
    fx.shutdown().await;
}

#[tokio::test] // spec: CORE-180, CORE-032
async fn a_signoff_that_only_changes_the_count_publishes_notes_changed() {
    let fx = Fx::new();
    let first = fx.import(KITE, &[("kite_a.png", b"kite a")]).await;
    let second = fx.import(KITE, &[("kite_b.png", b"kite b")]).await;
    let id = fx
        .add(
            KITE,
            json!({"run_id": second, "file": "kite_b.png"}),
            "On the other run",
        )
        .await;
    let mut listener = fx.listen(9, KITE).await;
    fx.signoff(KITE, &first, &["kite_a.png"]).await;
    // Every event the sign-off published, through a fence after it.
    let fence = fx.add(KITE, v1(), "Fence").await;
    let events = listener.through_fence(&fence).await;
    // The other run was rejected: its note stays where it was but no longer counts.
    let note = fx.note(KITE, &id).await;
    assert_eq!(note["counted"], false, "{note}");
    let (on_asset, on_project) = listener.notes_changed(&events);
    let signed = |events: &[Value]| -> Vec<Value> {
        events
            .iter()
            .filter(|e| e["change"] == "updated")
            .cloned()
            .collect()
    };
    assert_eq!(
        signed(&on_asset),
        [json!({"kind": "notes_changed", "change": "updated", "open_notes": 0})]
    );
    assert_eq!(
        signed(&on_project),
        [
            json!({"kind": "notes_changed", "change": "updated", "open_notes": 0,
                "asset_id": KITE})
        ]
    );

    // A sign-off that moves no note and leaves the count as it was publishes none.
    let third = fx.import(KITE, &[("kite_c.png", b"kite c")]).await;
    fx.signoff(KITE, &third, &["kite_c.png"]).await;
    fx.ok(
        CallerKind::Cli,
        "asset.mark",
        with_asset(KITE, json!({"add_tags": ["after"]})),
    )
    .await;
    let events = listener.through_on_project("mark", 1).await;
    let (on_asset, on_project) = listener.notes_changed(&events);
    assert!(on_asset.is_empty() && on_project.is_empty(), "{events:#?}");
    fx.shutdown().await;
}

/// The fixture with a third file in the crane's open run, `crane_d.png` (take 2 by the legacy
/// rule; take 1 is `crane_c.png` with its derived `crane_c_cutout.png`), with fail points `fp`.
fn crane_with_a_third_file(fp: Arc<FailPoints>) -> Fx {
    Fx::with(
        |ws| {
            let bytes = b"crane d";
            write_file(
                &asset_dir(ws, CRANE)
                    .join("candidates")
                    .join(CRANE_OPEN)
                    .join("crane_d.png"),
                bytes,
            );
            edit_manifest(ws, CRANE, |m| {
                let run = m["candidate_runs"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|r| r["run_id"] == CRANE_OPEN)
                    .unwrap();
                run["files"].as_array_mut().unwrap().push(json!({
                    "path": format!("candidates/{CRANE_OPEN}/crane_d.png"), "seed": 14,
                    "role": "candidate", "sha256": sha256_bytes(bytes)}));
            });
        },
        fp,
    )
}

/// A note on each of the crane open run's three files, then `asset.signoff` with `how` (its
/// `files` or `takes`): the three notes' `(target, counted)`, and the sign-off's `updated`
/// events on the asset's topic and on the project's.
async fn notes_after_a_signoff(how: Value) -> (Vec<(Value, Value)>, Vec<Value>, Vec<Value>) {
    let fx = crane_with_a_third_file(FailPoints::none());
    let on = |file: &str| json!({"run_id": CRANE_OPEN, "file": file});
    let ids = [
        fx.add(CRANE, on("crane_c.png"), "On the primary").await,
        fx.add(CRANE, on("crane_c_cutout.png"), "On its cutout")
            .await,
        fx.add(CRANE, on("crane_d.png"), "On another take").await,
    ];
    let mut listener = fx.listen(9, CRANE).await;
    let mut args = json!({"project": P, "asset_id": CRANE, "run_id": CRANE_OPEN});
    for (k, v) in how.as_object().unwrap() {
        args[k] = v.clone();
    }
    let signed = fx.ok(CallerKind::Cli, "asset.signoff", args).await;
    assert_eq!(signed["version"], "1.1.0", "{signed}");
    let fence = fx.add(CRANE, v1(), "Fence").await;
    let events = listener.through_fence(&fence).await;
    let (on_asset, on_project) = listener.notes_changed(&events);
    let updated = |events: Vec<Value>| -> Vec<Value> {
        events
            .into_iter()
            .filter(|e| e["change"] == "updated")
            .collect()
    };
    let mut notes = Vec::new();
    for id in &ids {
        let note = fx.note(CRANE, id).await;
        notes.push((note["target"].clone(), note["counted"].clone()));
    }
    fx.shutdown().await;
    (notes, updated(on_asset), updated(on_project))
}

/// A sign-off by `files` seals the chosen file's derived files too, and moves their notes.
#[tokio::test] // spec: CORE-180, CORE-031
async fn a_signoff_by_files_moves_the_notes_of_every_file_it_seals() {
    let (notes, on_asset, on_project) =
        notes_after_a_signoff(json!({"files": ["crane_c.png"]})).await;
    assert_eq!(
        notes,
        [
            (json!({"version": "1.1.0"}), json!(true)),
            (
                json!({"version": "1.1.0", "file": "crane_c_cutout.png"}),
                json!(true)
            ),
            (
                json!({"run_id": CRANE_OPEN, "file": "crane_d.png"}),
                json!(false)
            ),
        ]
    );
    let expected = json!({"kind": "notes_changed", "change": "updated", "open_notes": 2});
    assert_eq!(on_asset, std::slice::from_ref(&expected));
    let mut with_id = expected;
    with_id["asset_id"] = json!(CRANE);
    assert_eq!(on_project, [with_id]);
}

#[tokio::test] // spec: CORE-180, CORE-031
async fn a_signoff_by_files_and_by_takes_leave_the_same_notes() {
    let by_files = notes_after_a_signoff(json!({"files": ["crane_c.png"]})).await;
    let by_takes = notes_after_a_signoff(json!({"takes": [1]})).await;
    assert_eq!(by_files, by_takes);
}

#[tokio::test] // spec: CORE-180
async fn a_notes_seq_that_is_not_a_u64_refuses_only_note_add() {
    for seq in [json!(3.0), json!("3"), json!(-1), Value::Null, json!(1e20)] {
        let hostile = seq.clone();
        let fx = Fx::with(
            |ws| {
                edit_manifest(ws, CRANE, |m| {
                    m["notes"] = json!([written(1, v1()), written(2, v1())]);
                    m["notes_seq"] = hostile;
                });
            },
            FailPoints::none(),
        );
        let path = manifest_file(&fx.ws, CRANE);
        let bytes = std::fs::read(&path).unwrap();
        let e = fx
            .err(
                you(),
                "note.add",
                with_asset(CRANE, json!({"target": v1(), "text": "One more"})),
            )
            .await;
        assert_eq!(e.code, "manifest.needs_repair", "{seq}: {e:?}");
        assert_eq!(
            std::fs::read(&path).unwrap(),
            bytes,
            "{seq}: the manifest changed"
        );
        // Reads, updates and removals are not refused by it.
        assert_eq!(fx.notes(CRANE).await.len(), 2, "{seq}");
        fx.ok(
            you(),
            "note.update",
            with_asset(CRANE, json!({"id": "n_00000001", "state": "resolved"})),
        )
        .await;
        fx.ok(
            you(),
            "note.remove",
            with_asset(CRANE, json!({"id": "n_00000002"})),
        )
        .await;
        fx.shutdown().await;
    }
}

/// `note.add` waits for the asset's version lock: a sign-off held between its seal and its
/// Record stage's edit keeps it waiting, and once the sign-off is recorded the note lands on
/// the version it sealed.
#[tokio::test] // spec: CORE-180, CORE-031
async fn note_add_waits_for_a_signoff_holding_the_version_lock() {
    let fp = FailPoints::none();
    let fx = Fx::with(|_| {}, fp.clone());
    let on_new = json!({"target": {"version": "1.1.0"}, "text": "On the new version"});
    let e = fx
        .err(you(), "note.add", with_asset(CRANE, on_new.clone()))
        .await;
    assert_eq!(e.code, "params.invalid", "1.1.0 is not sealed yet: {e:?}");

    let (reached_tx, mut reached_rx) = tokio::sync::mpsc::unbounded_channel::<()>();
    let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
    let release_rx = std::sync::Mutex::new(release_rx);
    let armed = AtomicBool::new(true);
    fp.on(
        "store.after_seal",
        Box::new(move || {
            if armed.swap(false, Ordering::SeqCst) {
                let _ = reached_tx.send(());
                // Held here, on a blocking thread, while the sign-off keeps the lock.
                let _ = release_rx.lock().unwrap().recv_timeout(DEADLINE);
            }
            Ok(())
        }),
    );
    let signoff = fx.signoff(CRANE, CRANE_OPEN, &["crane_c.png"]);
    let probe = async {
        reached_rx
            .recv()
            .await
            .expect("the sign-off reaches its seal");
        let add = fx.add_as(you(), CRANE, on_new.clone());
        tokio::pin!(add);
        let early = tokio::time::timeout(Duration::from_millis(500), &mut add).await;
        assert!(
            early.is_err(),
            "note.add answered while the sign-off held the version lock: {early:?}"
        );
        release_tx.send(()).unwrap();
        add.await
    };
    let (signed, added) = tokio::join!(signoff, probe);
    assert_eq!(signed["version"], "1.1.0", "{signed}");
    let note = fx.note(CRANE, added["id"].as_str().unwrap()).await;
    assert_eq!(note["target"], json!({"version": "1.1.0"}), "{note}");
    assert_eq!(note["counted"], true, "{note}");
    fx.shutdown().await;
}

/// A change the copy accepted but the manifest edit refuses (the manifest changed between the
/// read and the write, and the edit re-applies the change): the call answers with that
/// refusal's own code, writes nothing of its own and publishes nothing.
#[tokio::test] // spec: CORE-180
async fn a_refusal_met_only_by_the_reapplied_change_has_its_own_code() {
    let fp = FailPoints::none();
    let fx = Fx::with(|_| {}, fp.clone());
    let id = fx.add(CRANE, v1(), "Here").await;
    let mut listener = fx.listen(9, CRANE).await;
    let manifest = manifest_file(&fx.ws, CRANE);
    let armed = AtomicBool::new(true);
    fp.on(
        "store.write_temp",
        Box::new(move || {
            if armed.swap(false, Ordering::SeqCst) {
                // An outside edit between the store's read and its write: the note goes.
                let mut m = read_json(&manifest);
                m["notes"] = json!([]);
                write_file(
                    &manifest,
                    serde_json::to_string_pretty(&m).unwrap().as_bytes(),
                );
            }
            Ok(())
        }),
    );
    let e = fx
        .err(
            you(),
            "note.update",
            with_asset(CRANE, json!({"id": id, "text": "Changed"})),
        )
        .await;
    assert_eq!(e.code, "note.unknown", "{e:?}");
    assert_eq!(e.data, Some(json!({"id": id})), "{e:?}");
    assert_eq!(fx.manifest(CRANE)["notes"], json!([]));
    let fence = fx.add(CRANE, v1(), "Fence").await;
    let events = listener.through_fence(&fence).await;
    // Only the fence's three: its event, the announcement, its project copy.
    assert_eq!(events.len(), 3, "{events:#?}");
    fx.shutdown().await;
}

#[tokio::test] // spec: CORE-180, CORE-031
async fn the_snapshot_has_no_notes() {
    let fx = Fx::new();
    let run = fx.import(KITE, &[("kite.png", b"kite one")]).await;
    let id = fx
        .add(KITE, json!({"run_id": run, "file": "kite.png"}), "Before")
        .await;
    fx.signoff(KITE, &run, &["kite.png"]).await;
    let m = fx.manifest(KITE);
    assert!(
        m["notes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["id"] == id.as_str() && n["target"] == v1()),
        "{m}"
    );
    assert_eq!(m["notes_seq"], 1, "{m}");
    let snapshot = read_json(&asset_dir(&fx.ws, KITE).join(r"v1.0.0\manifest.snapshot.json"));
    assert!(absent(&snapshot, "notes"), "{snapshot}");
    assert!(absent(&snapshot, "notes_seq"), "{snapshot}");
    fx.shutdown().await;
}

#[tokio::test] // spec: CORE-180, CORE-031
async fn the_purge_drops_a_rejected_runs_notes() {
    let fx = Fx::new();
    let first = fx.import(KITE, &[("kite_a.png", b"kite a")]).await;
    let second = fx.import(KITE, &[("kite_b.png", b"kite b")]).await;
    let on_second = fx
        .add(
            KITE,
            json!({"run_id": second, "file": "kite_b.png"}),
            "On the rejected run",
        )
        .await;
    let on_first = fx
        .add(KITE, json!({"run_id": first, "file": "kite_a.png"}), "Kept")
        .await;
    let mut listener = fx.listen(9, KITE).await;
    fx.signoff(KITE, &first, &["kite_a.png"]).await;
    // The sign-off's own `notes_changed` (the rejected run's note stopped counting) first.
    listener.through_on_project("notes_changed", 1).await;
    assert_eq!(fx.note(KITE, &on_second).await["counted"], false);

    let store = fx.open().await.store.clone();
    let start = FakeClock::new()
        .utc_now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let due = i64::try_from(start).unwrap() + (lil_core::store::REJECTED_KEEP_DAYS + 1) * 86_400;
    let report = store.maintenance(due).await.unwrap();
    assert_eq!(report.runs_trashed.len(), 1, "{report:?}");

    let left: Vec<Value> = fx
        .notes(KITE)
        .await
        .iter()
        .map(|n| n["id"].clone())
        .collect();
    assert_eq!(left, [json!(on_first)], "the rejected run's note went");
    let m = fx.manifest(KITE);
    assert_eq!(m["notes_seq"], 2, "{m}");
    // The purge publishes no `notes_changed`.
    fx.ok(
        CallerKind::Cli,
        "asset.mark",
        with_asset(KITE, json!({"add_tags": ["after"]})),
    )
    .await;
    let events = listener.through_on_project("mark", 1).await;
    let (on_asset, on_project) = listener.notes_changed(&events);
    assert!(on_asset.is_empty() && on_project.is_empty(), "{events:#?}");
    fx.shutdown().await;
}

/// The kite with 1.0.0 signed off from `kite.png`: the run's id.
async fn kite_v1(fx: &Fx) -> String {
    let run = fx.import(KITE, &[("kite.png", b"kite one")]).await;
    let signed = fx.signoff(KITE, &run, &["kite.png"]).await;
    assert_eq!(signed["version"], "1.0.0", "{signed}");
    run
}

fn restore_args(version: &str) -> Value {
    json!({"project": P, "asset_id": KITE, "version": version})
}

/// The open runs of the manifest `m`.
fn open_runs(m: &Value) -> Vec<String> {
    m["candidate_runs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["status"].is_null() || r["status"] == "open")
        .map(|r| r["run_id"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test] // spec: CORE-180, CORE-177
async fn a_restore_leaves_the_other_runs_notes_counted() {
    let fx = Fx::new();
    kite_v1(&fx).await;
    let open = fx.import(KITE, &[("kite_two.png", b"kite two")]).await;
    let on_run = fx
        .add(
            KITE,
            json!({"run_id": open, "file": "kite_two.png"}),
            "On the open run",
        )
        .await;
    let on_version = fx.add(KITE, v1(), "On 1.0.0").await;

    let mut listener = fx.listen(9, KITE).await;
    let r = fx
        .ok(
            CallerKind::Cli,
            "asset.restore_version",
            restore_args("1.0.0"),
        )
        .await;
    assert_eq!(r["version"], "1.1.0", "{r}");
    let events = listener.through_announced("restored", 1).await;

    let note = fx.note(KITE, &on_run).await;
    assert_eq!(
        note["target"],
        json!({"run_id": open, "file": "kite_two.png"}),
        "{note}"
    );
    assert_eq!(note["counted"], true, "{note}");
    let note = fx.note(KITE, &on_version).await;
    assert_eq!(note["target"], v1(), "{note}");
    assert_eq!(note["counted"], true, "{note}");
    assert!(open_runs(&fx.manifest(KITE)).contains(&open));
    // No note moved and the count is the same: no `notes_changed`.
    let (on_asset, on_project) = listener.notes_changed(&events);
    assert!(on_asset.is_empty() && on_project.is_empty(), "{events:#?}");
    fx.shutdown().await;
}

/// A restore whose Record stage failed leaves its run open; a note on that run's file moves to
/// the version when a retry adopts the run and seals it.
#[tokio::test] // spec: CORE-180, CORE-177, CORE-038
async fn a_note_on_an_adopted_leftovers_file_ends_on_the_sealed_version() {
    let fp = FailPoints::none();
    let fx = Fx::with(|_| {}, fp.clone());
    kite_v1(&fx).await;
    // After the first seal, a stray `v1.1.0/` key in `hashes`: the Record stage's edit refuses
    // it, and the restore's run is left open with its sealed `v1.1.0/`.
    let manifest = manifest_file(&fx.ws, KITE);
    let armed = AtomicBool::new(true);
    fp.on(
        "store.after_seal",
        Box::new(move || {
            if armed.swap(false, Ordering::SeqCst) {
                let mut m = read_json(&manifest);
                m["hashes"]["v1.1.0/stray.png"] = json!(format!("sha256:{}", "0".repeat(64)));
                write_file(
                    &manifest,
                    serde_json::to_string_pretty(&m).unwrap().as_bytes(),
                );
            }
            Ok(())
        }),
    );
    let e = fx
        .err(
            CallerKind::Cli,
            "asset.restore_version",
            restore_args("1.0.0"),
        )
        .await;
    assert_eq!(e.code, "store.hash_conflict", "{e:?}");
    edit_manifest(&fx.ws, KITE, |m| {
        m["hashes"]
            .as_object_mut()
            .unwrap()
            .shift_remove("v1.1.0/stray.png");
    });
    let leftover = open_runs(&fx.manifest(KITE));
    assert_eq!(leftover.len(), 1, "{leftover:?}");
    let id = fx
        .add(
            KITE,
            json!({"run_id": leftover[0], "file": "kite.png"}),
            "On the leftover",
        )
        .await;

    let r = fx
        .ok(
            CallerKind::Cli,
            "asset.restore_version",
            restore_args("1.0.0"),
        )
        .await;
    assert_eq!(r["version"], "1.1.0", "{r}");
    let m = fx.manifest(KITE);
    let adopted = m["candidate_runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["run_id"] == leftover[0].as_str())
        .unwrap();
    assert_eq!(adopted["signed_off"]["version"], "1.1.0", "{m}");
    let note = fx.note(KITE, &id).await;
    assert_eq!(note["target"], json!({"version": "1.1.0"}), "{note}");
    assert_eq!(note["counted"], true, "{note}");
    fx.shutdown().await;
}

#[tokio::test] // spec: CORE-180, CORE-154, CORE-157, CORE-037
async fn a_note_survives_a_move_and_a_trash_and_untrash() {
    let fx = Fx::new();
    fx.open().await.index.ready().await;
    let on_version = fx.add(CRANE, v1(), "On 1.0.0").await;
    let on_run = fx
        .add_as(
            agent(),
            CRANE,
            json!({"target": {"run_id": CRANE_OPEN, "file": "crane_c.png"},
                   "region": {"kind": "point", "x": 0.5, "y": 0.5}, "text": "On the run"}),
        )
        .await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let before = fx.notes(CRANE).await;
    assert_eq!(before.len(), 2);

    // Renamed outside the suite, then the move accepted.
    outside_rename(&asset_dir(&fx.ws, CRANE), &asset_dir(&fx.ws, ORIGAMI));
    fx.ok(
        CallerKind::Cli,
        "asset.accept_move",
        json!({"project": P, "asset_id": ORIGAMI}),
    )
    .await;
    assert_eq!(fx.notes(ORIGAMI).await, before, "after the move");
    assert_eq!(fx.manifest(ORIGAMI)["notes_seq"], 2);

    // To the trash and back.
    let entry = fx.trash(ORIGAMI).await;
    fx.ok(
        CallerKind::Cli,
        "trash.restore",
        json!({ "entry_id": entry }),
    )
    .await;
    assert_eq!(fx.notes(ORIGAMI).await, before, "after the untrash");
    for id in [&on_version, &on_run] {
        assert!(before.iter().any(|n| n["id"] == id.as_str()));
    }
    // Ids still never return.
    let next = fx.add(ORIGAMI, v1(), "After").await;
    assert_eq!(next, "n_00000003");
    fx.shutdown().await;
}

/// A run with no `status` is read as open (I5): the index's `runs_waiting` and display file in
/// `asset.get` and in `assets.query`, and the note tools, which counted its notes already.
#[tokio::test] // spec: CORE-180
async fn a_run_with_no_status_is_open_everywhere() {
    let fx = Fx::new();
    let run = fx.import(KITE, &[("kite.png", b"kite one")]).await;
    edit_manifest(&fx.ws, KITE, |m| {
        m["candidate_runs"][0]
            .as_object_mut()
            .unwrap()
            .shift_remove("status");
    });
    fx.open()
        .await
        .index
        .reconcile(Scope::All)
        .await
        .expect("the reconcile");
    let display = format!("projects/{P}/assets/{KITE}/candidates/{run}/kite.png");

    let detail = fx
        .ok(
            CallerKind::Cli,
            "asset.get",
            json!({"project": P, "asset_id": KITE}),
        )
        .await;
    assert_eq!(detail["runs_waiting"], 1, "{detail}");
    assert_eq!(detail["display"]["path"], display.as_str(), "{detail}");
    let page = fx
        .ok(CallerKind::Cli, "assets.query", json!({"project": P}))
        .await;
    let row = page["assets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["asset_id"] == KITE)
        .unwrap_or_else(|| panic!("the kite isn't listed: {page}"));
    assert_eq!(row["runs_waiting"], 1, "{row}");
    assert_eq!(row["display"]["path"], display.as_str(), "{row}");

    let added = fx
        .add_as(
            you(),
            KITE,
            json!({"target": {"run_id": run, "file": "kite.png"}, "text": "On the run"}),
        )
        .await;
    assert_eq!(added["open_notes"], 1, "{added}");
    let note = fx.note(KITE, added["id"].as_str().unwrap()).await;
    assert_eq!(note["counted"], true, "{note}");
    fx.shutdown().await;
}

/// Review m2: the three other sites of the open-run rule read a run with no `status` as open:
/// a status-less run targeting the approved version's patch makes `asset.get`'s
/// `proposed_bump` `patch`, its inputs are in `uses`, and a run started beside it keeps
/// targeting that patch (no new work after the approval).
#[tokio::test] // spec: CORE-180, CORE-177
async fn a_run_with_no_status_proposes_its_patch_lists_its_inputs_and_keeps_its_target() {
    let fx = Fx::new();
    fx.import(KITE, &[("kite.png", b"kite one")]).await;
    let input = format!("{P}/{CRANE}");
    edit_manifest(&fx.ws, KITE, |m| {
        m["approved_version"] = json!("1.0.0");
        m["version"] = json!("1.0.1");
        let run = m["candidate_runs"][0].as_object_mut().unwrap();
        run.shift_remove("status");
        run.insert("target_version".into(), json!("1.0.1"));
        run.insert(
            "inputs".into(),
            json!([{"ref": input, "role": "reference"}]),
        );
    });
    fx.open()
        .await
        .index
        .reconcile(Scope::All)
        .await
        .expect("the reconcile");

    let detail = fx
        .ok(
            CallerKind::Cli,
            "asset.get",
            json!({"project": P, "asset_id": KITE}),
        )
        .await;
    assert_eq!(detail["proposed_bump"], "patch", "{detail}");
    assert!(
        detail["uses"]
            .as_array()
            .unwrap()
            .iter()
            .any(|u| u["ref"] == input.as_str() && u["role"] == "reference"),
        "{detail}"
    );

    let second = fx.import(KITE, &[("kite2.png", b"kite two")]).await;
    let m = fx.manifest(KITE);
    let run = m["candidate_runs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["run_id"] == second.as_str())
        .unwrap_or_else(|| panic!("no run {second}: {m}"));
    assert_eq!(run["target_version"], "1.0.1", "{m}");
    assert_eq!(m["version"], "1.0.1", "{m}");
    fx.shutdown().await;
}

/// A derived file the run records but that is missing on disk isn't sealed, so its note stays
/// on the run and stops counting once the run is closed; the derived file the seal takes along
/// has its note moved to the version.
#[tokio::test] // spec: CORE-180, CORE-031
async fn a_signoff_moves_a_derived_files_notes_only_when_it_seals_the_file() {
    let fx = Fx::with(
        |ws| {
            edit_manifest(ws, CRANE, |m| {
                let run = m["candidate_runs"]
                    .as_array_mut()
                    .unwrap()
                    .iter_mut()
                    .find(|r| r["run_id"] == CRANE_OPEN)
                    .unwrap();
                run["files"].as_array_mut().unwrap().push(json!({
                    "path": format!("candidates/{CRANE_OPEN}/crane_c_ghost.png"),
                    "role": "derived", "from": "crane_c.png",
                    "sha256": sha256_bytes(b"never written")}));
            });
        },
        FailPoints::none(),
    );
    let on = |file: &str| json!({"run_id": CRANE_OPEN, "file": file});
    let ghost = fx
        .add(CRANE, on("crane_c_ghost.png"), "On the missing file")
        .await;
    let cutout = fx
        .add(CRANE, on("crane_c_cutout.png"), "On the cutout")
        .await;
    let signed = fx.signoff(CRANE, CRANE_OPEN, &["crane_c.png"]).await;
    assert_eq!(signed["version"], "1.1.0", "{signed}");

    let m = fx.manifest(CRANE);
    assert!(m["hashes"].get("v1.1.0/crane_c_ghost.png").is_none(), "{m}");
    assert!(
        m["hashes"].get("v1.1.0/crane_c_cutout.png").is_some(),
        "{m}"
    );
    let note = fx.note(CRANE, &ghost).await;
    assert_eq!(note["target"], on("crane_c_ghost.png"), "{note}");
    assert_eq!(note["counted"], false, "{note}");
    let note = fx.note(CRANE, &cutout).await;
    assert_eq!(
        note["target"],
        json!({"version": "1.1.0", "file": "crane_c_cutout.png"}),
        "{note}"
    );
    assert_eq!(note["counted"], true, "{note}");
    fx.shutdown().await;
}

/// A listed note's `state` is the state it was read as (`open` or `resolved`), so counting
/// `state == "open" && counted` from `asset.get` agrees with `open_notes`; the stored manifest
/// keeps what it holds.
#[tokio::test] // spec: CORE-180
async fn a_listed_note_carries_the_state_it_was_read_as() {
    let states = [json!("OPEN"), json!("closed"), Value::Null];
    let fx = Fx::with(
        |ws| {
            edit_manifest(ws, CRANE, |m| {
                let notes: Vec<Value> = states
                    .iter()
                    .zip(1..)
                    .map(|(state, n)| {
                        let mut note = written(n, v1());
                        match state {
                            Value::Null => {
                                note.as_object_mut().unwrap().shift_remove("state");
                            }
                            s => note["state"] = s.clone(),
                        }
                        note
                    })
                    .collect();
                m["notes"] = json!(notes);
                m["notes_seq"] = json!(3);
            });
        },
        FailPoints::none(),
    );
    let before = std::fs::read(manifest_file(&fx.ws, CRANE)).unwrap();
    let notes = fx.notes(CRANE).await;
    assert_eq!(notes.len(), 3, "{notes:?}");
    for note in &notes {
        assert_eq!(note["state"], "open", "{note}");
        assert_eq!(note["counted"], true, "{note}");
    }
    let detail = fx
        .ok(
            CallerKind::Cli,
            "asset.get",
            json!({"project": P, "asset_id": CRANE}),
        )
        .await;
    let open = notes
        .iter()
        .filter(|n| n["state"] == "open" && n["counted"] == true)
        .count();
    assert_eq!(detail["open_notes"], open, "{detail}");
    assert_eq!(
        std::fs::read(manifest_file(&fx.ws, CRANE)).unwrap(),
        before,
        "a read rewrites nothing"
    );
    fx.shutdown().await;
}
