//! What more than one of the diagnostics test programs needs, the same in each. Each program
//! keeps its own `diagnostics()`: their sources, buses and answers differ.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use lil_core::diagnostics::{Diagnostics, STORE_FILE};
use lil_core::events::EventBus;
use lil_core::events::span::Span;
use lil_protocol::SpanKind;
use lil_testkit::{RawPipe, TestEnv};
use serde_json::{Value, json};

/// A failure deadline only, never a measurement (QA-031).
const DEADLINE: Duration = Duration::from_secs(60);

/// The diagnostics store's file in `env`.
pub fn store_path(env: &TestEnv) -> PathBuf {
    env.env.local_dir().join(STORE_FILE)
}

/// A `cli` session of `env`'s core, in no workspace.
pub fn session_without_workspace(env: &TestEnv) -> RawPipe {
    let mut pipe = RawPipe::connect(env);
    let hello = pipe.hello(json!({ "workspace": "none" }));
    assert_eq!(hello["result"]["status"], "ok", "hello: {hello}");
    pipe
}

/// A `cli` session of `env`'s core, in `ws` when given.
pub fn session_in(env: &TestEnv, ws: Option<&Path>) -> RawPipe {
    let mut pipe = RawPipe::connect(env);
    let workspace = ws.map_or_else(|| "none".to_string(), |ws| env.workspace_id(ws));
    let hello = pipe.hello(json!({ "workspace": workspace }));
    assert_eq!(hello["result"]["status"], "ok", "hello: {hello}");
    pipe
}

/// `diagnostics.bundle` with `args`, checked `ok`.
pub fn bundle(pipe: &mut RawPipe, args: Value, key: &str) -> Value {
    pipe.tool_ok("diagnostics.bundle", args, Some(key))
}

/// Waits until job `id` has finished; returns its summary.
pub fn wait_done(pipe: &mut RawPipe, id: &str) -> Value {
    let until = Instant::now() + DEADLINE;
    loop {
        let waited = pipe.tool_ok("job.wait", json!({"job_id": id, "timeout_s": 5}), None);
        if waited["done"] == true {
            return waited["job"].clone();
        }
        assert!(Instant::now() < until, "job {id} did not finish: {waited}");
    }
}

/// Waits until `done`, failing past a deadline (never a measurement, QA-031).
pub async fn wait_for(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + DEADLINE;
    while !done() {
        assert!(Instant::now() < deadline, "never: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Opens run `key` of `kind` now, in a span of its own, and takes its record (the environment
/// as it now stands); the span.
pub async fn open_run(d: &Diagnostics, bus: &EventBus, kind: &str, key: &str) -> Arc<Span> {
    let span = bus.open_span(SpanKind::Internal, Vec::new());
    span.clone()
        .scope(async {
            d.run_opened(kind, key);
            d.run_recorded(kind, key, None).await;
        })
        .await;
    span
}

/// A bundle result's `path`.
pub fn path_of(result: &Value) -> PathBuf {
    PathBuf::from(
        result["path"]
            .as_str()
            .unwrap_or_else(|| panic!("no path: {result}")),
    )
}

/// Every file under `dir` with its length and modification time.
pub fn tree(dir: &Path) -> BTreeMap<PathBuf, (u64, SystemTime)> {
    let mut found = BTreeMap::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() {
            found.extend(tree(&path));
        } else {
            found.insert(path, (meta.len(), meta.modified().unwrap()));
        }
    }
    found
}

/// Makes `path`, a test's own file, read-only, or writable again.
#[allow(clippy::disallowed_methods, clippy::permissions_set_readonly_false)]
pub fn set_readonly(path: &Path, readonly: bool) {
    let mut perms = std::fs::metadata(path).unwrap().permissions();
    perms.set_readonly(readonly);
    std::fs::set_permissions(path, perms).unwrap();
}

/// Sets `path`'s last write to `ago` before now.
#[allow(clippy::disallowed_methods)] // it only sets a test file's time
pub fn written_ago(path: &Path, ago: Duration) {
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::now() - ago)
        .unwrap();
}

/// Sets the file system's creation time of `path` to `at`.
#[allow(clippy::disallowed_methods)] // it only sets a test file's time
pub fn created_at(path: &Path, at: SystemTime) {
    use std::os::windows::fs::FileTimesExt as _;
    let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
    file.set_times(std::fs::FileTimes::new().set_created(at))
        .unwrap();
}

/// Sets the file system's creation time of `path` to `ago` before now.
pub fn created_ago(path: &Path, ago: Duration) {
    created_at(path, SystemTime::now() - ago);
}
