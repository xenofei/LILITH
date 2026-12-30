//! The core's detectors (QA-109; Appendix M "Detectors"): each one's fault, forced, is a finding
//! of its code at its place, and its next healthy run verifies that finding, with or without a
//! claim, as a check's pass does (QA-114), while a healthy run of another subject (another
//! volume, another process's log) leaves it open. Each run keeps its heartbeat. The registry,
//! with the app's detector, is `lil_protocol::DETECTORS`. Detectors only read: no tool is called
//! during any run, and what they read is left as it was.
//!
//! The disk, telemetry and git lock detectors run on a `Diagnostics` of their own, with the
//! volume read, the git lock and whether git runs that the test gives (a fake `index.lock` in a
//! temporary folder, never a real repository's); the others in an in-process core with the fake
//! clock, whose detectors don't run by themselves (no `LIL_TEST_DETECTORS_EVERY_MS`), so each
//! test runs them.
//!
//! Durations are failure deadlines (QA-031).

use std::collections::BTreeSet;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use lil_core::diagnostics::detectors::{
    APP_DETECTORS, DETECTOR_INTERVAL, DISK_LOW_BYTES, RATE_WINDOW, VOLUME_READ_TIMEOUT, VolumeRead,
    WorkspaceGit, registry,
};
use lil_core::diagnostics::{
    Component, DetectorSources, Diagnostics, DiagnosticsSources, Finding, Place, STORE_FILE, State,
    Store,
};
use lil_core::events::EventBus;
use lil_core::jobs::{Lane, PauseReason};
use lil_core::store::GitGate;
use lil_core::telemetry::{HwSources, PowerSettings, Telemetry, TickMode};
use lil_core::{CoreConfig, CoreThread, start_in_thread};
use lil_platform::Clock;
use lil_protocol::codes;
use lil_testkit::files::write_file;
use lil_testkit::{FakeClock, FakeComfy, RawPipe, TestEnv, ensure_built};
use serde_json::{Value, json};

const DEADLINE: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(100);

/// A volume GUID the disk tests' workspace volume has.
const GUID: &str = "0a1b2c3d-0000-4000-8000-00000000000a";
/// The GUID of the disk tests' other volume, the local data's, with plenty free.
const OTHER_GUID: &str = "0a1b2c3d-0000-4000-8000-00000000000b";
const GIB: u64 = 1024 * 1024 * 1024;

fn block<F: Future>(f: F) -> F::Output {
    runtime().block_on(f)
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("a runtime")
}

/// Diagnostics over `env`'s store with `clock` and `sources`, running the registry's
/// detectors over `detectors`.
fn diagnostics(
    env: &TestEnv,
    clock: &Arc<FakeClock>,
    sources: DiagnosticsSources,
    detectors: DetectorSources,
) -> Arc<Diagnostics> {
    let bus = Arc::new(EventBus::new(clock.clone()));
    let d = Diagnostics::new(
        env.env.clone(),
        clock.clone(),
        bus.clone(),
        sources,
        Store::open(&env.env.local_dir().join(STORE_FILE), clock.clone()),
    );
    bus.set_sink(d.store().event_sink());
    d.set_detectors(registry(), detectors);
    d
}

/// Detector sources whose workspace is on a volume with `free` bytes free, and whose local
/// data is on another volume, with 100 GiB free: a healthy subject in every run.
fn volume_with(env: &TestEnv, free: &Arc<AtomicU64>) -> DetectorSources {
    let (workspace, local) = (env.root().join("ws"), env.root().join("local"));
    let on_workspace = workspace.clone();
    let free = free.clone();
    DetectorSources {
        folders: Arc::new(move || {
            vec![
                ("the workspace", workspace.clone()),
                ("the local data", local.clone()),
            ]
        }),
        volume: Arc::new(move |path: &Path| {
            Ok(if path == on_workspace {
                VolumeRead {
                    id: format!("\\\\?\\Volume{{{GUID}}}\\"),
                    network: false,
                    free_bytes: free.load(Ordering::SeqCst),
                }
            } else {
                VolumeRead {
                    id: format!("\\\\?\\Volume{{{OTHER_GUID}}}\\"),
                    network: false,
                    free_bytes: 100 * GIB,
                }
            })
        }),
        ..DetectorSources::default()
    }
}

/// The findings of `code`.
fn findings_of(d: &Diagnostics, code: &str) -> Vec<Finding> {
    d.findings(None, None)
        .findings
        .into_iter()
        .filter(|f| f.code == code)
        .collect()
}

/// The one finding of `code`, at `place`, with its newest occurrence's message and data.
fn the_finding(d: &Diagnostics, code: &str, place: &str) -> (Finding, String, Value) {
    let found = findings_of(d, code);
    assert_eq!(found.len(), 1, "one finding of {code}: {found:?}");
    let finding = found.into_iter().next().unwrap();
    assert_eq!(finding.place, place, "{finding:?}");
    let detail = d.finding(&finding.id).expect("its detail");
    let last = detail.occurrences.last().expect("an occurrence").clone();
    (finding, last.message, last.data.unwrap_or(Value::Null))
}

/// An in-process core on `clock` whose detectors run only when the test runs them.
fn core_on(env: &TestEnv, clock: Arc<FakeClock>, edit: impl FnOnce(&mut CoreConfig)) -> CoreThread {
    let mut cfg = CoreConfig {
        clock,
        test_parent_pid: None,
        ..CoreConfig::for_env(env.env.clone()).expect("core config")
    };
    edit(&mut cfg);
    assert!(cfg.detectors_every.is_none(), "the test runs the detectors");
    start_in_thread(cfg)
}

/// The core's diagnostics.
fn diagnostics_of(core: &CoreThread) -> Arc<Diagnostics> {
    core.core().diagnostics().expect("the core's diagnostics")
}

/// A connection with no workspace.
fn session(env: &TestEnv) -> RawPipe {
    let mut pipe = RawPipe::connect(env);
    let hello = pipe.hello(json!({"workspace": "none"}));
    assert_eq!(hello["result"]["status"], "ok", "{hello}");
    pipe
}

/// Runs detector `id` until `done` holds of the core's diagnostics.
fn run_until(d: &Diagnostics, id: &str, what: &str, mut done: impl FnMut(&Diagnostics) -> bool) {
    let deadline = Instant::now() + DEADLINE;
    loop {
        assert!(block(d.run_detector(id)), "{id} is a detector");
        if done(d) {
            return;
        }
        assert!(Instant::now() < deadline, "{what}: not within {DEADLINE:?}");
        std::thread::sleep(POLL);
    }
}

/// The engine's entry of `engines.status` once `pred` holds of it.
fn until_engine(pipe: &mut RawPipe, what: &str, pred: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + DEADLINE;
    loop {
        let out = pipe.tool("engines.status", json!({}), None);
        let engine = out["structured"]["engines"][0].clone();
        if pred(&engine) {
            return engine;
        }
        assert!(
            Instant::now() < deadline,
            "{what}: not within {DEADLINE:?}: {engine}"
        );
        std::thread::sleep(POLL);
    }
}

fn path_str(p: &Path) -> String {
    p.to_str().expect("a UTF-8 test path").to_string()
}

/// Today's (by `clock`) log file of `process` in `env`'s logs folder.
fn todays_log(env: &TestEnv, clock: &FakeClock, process: &str) -> PathBuf {
    let today = lil_platform::logs::utc_date(clock.utc_now());
    env.env.logs_dir().join(format!("{process}.{today}.log"))
}

/// A log's lines, the last one its day's `log_capped` line when `capped`.
fn log_lines(capped: bool) -> Vec<u8> {
    let mut text = String::from(
        "{\"timestamp\":\"2026-01-01T00:00:00.000000Z\",\"level\":\"INFO\",\"fields\":{\"message\":\"logging started\"}}\n",
    );
    if capped {
        text.push_str(
            "{\"timestamp\":\"2026-01-01T00:00:01.000000Z\",\"level\":\"WARN\",\"fields\":{\"message\":\"log_capped\",\"cap_bytes\":67108864},\"target\":\"lil_platform::logs\"}\n",
        );
    }
    text.into_bytes()
}

// ---------------------------------------------------------------------------------------------
// The registry.
// ---------------------------------------------------------------------------------------------

/// The registry's ids, with the app's detector's, are `lil_protocol::DETECTORS`; each
/// registered detector runs every [`DETECTOR_INTERVAL`] and raises a code of its own.
#[test] // spec: QA-109, ARCH-083
fn the_registry_with_the_apps_and_the_git_lock_is_the_protocols_list() {
    let registered: Vec<&str> = registry().iter().map(|d| d.id).collect();
    assert!(registered.contains(&"git_lock"), "{registered:?}");
    let mut all: BTreeSet<&str> = registered.iter().copied().collect();
    assert_eq!(
        all.len(),
        registered.len(),
        "ids are unique: {registered:?}"
    );
    all.extend(APP_DETECTORS);
    let protocol: BTreeSet<&str> = lil_protocol::diagnostics_ids::DETECTORS
        .iter()
        .copied()
        .collect();
    assert_eq!(all, protocol);
    for id in &APP_DETECTORS {
        assert!(!registered.contains(id), "{id} isn't the core's to run");
    }
    let codes: BTreeSet<&str> = registry().iter().map(|d| d.code.code).collect();
    assert_eq!(codes.len(), registered.len(), "a code each");
    assert!(registry().iter().all(|d| d.interval == DETECTOR_INTERVAL));
}

// ---------------------------------------------------------------------------------------------
// disk_filling.
// ---------------------------------------------------------------------------------------------

/// Under 1 GiB free is a finding at the volume's place, once while it lasts; the other
/// volume's healthy runs leave it open; the heartbeat keeps the run; with space again, the next
/// run verifies it, with no claim.
#[test] // spec: QA-109, QA-114, QA-117
fn under_1_gib_free_is_a_finding() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let free = Arc::new(AtomicU64::new(DISK_LOW_BYTES - 1));
    let d = diagnostics(
        &env,
        &clock,
        DiagnosticsSources::default(),
        volume_with(&env, &free),
    );
    assert!(block(d.run_detector("disk_filling")));
    let place = format!("volume:{GUID}");
    let (finding, message, data) = the_finding(&d, codes::DISK_FILLING.code, &place);
    assert_eq!(finding.state, State::New);
    assert!(
        message.contains("the workspace has under 1 GiB free"),
        "{message}"
    );
    assert_eq!(data["free_bytes"], DISK_LOW_BYTES - 1, "{data}");
    let beat = d
        .detector_heartbeats()
        .into_iter()
        .find(|b| b.id == "disk_filling")
        .unwrap();
    assert_eq!(beat.last_run_ms, Some(ms(clock.utc_now())), "{beat:?}");
    assert_eq!(beat.interval_s, DETECTOR_INTERVAL.as_secs());

    // Still low: the same finding, not another occurrence.
    clock.advance(Duration::from_secs(60));
    assert!(block(d.run_detector("disk_filling")));
    let (again, _, _) = the_finding(&d, codes::DISK_FILLING.code, &place);
    assert_eq!(again.occurrences, 1, "{again:?}");
    assert_eq!(again.state, State::New, "another volume's pass: {again:?}");

    // A healthy run: 1 GiB free is enough, with no rate yet.
    free.store(DISK_LOW_BYTES, Ordering::SeqCst);
    clock.advance(Duration::from_secs(60));
    assert!(block(d.run_detector("disk_filling")));
    let (healthy, _, _) = the_finding(&d, codes::DISK_FILLING.code, &place);
    assert_eq!(healthy.state, State::VerifiedFixed, "{healthy:?}");
}

/// Full within the hour at the rate of the last 15 minutes is a finding; a faster burst before
/// the 15 minutes is none, and a slower rate is healthy.
#[test] // spec: QA-109
fn disk_full_within_an_hour_is_a_finding() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let free = Arc::new(AtomicU64::new(40 * GIB));
    let d = diagnostics(
        &env,
        &clock,
        DiagnosticsSources::default(),
        volume_with(&env, &free),
    );
    assert!(block(d.run_detector("disk_filling")));
    // 10 GiB in 5 minutes: no read 15 minutes old yet, so no rate.
    clock.advance(Duration::from_secs(5 * 60));
    free.store(30 * GIB, Ordering::SeqCst);
    assert!(block(d.run_detector("disk_filling")));
    assert!(findings_of(&d, codes::DISK_FILLING.code).is_empty());

    // 20 GiB in the 15 minutes: the 20 GiB left go in 15 minutes.
    clock.advance(RATE_WINDOW - Duration::from_secs(5 * 60));
    free.store(20 * GIB, Ordering::SeqCst);
    assert!(block(d.run_detector("disk_filling")));
    let place = format!("volume:{GUID}");
    let (_, message, data) = the_finding(&d, codes::DISK_FILLING.code, &place);
    assert!(
        message.contains("fills in about 15 minutes at the rate of the last 15 minutes"),
        "{message}"
    );
    assert_eq!(data["minutes_left"], 15, "{data}");

    // The rate slows: 1 GiB in the last 15 minutes leaves hours.
    clock.advance(RATE_WINDOW);
    free.store(19 * GIB, Ordering::SeqCst);
    assert!(block(d.run_detector("disk_filling")));
    let (healthy, _, _) = the_finding(&d, codes::DISK_FILLING.code, &place);
    assert_eq!(healthy.state, State::VerifiedFixed, "{healthy:?}");
}

/// How the workspace's volume read goes in [`a_volume_that_cant_be_read_keeps_its_fault`].
const READ_OK: u8 = 0;
const READ_FAILS: u8 = 1;
const READ_STALLS: u8 = 2;

/// A volume that can't be read in a run, whether its read fails or stalls past
/// [`VOLUME_READ_TIMEOUT`], keeps its fault: the next faulty read is no new occurrence, and
/// the other volume's healthy run leaves it open. A stalled read is waited for at most the
/// timeout, and isn't started again while it still runs.
#[test] // spec: QA-109
fn a_volume_that_cant_be_read_keeps_its_fault() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let free = Arc::new(AtomicU64::new(DISK_LOW_BYTES - 1));
    let (mode, stalls_ended) = (
        Arc::new(AtomicU8::new(READ_OK)),
        Arc::new(AtomicU64::new(0)),
    );
    let mut sources = volume_with(&env, &free);
    let (inner, workspace) = (sources.volume.clone(), env.root().join("ws"));
    let (read_mode, ended) = (mode.clone(), stalls_ended.clone());
    sources.volume = Arc::new(move |path: &Path| {
        if path == workspace {
            match read_mode.load(Ordering::SeqCst) {
                READ_FAILS => return Err("the volume can't be read".to_string()),
                READ_STALLS => {
                    while read_mode.load(Ordering::SeqCst) == READ_STALLS {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    ended.fetch_add(1, Ordering::SeqCst);
                }
                _ => {}
            }
        }
        inner(path)
    });
    let d = diagnostics(&env, &clock, DiagnosticsSources::default(), sources);
    let place = format!("volume:{GUID}");
    let one_open_occurrence = |what: &str| {
        let (finding, _, _) = the_finding(&d, codes::DISK_FILLING.code, &place);
        assert_eq!(
            (finding.occurrences, finding.state),
            (1, State::New),
            "{what}: {finding:?}"
        );
    };
    // One runtime for the test: dropping one waits for its stalled read.
    let rt = runtime();
    let timed_run = || {
        clock.advance(Duration::from_secs(60));
        let start = Instant::now();
        assert!(rt.block_on(d.run_detector("disk_filling")));
        start.elapsed()
    };
    timed_run();
    one_open_occurrence("the first read");

    mode.store(READ_FAILS, Ordering::SeqCst);
    timed_run();
    one_open_occurrence("a failed read");
    mode.store(READ_OK, Ordering::SeqCst);
    timed_run();
    one_open_occurrence("faulty again after a failed read");

    mode.store(READ_STALLS, Ordering::SeqCst);
    let took = timed_run();
    assert!(
        took >= VOLUME_READ_TIMEOUT - Duration::from_millis(100) && took < DEADLINE,
        "a stalled read is waited for its timeout: {took:?}"
    );
    one_open_occurrence("a stalled read");
    let took = timed_run();
    assert!(
        took < VOLUME_READ_TIMEOUT,
        "a read still running isn't started again: {took:?}"
    );
    one_open_occurrence("a read still stalled");

    mode.store(READ_OK, Ordering::SeqCst);
    let deadline = Instant::now() + DEADLINE;
    while stalls_ended.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline, "the stalled read never ended");
        std::thread::sleep(POLL);
    }
    timed_run();
    one_open_occurrence("faulty again after a stalled read");

    free.store(DISK_LOW_BYTES, Ordering::SeqCst);
    timed_run();
    let (healthy, _, _) = the_finding(&d, codes::DISK_FILLING.code, &place);
    assert_eq!(healthy.state, State::VerifiedFixed, "{healthy:?}");
}

/// QA-113, QA-116: the problems of a workspace that is neither open nor the default aren't
/// checked any more: out of the count, with no fix, their state kept. Once it is the default again
/// they are back with that state, or verified fixed when the open's own look passes. A default
/// whose `lilith.yaml` can't be read leaves every workspace's in the normal list.
#[test] // spec: QA-113, QA-116
fn a_workspace_left_behind_isnt_checked_any_more() {
    let env = TestEnv::new();
    let (first, second) = (env.make_workspace("first"), env.make_workspace("second"));
    env.register_workspace(&first, true);
    env.register_workspace(&second, false);
    let core = core_on(&env, FakeClock::new(), |_| {});
    let d = diagnostics_of(&core);
    let mut pipe = session(&env);
    let mut n = 0;
    let mut make_default = |ws: &Path| {
        n += 1;
        let key = format!("default-{n}");
        pipe.tool_ok(
            "workspace.set_default",
            json!({"path": path_str(ws)}),
            Some(&key),
        );
    };
    let open = |ws: &Path| {
        let mut pipe = RawPipe::connect(&env);
        let hello = pipe.hello(json!({"workspace": env.workspace_id(ws)}));
        assert_eq!(hello["result"]["status"], "ok", "{hello}");
        pipe.tool_ok("trash.list", json!({"scope": "workspace"}), None);
        pipe
    };
    drop(open(&first));
    let place = Place::new(Component::Workspace, &env.workspace_id(&first));
    for code in [&codes::WATCH_RESCAN_FAILED, &codes::STORE_ORPHAN] {
        d.report(code, place.clone(), "it happened", Value::Null);
    }
    let of = |code: &str| the_finding(&d, code, &place.to_string()).0;
    let id = of(codes::WATCH_RESCAN_FAILED.code).id;
    d.seen(std::slice::from_ref(&id)).unwrap();
    let is = |code: &str, state: State, not_checked: bool, needs_you: u64, what: &str| {
        let f = of(code);
        assert_eq!(
            (f.state, f.not_checked),
            (state, not_checked),
            "{what}: {f:?}"
        );
        assert_eq!(d.needs_you(), needs_you, "{what}");
    };
    let rescan = codes::WATCH_RESCAN_FAILED.code;
    is(rescan, State::Ongoing, false, 2, "the default");

    make_default(&second);
    is(rescan, State::Ongoing, true, 0, "left behind");
    is(codes::STORE_ORPHAN.code, State::New, true, 0, "left behind");
    let mut other = session(&env);
    let page = other.tool_ok("diagnostics.finding", json!({"id": id}), None);
    assert_eq!(page["finding"]["not_checked"], true, "{page}");
    assert_eq!(page["fixes"], json!([]), "{page}");
    let refused = other.tool(
        "diagnostics.fix",
        json!({"finding": id, "fix": "restart_core"}),
        Some("k-fix"),
    );
    assert_eq!(refused["error"]["code"], "params.invalid", "{refused}");

    make_default(&first);
    is(rescan, State::Ongoing, false, 2, "the default again");
    drop(open(&first));
    let orphans = codes::STORE_ORPHAN.code;
    is(orphans, State::VerifiedFixed, false, 1, "its open passed");

    make_default(&second);
    is(rescan, State::Ongoing, true, 0, "left behind again");
    write_file(&second.join("lilith.yaml"), b"name: [not closed\n");
    core.core().hub().refresh_default();
    is(
        rescan,
        State::Ongoing,
        false,
        1,
        "the default's id isn't known",
    );
}

/// QA-113, QA-116: with a mistake in `[engines.comfyui]` the model folder isn't known, so a full
/// drive that holds no other folder stays in the normal list; with no such table there is none.
#[test] // spec: QA-113, QA-116
fn an_unread_model_folder_keeps_a_full_drive_checked() {
    let place = Place::new(Component::Volume, "0a1b2c3d-0000-4000-8000-00000000000a");
    for (settings, not_checked) in [("", true), ("[engines.comfyui]\nport = 'x'\n", false)] {
        let env = TestEnv::new();
        env.register_workspace(&env.make_workspace("w"), true);
        env.suite_toml_set(settings);
        let core = core_on(&env, FakeClock::new(), |_| {});
        let d = diagnostics_of(&core);
        d.report(&codes::DISK_FILLING, place.clone(), "it fills", Value::Null);
        assert!(block(d.run_detector("disk_filling")));
        let full = the_finding(&d, codes::DISK_FILLING.code, &place.to_string()).0;
        assert_eq!(full.not_checked, not_checked, "{settings:?}: {full:?}");
    }
}

/// Every network share is at `volume:network`, one place for them all, each share keyed by its
/// own root: a healthy share leaves the low one's finding open there.
#[test] // spec: QA-109
fn a_network_share_is_at_volume_network() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let free = Arc::new(AtomicU64::new(DISK_LOW_BYTES - 1));
    let (low, fine) = (env.root().join("low"), env.root().join("fine"));
    let (folders, on_low, read_free) = ((low.clone(), fine.clone()), low.clone(), free.clone());
    let sources = DetectorSources {
        folders: Arc::new(move || {
            vec![
                ("the workspace", folders.0.clone()),
                ("the model folder", folders.1.clone()),
            ]
        }),
        volume: Arc::new(move |path: &Path| {
            Ok(if path == on_low {
                VolumeRead {
                    id: "\\\\nas\\a\\".to_string(),
                    network: true,
                    free_bytes: read_free.load(Ordering::SeqCst),
                }
            } else {
                VolumeRead {
                    id: "\\\\nas\\b\\".to_string(),
                    network: true,
                    free_bytes: 100 * GIB,
                }
            })
        }),
        ..DetectorSources::default()
    };
    let d = diagnostics(&env, &clock, DiagnosticsSources::default(), sources);
    assert!(block(d.run_detector("disk_filling")));
    clock.advance(Duration::from_secs(60));
    assert!(block(d.run_detector("disk_filling")));
    let (open, message, _) = the_finding(&d, codes::DISK_FILLING.code, "volume:network");
    assert_eq!((open.occurrences, open.state), (1, State::New), "{open:?}");
    assert!(
        message.contains("the workspace has under 1 GiB"),
        "{message}"
    );

    free.store(DISK_LOW_BYTES, Ordering::SeqCst);
    clock.advance(Duration::from_secs(60));
    assert!(block(d.run_detector("disk_filling")));
    let (healthy, _, _) = the_finding(&d, codes::DISK_FILLING.code, "volume:network");
    assert_eq!(healthy.state, State::VerifiedFixed, "{healthy:?}");
}

/// Unix ms of `t`.
fn ms(t: std::time::SystemTime) -> i64 {
    let since = t.duration_since(std::time::UNIX_EPOCH).unwrap();
    i64::try_from(since.as_millis()).unwrap()
}

// ---------------------------------------------------------------------------------------------
// job_held.
// ---------------------------------------------------------------------------------------------

/// A job a paused lane has held for 10 minutes (queued once the lane was paused) is a finding
/// at `process:lil-core`; once the lane resumes, the queue's next healthy run verifies it, with
/// no claim.
#[test] // spec: QA-109, QA-114
fn job_held_10_minutes_is_a_finding() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let core = core_on(&env, clock.clone(), |_| {});
    let d = diagnostics_of(&core);
    let jobs = core.core().jobs().clone();
    let mut pipe = session(&env);
    block(jobs.pause(Lane::Cpu, PauseReason::Manual));
    let queued = ms(clock.utc_now()) / 1000;
    let job = pipe.tool_ok(
        "test.job",
        json!({"lane": "cpu", "gated": true}),
        Some("held-1"),
    );
    let job_id = job["job"]["job_id"].as_str().unwrap().to_string();
    assert_eq!(jobs.held_jobs(), vec![(job_id.clone(), queued)]);

    clock.advance(Duration::from_secs(9 * 60 + 59));
    assert!(block(d.run_detector("job_held")));
    assert!(
        findings_of(&d, codes::JOB_HELD.code).is_empty(),
        "under 10 minutes"
    );

    // The first run that sees it at 10 minutes reports it: the wait is the job's own.
    clock.advance(Duration::from_secs(1));
    assert!(block(d.run_detector("job_held")));
    let (_, message, data) = the_finding(&d, codes::JOB_HELD.code, "process:lil-core");
    assert!(
        message.contains("held in the queue for 10 minutes"),
        "{message}"
    );
    assert_eq!(data["held_s"], 600, "{data}");

    block(jobs.resume(Lane::Cpu, PauseReason::Manual));
    run_until(&d, "job_held", "the job no longer held", |_| {
        jobs.held_jobs().is_empty()
    });
    let (healthy, _, _) = the_finding(&d, codes::JOB_HELD.code, "process:lil-core");
    assert_eq!(healthy.state, State::VerifiedFixed, "{healthy:?}");
    pipe.tool_ok(
        "test.job_release",
        json!({"job_id": job_id}),
        Some("held-2"),
    );
}

/// A job that waited 15 minutes behind a running one, and is then held by a pause, counts from
/// the pause: no finding until 10 minutes after it.
#[test] // spec: QA-109
fn a_job_that_waited_before_the_pause_counts_from_the_pause() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let core = core_on(&env, clock.clone(), |_| {});
    let d = diagnostics_of(&core);
    let jobs = core.core().jobs().clone();
    let mut pipe = session(&env);
    let job_id = |out: &Value| out["job"]["job_id"].as_str().unwrap().to_string();
    let running = job_id(&pipe.tool_ok(
        "test.job",
        json!({"lane": "cpu", "gated": true}),
        Some("waited-1"),
    ));
    let waiting = job_id(&pipe.tool_ok(
        "test.job",
        json!({"lane": "cpu", "gated": true}),
        Some("waited-2"),
    ));
    clock.advance(Duration::from_secs(15 * 60));
    assert!(block(d.run_detector("job_held")));
    assert!(findings_of(&d, codes::JOB_HELD.code).is_empty(), "not held");

    block(jobs.pause(Lane::Cpu, PauseReason::Manual));
    let paused = ms(clock.utc_now()) / 1000;
    assert_eq!(jobs.held_jobs(), vec![(waiting.clone(), paused)]);
    assert!(block(d.run_detector("job_held")));
    clock.advance(Duration::from_secs(9 * 60 + 59));
    assert!(block(d.run_detector("job_held")));
    assert!(
        findings_of(&d, codes::JOB_HELD.code).is_empty(),
        "under 10 minutes since the pause"
    );
    clock.advance(Duration::from_secs(1));
    assert!(block(d.run_detector("job_held")));
    let (_, _, data) = the_finding(&d, codes::JOB_HELD.code, "process:lil-core");
    assert_eq!(data["held_s"], 600, "{data}");

    block(jobs.resume(Lane::Cpu, PauseReason::Manual));
    for (i, id) in [running, waiting].into_iter().enumerate() {
        pipe.tool_ok(
            "test.job_release",
            json!({"job_id": id}),
            Some(&format!("waited-release-{i}")),
        );
    }
}

// ---------------------------------------------------------------------------------------------
// engine_exited.
// ---------------------------------------------------------------------------------------------

/// The owned engine that exits when the suite didn't stop it is a finding at `engine:comfyui`
/// naming its exit code and its last error lines (all of them: the pipe is read to its end
/// first), with no path in them. Started again and ready, the next run verifies it, with no
/// claim.
#[test] // spec: QA-109
fn owned_engine_exit_names_code_and_last_lines_without_paths() {
    let env = TestEnv::new();
    let root = env.root().join("comfy-exits");
    write_file(&root.join("main.py"), b"");
    write_file(&root.join("fake-exit"), b"");
    env.suite_toml_set(&format!(
        "[engines.comfyui]\nroot = '{}'\npython = '{}'\nport = {}\nautostart = false\n",
        path_str(&root),
        path_str(&ensure_built().fake_comfyui),
        lil_testkit::free_loopback_port()
    ));
    let core = core_on(&env, FakeClock::new(), |_| {});
    let d = diagnostics_of(&core);
    let mut pipe = session(&env);
    pipe.tool_ok(
        "engines.start",
        json!({"engine": "comfyui"}),
        Some("start-1"),
    );
    run_until(&d, "engine_exited", "the exit's finding", |d| {
        !findings_of(d, codes::ENGINE_EXITED.code).is_empty()
    });
    let (_, message, data) = the_finding(&d, codes::ENGINE_EXITED.code, "engine:comfyui");
    assert!(message.contains("exited with 3"), "{message}");
    assert!(
        message.contains("RuntimeError: the fake ComfyUI stops here"),
        "{message}"
    );
    assert!(message.contains("File \"<path>\", line 12"), "{message}");
    for needle in ["Fake", "execution.py", ":\\"] {
        assert!(!message.contains(needle), "a path in {message:?}");
    }
    assert_eq!(data["class"], "owned", "{data}");
    assert_eq!(data["exit_code"], 3, "{data}");
    let lines = data["lines"].as_array().expect("lines");
    assert_eq!(
        lines.len(),
        3,
        "every line the fake wrote as it exited: {data}"
    );
    assert!(
        lines[0].as_str().unwrap().starts_with("Traceback"),
        "{data}"
    );

    // Started again, it exits again before the next run: a second fault, not the first going on.
    until_engine(&mut pipe, "the engine stopped", |e| e["state"] == "stopped");
    pipe.tool_ok(
        "engines.start",
        json!({"engine": "comfyui"}),
        Some("start-again"),
    );
    until_engine(&mut pipe, "the engine stopped again", |e| {
        e["state"] == "stopped"
    });
    run_until(&d, "engine_exited", "the second exit's occurrence", |d| {
        the_finding(d, codes::ENGINE_EXITED.code, "engine:comfyui")
            .0
            .occurrences
            == 2
    });

    lil_core::store::fsops::remove_file(&root.join("fake-exit")).unwrap();
    pipe.tool_ok(
        "engines.start",
        json!({"engine": "comfyui"}),
        Some("start-2"),
    );
    until_engine(&mut pipe, "the engine ready again", |e| {
        e["state"] == "ready"
    });
    assert!(block(d.run_detector("engine_exited")));
    let (healthy, _, _) = the_finding(&d, codes::ENGINE_EXITED.code, "engine:comfyui");
    assert_eq!(healthy.state, State::VerifiedFixed, "{healthy:?}");
}

/// The attached engine that stops answering is a finding at `engine:comfyui`; it is reported
/// once, not at each run after.
#[test] // spec: QA-109
fn attached_engine_that_stops_answering_is_a_finding() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    env.suite_toml_set(&format!(
        "[engines.comfyui]\nport = {}\nroot = '{}'\nautostart = false\n",
        fake.port(),
        path_str(&fake.root()),
    ));
    let clock = FakeClock::new();
    let core = core_on(&env, clock.clone(), |_| {});
    let d = diagnostics_of(&core);
    let mut pipe = session(&env);
    until_engine(&mut pipe, "the attached engine ready", |e| {
        e["class"] == "attached" && e["state"] == "ready"
    });
    assert!(block(d.run_detector("engine_exited")));
    assert!(
        findings_of(&d, codes::ENGINE_EXITED.code).is_empty(),
        "it answers"
    );

    drop(fake);
    // Unanswered for 30 s of the core's clock (`RESTART_CLEARS_AFTER`): it is gone.
    run_until(&d, "engine_exited", "the attached engine's finding", |d| {
        clock.advance(Duration::from_secs(31));
        !findings_of(d, codes::ENGINE_EXITED.code).is_empty()
    });
    let (_, message, data) = the_finding(&d, codes::ENGINE_EXITED.code, "engine:comfyui");
    assert!(
        message.contains("attached to stopped answering"),
        "{message}"
    );
    assert_eq!(data["class"], "attached", "{data}");
    for _ in 0..3 {
        assert!(block(d.run_detector("engine_exited")));
    }
    let (once, _, _) = the_finding(&d, codes::ENGINE_EXITED.code, "engine:comfyui");
    assert_eq!(once.occurrences, 1, "{once:?}");
}

// ---------------------------------------------------------------------------------------------
// telemetry_memory_only.
// ---------------------------------------------------------------------------------------------

/// Telemetry kept in memory only is a finding at `process:lil-core` saying why, redacted as
/// every report is (a path under the user's profile is not kept). The next core's telemetry on
/// disk verifies it at its detector's first run, with no claim.
#[test] // spec: QA-109, QA-114, CORE-059, ARCH-121
fn telemetry_memory_only_is_a_finding() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let telemetry_on = |db: PathBuf| {
        let bus = Arc::new(EventBus::new(clock.clone()));
        Telemetry::start(
            HwSources::none(),
            db,
            clock.clone(),
            PowerSettings::default(),
            bus,
            TickMode::Manual,
        )
    };
    let with = |telemetry: Arc<Telemetry>| {
        diagnostics(
            &env,
            &clock,
            DiagnosticsSources {
                telemetry: Some(telemetry),
                ..DiagnosticsSources::default()
            },
            DetectorSources::default(),
        )
    };
    // Its folder, in the profile, is a file: in memory only, and the reason names the path.
    let profile = env.env.user_profile();
    let blocker = profile.join("not-a-folder");
    write_file(&blocker, b"a file\n");
    let in_memory = telemetry_on(blocker.join("telemetry.db"));
    let why = in_memory.memory_only().expect("kept in memory only");
    let profile_text = profile.display().to_string();
    assert!(
        why.contains(&profile_text),
        "the fixture's reason names the path: {why}"
    );
    let d = with(in_memory);
    assert!(block(d.run_detector("telemetry_memory_only")));
    let place = "process:lil-core";
    let (_, message, _) = the_finding(&d, codes::TELEMETRY_MEMORY_ONLY.code, place);
    assert!(
        message.contains("kept only until the core exits"),
        "{message}"
    );
    assert!(!message.contains(&profile_text), "{message}");
    // The store keeps a message with its paths cut (Appendix M "App reports").
    assert!(message.contains("cannot create <path>: "), "{message}");
    d.store().flush();
    drop(d);

    // The next core: on disk, healthy; its first run verifies the open finding.
    let on_disk = telemetry_on(env.env.local_dir().join("telemetry.db"));
    assert_eq!(on_disk.memory_only(), None);
    let d = with(on_disk);
    let (open, _, _) = the_finding(&d, codes::TELEMETRY_MEMORY_ONLY.code, place);
    assert_eq!(open.state, State::New, "kept across the restart: {open:?}");
    assert!(block(d.run_detector("telemetry_memory_only")));
    let (healthy, _, _) = the_finding(&d, codes::TELEMETRY_MEMORY_ONLY.code, place);
    assert_eq!(healthy.state, State::VerifiedFixed, "{healthy:?}");
}

// ---------------------------------------------------------------------------------------------
// log_capped.
// ---------------------------------------------------------------------------------------------

/// A process's log of today (the date the detector reads, by the core's clock) that ends at
/// its cap is a finding at `process:<process>`; another process's healthy log leaves it open.
/// Healthy needs a whole day gone right: not today's file no longer capped, nor a new date
/// whose last complete day (the capped one) ended at the cap; only once the process's last
/// complete day ended below the cap, and today's hasn't reached it, does a run verify the
/// finding, with no claim.
#[test] // spec: QA-109, QA-114, ARCH-117
fn log_at_cap_is_a_finding() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let core = core_on(&env, clock.clone(), |_| {});
    let d = diagnostics_of(&core);
    let image = todays_log(&env, &clock, "lil-image");
    write_file(&image, &log_lines(true));
    write_file(&todays_log(&env, &clock, "lil-mcp"), &log_lines(false));

    assert!(block(d.run_detector("log_capped")));
    let place = "process:lil-image";
    let (_, message, _) = the_finding(&d, codes::LOG_CAPPED.code, place);
    assert!(
        message.contains("lil-image's log reached its 64 MiB limit today"),
        "{message}"
    );
    let still_open = |what: &str| {
        assert!(block(d.run_detector("log_capped")));
        let (open, _, _) = the_finding(&d, codes::LOG_CAPPED.code, place);
        assert_eq!(
            (open.occurrences, open.state),
            (1, State::New),
            "{what}: {open:?}"
        );
    };
    clock.advance(Duration::from_secs(60));
    still_open("lil-mcp's healthy log");
    write_file(&image, &log_lines(false));
    still_open("today no longer capped, with no complete day");

    // A new date: its last complete day is the capped one, with or without a file of today.
    write_file(&image, &log_lines(true));
    clock.advance(Duration::from_secs(24 * 60 * 60));
    still_open("a new date, no file yet");
    let next_day = todays_log(&env, &clock, "lil-image");
    write_file(&next_day, &log_lines(false));
    still_open("a new date whose last complete day was capped");

    // The day after: its last complete day ended below the cap.
    clock.advance(Duration::from_secs(24 * 60 * 60));
    assert!(block(d.run_detector("log_capped")));
    let (healthy, _, _) = the_finding(&d, codes::LOG_CAPPED.code, place);
    assert_eq!(healthy.state, State::VerifiedFixed, "{healthy:?}");
}

// ---------------------------------------------------------------------------------------------
// git_lock.
// ---------------------------------------------------------------------------------------------

/// The workspace id of the git lock tests' workspace.
const WS_ID: &str = "0123456789abcdef";

/// A workspace folder whose git folder holds a fake `index.lock`, last written `ago` ago, and
/// a `HEAD`; never a real repository. Its lock and its gate.
fn fake_lock(env: &TestEnv, ago: Duration) -> (PathBuf, Arc<GitGate>) {
    let root = env.root().join("ws-git");
    write_file(&root.join(".git").join("HEAD"), b"ref: refs/heads/main\n");
    let lock = root.join(".git").join("index.lock");
    write_file(&lock, b"DIRC");
    written_ago(&lock, ago);
    (lock, Arc::new(GitGate::new(&root)))
}

/// Sets `path`'s last write to `ago` before now.
#[allow(clippy::disallowed_methods)] // it only sets a test file's time
fn written_ago(path: &Path, ago: Duration) {
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::now() - ago)
        .unwrap();
}

/// Holds `path` open, as git does while it works.
fn hold(path: &Path) -> std::fs::File {
    std::fs::File::open(path).unwrap()
}

/// Git doesn't run.
const NO_GIT: u8 = 0;
/// Git runs.
const GIT_RUNS: u8 = 1;
/// The running processes can't be read.
const GIT_UNKNOWN: u8 = 2;

/// Detector sources whose one open workspace is `gate`'s (at `root`), git running as `git` says
/// ([`NO_GIT`], [`GIT_RUNS`], [`GIT_UNKNOWN`]).
fn git_sources(root: &Path, gate: &Arc<GitGate>, git: &Arc<AtomicU8>) -> DetectorSources {
    let (root, gate, git) = (root.to_path_buf(), gate.clone(), git.clone());
    DetectorSources {
        git_locks: Arc::new(move || {
            vec![WorkspaceGit {
                id: WS_ID.to_string(),
                root: root.clone(),
                gate: gate.clone(),
            }]
        }),
        git_running: Arc::new(move || match git.load(Ordering::SeqCst) {
            NO_GIT => Ok(false),
            GIT_RUNS => Ok(true),
            _ => Err("the process list was cut short".to_string()),
        }),
        ..DetectorSources::default()
    }
}

/// A `Diagnostics` running `git_lock` over a fake lock written `ago` ago; its lock and whether
/// git runs.
fn git_lock_diagnostics(
    env: &TestEnv,
    clock: &Arc<FakeClock>,
    ago: Duration,
) -> (Arc<Diagnostics>, PathBuf, Arc<AtomicU8>) {
    let (lock, gate) = fake_lock(env, ago);
    let git = Arc::new(AtomicU8::new(NO_GIT));
    let d = diagnostics(
        env,
        clock,
        DiagnosticsSources::default(),
        git_sources(&env.root().join("ws-git"), &gate, &git),
    );
    (d, lock, git)
}

/// The place of the git lock tests' findings.
fn ws_place() -> String {
    format!("workspace:{WS_ID}")
}

/// ARCH-083: an `index.lock` last written more than 60 s ago that no process holds, while no git
/// runs, is a finding at its workspace naming the lock and its age; one written within the 60 s
/// is none. The detector never removes or changes the lock, and once the lock is gone (you
/// removed it) its next run verifies the finding.
#[test] // spec: ARCH-083, QA-109, QA-114
#[allow(clippy::disallowed_methods)] // it removes the test's fake lock, as you would
fn lock_older_than_60s_unheld_with_no_git_is_a_finding() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, lock, _git) = git_lock_diagnostics(&env, &clock, Duration::from_secs(30));
    assert!(block(d.run_detector("git_lock")));
    assert!(
        findings_of(&d, codes::GIT_LOCK_STALE.code).is_empty(),
        "30 s"
    );

    written_ago(&lock, Duration::from_secs(120));
    let written = std::fs::metadata(&lock).unwrap().modified().unwrap();
    for _ in 0..5 {
        assert!(block(d.run_detector("git_lock")));
        clock.advance(DETECTOR_INTERVAL);
    }
    let (finding, message, data) = the_finding(&d, codes::GIT_LOCK_STALE.code, &ws_place());
    assert_eq!((finding.state, finding.occurrences), (State::New, 1));
    // The store cuts the path a message gives last; the lock's name stays in the data, which a
    // fix reads.
    assert!(message.ends_with("until it's removed: <path>"), "{message}");
    assert!(
        message.contains("No program has it open and no Git program is running on this PC"),
        "{message}"
    );
    assert_eq!(data["lock"], r".git\index.lock", "{data}");
    let age = data["age_s"].as_u64().unwrap();
    assert!((120..180).contains(&age), "{data}");
    assert!(message.contains("hasn't changed for 2 min."), "{message}");
    // Only read: the lock is as it was.
    assert_eq!(std::fs::read(&lock).unwrap(), b"DIRC");
    assert_eq!(
        std::fs::metadata(&lock).unwrap().modified().unwrap(),
        written
    );
    let beat = d
        .detector_heartbeats()
        .into_iter()
        .find(|b| b.id == "git_lock")
        .unwrap();
    assert!(beat.last_run_ms.is_some(), "{beat:?}");

    std::fs::remove_file(&lock).unwrap();
    assert!(block(d.run_detector("git_lock")));
    let (gone, _, _) = the_finding(&d, codes::GIT_LOCK_STALE.code, &ws_place());
    assert_eq!(gone.state, State::VerifiedFixed, "{gone:?}");
}

/// ARCH-083: a stale-aged lock a process holds open is no finding (git may be working), and
/// neither verifies an open finding nor adds to it; let go, it is the same finding.
#[test] // spec: ARCH-083, QA-109
fn held_lock_is_not() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, lock, _git) = git_lock_diagnostics(&env, &clock, Duration::from_secs(120));
    let held = hold(&lock);
    assert!(block(d.run_detector("git_lock")));
    assert!(findings_of(&d, codes::GIT_LOCK_STALE.code).is_empty());
    drop(held);
    assert!(block(d.run_detector("git_lock")));
    the_finding(&d, codes::GIT_LOCK_STALE.code, &ws_place());

    let held = hold(&lock);
    assert!(block(d.run_detector("git_lock")));
    let (open, _, _) = the_finding(&d, codes::GIT_LOCK_STALE.code, &ws_place());
    assert_eq!((open.state, open.occurrences), (State::New, 1), "{open:?}");
    drop(held);
    assert!(block(d.run_detector("git_lock")));
    let (again, _, _) = the_finding(&d, codes::GIT_LOCK_STALE.code, &ws_place());
    assert_eq!(again.occurrences, 1, "the same fault, no new occurrence");
    assert!(lock.exists());
}

/// ARCH-083: a stale-aged, unheld lock while a git process runs, or while the running
/// processes can't be read, is no finding, and neither verifies an open finding nor adds to it.
#[test] // spec: ARCH-083, QA-109
fn lock_with_git_running_is_not() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, lock, git) = git_lock_diagnostics(&env, &clock, Duration::from_secs(120));
    for not_known in [GIT_RUNS, GIT_UNKNOWN] {
        git.store(not_known, Ordering::SeqCst);
        assert!(block(d.run_detector("git_lock")));
        assert!(findings_of(&d, codes::GIT_LOCK_STALE.code).is_empty());
    }
    git.store(NO_GIT, Ordering::SeqCst);
    assert!(block(d.run_detector("git_lock")));
    the_finding(&d, codes::GIT_LOCK_STALE.code, &ws_place());

    for not_known in [GIT_RUNS, GIT_UNKNOWN] {
        git.store(not_known, Ordering::SeqCst);
        assert!(block(d.run_detector("git_lock")));
        let (open, _, _) = the_finding(&d, codes::GIT_LOCK_STALE.code, &ws_place());
        assert_eq!((open.state, open.occurrences), (State::New, 1), "{open:?}");
    }
    assert!(lock.exists());
}

// ---------------------------------------------------------------------------------------------
// They change nothing.
// ---------------------------------------------------------------------------------------------

/// The jobs `jobs.list` shows, each with its status and its last update.
fn job_rows(pipe: &mut RawPipe) -> Vec<(String, String, String)> {
    let out = pipe.tool_ok("jobs.list", json!({}), None);
    let mut rows: Vec<(String, String, String)> = out["jobs"]
        .as_array()
        .expect("jobs")
        .iter()
        .map(|j| {
            (
                j["job_id"].as_str().unwrap().to_string(),
                j["status"].to_string(),
                j["updated"].to_string(),
            )
        })
        .collect();
    rows.sort();
    rows
}

/// Every detector, run many times with its fault forced (a volume nearly full, a held job, an
/// owned engine that exited, telemetry kept in memory only, a capped log), calls no tool, and
/// what it read is as it was: the engine's view (its state, its pid, whether it needs a
/// restart), the job rows (their last update), the queue, the pause, the log.
#[test] // spec: QA-109
#[allow(clippy::disallowed_methods)] // it only opens `telemetry.db`, to hold it against the core
fn detectors_change_nothing() {
    use std::os::windows::fs::OpenOptionsExt as _;
    let env = TestEnv::new();
    let root = env.root().join("comfy-exits");
    write_file(&root.join("main.py"), b"");
    write_file(&root.join("fake-exit"), b"");
    env.suite_toml_set(&format!(
        "[engines.comfyui]\nroot = '{}'\npython = '{}'\nport = {}\nautostart = false\n",
        path_str(&root),
        path_str(&ensure_built().fake_comfyui),
        lil_testkit::free_loopback_port()
    ));
    // `telemetry.db` held with no sharing while the core starts: its telemetry is in memory.
    let db = env.env.local_dir().join("telemetry.db");
    write_file(&db, b"");
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&db)
        .expect("telemetry.db held");
    let clock = FakeClock::new();
    let core = core_on(&env, clock.clone(), |cfg| {
        cfg.volume_free = Some(1000);
        cfg.job_held_after = Some(Duration::ZERO);
    });
    assert!(core.core().telemetry().memory_only().is_some());
    drop(held);
    let d = diagnostics_of(&core);
    let jobs = core.core().jobs().clone();
    let mut pipe = session(&env);
    pipe.tool_ok(
        "engines.start",
        json!({"engine": "comfyui"}),
        Some("nothing-start"),
    );
    until_engine(&mut pipe, "the engine exited", |e| e["state"] == "stopped");
    block(jobs.pause(Lane::Cpu, PauseReason::Manual));
    let job = pipe.tool_ok(
        "test.job",
        json!({"lane": "cpu", "gated": true}),
        Some("nothing-1"),
    );
    let job_id = job["job"]["job_id"].as_str().unwrap().to_string();
    let log = todays_log(&env, &clock, "lil-image");
    write_file(&log, &log_lines(true));

    let lifecycle = core.core().lifecycle().clone();
    let engine_before = until_engine(&mut pipe, "the engine's view", |_| true);
    let rows_before = job_rows(&mut pipe);
    let log_before = std::fs::read(&log).unwrap();
    let calls = lifecycle.calls_started();
    for _ in 0..10 {
        block(d.run_detectors());
        clock.advance(Duration::from_secs(60));
    }
    assert_eq!(lifecycle.calls_started(), calls, "a detector called a tool");
    let engine_after = until_engine(&mut pipe, "the engine's view", |_| true);
    for key in ["state", "pid", "restart_needed"] {
        assert_eq!(engine_after[key], engine_before[key], "the engine's {key}");
    }
    assert_eq!(job_rows(&mut pipe), rows_before, "a job row changed");
    assert_eq!(std::fs::read(&log).unwrap(), log_before, "the log changed");
    assert_eq!(
        jobs.held_jobs()
            .into_iter()
            .map(|(id, _)| id)
            .collect::<Vec<_>>(),
        vec![job_id.clone()],
        "the queue changed"
    );
    for code in [
        &codes::DISK_FILLING,
        &codes::JOB_HELD,
        &codes::ENGINE_EXITED,
        &codes::TELEMETRY_MEMORY_ONLY,
        &codes::LOG_CAPPED,
    ] {
        assert_eq!(findings_of(&d, code.code).len(), 1, "{}", code.code);
    }
    let beats = d.detector_heartbeats();
    assert_eq!(beats.len(), registry().len());
    assert!(beats.iter().all(|b| b.last_run_ms.is_some()), "{beats:?}");
    block(jobs.resume(Lane::Cpu, PauseReason::Manual));
    pipe.tool_ok(
        "test.job_release",
        json!({"job_id": job_id}),
        Some("nothing-2"),
    );
}
