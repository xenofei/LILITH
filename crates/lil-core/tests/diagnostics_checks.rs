//! The diagnostics checks (QA-108, QA-114, ARCH-020; PDF-R10; Appendix M "Diagnostics checks"):
//! when they run by themselves (in process, with a fake clock and a quiet signal the test
//! sets), how often (a `skipped` run not counted, a clock gone back), that they never keep the
//! core running (a slow one neither), the findings a run, or `workspace.doctor`, opens and
//! verifies, a check that needs the engine, and that every git command a check runs takes no
//! optional lock (through a real test-channel core, `diagnostics.check_run`). The core's own
//! checks: `git_floor` (OPS-006) on versions as Git for Windows and git-lfs print them, and that
//! it never installs; `torch_build` (IMG-116) on `/system_stats` answers.
//!
//! Durations are failure deadlines, and the short pauses that show something did *not* happen
//! (QA-031).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lil_core::diagnostics::checks::{
    CHECK_IDS, CHECK_INTERVAL, CheckFuture, IDLE_AFTER, Quiet, RETRY_SKIPPED, TorchBuildFuture,
    code_of, fixed_git_floor, git_floor_of, registry, run_by_themselves, torch_build_of,
};
use lil_core::diagnostics::{
    Check, CheckRun, CheckSources, CheckState, DIAGNOSTICS_TOPIC, Diagnostics, DiagnosticsSources,
    Runs, STORE_FILE, Store,
};
use lil_core::engines::comfyui::client::{ComfyClient, TorchBuild};
use lil_core::events::EventBus;
use lil_core::identity::TrustedDirs;
use lil_core::lifecycle::{DrainReason, IDLE_EXIT_AFTER, Lifecycle};
use lil_core::{CoreConfig, CoreThread, start_in_thread};
use lil_platform::Clock;
use lil_protocol::codes_meta::{self, FixId};
use lil_testkit::files::write_file;
use lil_testkit::{FakeClock, FakeComfy, RawPipe, TestApp, TestEnv, ensure_built};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

const DEADLINE: Duration = Duration::from_secs(60);
/// The loop's look in the in-process tests.
const EVERY: Duration = Duration::from_millis(10);
/// Long enough for the loop to look many times: what hasn't run by then doesn't.
const PAUSE: Duration = Duration::from_millis(300);

/// A check of `id` that counts its runs and returns `state`.
fn counted(id: &'static str, runs: Runs, state: CheckState) -> (Check, Arc<AtomicUsize>) {
    let count = Arc::new(AtomicUsize::new(0));
    let seen = count.clone();
    let run = CheckRun::Own(Arc::new(move || -> CheckFuture {
        seen.fetch_add(1, Ordering::SeqCst);
        Box::pin(async move { (state, "counted".to_string()) })
    }));
    (Check::new(id, runs, run).expect("a check code"), count)
}

/// Diagnostics over `env`'s store with `clock`, its `diagnostics` events sent to the returned
/// receiver.
async fn diagnostics(
    env: &TestEnv,
    clock: &Arc<FakeClock>,
) -> (Arc<Diagnostics>, tokio::sync::mpsc::Receiver<String>) {
    let bus = Arc::new(EventBus::new(clock.clone()));
    let (tx, rx) = tokio::sync::mpsc::channel::<String>(1024);
    bus.attach(1, tx);
    bus.subscribe(1, &[DIAGNOSTICS_TOPIC.to_string()], &BTreeMap::new())
        .await;
    let d = Diagnostics::new(
        env.env.clone(),
        clock.clone(),
        bus.clone(),
        DiagnosticsSources::default(),
        Store::open(&env.env.local_dir().join(STORE_FILE), clock.clone()),
    );
    bus.set_sink(d.store().event_sink());
    (d, rx)
}

/// A quiet signal the test sets.
fn quiet_signal() -> (Quiet, Arc<Mutex<Option<Duration>>>) {
    let quiet = Arc::new(Mutex::new(None));
    let read = quiet.clone();
    (Arc::new(move || *read.lock().unwrap()), quiet)
}

async fn wait_for(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + DEADLINE;
    while !done() {
        assert!(Instant::now() < deadline, "never: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn runs(count: &AtomicUsize) -> usize {
    count.load(Ordering::SeqCst)
}

/// A check of `id` that counts its runs and returns the state the test sets.
fn switched(id: &'static str, runs: Runs) -> (Check, Arc<AtomicUsize>, Arc<Mutex<CheckState>>) {
    let count = Arc::new(AtomicUsize::new(0));
    let state = Arc::new(Mutex::new(CheckState::Ok));
    let (seen, now) = (count.clone(), state.clone());
    let run = CheckRun::Own(Arc::new(move || -> CheckFuture {
        seen.fetch_add(1, Ordering::SeqCst);
        let state = *now.lock().unwrap();
        Box::pin(async move { (state, "switched".to_string()) })
    }));
    (
        Check::new(id, runs, run).expect("a check code"),
        count,
        state,
    )
}

/// Starts `d`'s checks by themselves with no quiet (only the start checks, at start and at an
/// app's start); stop them with the returned token.
fn loop_start_checks(d: &Arc<Diagnostics>) -> (CancellationToken, tokio::task::JoinHandle<()>) {
    let stop = CancellationToken::new();
    let looping = tokio::spawn(run_by_themselves(
        Arc::downgrade(d),
        Arc::new(|| None),
        EVERY,
        stop.clone(),
    ));
    (stop, looping)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-108
async fn checks_run_at_start_and_when_idle() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, _events) = diagnostics(&env, &clock).await;
    let (start, started) = counted("git.core_longpaths", Runs::Start, CheckState::Ok);
    let (idle, idled) = counted("workspace.orphans", Runs::Idle, CheckState::Ok);
    let (asked, asked_runs) = counted("git.repository", Runs::DoctorOnly, CheckState::Ok);
    d.set_checks(vec![start, idle, asked], CheckSources::default());
    let (quiet, set_quiet) = quiet_signal();
    let stop = CancellationToken::new();
    let looping = tokio::spawn(run_by_themselves(
        Arc::downgrade(&d),
        quiet,
        EVERY,
        stop.clone(),
    ));

    // At start: the start checks only.
    wait_for("the start check at start", || runs(&started) == 1).await;
    tokio::time::sleep(PAUSE).await;
    assert_eq!((runs(&idled), runs(&asked_runs)), (0, 0), "not idle yet");

    // Quiet, but for less than 5 minutes: still nothing more.
    *set_quiet.lock().unwrap() = Some(Duration::from_secs(4 * 60 + 59));
    tokio::time::sleep(PAUSE).await;
    assert_eq!(runs(&idled), 0, "quiet for less than 5 minutes");

    // Idle: the idle checks; the start check isn't due again, a doctor-only one never runs.
    *set_quiet.lock().unwrap() = Some(Duration::from_secs(5 * 60));
    wait_for("the idle check when idle", || runs(&idled) == 1).await;
    tokio::time::sleep(PAUSE).await;
    assert_eq!((runs(&started), runs(&asked_runs)), (1, 0));

    // An app's start, 6 hours on: the start checks again, not the idle ones.
    *set_quiet.lock().unwrap() = None;
    clock.advance(CHECK_INTERVAL);
    d.app_started();
    wait_for("the start check at an app's start", || runs(&started) == 2).await;
    tokio::time::sleep(PAUSE).await;
    assert_eq!((runs(&idled), runs(&asked_runs)), (1, 0));

    // On request, any check runs, whenever.
    let ran = d.run_check("git.repository").await.expect("a check");
    assert_eq!(ran.check.state, CheckState::Ok);
    assert_eq!(runs(&asked_runs), 1);
    stop.cancel();
    looping.await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-108
async fn each_check_at_most_every_6_hours() {
    assert_eq!(CHECK_INTERVAL, Duration::from_secs(6 * 60 * 60));
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (quiet, set_quiet) = quiet_signal();
    *set_quiet.lock().unwrap() = Some(Duration::from_secs(60 * 60));
    {
        let (d, _events) = diagnostics(&env, &clock).await;
        let (start, started) = counted("git.core_longpaths", Runs::Start, CheckState::Ok);
        let (idle, idled) = counted("workspace.orphans", Runs::Idle, CheckState::Ok);
        d.set_checks(vec![start, idle], CheckSources::default());
        let stop = CancellationToken::new();
        let looping = tokio::spawn(run_by_themselves(
            Arc::downgrade(&d),
            quiet.clone(),
            EVERY,
            stop.clone(),
        ));
        wait_for("both checks once", || {
            runs(&started) == 1 && runs(&idled) == 1
        })
        .await;
        clock.advance(CHECK_INTERVAL - Duration::from_secs(1));
        tokio::time::sleep(PAUSE).await;
        assert_eq!(
            (runs(&started), runs(&idled)),
            (1, 1),
            "a second short of 6 h"
        );
        clock.advance(Duration::from_secs(1));
        wait_for("both checks again at 6 h", || {
            runs(&started) == 2 && runs(&idled) == 2
        })
        .await;
        stop.cancel();
        looping.await.unwrap();
        d.store().close();
    }

    // The next core reads each check's last run from its heartbeat: nothing is due yet.
    let (d, _events) = diagnostics(&env, &clock).await;
    let (start, started) = counted("git.core_longpaths", Runs::Start, CheckState::Ok);
    let (idle, idled) = counted("workspace.orphans", Runs::Idle, CheckState::Ok);
    d.set_checks(vec![start, idle], CheckSources::default());
    let listed = d.checks();
    assert!(
        listed
            .iter()
            .all(|c| c.last_run.is_some() && c.state.is_none()),
        "{listed:?}"
    );
    let stop = CancellationToken::new();
    let looping = tokio::spawn(run_by_themselves(
        Arc::downgrade(&d),
        quiet,
        EVERY,
        stop.clone(),
    ));
    tokio::time::sleep(PAUSE).await;
    assert_eq!(
        (runs(&started), runs(&idled)),
        (0, 0),
        "ran less than 6 h ago"
    );
    stop.cancel();
    looping.await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-108
async fn a_skipped_run_does_not_count_and_is_retried_later() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, _events) = diagnostics(&env, &clock).await;
    let (check, count, state) = switched("git.core_longpaths", Runs::Start);
    d.set_checks(vec![check], CheckSources::default());
    let (stop, looping) = loop_start_checks(&d);
    wait_for("the check at start", || runs(&count) == 1).await;

    // 6 hours on it is due again, and skipped (no default workspace, say).
    clock.advance(CHECK_INTERVAL);
    *state.lock().unwrap() = CheckState::Skipped;
    d.app_started();
    wait_for("the check skipped", || runs(&count) == 2).await;

    // Not tried again in a tight loop: each app's start looks, nothing runs for a minute.
    for _ in 0..3 {
        d.app_started();
        tokio::time::sleep(PAUSE / 3).await;
    }
    assert_eq!(
        runs(&count),
        2,
        "a skipped check waits before it is tried again"
    );

    // A minute on it is tried again: the skipped run didn't count towards the 6 hours.
    clock.advance(RETRY_SKIPPED);
    *state.lock().unwrap() = CheckState::Ok;
    d.app_started();
    wait_for("the check tried again", || runs(&count) == 3).await;

    // That run counted: not due again.
    clock.advance(RETRY_SKIPPED);
    d.app_started();
    tokio::time::sleep(PAUSE).await;
    assert_eq!(runs(&count), 3, "ran a minute ago");
    stop.cancel();
    looping.await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-108
async fn a_last_run_later_than_now_is_due() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, _events) = diagnostics(&env, &clock).await;
    let (check, count, _state) = switched("git.core_longpaths", Runs::Start);
    d.set_checks(vec![check], CheckSources::default());
    let (stop, looping) = loop_start_checks(&d);
    wait_for("the check at start", || runs(&count) == 1).await;
    d.app_started();
    tokio::time::sleep(PAUSE).await;
    assert_eq!(runs(&count), 1, "ran just now");

    // The wall clock goes back an hour: its last run is in the future, so it runs again.
    clock.shift_utc(-60 * 60);
    d.app_started();
    wait_for("the check after the clock went back", || runs(&count) == 2).await;
    stop.cancel();
    looping.await.unwrap();
}

#[tokio::test] // spec: QA-108, QA-114
async fn a_passing_check_verifies_a_snoozed_finding() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, _events) = diagnostics(&env, &clock).await;
    let (check, _count, state) = switched("git.core_longpaths", Runs::Start);
    d.set_checks(vec![check], CheckSources::default());

    *state.lock().unwrap() = CheckState::Problem;
    let failed = d.run_check("git.core_longpaths").await.expect("a check");
    let finding = failed.finding.expect("a finding");
    let in_a_day = clock.utc_now() + Duration::from_secs(24 * 60 * 60);
    let until_ms = i64::try_from(
        in_a_day
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    let snoozed = d.snooze(&finding.id, until_ms).expect("snoozed");
    assert_eq!(serde_json::to_value(snoozed[0].state).unwrap(), "snoozed");

    *state.lock().unwrap() = CheckState::Ok;
    let passed = d.run_check("git.core_longpaths").await.expect("a check");
    let verified = passed.finding.expect("the finding it verified");
    assert_eq!(verified.id, finding.id);
    assert_eq!(
        serde_json::to_value(verified.state).unwrap(),
        "verified_fixed"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-108, ARCH-020
async fn a_slow_check_never_keeps_the_core_running() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, _events) = diagnostics(&env, &clock).await;
    let started = Arc::new(AtomicUsize::new(0));
    let seen = started.clone();
    let slow = Check::new(
        "workspace.orphans",
        Runs::Idle,
        CheckRun::Own(Arc::new(move || -> CheckFuture {
            seen.fetch_add(1, Ordering::SeqCst);
            Box::pin(std::future::pending())
        })),
    )
    .expect("a check code");
    d.set_checks(vec![slow], CheckSources::default());
    let lifecycle = Lifecycle::new(clock.clone(), IDLE_EXIT_AFTER);
    let quiet = lifecycle.clone();
    let looping = tokio::spawn(run_by_themselves(
        Arc::downgrade(&d),
        Arc::new(move || quiet.quiet_for()),
        EVERY,
        lifecycle.drain_token(),
    ));

    // An app connected and quiet for 5 minutes: the idle check starts, and never ends.
    lifecycle.connection_opened();
    lifecycle.app_opened();
    clock.advance(IDLE_AFTER);
    wait_for("the slow check started", || runs(&started) == 1).await;

    // The app leaves; 10 minutes on, with the check still running, the core is idle and
    // drains, and the checks stop.
    lifecycle.app_closed();
    lifecycle.connection_closed();
    clock.advance(IDLE_EXIT_AFTER);
    assert_eq!(lifecycle.tick(), Some(DrainReason::Idle));
    lifecycle.begin_drain(DrainReason::Idle);
    tokio::time::timeout(DEADLINE, looping)
        .await
        .expect("the checks stop at the drain")
        .unwrap();
}

/// An in-process core on `clock` with the test profile's git environment and `extra_git`,
/// whose checks run by themselves when `every` is set, and which trusts the test app
/// (`ui:test`).
fn core_on(
    env: &TestEnv,
    clock: Arc<FakeClock>,
    every: Option<Duration>,
    extra_git: &[(&str, &Path)],
) -> CoreThread {
    let mut git_env = env.git_env();
    git_env.extend(
        extra_git
            .iter()
            .map(|(k, v)| ((*k).into(), v.as_os_str().to_owned())),
    );
    let base = CoreConfig::for_env(env.env.clone()).expect("core config");
    start_in_thread(CoreConfig {
        clock,
        test_parent_pid: None,
        git_env,
        checks_every: every,
        trusted: TrustedDirs {
            app_dirs: vec![ensure_built().dir.clone()],
            test_app: true,
            ..base.trusted.clone()
        },
        ..base
    })
}

/// A fresh idempotency key: `diagnostics.check_run` is a write.
fn key() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    format!("check-{}", NEXT.fetch_add(1, Ordering::SeqCst))
}

/// A connection whose hello names `ws` (or none), subscribed to the `diagnostics` topic.
fn session(env: &TestEnv, ws: Option<&Path>) -> RawPipe {
    let mut pipe = RawPipe::connect(env);
    let hello = pipe.hello(ws.map_or(json!({}), |ws| json!({ "workspace": env.workspace_id(ws) })));
    assert_eq!(hello["result"]["status"], "ok", "{hello}");
    let subscribed = pipe.call("lil/subscribe", json!({"topics": [DIAGNOSTICS_TOPIC]}));
    assert!(subscribed.get("result").is_some(), "{subscribed}");
    pipe
}

/// The next `check_ran` event of check `id`.
fn check_ran(pipe: &mut RawPipe, id: &str) -> Value {
    check_ran_in(|left| pipe.next_event(left), id)
}

/// The next `check_ran` event of check `id` that `next` gives.
fn check_ran_in(mut next: impl FnMut(Duration) -> Option<Value>, id: &str) -> Value {
    let deadline = Instant::now() + DEADLINE;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let event = next(left).unwrap_or_else(|| panic!("no check_ran of {id}"));
        let data = &event["data"];
        if data["kind"] == "check_ran" && data["check"] == id {
            return data.clone();
        }
    }
}

#[test] // spec: QA-108, ARCH-020
fn checks_never_keep_the_core_running() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let core = core_on(&env, clock.clone(), Some(EVERY), &[]);
    let lifecycle = core.core().lifecycle().clone();
    {
        // With an app connected and the core quiet for 5 minutes, the idle checks run (no
        // default workspace: each is `skipped`).
        let mut app = TestApp::start(&env, None, &[DIAGNOSTICS_TOPIC]);
        clock.advance(IDLE_AFTER);
        let ran = check_ran_in(|left| app.next_event(left), "workspace.orphans");
        assert_eq!(ran["state"], "skipped", "{ran}");
    }
    let deadline = Instant::now() + DEADLINE;
    while lifecycle.connections() > 0 {
        assert!(Instant::now() < deadline, "the connection never closed");
        std::thread::sleep(Duration::from_millis(10));
    }
    // Every check due again, and 10 minutes after the last client: the core exits.
    clock.advance(CHECK_INTERVAL + Duration::from_secs(10 * 60));
    let report = core.wait_stopped(DEADLINE).expect("the core stops");
    assert_eq!(report.reason, DrainReason::Idle);
}

/// The fixture workspace as the default, a git repository with everything committed.
fn git_fixture(env: &TestEnv) -> PathBuf {
    let ws = env.copy_fixture_workspace("doctor");
    env.register_workspace(&ws, true);
    env.git_init(&ws);
    ws
}

#[test] // spec: QA-108, QA-114
fn a_failing_check_opens_its_finding_and_passing_verifies_it() {
    let env = TestEnv::new();
    let ws = git_fixture(&env);
    let _core = core_on(&env, FakeClock::new(), None, &[]);
    let mut pipe = session(&env, Some(&ws));

    // The fixture's `.gitignore` lacks the suite's entries: a problem, a finding that needs you.
    let failed = pipe.tool_ok(
        "diagnostics.check_run",
        json!({"id": "gitignore.entries"}),
        Some(&key()),
    );
    assert_eq!(failed["check"]["id"], "gitignore.entries", "{failed}");
    assert_eq!(failed["check"]["state"], "problem", "{failed}");
    let finding = &failed["finding"];
    assert_eq!(finding["code"], "check.gitignore.entries", "{failed}");
    assert_eq!(finding["place"], "check:gitignore.entries");
    assert_eq!(
        (&finding["state"], &finding["needs_you"]),
        (&json!("new"), &json!(true))
    );
    let ran = check_ran(&mut pipe, "gitignore.entries");
    assert_eq!(
        ran,
        json!({"kind": "check_ran", "check": "gitignore.entries", "state": "problem",
               "finding": finding["id"]})
    );
    // The check changed nothing.
    let gitignore = std::fs::read_to_string(ws.join(".gitignore")).unwrap_or_default();
    assert!(!gitignore.contains(".trash/"), "{gitignore}");

    // `workspace.doctor` fixes it, and the same check passing there verifies the finding.
    let doctor = pipe.tool_ok("workspace.doctor", json!({"fix": true}), Some("fix"));
    assert!(
        doctor["checks"]
            .as_array()
            .expect("checks")
            .iter()
            .any(|c| c["id"] == "gitignore.entries" && c["state"] == "fixed"),
        "{doctor}"
    );
    let found = pipe.tool_ok("diagnostics.finding", json!({"id": finding["id"]}), None);
    assert_eq!(found["finding"]["state"], "verified_fixed", "{found}");

    // Broken again, then fixed by hand: the check passing verifies its finding.
    let fixed = std::fs::read(ws.join(".gitignore")).expect("the fixed .gitignore");
    write_file(&ws.join(".gitignore"), gitignore.as_bytes());
    let failed = pipe.tool_ok(
        "diagnostics.check_run",
        json!({"id": "gitignore.entries"}),
        Some(&key()),
    );
    assert_eq!(failed["check"]["state"], "problem", "{failed}");
    let again = failed["finding"]["id"].clone();
    write_file(&ws.join(".gitignore"), &fixed);
    let passed = pipe.tool_ok(
        "diagnostics.check_run",
        json!({"id": "gitignore.entries"}),
        Some(&key()),
    );
    assert_eq!(passed["check"]["state"], "ok", "{passed}");
    assert_eq!(passed["finding"]["id"], again);
    assert_eq!(passed["finding"]["state"], "verified_fixed", "{passed}");
    assert_eq!(
        check_ran(&mut pipe, "gitignore.entries")["state"],
        "problem"
    );
    assert_eq!(check_ran(&mut pipe, "gitignore.entries")["state"], "ok");

    // An `info` of an info-only check: a finding that doesn't need you.
    write_file(&ws.join("CLAUDE.md"), b"# instructions\n");
    let info = pipe.tool_ok(
        "diagnostics.check_run",
        json!({"id": "instruction.files"}),
        Some(&key()),
    );
    assert_eq!(info["check"]["state"], "info", "{info}");
    assert_eq!(info["finding"]["code"], "check.instruction.files");
    assert_eq!(info["finding"]["needs_you"], false);

    // `diagnostics.checks` lists every check with its last run.
    let listed = pipe.tool_ok("diagnostics.checks", json!({}), None);
    let checks = listed["checks"].as_array().expect("checks");
    let ids: Vec<&str> = checks.iter().map(|c| c["id"].as_str().unwrap()).collect();
    let want: Vec<&str> = CHECK_IDS
        .iter()
        .copied()
        .chain(["git_floor", "torch_build"])
        .collect();
    assert_eq!(ids, want);
    let gi = &checks[4];
    assert_eq!(
        (&gi["state"], &gi["code"]),
        (&json!("ok"), &json!("check.gitignore.entries"))
    );
    assert!(gi["last_run"].is_string(), "{gi}");
    assert!(
        checks[0].get("last_run").is_none(),
        "never ran: {}",
        checks[0]
    );

    // An unknown check.
    let unknown = pipe.tool(
        "diagnostics.check_run",
        json!({"id": "no.such"}),
        Some(&key()),
    );
    assert_eq!(
        unknown["error"]["code"], "diagnostics.finding_unknown",
        "{unknown}"
    );
}

#[tokio::test] // spec: QA-108
async fn engine_check_is_skipped_while_stopped() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, mut events) = diagnostics(&env, &clock).await;
    let (mut torch, torch_runs) = counted("torch_build", Runs::Start, CheckState::Ok);
    torch.needs_engine = true;
    let ready = Arc::new(AtomicBool::new(false));
    let engine = ready.clone();
    d.set_checks(
        vec![torch],
        CheckSources {
            engine_ready: Arc::new(move || engine.load(Ordering::SeqCst)),
            ..CheckSources::default()
        },
    );
    let skipped = d.run_check("torch_build").await.expect("a check");
    assert_eq!(skipped.check.state, CheckState::Skipped);
    assert!(skipped.finding.is_none());
    assert_eq!(runs(&torch_runs), 0, "not run while the engine is stopped");
    let event: Value = serde_json::from_str(
        &tokio::time::timeout(DEADLINE, events.recv())
            .await
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        event["params"]["data"],
        json!({"kind": "check_ran", "check": "torch_build", "state": "skipped"})
    );
    assert!(code_of("torch_build").is_some());

    ready.store(true, Ordering::SeqCst);
    let ran = d.run_check("torch_build").await.expect("a check");
    assert_eq!(ran.check.state, CheckState::Ok);
    assert_eq!(runs(&torch_runs), 1);
}

/// Every top-level git process in the trace2 event files of `dir`: its argv and the
/// `GIT_OPTIONAL_LOCKS` value it saw.
fn git_runs(dir: &Path) -> Vec<(Vec<String>, Option<String>)> {
    let mut runs: BTreeMap<String, (Vec<String>, Option<String>)> = BTreeMap::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let text = std::fs::read_to_string(entry.unwrap().path()).unwrap();
        for line in text.lines() {
            let event: Value = serde_json::from_str(line).unwrap();
            let sid = event["sid"].as_str().unwrap().to_string();
            if sid.contains('/') {
                continue; // a process git itself started
            }
            let run = runs.entry(sid).or_default();
            match event["event"].as_str() {
                Some("start") => {
                    run.0 = event["argv"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|a| a.as_str().unwrap().to_string())
                        .collect();
                }
                Some("def_param") if event["param"] == "GIT_OPTIONAL_LOCKS" => {
                    run.1 = event["value"].as_str().map(str::to_string);
                }
                _ => {}
            }
        }
    }
    runs.into_values().collect()
}

#[test] // spec: QA-108
#[allow(clippy::disallowed_methods)] // the test makes git's trace folder
fn check_git_commands_take_no_optional_locks() {
    let env = TestEnv::new();
    let ws = git_fixture(&env);
    let trace = env.root().join("git trace");
    std::fs::create_dir_all(&trace).unwrap();
    let _core = core_on(
        &env,
        FakeClock::new(),
        None,
        &[
            ("GIT_TRACE2_EVENT", &trace),
            ("GIT_TRACE2_ENV_VARS", Path::new("GIT_OPTIONAL_LOCKS")),
        ],
    );
    let mut pipe = session(&env, Some(&ws));
    for id in CHECK_IDS.iter().copied().chain(["git_floor"]) {
        pipe.tool_ok("diagnostics.check_run", json!({ "id": id }), Some(&key()));
    }
    let runs = git_runs(&trace);
    let commands: Vec<&str> = runs
        .iter()
        .filter_map(|(argv, _)| argv.get(2).map(String::as_str))
        .collect();
    for command in ["config", "ls-files", "cat-file", "version", "lfs"] {
        assert!(commands.contains(&command), "no git {command}: {runs:?}");
    }
    for (argv, locks) in &runs {
        assert_eq!(
            argv.get(1).map(String::as_str),
            Some("--no-optional-locks"),
            "{argv:?}"
        );
        assert_eq!(locks.as_deref(), Some("0"), "{argv:?}");
    }
}

/// What Git for Windows and git-lfs print, at or above the floor.
const GIT_PRINTS: &str = "git version 2.47.1.windows.1\n";
const LFS_PRINTS: &str = "git-lfs/3.8.0 (GitHub; windows amd64; go 1.24.4)\n";

/// A check of `id` whose run gives `result`.
fn giving(id: &'static str, result: (CheckState, String)) -> Check {
    let run = CheckRun::Own(Arc::new(move || -> CheckFuture {
        let result = result.clone();
        Box::pin(async move { result })
    }));
    Check::new(id, Runs::Start, run).expect("a check code")
}

#[tokio::test] // spec: OPS-006, QA-108
async fn git_below_2_38_fails_the_floor() {
    let (state, detail) = git_floor_of(Ok("git version 2.37.3.windows.1\n"), Some(Ok(LFS_PRINTS)));
    assert_eq!(state, CheckState::Problem, "{detail}");
    assert!(
        detail.contains("Git 2.37.3.windows.1 is older than 2.38"),
        "{detail}"
    );
    // At the floor, and above it: a pass.
    for git in [
        "git version 2.38.0.windows.1\n",
        GIT_PRINTS,
        "git version 3.0.0\n",
    ] {
        let (state, detail) = git_floor_of(Ok(git), Some(Ok(LFS_PRINTS)));
        assert_eq!(state, CheckState::Ok, "{git}: {detail}");
    }
    // No Git at all is below the floor too, named once (git-lfs isn't read without Git); a
    // version that can't be read is skipped.
    let (state, detail) = git_floor_of(Err("Git isn't installed (no git on PATH)"), None);
    assert_eq!(state, CheckState::Problem, "{detail}");
    assert_eq!(detail.matches("Git isn't installed").count(), 1, "{detail}");
    assert!(detail.contains("Git 2.38 or later is needed"), "{detail}");
    assert!(!detail.contains("Git LFS 3.8 or later"), "{detail}");
    let (state, _) = git_floor_of(Ok("something else\n"), Some(Ok(LFS_PRINTS)));
    assert_eq!(state, CheckState::Skipped);

    // Through Diagnostics: the failing result opens the finding of `check.git_floor`.
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, _events) = diagnostics(&env, &clock).await;
    let below = git_floor_of(Ok("git version 2.30.0.windows.2\n"), Some(Ok(LFS_PRINTS)));
    d.set_checks(vec![giving("git_floor", below)], CheckSources::default());
    let ran = d.run_check("git_floor").await.expect("a check");
    assert_eq!(ran.check.state, CheckState::Problem);
    let finding = ran.finding.expect("a finding");
    assert_eq!(finding.code, "check.git_floor");
    assert_eq!(finding.place, "check:git_floor");
    assert!(finding.needs_you);
}

#[test] // spec: OPS-006, QA-108
fn git_lfs_below_3_8_fails_the_floor() {
    let (state, detail) = git_floor_of(
        Ok(GIT_PRINTS),
        Some(Ok("git-lfs/3.6.1 (GitHub; windows amd64; go 1.23.3)\n")),
    );
    assert_eq!(state, CheckState::Problem, "{detail}");
    assert!(
        detail.contains("Git LFS 3.6.1 is older than 3.8"),
        "{detail}"
    );
    let (state, detail) = git_floor_of(
        Ok(GIT_PRINTS),
        Some(Ok(
            "git-lfs/3.7.1 (GitHub; windows amd64; go 1.24.4; git 1234abcd)\n",
        )),
    );
    assert_eq!(state, CheckState::Problem, "{detail}");
    // Both below: both named.
    let (state, detail) = git_floor_of(
        Ok("git version 2.37.0.windows.1\n"),
        Some(Ok("git-lfs/3.6.1 (GitHub; windows amd64; go 1.23.3)\n")),
    );
    assert_eq!(state, CheckState::Problem);
    assert!(
        detail.contains("Git 2.37.0.windows.1") && detail.contains("Git LFS 3.6.1"),
        "{detail}"
    );
    // At the floor, and above it: a pass.
    for lfs in [
        LFS_PRINTS,
        "git-lfs/3.10.2 (GitHub; windows amd64; go 1.25.0)\n",
        "git-lfs/4.0.0 (GitHub; windows arm64; go 1.26.1)\n",
    ] {
        let (state, detail) = git_floor_of(Ok(GIT_PRINTS), Some(Ok(lfs)));
        assert_eq!(state, CheckState::Ok, "{lfs}: {detail}");
    }
    // No git-lfs: `git lfs` isn't a git command.
    let (state, detail) = git_floor_of(
        Ok(GIT_PRINTS),
        Some(Err(
            "`git lfs version` failed (exit code 1): git: 'lfs' is not a git command.",
        )),
    );
    assert_eq!(state, CheckState::Problem, "{detail}");
    assert!(
        detail.contains("Git LFS 3.8 or later is needed"),
        "{detail}"
    );
}

#[test] // spec: OPS-006, OPS-007, QA-108
#[allow(clippy::disallowed_methods)] // the test makes git's trace folder
fn floor_check_never_installs() {
    // Its only fix runs it again: the upgrade stays OPS-007's offer, which asks first.
    let meta = codes_meta::meta("check.git_floor").expect("its meta");
    assert_eq!(meta.fixes, [FixId::RunCheckAgain]);
    let (_, detail) = git_floor_of(Ok("git version 2.30.0\n"), Some(Ok(LFS_PRINTS)));
    assert!(detail.contains("The check installs nothing"), "{detail}");

    // Run by a real core: it only reads the two versions, whatever this PC has (the core's
    // environment record reads the same two, once per core run).
    let env = TestEnv::new();
    let trace = env.root().join("git trace");
    std::fs::create_dir_all(&trace).unwrap();
    let _core = core_on(
        &env,
        FakeClock::new(),
        None,
        &[
            ("GIT_TRACE2_EVENT", &trace),
            ("GIT_TRACE2_ENV_VARS", Path::new("GIT_OPTIONAL_LOCKS")),
        ],
    );
    let mut pipe = session(&env, None);
    let ran = pipe.tool_ok(
        "diagnostics.check_run",
        json!({"id": "git_floor"}),
        Some(&key()),
    );
    let state = ran["check"]["state"].as_str().expect("a state");
    assert!(state == "ok" || state == "problem", "{ran}");
    let mut commands: Vec<Vec<String>> = git_runs(&trace)
        .into_iter()
        .map(|(argv, locks)| {
            assert_eq!(locks.as_deref(), Some("0"), "{argv:?}");
            argv.into_iter().skip(1).collect()
        })
        .collect();
    commands.sort();
    let read = [
        vec!["--no-optional-locks", "lfs", "version"],
        vec!["--no-optional-locks", "version"],
    ];
    // The check's own read, and at most one more each for the start's record.
    for command in &read {
        let n = commands.iter().filter(|c| c == &command).count();
        assert!((1..=2).contains(&n), "{command:?} ran {n} times: {ran}");
    }
    assert!(
        commands.iter().all(|c| read.iter().any(|r| r == c)),
        "{commands:?}: {ran}"
    );
}

/// A `/system_stats` answer as ComfyUI gives it, with `pytorch_version` (none: left out).
fn system_stats(pytorch: Option<&str>) -> Value {
    let mut stats = json!({
        "system": {
            "os": "nt",
            "ram_total": 34_359_738_368_u64,
            "ram_free": 17_179_869_184_u64,
            "comfyui_version": "0.42.1",
            "required_frontend_version": "1.0.0",
            "python_version": "3.12.11 (main) [MSC v.1943 64 bit (AMD64)]",
            "embedded_python": false,
            "argv": ["main.py", "--listen", "127.0.0.1", "--port", "8188"],
        },
        "devices": [{
            "name": "cuda:0 Fake GPU : cudaMallocAsync",
            "type": "cuda",
            "index": 0,
            "vram_total": 17_179_869_184_u64,
            "vram_free": 16_106_127_360_u64,
            "torch_vram_total": 0,
            "torch_vram_free": 0,
        }],
    });
    if let Some(version) = pytorch {
        stats["system"]["pytorch_version"] = json!(version);
    }
    stats
}

/// Diagnostics whose only check is the registry's `torch_build`, the engine ready and its
/// build read through `read`.
async fn torch_checked(
    env: &TestEnv,
    read: impl Fn() -> TorchBuildFuture + Send + Sync + 'static,
) -> Arc<Diagnostics> {
    let (d, _events) = diagnostics(env, &FakeClock::new()).await;
    let torch = registry()
        .into_iter()
        .find(|c| c.id == "torch_build")
        .expect("the torch_build check");
    assert!(torch.needs_engine);
    d.set_checks(
        vec![torch],
        CheckSources {
            engine_ready: Arc::new(|| true),
            torch_build: Arc::new(read),
            ..CheckSources::default()
        },
    );
    d
}

#[tokio::test] // spec: IMG-116, IMG-111, QA-108
async fn cuda_12_8_build_fails_the_torch_check() {
    let stats = system_stats(Some("2.11.0+cu128"));
    assert_eq!(
        TorchBuild::of(&stats),
        TorchBuild::Cuda {
            version: "2.11.0+cu128".to_string(),
            major: 12,
            minor: 8
        }
    );
    let env = TestEnv::new();
    let d = torch_checked(&env, move || -> TorchBuildFuture {
        let stats = stats.clone();
        Box::pin(async move { Ok(TorchBuild::of(&stats)) })
    })
    .await;
    let ran = d.run_check("torch_build").await.expect("a check");
    assert_eq!(ran.check.state, CheckState::Problem, "{:?}", ran.check);
    assert!(
        ran.check.detail.contains("CUDA 12.8, below 13"),
        "{:?}",
        ran.check
    );
    let finding = ran.finding.expect("a finding");
    assert_eq!(finding.code, "check.torch_build");
    assert_eq!(finding.place, "check:torch_build");
    assert!(finding.needs_you);

    // Older CUDA builds, a CPU-only build and one that names no CUDA build fail it too.
    for (version, says) in [
        ("2.7.1+cu118", "CUDA 11.8, below 13"),
        ("2.11.0+cpu", "a CPU-only build, without CUDA"),
        ("2.11.0", "names no CUDA build"),
        ("2.9.0+rocm6.4", "names no CUDA build"),
    ] {
        let (state, detail) = torch_build_of(&TorchBuild::of(&system_stats(Some(version))));
        assert_eq!(state, CheckState::Problem, "{version}: {detail}");
        assert!(detail.contains(says), "{version}: {detail}");
    }
    assert!(matches!(
        TorchBuild::of(&system_stats(Some("2.11.0+cpu"))),
        TorchBuild::Cpu { .. }
    ));
    // An answer that names no PyTorch version can't be judged: skipped.
    assert_eq!(TorchBuild::of(&system_stats(None)), TorchBuild::Missing);
    assert_eq!(torch_build_of(&TorchBuild::Missing).0, CheckState::Skipped);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: IMG-116, QA-108
async fn cuda_13_build_passes() {
    for (version, major, minor) in [("2.11.0+cu130", 13, 0), ("2.12.0+cu131", 13, 1)] {
        let build = TorchBuild::of(&system_stats(Some(version)));
        assert_eq!(
            build,
            TorchBuild::Cuda {
                version: version.to_string(),
                major,
                minor
            }
        );
        assert_eq!(torch_build_of(&build).0, CheckState::Ok, "{version}");
    }
    // Read at each run through the client, from a ComfyUI that answers as a CUDA 13 build.
    let fake = FakeComfy::start();
    let client = ComfyClient::new(&fake.url()).expect("a loopback client");
    let env = TestEnv::new();
    let d = torch_checked(&env, move || -> TorchBuildFuture {
        let client = client.clone();
        Box::pin(async move { client.torch_build().await.map_err(|e| e.to_string()) })
    })
    .await;
    let ran = d.run_check("torch_build").await.expect("a check");
    assert_eq!(ran.check.state, CheckState::Ok, "{:?}", ran.check);
    assert!(ran.check.detail.contains("CUDA 13.0"), "{:?}", ran.check);
    assert!(ran.finding.is_none());
}

#[test] // spec: OPS-006, QA-108
#[allow(clippy::disallowed_methods)] // the test makes git's trace folder
fn fixed_git_versions_stand_in_for_git_on_a_test_channel() {
    // The test channel's versions are judged as printed ones are.
    let (state, detail) = fixed_git_floor("2.47.1.windows.1|3.8.0");
    assert_eq!(state, CheckState::Ok, "{detail}");
    let (state, detail) = fixed_git_floor("2.47.1.windows.1|3.6.1");
    assert_eq!(state, CheckState::Problem, "{detail}");
    assert!(
        detail.contains("Git LFS 3.6.1 is older than 3.8"),
        "{detail}"
    );
    let (state, detail) = fixed_git_floor("2.47.1.windows.1|missing");
    assert_eq!(state, CheckState::Problem, "{detail}");
    assert!(
        detail.contains("Git LFS 3.8 or later is needed"),
        "{detail}"
    );
    assert_eq!(fixed_git_floor("2.47.1").0, CheckState::Skipped);

    // "missing" through a core's override: a problem naming Git once, and no git runs.
    let env = TestEnv::new();
    let trace = env.root().join("git trace");
    std::fs::create_dir_all(&trace).unwrap();
    let mut git_env = env.git_env();
    git_env.push(("GIT_TRACE2_EVENT".into(), trace.as_os_str().to_owned()));
    let base = CoreConfig::for_env(env.env.clone()).expect("core config");
    let _core = start_in_thread(CoreConfig {
        clock: FakeClock::new(),
        test_parent_pid: None,
        git_env,
        checks_every: None,
        git_versions: Some("missing|missing".to_string()),
        ..base
    });
    let mut pipe = session(&env, None);
    let ran = pipe.tool_ok(
        "diagnostics.check_run",
        json!({"id": "git_floor"}),
        Some(&key()),
    );
    assert_eq!(ran["check"]["state"], "problem", "{ran}");
    let detail = ran["check"]["detail"].as_str().expect("a detail");
    assert_eq!(detail.matches("Git isn't installed").count(), 1, "{detail}");
    assert!(!detail.contains("Git LFS 3.8 or later"), "{detail}");
    assert_eq!(ran["finding"]["code"], "check.git_floor", "{ran}");
    assert!(
        git_runs(&trace).is_empty(),
        "git ran: {:?}",
        git_runs(&trace)
    );
}
