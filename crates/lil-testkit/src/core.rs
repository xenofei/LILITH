//! Core fixtures: start a real `lil-core`, and make sure none outlives its test (QA-056).
//!
//! Every core is started through `lil_platform::process::spawn_detached`, never
//! `std::process::Command`, which would let it inherit the test harness's capture pipes
//! (ARCH-019, Global Constraints: dependency boundaries). The returned `ProcessHandle` is kept,
//! so the fixture can wait for and kill exactly that process.
//!
//! Cleanup:
//! - [`CoreFixture`]'s drop connects, says hello and sends `core/drain`. A core that answers
//!   with a JSON-RPC error (-32601 or -32001 before the drain exists) or does not exit within
//!   5 s is killed.
//! - Before the drain, unless the test is already panicking, the drop reads the core's
//!   `diagnostics.health` (build check 5, QA-122, QA-117) on the same connection; once the core
//!   is gone it fails the test when the core dropped an event for a reason the test didn't
//!   declare with [`CoreFixture::expect_drops`], or published one of a kind the event registry
//!   doesn't declare. A core that already exited is not checked. A health the core answered
//!   with an error or in another shape fails the test (the check is broken). A health that
//!   can't be read (no connection, a hello that isn't `ok`, a timeout or a broken pipe) is
//!   skipped with one line on stderr. `lil_core::CoreThread` checks an in-process core the
//!   same way.
//! - [`KillOnDrop`] kills its process on drop.
//! - `TestEnv`'s drop drains any core still on its channel ([`drain_channel`]), which covers
//!   cores that `lil` started. Build check 5 doesn't check those: nothing reads their health.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use lil_platform::pipe::{ConnectError, open_client};
use lil_platform::process::{ProcessHandle, SpawnRequest, spawn_detached};
use serde_json::{Value, json};

use crate::bins::ensure_built;
use crate::env::TestEnv;
use crate::gitops::LEAKY_GIT_VARS;
use crate::raw_pipe::{RawPipe, merge_hello};

/// How long [`CoreFixture::start`] waits for the core's pipe.
const PIPE_DEADLINE: Duration = Duration::from_secs(30);
/// How long a drain may take before the core is killed, and how long cleanup waits for a
/// killed process.
const DRAIN_WAIT: Duration = Duration::from_secs(5);
/// How long cleanup waits for a hello or drain response.
const CLEANUP_CALL: Duration = Duration::from_secs(5);
/// How long `CoreFixture`'s drop tries to connect to a core that still runs.
const FIXTURE_CONNECT: Duration = Duration::from_secs(2);
/// How long `TestEnv`'s drop retries a busy pipe on its channel, or a missing one after it
/// launched a `lil` or core.
const ENV_CONNECT: Duration = Duration::from_millis(200);
/// Pause between polls of a pipe.
const POLL: Duration = Duration::from_millis(20);

/// A running `lil-core` on a test channel, started by this process.
#[derive(Debug)]
pub struct CoreFixture {
    handle: ProcessHandle,
    pipe: String,
    /// The drop reasons the test forces ([`CoreFixture::expect_drops`]).
    expected_drops: BTreeSet<String>,
}

impl CoreFixture {
    /// Starts the test build of `lil-core` on `env`'s channel and waits up to 30 s for its
    /// pipe.
    ///
    /// It returns early: the core claims its pipe before it opens its log and the suite
    /// `state.db`, so when this returns the core may not have created or opened `state.db`
    /// yet, nor be serving. A test that reads or writes `state.db` or its `-wal`, `-shm` or
    /// `-journal` files before its first call uses [`CoreFixture::start_ready`]. (A first
    /// `core/hello` waits by itself: it is answered only once the core serves.)
    ///
    /// # Panics
    /// If `lil-core.exe` is missing, cannot be started, exits early or opens no pipe in time.
    pub fn start(env: &TestEnv) -> CoreFixture {
        CoreFixture::start_exe(env, &ensure_built().lil_core)
    }

    /// [`CoreFixture::start`], then waits up to 30 s for an `ok` answer to a `core/hello`
    /// (on a connection closed again at once): by then the core has opened the suite
    /// `state.db` and serves.
    ///
    /// # Panics
    /// As [`CoreFixture::start`], and if the hello is not answered `ok` in time.
    pub fn start_ready(env: &TestEnv) -> CoreFixture {
        let fixture = CoreFixture::start(env);
        let Some(mut conn) = RawPipe::connect_name(&fixture.pipe, PIPE_DEADLINE) else {
            panic!(
                "cannot connect to {} after the core opened it",
                fixture.pipe
            );
        };
        match conn.try_call(
            lil_protocol::method::HELLO,
            merge_hello(json!({})),
            PIPE_DEADLINE,
        ) {
            Ok(hello) if hello["result"]["status"] == "ok" => {}
            Ok(hello) => panic!("the core did not answer core/hello with ok: {hello}"),
            Err(e) => panic!("the core did not answer core/hello: {e}"),
        }
        fixture
    }

    /// [`CoreFixture::start`] with another core executable, for example a copy of
    /// `lil-core.exe` in another folder.
    pub fn start_exe(env: &TestEnv, exe: &Path) -> CoreFixture {
        CoreFixture::launch(env, exe, &[])
    }

    /// [`CoreFixture::start`] with extra variables; each replaces a `child_env` variable of
    /// the same name (compared case-insensitively).
    pub fn start_with_env(env: &TestEnv, extra: &[(&str, &str)]) -> CoreFixture {
        CoreFixture::launch(env, &ensure_built().lil_core, extra)
    }

    /// Starts the test build of `lil-core` on `env`'s channel without waiting for anything,
    /// for tests of how it exits.
    ///
    /// # Panics
    /// If `lil-core.exe` is missing or cannot be started.
    pub fn spawn_raw(env: &TestEnv) -> KillOnDrop {
        CoreFixture::spawn_raw_with_env(env, &[])
    }

    /// [`CoreFixture::spawn_raw`] with extra variables; each replaces a `child_env` variable
    /// of the same name (compared case-insensitively).
    pub fn spawn_raw_with_env(env: &TestEnv, extra: &[(&str, &str)]) -> KillOnDrop {
        KillOnDrop(spawn_core(env, &ensure_built().lil_core, extra))
    }

    fn launch(env: &TestEnv, exe: &Path, extra: &[(&str, &str)]) -> CoreFixture {
        let handle = spawn_core(env, exe, extra);
        let pipe = env.env.pipe_name();
        wait_for_pipe(&handle, &pipe, exe);
        CoreFixture {
            handle,
            pipe,
            expected_drops: BTreeSet::new(),
        }
    }

    /// Declares that this test makes the core drop events for `reason` (`client_queue_full`
    /// or `payload_too_large`, as `diagnostics.health` names them), so the end-of-test check
    /// lets those drops through (module docs). The drops need not happen.
    pub fn expect_drops(&mut self, reason: &str) {
        self.expected_drops.insert(reason.to_string());
    }

    pub fn pid(&self) -> u32 {
        self.handle.pid()
    }

    /// The core's exit code once it has exited, or `None` if it still runs after `within`.
    /// `within` is a failure deadline, never a measurement.
    pub fn wait_exit(&mut self, within: Duration) -> Option<u32> {
        wait_handle(&self.handle, within)
    }

    /// Kills the core at once, as a crash or a power cut would stop it (nothing is drained),
    /// and waits for it to exit.
    ///
    /// # Panics
    /// If it still runs after the drain wait.
    pub fn kill(self) {
        let _ = self.handle.kill();
        assert!(
            wait_handle(&self.handle, DRAIN_WAIT).is_some(),
            "the killed core still runs"
        );
    }
}

impl Drop for CoreFixture {
    fn drop(&mut self) {
        if matches!(self.handle.exit_code(), Ok(Some(_))) {
            return;
        }
        // A test that is already failing keeps its own failure (a second panic would abort).
        let check = !std::thread::panicking();
        let pipe = self.pipe.clone();
        let (asked, health) = off_runtime(move || ask_drain(&pipe, FIXTURE_CONNECT, check))
            .unwrap_or_else(|| {
                let why = "the drain's helper thread panicked".to_string();
                (DrainAsk::Refused, Health::Unreadable(why))
            });
        if asked != DrainAsk::Accepted || wait_handle(&self.handle, DRAIN_WAIT).is_none() {
            let _ = self.handle.kill();
            let _ = wait_handle(&self.handle, DRAIN_WAIT);
        }
        match health {
            Health::NotRead => {}
            Health::Unreadable(why) => eprintln!(
                "lil-testkit: build check 5 skipped, the core's diagnostics.health could not be \
                 read at the end of the test: {why}"
            ),
            Health::Broken(why) => panic!(
                "build check 5 is broken: the core's diagnostics.health at the end of the test \
                 {why}"
            ),
            Health::Read(health) => {
                let failures = health_failures(&health, &self.expected_drops);
                assert!(
                    failures.is_empty(),
                    "the core's diagnostics.health at the end of the test (build check 5, \
                     QA-117): {}; declare a drop the test forces with CoreFixture::expect_drops. \
                     Health: {health}",
                    failures.join("; ")
                );
            }
        }
    }
}

/// What the fixture's drop learnt of the core's `diagnostics.health` (module docs).
#[derive(Debug, Clone, PartialEq)]
enum Health {
    /// Not asked for (the test is panicking, or `TestEnv`'s drain), or an in-process core.
    NotRead,
    /// Its `structured`, in the shape the check reads.
    Read(Value),
    /// The core answered it with an error, or in another shape: the check is broken.
    Broken(String),
    /// It couldn't be asked or answered: no connection, a hello that isn't `ok`, a timeout or a
    /// broken pipe.
    Unreadable(String),
}

/// Why `health` (`diagnostics.health`'s `structured`) isn't in the shape the check reads:
/// `dropped`, an object of counts, and `unknown_kinds`, a count. `None` when it is.
fn malformed(health: &Value) -> Option<String> {
    let counts = health["dropped"]
        .as_object()
        .is_some_and(|d| d.values().all(Value::is_u64));
    if !counts {
        return Some(format!("has no dropped counts: {health}"));
    }
    if !health["unknown_kinds"].is_u64() {
        return Some(format!("has no unknown_kinds count: {health}"));
    }
    None
}

/// What the end-of-test check finds wrong in `health` (`diagnostics.health`'s `structured`),
/// with the drop reasons in `expected` let through. Empty when nothing is.
fn health_failures(health: &Value, expected: &BTreeSet<String>) -> Vec<String> {
    let mut failures = Vec::new();
    let dropped = health["dropped"].as_object();
    for (reason, n) in dropped.into_iter().flatten() {
        let n = n.as_u64().unwrap_or(u64::MAX);
        if n > 0 && !expected.contains(reason) {
            failures.push(format!("{n} event(s) dropped for {reason}"));
        }
    }
    for reason in expected {
        if !dropped.is_some_and(|d| d.contains_key(reason)) {
            failures.push(format!(
                "expect_drops({reason:?}) names no reason the core counts"
            ));
        }
    }
    let unknown = health["unknown_kinds"].as_u64().unwrap_or(u64::MAX);
    if unknown > 0 {
        failures.push(format!(
            "{unknown} event(s) published of a kind the event registry doesn't declare"
        ));
    }
    failures
}

/// A process that is killed when this is dropped.
#[derive(Debug)]
pub struct KillOnDrop(pub ProcessHandle);

impl KillOnDrop {
    /// The exit code once the process has exited, or `None` if it still runs after `within`.
    /// `within` is a failure deadline, never a measurement.
    pub fn wait_exit(&self, within: Duration) -> Option<u32> {
        wait_handle(&self.0, within)
    }
}

impl Drop for KillOnDrop {
    /// Kills the process if it still runs, then waits up to 5 s for it to end.
    fn drop(&mut self) {
        if !matches!(self.0.exit_code(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = wait_handle(&self.0, DRAIN_WAIT);
        }
    }
}

/// `spawn_detached` of `exe` with `env.child_env()`, `extra` replacing same-named variables,
/// and [`LEAKY_GIT_VARS`] removed from what the core inherits (QA-038): a test run from inside
/// a git hook never gives the core a `GIT_DIR` that points its `git` runs at another
/// repository.
fn spawn_core(env: &TestEnv, exe: &Path, extra: &[(&str, &str)]) -> ProcessHandle {
    // Set first, so a start that fails later (no pipe in time) still gets the drop's retry.
    env.launched
        .store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(
        exe.is_file(),
        "the core executable {} does not exist; it is the `lil-core` binary of crates/lil-core, \
         built into target\\testbins by lil_testkit::bins::ensure_built",
        exe.display()
    );
    let mut vars = env.child_env();
    for (name, value) in extra {
        vars.retain(|(existing, _)| !existing.eq_ignore_ascii_case(name));
        vars.push((OsString::from(name), OsString::from(value)));
    }
    spawn_detached(&SpawnRequest {
        exe: exe.to_path_buf(),
        args: Vec::new(),
        extra_env: vars,
        remove_env: LEAKY_GIT_VARS.iter().map(OsString::from).collect(),
    })
    .unwrap_or_else(|e| panic!("cannot start {}: {e}", exe.display()))
}

/// Waits until `pipe` exists. Kills the core and panics if it does not appear in time; panics
/// if the core exits first.
fn wait_for_pipe(handle: &ProcessHandle, pipe: &str, exe: &Path) {
    let rt = runtime();
    let deadline = Instant::now() + PIPE_DEADLINE;
    loop {
        // A connection that opens is closed again at once; a busy pipe exists too.
        match rt.block_on(async { open_client(pipe).map(drop) }) {
            Ok(()) | Err(ConnectError::Busy) => return,
            Err(_) => {}
        }
        if let Ok(Some(code)) = handle.exit_code() {
            panic!(
                "{} exited with code {code} before it opened {pipe}",
                exe.display()
            );
        }
        if Instant::now() >= deadline {
            let _ = handle.kill();
            panic!(
                "{} did not open {pipe} within {PIPE_DEADLINE:?}; it was killed",
                exe.display()
            );
        }
        std::thread::sleep(POLL);
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("cannot build a tokio runtime")
}

/// The exit code once `handle`'s process has exited, or `None` after `within`. Never panics.
fn wait_handle(handle: &ProcessHandle, within: Duration) -> Option<u32> {
    if let Ok(Some(code)) = handle.exit_code() {
        return Some(code);
    }
    off_runtime(|| {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .ok()?;
        rt.block_on(async { tokio::time::timeout(within, handle.wait()).await })
            .ok()?
            .ok()
    })
    .flatten()
}

/// Runs `f` here, or on a helper thread when this thread is inside a tokio runtime (an async
/// test dropping a fixture), where blocking on another runtime would panic. `None` if `f`
/// panicked on the helper thread.
fn off_runtime<T: Send>(f: impl FnOnce() -> T + Send) -> Option<T> {
    if tokio::runtime::Handle::try_current().is_err() {
        return Some(f());
    }
    std::thread::scope(|s| s.spawn(f).join().ok())
}

/// What a core said when asked to drain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DrainAsk {
    /// No pipe opened within the connect time.
    NoCore,
    /// The pipe is served by this very process (an in-process core of an async test).
    InProcess,
    /// `core/drain` returned an ok `Outcome`.
    Accepted,
    /// Anything else: a JSON-RPC error (-32601 or -32001 before the drain exists), an error
    /// `Outcome`, no answer, or a broken connection.
    Refused,
}

/// Connects to `pipe`, says hello, reads `diagnostics.health` when `health` is set and asks
/// for `core/drain`. Never panics.
fn ask_drain(pipe: &str, connect_within: Duration, health: bool) -> (DrainAsk, Health) {
    let Some(conn) = RawPipe::connect_name(pipe, connect_within) else {
        let read = if health {
            Health::Unreadable(format!("no connection within {connect_within:?}"))
        } else {
            Health::NotRead
        };
        return (DrainAsk::NoCore, read);
    };
    drain_over(conn, None, health)
}

/// Says hello on `conn`, reads `diagnostics.health` when `health` is set, and asks for
/// `core/drain`, counting the hello in `counts`. Never panics.
fn drain_over(mut conn: RawPipe, counts: Option<&DrainCounts>, health: bool) -> (DrainAsk, Health) {
    if conn.server_pid() == Some(std::process::id()) {
        return (DrainAsk::InProcess, Health::NotRead);
    }
    if let Some(counts) = counts {
        counts.hellos.fetch_add(1, Ordering::Relaxed);
    }
    let hello = match conn.try_call(
        lil_protocol::method::HELLO,
        merge_hello(Value::Null),
        CLEANUP_CALL,
    ) {
        Ok(hello) => hello,
        Err(e) => {
            let read = if health {
                Health::Unreadable(format!("hello: {e}"))
            } else {
                Health::NotRead
            };
            return (DrainAsk::Refused, read);
        }
    };
    let health = match (health, hello["result"]["status"] == "ok") {
        (false, _) => Health::NotRead,
        (true, false) => Health::Unreadable(format!("the hello wasn't ok: {hello}")),
        (true, true) => read_health(&mut conn),
    };
    let asked = match conn.try_call(lil_protocol::method::DRAIN, json!({}), CLEANUP_CALL) {
        Ok(response) if response["result"]["status"] == "ok" => DrainAsk::Accepted,
        _ => DrainAsk::Refused,
    };
    (asked, health)
}

/// `diagnostics.health` on `conn`, after an `ok` hello (module docs).
fn read_health(conn: &mut RawPipe) -> Health {
    let params = json!({"name": "diagnostics.health", "arguments": {}});
    match conn.try_call(lil_protocol::method::TOOLS_CALL, params, CLEANUP_CALL) {
        Ok(response) => health_of(&response),
        Err(e) => Health::Unreadable(e),
    }
}

/// What a `tools/call` `response` of `diagnostics.health` says. A `core.draining` error is
/// [`Health::Unreadable`]: a drain that began after the hello (the test's own, or the idle
/// exit) is no broken check.
fn health_of(response: &Value) -> Health {
    let result = &response["result"];
    if result["status"] != "ok" {
        if result["error"]["code"] == lil_protocol::codes::CORE_DRAINING.code {
            return Health::Unreadable(format!("the core is draining: {response}"));
        }
        return Health::Broken(format!("was not ok: {response}"));
    }
    let structured = &result["structured"];
    match malformed(structured) {
        Some(why) => Health::Broken(why),
        None => Health::Read(structured.clone()),
    }
}

/// What `TestEnv`'s drop did, for the test that checks it never waits without a core.
#[derive(Debug, Default)]
pub(crate) struct DrainCounts {
    /// `open_client` probes of the channel's pipe.
    pub(crate) probes: AtomicUsize,
    /// Short retries of a missing pipe after a launch.
    pub(crate) retries: AtomicUsize,
    /// `core/hello` attempts.
    pub(crate) hellos: AtomicUsize,
}

/// `TestEnv`'s cleanup. One `open_client` probe of `pipe`. No pipe (`NotFound`) returns at
/// once, unless the env `launched` a `lil` or core, which may still be starting: then, as for a
/// busy pipe, connecting is retried for up to 200 ms. A core that answers gets hello and
/// `core/drain`; if it accepts, this waits up to 5 s for the pipe to disappear. An in-process
/// core (served by this process) is left to its test. Never panics.
pub(crate) fn drain_channel(pipe: &str, launched: bool, counts: Arc<DrainCounts>) {
    let pipe = pipe.to_string();
    off_runtime(move || {
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return;
        };
        counts.probes.fetch_add(1, Ordering::Relaxed);
        let conn = match rt.block_on(async { open_client(&pipe) }) {
            Ok(client) => RawPipe::from_client(rt, client),
            Err(ConnectError::Busy) => match RawPipe::connect_name(&pipe, ENV_CONNECT) {
                Some(conn) => conn,
                None => return,
            },
            Err(ConnectError::NotFound) if launched => {
                counts.retries.fetch_add(1, Ordering::Relaxed);
                match RawPipe::connect_name(&pipe, ENV_CONNECT) {
                    Some(conn) => conn,
                    None => return,
                }
            }
            Err(_) => return,
        };
        if drain_over(conn, Some(&counts), false).0 != DrainAsk::Accepted {
            return;
        }
        let Ok(rt) = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        else {
            return;
        };
        let deadline = Instant::now() + DRAIN_WAIT;
        while Instant::now() < deadline {
            if let Err(ConnectError::NotFound) = rt.block_on(async { open_client(&pipe).map(drop) })
            {
                return;
            }
            std::thread::sleep(POLL);
        }
    });
}

/// Set in a helper child's environment: the test `helper_sleep_forever` then sleeps. Shared
/// by every test in the crate that needs a long-running child.
#[cfg(test)]
pub(crate) const HELPER_SLEEP_ENV: &str = "LIL_TESTKIT_HELPER_SLEEP";
/// The libtest name of that helper, for `<test binary> <name> --exact`.
#[cfg(test)]
pub(crate) const HELPER_SLEEP_TEST: &str = "core::tests::helper_sleep_forever";

#[cfg(test)]
mod tests {
    use super::*;
    use lil_platform::process::{self, SpawnRequest, spawn_detached};
    use std::ffi::OsString;
    use std::time::Duration;

    use super::{HELPER_SLEEP_ENV as HELPER_ENV, HELPER_SLEEP_TEST};

    /// The test binary doubles as a long-running child (ruling P6): with `HELPER_ENV` set this
    /// test sleeps and never exits on its own within any test's lifetime; without it, it
    /// returns at once.
    #[test]
    fn helper_sleep_forever() {
        if std::env::var_os(HELPER_ENV).is_none() {
            return;
        }
        // A safety bound only, far beyond every test deadline, in case a kill is ever missed.
        for _ in 0..600 {
            std::thread::sleep(Duration::from_secs(1));
        }
    }

    /// The end-of-test check's reading of `diagnostics.health` (build check 5): an undeclared
    /// drop, an unknown kind and an `expect_drops` reason the core doesn't count each fail; a
    /// declared drop passes; a health in another shape is malformed; a `core.draining` answer
    /// is unreadable, any other error broken. The fixture tests (`tests/dropped_events.rs`)
    /// drive a real core.
    #[test] // spec: QA-122, QA-117
    fn health_failures_names_each_problem() {
        let health = |queue: u64, unknown: u64| {
            json!({
                "dropped": {"client_queue_full": queue, "payload_too_large": 0},
                "unknown_kinds": unknown,
            })
        };
        let none = BTreeSet::new();
        let queue_full = BTreeSet::from(["client_queue_full".to_string()]);
        assert!(health_failures(&health(0, 0), &none).is_empty());
        assert_eq!(
            health_failures(&health(3, 0), &none),
            ["3 event(s) dropped for client_queue_full"]
        );
        assert!(health_failures(&health(3, 0), &queue_full).is_empty());
        assert_eq!(
            health_failures(&health(0, 2), &queue_full),
            ["2 event(s) published of a kind the event registry doesn't declare"]
        );
        assert_eq!(
            health_failures(&health(0, 0), &BTreeSet::from(["queue_full".to_string()])),
            ["expect_drops(\"queue_full\") names no reason the core counts"]
        );
        // A health in another shape is a broken check, never a pass.
        assert_eq!(malformed(&health(0, 0)), None);
        assert!(malformed(&json!({"unknown_kinds": 0})).is_some());
        assert!(
            malformed(&json!({"dropped": {"client_queue_full": "1"}, "unknown_kinds": 0}))
                .is_some()
        );
        assert!(malformed(&json!({"dropped": {}})).is_some());
        // A drain that began after the hello skips the check; any other error breaks it.
        let answer = |result: Value| json!({"jsonrpc": "2.0", "id": 2, "result": result});
        let error = |code: &str| answer(json!({"status": "error", "error": {"code": code}}));
        assert!(matches!(
            health_of(&error("core.draining")),
            Health::Unreadable(_)
        ));
        assert!(matches!(
            health_of(&error("tool.unknown")),
            Health::Broken(_)
        ));
        assert!(matches!(
            health_of(&json!({"jsonrpc": "2.0", "id": 2, "error": {"code": -32601}})),
            Health::Broken(_)
        ));
        assert_eq!(
            health_of(&answer(json!({"status": "ok", "structured": health(0, 0)}))),
            Health::Read(health(0, 0))
        );
    }

    #[test] // spec: QA-056
    fn kill_on_drop_kills_a_running_child() {
        let handle = spawn_detached(&SpawnRequest {
            exe: std::env::current_exe().unwrap(),
            args: vec![OsString::from(HELPER_SLEEP_TEST), OsString::from("--exact")],
            extra_env: vec![(OsString::from(HELPER_ENV), OsString::from("1"))],
            remove_env: Vec::new(),
        })
        .expect("spawn the helper");
        // A separately held handle, so the check does not depend on the guard's own handle.
        let probe = process::open(handle.pid()).expect("open the helper");
        assert_eq!(
            probe.exit_code().unwrap(),
            None,
            "the helper exited by itself"
        );

        drop(KillOnDrop(handle));

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        // Drop already waited; the deadline only bounds a failure.
        let code = rt
            .block_on(async { tokio::time::timeout(Duration::from_secs(10), probe.wait()).await })
            .expect("the helper still runs after KillOnDrop was dropped")
            .unwrap();
        assert_eq!(code, 1, "TerminateProcess exit code");
        assert!(probe.exit_code().unwrap().is_some());
    }
}
