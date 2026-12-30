//! The asset write tools (CORE-019, CORE-023, CORE-026, CORE-027, CORE-028, CORE-029, CORE-031,
//! CORE-032, CORE-047, CORE-051, CORE-052, CORE-053, ARCH-042, ARCH-060, ARCH-075, QA-005):
//! `asset.import` (copy and link-external), `asset.collect`, `asset.signoff`,
//! `asset.request_signoff` and `asset.pin_input`, and the read side of plan 4b's tile fields, Uses
//! and Used by (APP-147, APP-148), through the dispatcher of an in-process core
//! with the fake clock and ids (QA-031), on a copy of the spec fixture workspace under the
//! test's `TestEnv` root. Fixture files are written with `lil_testkit::files::write_file`.
//!
//! The tests are in `assets/`, one file per subject. This file holds the fixture and the helpers
//! that more than one of them uses.

#[path = "assets/candidate.rs"]
mod candidate;
#[path = "assets/events.rs"]
mod events;
#[path = "assets/failures.rs"]
mod failures;
#[path = "assets/import.rs"]
mod import;
#[path = "assets/instruction_names.rs"]
mod instruction_names;
#[path = "assets/marks.rs"]
mod marks;
#[path = "assets/open_runs.rs"]
mod open_runs;
#[path = "assets/restore.rs"]
mod restore;
#[path = "assets/status_log.rs"]
mod status_log;
#[path = "assets/tile_fields.rs"]
mod tile_fields;
#[path = "assets/trust.rs"]
mod trust;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use lil_core::events::EventBus;
use lil_core::pipeline::{
    RecordBranch, RecordPlan, apply_record, auto_pick, signed_off_by, start_candidate_run,
};
use lil_core::session::Session;
use lil_core::state::StateRegistry;
use lil_core::store::{ChangeSink, CommitOp, ManifestEdit, StoreError, StoreEvent, Writer, WsPath};
use lil_core::tools::{Dispatcher, PipelineHooks, TestGates, core_registry};
use lil_core::workspace::{OpenWorkspace, WorkspaceHub, WorkspaceRef};
use lil_platform::fs::{Probe, SystemProbe};
use lil_platform::paths::folder_key;
use lil_platform::{Clock, IdSource};
use lil_protocol::{CallerKind, EffectClass, ErrorBody, Outcome, ToolCallParams, ToolOutput};
use lil_schema::{
    AutoPick, AutoPickCandidate, AutoPickReason, CandidateFile, Gate, Manifest, StatusBy,
};
use lil_testkit::files::write_file;
use lil_testkit::{FakeClock, SeqIds, TestEnv, sha256_bytes, version_content_hash_of};
use serde_json::{Value, json};

const KITE: &str = "prop_kite";
const KITE_DIR: &str = "projects/sketchbook/assets/prop_kite";

fn key() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("assets-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// The file at the workspace-relative `rel`.
fn file(ws: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(ws.to_path_buf(), |p, c| p.join(c))
}

fn read_text(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&read_text(path))
        .unwrap_or_else(|e| panic!("{} is not JSON: {e}", path.display()))
}

fn ws_ref(ws: &Path) -> WorkspaceRef {
    let canonical = std::fs::canonicalize(ws).expect("canonicalize");
    let text = canonical.to_string_lossy().into_owned();
    WorkspaceRef {
        id: lil_platform::Env::workspace_hash(&canonical),
        path: PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)),
    }
}

/// The lines directly under `## Done` that are entries.
fn done_entries(text: &str) -> Vec<String> {
    text.lines()
        .skip_while(|l| l.trim_end() != "## Done")
        .skip(1)
        .take_while(|l| l.starts_with("- "))
        .map(str::to_string)
        .collect()
}

/// No ComfyUI engine: the inbox watches nothing.
struct NoEngine;

impl lil_core::inbox::EngineOutput for NoEngine {
    fn owned_output(&self) -> Option<PathBuf> {
        None
    }
}

/// An owned engine whose output folder is the one given.
struct EngineOutputAt(PathBuf);

impl lil_core::tools::OutputFolder for EngineOutputAt {
    fn owned_output(&self) -> Option<PathBuf> {
        Some(self.0.clone())
    }
}

/// An in-process core's dispatcher over a copy of the fixture workspace.
struct Fx {
    dispatcher: Dispatcher,
    hub: Arc<WorkspaceHub>,
    events: Arc<EventBus>,
    ws_ref: WorkspaceRef,
    ws: PathBuf,
    _states: Arc<StateRegistry>,
    /// Last: fields drop in order, and the folder cannot go while the dispatcher holds
    /// state.db open.
    env: TestEnv,
}

impl Fx {
    /// Closes the hub (each open workspace's watcher, index, `state.db` and `core.lock`) and
    /// joins the state actors, then removes the test's folder, which nothing holds open any
    /// more, and fails the test if anything in it was left behind.
    async fn shutdown(self) {
        let Fx {
            dispatcher,
            hub,
            _states: states,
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

    fn new() -> Fx {
        Fx::with(|_| {})
    }

    /// The fixture workspace after `setup` wrote into it, registered as the default.
    fn with(setup: impl FnOnce(&Path)) -> Fx {
        Fx::build(setup, |_| Arc::new(SystemProbe))
    }

    /// [`Fx::with`], with the probe `probe` makes for the test's env.
    fn build(setup: impl FnOnce(&Path), probe: impl FnOnce(&TestEnv) -> Arc<dyn Probe>) -> Fx {
        Fx::build_with(setup, probe, lil_core::store::FailPoints::none())
    }

    /// [`Fx::build`], with the store's fail points `fp` (hooks only).
    fn build_with(
        setup: impl FnOnce(&Path),
        probe: impl FnOnce(&TestEnv) -> Arc<dyn Probe>,
        fp: Arc<lil_core::store::FailPoints>,
    ) -> Fx {
        let env = TestEnv::new();
        let probe = probe(&env);
        let ws = env.copy_fixture_workspace("assets");
        setup(&ws);
        env.register_workspace(&ws, true);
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
        let gates = Arc::new(TestGates::new());
        // The outside files (`Fx::outside`) lie in the engine's output folder, so an agent may
        // import them (CORE-029).
        let services = lil_core::tools::AssetServices::unwired();
        let _ = services
            .engine_output
            .set(Arc::new(EngineOutputAt(env.root().join("import-src"))));
        let mut reg = core_registry(
            true,
            &gates,
            &states,
            &hub,
            &env.env,
            &probe,
            Arc::default(),
            &services,
        );
        // `inbox.keep`, over an inbox with no engine (nothing is watched).
        let inbox = lil_core::inbox::Inbox::new(
            hub.clone(),
            events.clone(),
            Arc::new(NoEngine),
            Arc::default(),
            lil_core::inbox::InboxOptions::default(),
        );
        lil_core::inbox::register_inbox_tools(&mut reg, &inbox);
        let lifecycle =
            lil_core::Lifecycle::new(clock.clone(), lil_core::lifecycle::IDLE_EXIT_AFTER);
        let dispatcher = Dispatcher::new(
            reg,
            PipelineHooks::plan2(),
            states.clone(),
            events.clone(),
            hub.clone(),
            ids,
            clock,
            lifecycle,
        );
        Fx {
            dispatcher,
            hub,
            events,
            ws_ref: ws_ref(&ws),
            ws,
            _states: states,
            env,
        }
    }

    async fn open(&self) -> Arc<OpenWorkspace> {
        self.hub
            .open(&self.ws_ref)
            .await
            .expect("the workspace opens")
    }

    async fn call_as(
        &self,
        caller: CallerKind,
        workspace: bool,
        name: &str,
        args: Value,
    ) -> Outcome<ToolOutput> {
        let Value::Object(arguments) = args else {
            panic!("arguments must be an object");
        };
        let write = !matches!(
            self.dispatcher
                .registry()
                .get(name)
                .map(|t| t.descriptor().effect),
            Some(EffectClass::Read)
        );
        let session = Arc::new(Session {
            id: "s_assets".into(),
            caller,
            non_interactive: false,
            workspace: workspace.then(|| self.ws_ref.clone()),
            capabilities: Vec::new(),
            client_pid: 1,
            profile_id: None,
        });
        let params = ToolCallParams {
            name: name.into(),
            arguments,
            idempotency_key: write.then(key),
            trace_id: None,
        };
        self.dispatcher.call(session, params).await
    }

    async fn output(&self, name: &str, args: Value) -> ToolOutput {
        match self
            .call_as(CallerKind::Cli, true, name, args.clone())
            .await
        {
            Outcome::Ok(out) => out,
            other => panic!("{name} {args}: {other:?}"),
        }
    }

    async fn ok(&self, name: &str, args: Value) -> Value {
        self.output(name, args).await.structured
    }

    async fn err(&self, name: &str, args: Value) -> ErrorBody {
        match self
            .call_as(CallerKind::Cli, true, name, args.clone())
            .await
        {
            Outcome::Error { error } => error,
            other => panic!("{name} {args} should fail: {other:?}"),
        }
    }

    /// A file outside the workspace.
    fn outside(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.env.root().join("import-src").join(name);
        write_file(&path, bytes);
        path
    }

    /// `asset.import` (copy) of the outside files `files` into `asset`; the result.
    async fn import(&self, asset: &str, files: &[(&str, &[u8])]) -> Value {
        let paths: Vec<String> = files
            .iter()
            .map(|(n, b)| self.outside(n, b).to_string_lossy().into_owned())
            .collect();
        self.ok(
            "asset.import",
            json!({"project": "sketchbook", "asset_id": asset, "type": "image",
                   "files": paths, "mode": "copy"}),
        )
        .await
    }

    async fn import_run(&self, asset: &str, name: &str, bytes: &[u8]) -> String {
        let r = self.import(asset, &[(name, bytes)]).await;
        r["run_id"].as_str().expect("a run id").to_string()
    }

    async fn signoff(&self, asset: &str, run: &str, files: &[&str], extra: Value) -> Value {
        let mut args = json!({"project": "sketchbook", "asset_id": asset, "run_id": run,
                              "files": files});
        for (k, v) in extra.as_object().unwrap() {
            args[k] = v.clone();
        }
        self.ok("asset.signoff", args).await
    }

    fn path(&self, rel: &str) -> PathBuf {
        file(&self.ws, rel)
    }

    fn manifest(&self, asset: &str) -> Value {
        read_json(&self.path(&format!(
            "projects/sketchbook/assets/{asset}/{asset}.manifest.json"
        )))
    }

    fn ws_id(&self) -> String {
        self.ws_ref.id.clone()
    }
}

fn is_uuid_v4(s: &str) -> bool {
    let groups: Vec<&str> = s.split('-').collect();
    groups.len() == 5
        && [8, 4, 4, 4, 12]
            .iter()
            .zip(&groups)
            .all(|(n, g)| g.len() == *n && g.bytes().all(|b| b.is_ascii_hexdigit()))
        && groups[2].starts_with('4')
}

fn run_of<'a>(m: &'a Value, run: &str) -> &'a Value {
    m["candidate_runs"]
        .as_array()
        .and_then(|runs| runs.iter().find(|r| r["run_id"] == run))
        .unwrap_or_else(|| panic!("no run {run}: {m}"))
}

fn assert_handoff(v: &Value) {
    for list in ["unlocks", "made_stale", "refs"] {
        assert!(v["handoff"][list].is_array(), "handoff.{list}: {v}");
    }
}

const CRANE: &str = "chr_paper_crane";

/// The manifest file of `asset` in the workspace at `ws`.
fn manifest_file(ws: &Path, asset: &str) -> PathBuf {
    file(
        ws,
        &format!("projects/sketchbook/assets/{asset}/{asset}.manifest.json"),
    )
}

/// Rewrites the manifest of `asset` in the workspace at `ws` with `edit`, before the core
/// starts.
fn edit_fixture_manifest(ws: &Path, asset: &str, edit: impl FnOnce(&mut Value)) {
    let path = manifest_file(ws, asset);
    let mut m = read_json(&path);
    edit(&mut m);
    write_file(
        &path,
        format!("{}\n", serde_json::to_string_pretty(&m).unwrap()).as_bytes(),
    );
}

/// The manifest's `status_log`.
fn status_log(m: &Value) -> Vec<Value> {
    m["status_log"]
        .as_array()
        .unwrap_or_else(|| panic!("no status_log: {m}"))
        .clone()
}

/// Edits the fixture manifest of `asset` (in `sketchbook`) in the workspace folder `ws`.
fn edit_manifest(ws: &Path, asset: &str, edit: impl FnOnce(&mut Value)) {
    let path = file(
        ws,
        &format!("projects/sketchbook/assets/{asset}/{asset}.manifest.json"),
    );
    let mut m = read_json(&path);
    edit(&mut m);
    write_file(&path, serde_json::to_string_pretty(&m).unwrap().as_bytes());
}

/// The summary of `asset` in an `assets.query` page.
fn summary_in<'a>(page: &'a Value, asset: &str) -> &'a Value {
    page["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|s| s["asset_id"] == asset))
        .unwrap_or_else(|| panic!("no {asset} in {page}"))
}

const LAMP: &str = "prop_signal_lamp";
/// The crane's open run (read by the legacy rule: take 1 is `crane_c.png` with the derived
/// `crane_c_cutout.png` as its companion) and its closed (`selected`) run.
const CRANE_OPEN_RUN: &str = "r_20261003_1400";

/// `asset.mark` arguments: `extra` on top of the project and `asset`.
fn mark_args(asset: &str, extra: Value) -> Value {
    let mut args = json!({"project": "sketchbook", "asset_id": asset});
    for (k, v) in extra.as_object().unwrap() {
        args[k] = v.clone();
    }
    args
}

/// Every file under the folder `root` with its bytes (empty when it is missing).
fn tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return out;
    };
    for e in entries.map(Result::unwrap) {
        let path = e.path();
        if path.is_dir() {
            out.extend(tree(&path));
        } else {
            out.insert(path.clone(), std::fs::read(&path).unwrap());
        }
    }
    out
}

/// The run `run` of the manifest `m`, to edit.
fn run_mut<'a>(m: &'a mut Value, run: &str) -> &'a mut Value {
    m["candidate_runs"]
        .as_array_mut()
        .and_then(|runs| runs.iter_mut().find(|r| r["run_id"] == run))
        .unwrap_or_else(|| panic!("no run {run}"))
}

/// The run of `m` signed off as `version`.
fn signed_run<'a>(m: &'a Value, version: &str) -> &'a Value {
    m["candidate_runs"]
        .as_array()
        .and_then(|runs| runs.iter().find(|r| r["signed_off"]["version"] == version))
        .unwrap_or_else(|| panic!("no run signed off as {version}: {m}"))
}

/// The kite signed off twice. `v1.0.0` by take: take 1 is `kite.png` (primary) with its
/// companion `kite_mask.png`, and the run has `source/kite.kra`; `v1.1.0` from a second run's
/// `kite.png`, with other bytes. Returns the first run's id.
async fn kite_versions(fx: &Fx) -> String {
    let first = fx
        .import(
            KITE,
            &[("kite.png", b"kite one"), ("kite_mask.png", b"mask one")],
        )
        .await;
    let run = first["run_id"].as_str().unwrap().to_string();
    edit_manifest(&fx.ws, KITE, |m| {
        let files = &mut run_mut(m, &run)["files"];
        files[0]["take"] = json!(1);
        files[0]["primary"] = json!(true);
        files[1]["take"] = json!(1);
    });
    write_file(
        &fx.path(&format!("{KITE_DIR}/candidates/{run}/source/kite.kra")),
        b"layered source",
    );
    let signed = fx
        .ok(
            "asset.signoff",
            json!({"project": "sketchbook", "asset_id": KITE, "run_id": run, "takes": [1]}),
        )
        .await;
    assert_eq!(signed["version"], "1.0.0", "{signed}");
    let second = fx.import_run(KITE, "kite.png", b"kite two").await;
    let signed = fx.signoff(KITE, &second, &["kite.png"], json!({})).await;
    assert_eq!(signed["version"], "1.1.0", "{signed}");
    run
}

fn restore_args(version: &str) -> Value {
    json!({"project": "sketchbook", "asset_id": KITE, "version": version})
}

/// The kinds of the events that reach `rx` within `wait`, in order, up to the first `stop`
/// kind.
async fn kinds_until(
    rx: &mut tokio::sync::mpsc::Receiver<String>,
    stop: &str,
    wait: std::time::Duration,
) -> Vec<String> {
    let deadline = tokio::time::Instant::now() + wait;
    let mut kinds = Vec::new();
    while tokio::time::Instant::now() < deadline {
        while let Ok(line) = rx.try_recv() {
            let v: Value = serde_json::from_str(&line).unwrap();
            let kind = v["params"]["data"]["kind"].as_str().unwrap_or_default();
            kinds.push(kind.to_string());
            if kind == stop {
                return kinds;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    kinds
}

/// A subscriber of the kite's topic, on connection 9.
async fn kite_events(fx: &Fx) -> tokio::sync::mpsc::Receiver<String> {
    let (tx, rx) = tokio::sync::mpsc::channel(64);
    fx.events.attach(9, tx);
    let topic = format!("asset:lil://{}/sketchbook/{KITE}", fx.ws_id());
    fx.events
        .subscribe(9, std::slice::from_ref(&topic), &Default::default())
        .await;
    rx
}

fn override_args(run: &str, files: &[&str], overrides: &str) -> Value {
    json!({"project": "sketchbook", "asset_id": KITE, "run_id": run, "files": files,
           "overrides": overrides})
}

/// The open runs of the manifest `m`, by id.
fn open_runs(m: &Value) -> Vec<String> {
    m["candidate_runs"]
        .as_array()
        .map(|runs| {
            runs.iter()
                .filter(|r| r["status"].is_null() || r["status"] == "open")
                .filter(|r| r["trashed_utc"].is_null())
                .map(|r| r["run_id"].as_str().unwrap_or_default().to_string())
                .collect()
        })
        .unwrap_or_default()
}

fn app() -> CallerKind {
    CallerKind::Ui("image".into())
}

/// A subscriber of the kite's topic and `workspace`, on connection 11; the kite's topic.
async fn kite_and_workspace(fx: &Fx) -> (tokio::sync::mpsc::Receiver<String>, String) {
    let (tx, rx) = tokio::sync::mpsc::channel(256);
    fx.events.attach(11, tx);
    let topic = format!("asset:lil://{}/sketchbook/{KITE}", fx.ws_id());
    fx.events
        .subscribe(
            11,
            &[topic.clone(), "workspace".to_string()],
            &Default::default(),
        )
        .await;
    (rx, topic)
}

/// The `asset_changed` announcement of a `change` of the kite.
fn kite_changed(change: &str) -> Value {
    json!({"kind": "asset_changed", "project": "sketchbook", "asset_id": KITE, "change": change})
}

/// `(topic, data)` of the events that reach `rx`, in order, through the announcement of a
/// `last` change of the kite (30 s at most, a failure deadline only).
async fn events_through(
    rx: &mut tokio::sync::mpsc::Receiver<String>,
    last: &str,
) -> Vec<(String, Value)> {
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
    let mut seen = Vec::new();
    while tokio::time::Instant::now() < deadline {
        while let Ok(line) = rx.try_recv() {
            let v: Value = serde_json::from_str(&line).unwrap();
            let topic = v["params"]["topic"].as_str().unwrap().to_string();
            let data = v["params"]["data"].clone();
            let done = topic == "workspace" && data == kite_changed(last);
            seen.push((topic, data));
            if done {
                return seen;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("no announcement of {last} within 30 s: {seen:#?}");
}

/// Asserts that each event on the kite's `topic` in `events` is followed at once by its
/// announcement on `workspace`, and that the kite has no other announcement; returns the
/// changes announced, in order.
fn assert_each_announced(events: &[(String, Value)], topic: &str) -> Vec<String> {
    let mut changes = Vec::new();
    for (i, (t, data)) in events.iter().enumerate() {
        if t == topic {
            let kind = data["kind"]
                .as_str()
                .expect("the core's events have a kind");
            assert_eq!(
                events.get(i + 1),
                Some(&("workspace".to_string(), kite_changed(kind))),
                "{kind} is announced right after it: {events:#?}"
            );
            changes.push(kind.to_string());
        }
    }
    let announced = events
        .iter()
        .filter(|(t, d)| t == "workspace" && d["kind"] == "asset_changed" && d["asset_id"] == KITE)
        .count();
    assert_eq!(announced, changes.len(), "{events:#?}");
    changes
}
