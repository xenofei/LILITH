//! Diagnostics watches itself (QA-117; Appendix M "Diagnostics watches itself"): a detector or
//! check with no run for twice its interval is a `diagnostics.heartbeat_missed` finding, counted
//! in awake time once the detectors run by themselves and in quiet time (quiet for `IDLE_AFTER`
//! with an app connected) once the checks do, so a PC asleep, a day with no app open or a long
//! batch makes none late; a skipped check is no late one; an app's heartbeat is late only from
//! its first, while its app is connected; a finding is verified only once each heartbeat at its
//! place has beaten again, never by time alone; a clock jump is a marker in the event log, not a
//! finding, and wakes the snooze timer; and `diagnostics.health` counts the store's failed
//! writes, its size and its pinned evidence, and says when it keeps the run in memory.
//!
//! Each test runs a `Diagnostics` of its own on the fake clock and watches it itself
//! (`Diagnostics::watch_itself`), as the core's watch does every minute.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lil_core::diagnostics::checks::{
    CHECK_INTERVAL, Check, CheckFuture, CheckRun, CheckSources, IDLE_AFTER, Quiet, Runs,
};
use lil_core::diagnostics::detectors::{DETECTOR_INTERVAL, registry};
use lil_core::diagnostics::{
    CheckState, Component, DIAGNOSTICS_TOPIC, DetectorSources, Diagnostics, DiagnosticsSources,
    Finding, Place, SNOOZE_RECHECK, STORE_FILE, State, Store, StoreState, fixes_at,
};
use lil_core::events::EventBus;
use lil_core::session::Session;
use lil_core::transport::ConnObserver;
use lil_platform::Clock;
use lil_protocol::codes_meta::FixId;
use lil_protocol::{CallerKind, codes};
use lil_testkit::{CoreFixture, FakeClock, RawPipe, TestEnv};
use rusqlite::Connection;
use serde_json::{Value, json};

const HEARTBEAT_MISSED: &str = "diagnostics.heartbeat_missed";
const CORE: &str = "process:lil-core";
const IMAGE: &str = "process:lil-image";

fn block<F: std::future::Future>(f: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a runtime")
        .block_on(f)
}

/// Diagnostics over `env`'s store on `clock`, with the registry's detectors (which read nothing
/// here), and its bus.
fn diagnostics(env: &TestEnv, clock: &Arc<FakeClock>) -> (Arc<Diagnostics>, Arc<EventBus>) {
    let bus = Arc::new(EventBus::new(clock.clone()));
    let d = Diagnostics::new(
        env.env.clone(),
        clock.clone(),
        bus.clone(),
        DiagnosticsSources::default(),
        Store::open(&env.env.local_dir().join(STORE_FILE), clock.clone()),
    );
    bus.set_sink(d.store().event_sink());
    d.set_detectors(registry(), DetectorSources::default());
    (d, bus)
}

/// The findings of `diagnostics.heartbeat_missed`.
fn missed(d: &Diagnostics) -> Vec<Finding> {
    d.findings(None, None)
        .findings
        .into_iter()
        .filter(|f| f.code == HEARTBEAT_MISSED)
        .collect()
}

/// The one `diagnostics.heartbeat_missed` finding, at `place`, with its occurrences' data.
fn the_missed(d: &Diagnostics, place: &str) -> (Finding, Vec<Value>) {
    let found = missed(d);
    assert_eq!(found.len(), 1, "{found:?}");
    let finding = found.into_iter().next().unwrap();
    assert_eq!(finding.place, place, "{finding:?}");
    let detail = d.finding(&finding.id).expect("its detail");
    let data = detail
        .occurrences
        .iter()
        .map(|o| o.data.clone().unwrap_or(Value::Null))
        .collect();
    (finding, data)
}

/// The heartbeats `diagnostics.health` says are late.
fn late(d: &Diagnostics) -> BTreeSet<String> {
    d.health()
        .heartbeats
        .into_iter()
        .filter(|h| h.late)
        .map(|h| h.id)
        .collect()
}

fn ids(list: &[&str]) -> BTreeSet<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

/// An app's session (`ui:<app>`).
fn app(app: &str) -> Session {
    Session {
        id: format!("s_{app}"),
        caller: CallerKind::Ui(app.into()),
        non_interactive: false,
        workspace: None,
        capabilities: lil_protocol::CAPABILITIES
            .iter()
            .map(|c| (*c).to_string())
            .collect(),
        client_pid: 1,
        profile_id: None,
    }
}

/// Every detector's id.
fn detector_ids() -> BTreeSet<String> {
    registry().iter().map(|d| d.id.to_string()).collect()
}

/// A check that passes.
fn ok() -> CheckRun {
    CheckRun::Own(Arc::new(|| {
        Box::pin(async { (CheckState::Ok, String::new()) }) as CheckFuture
    }))
}

/// `git_floor` (start), `workspace.orphans` (idle) and `legacy.names` (`doctor_only`), each
/// passing.
fn set_checks(d: &Diagnostics) {
    d.set_checks(
        vec![
            Check::new("git_floor", Runs::Start, ok()).unwrap(),
            Check::new("workspace.orphans", Runs::Idle, ok()).unwrap(),
            Check::new("legacy.names", Runs::DoctorOnly, ok()).unwrap(),
        ],
        CheckSources::default(),
    );
}

/// How long the core has been quiet with an app connected, as the lifecycle tells it: since
/// the fake clock's monotonic time the test sets, or not (`None`: no app, or busy).
struct QuietSince {
    since: Arc<Mutex<Option<Duration>>>,
    clock: Arc<FakeClock>,
}

impl QuietSince {
    fn new(clock: &Arc<FakeClock>) -> QuietSince {
        QuietSince {
            since: Arc::new(Mutex::new(None)),
            clock: clock.clone(),
        }
    }

    /// The lifecycle's look at it.
    fn quiet(&self) -> Quiet {
        let (since, clock) = (self.since.clone(), self.clock.clone());
        Arc::new(move || {
            since
                .lock()
                .unwrap()
                .map(|s| clock.monotonic().saturating_sub(s))
        })
    }

    /// Quiet from now, an app connected.
    fn begins(&self) {
        *self.since.lock().unwrap() = Some(self.clock.monotonic());
    }

    /// Not quiet: no app connected, or a call or a job runs.
    fn busy(&self) {
        *self.since.lock().unwrap() = None;
    }
}

/// The state of finding `id`.
fn state_of(d: &Diagnostics, id: &str) -> State {
    d.finding(id).expect("the finding").finding.state
}

/// A detector with no run for twice its interval of awake time is a finding at the core's place,
/// once the detectors run by themselves: never before (a test channel without
/// `LIL_TEST_DETECTORS_EVERY_MS`), never for time the PC slept, and a watch that finds it still
/// late adds nothing. Its next run on time verifies it.
#[test] // spec: QA-117
fn a_detector_late_by_twice_its_interval_is_a_finding() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, _bus) = diagnostics(&env, &clock);

    // Not running by themselves: no heartbeat is watched, however long.
    block(d.run_detectors());
    clock.advance(10 * DETECTOR_INTERVAL);
    d.watch_itself();
    assert!(missed(&d).is_empty());
    assert!(late(&d).is_empty());

    // From now they run by themselves.
    d.watch_detectors();
    block(d.run_detectors());
    d.watch_itself();
    clock.advance(2 * DETECTOR_INTERVAL - Duration::from_secs(1));
    d.watch_itself();
    assert!(missed(&d).is_empty());
    // An hour asleep is no awake time.
    clock.sleep(Duration::from_secs(3600));
    d.watch_itself();
    assert!(missed(&d).is_empty());
    assert!(late(&d).is_empty());

    // Twice the interval: each is late, one finding at the core's place names them.
    clock.advance(Duration::from_secs(1));
    d.watch_itself();
    let (finding, data) = the_missed(&d, CORE);
    assert_eq!(finding.state, State::New, "{finding:?}");
    assert_eq!(finding.occurrences, 1, "{finding:?}");
    let named: BTreeSet<String> = data[0]["heartbeats"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    assert_eq!(named, detector_ids());
    assert_eq!(late(&d), detector_ids());
    let health = d.health();
    let disk = health
        .heartbeats
        .iter()
        .find(|h| h.id == "disk_filling")
        .unwrap();
    assert_eq!(disk.interval_s, DETECTOR_INTERVAL.as_secs());
    assert!(disk.last_run.is_some(), "{disk:?}");

    // Still late at the next watch: no new occurrence.
    clock.advance(DETECTOR_INTERVAL);
    d.watch_itself();
    let (finding, _) = the_missed(&d, CORE);
    assert_eq!(finding.occurrences, 1, "{finding:?}");

    // They run again: on time, and the finding is verified.
    block(d.run_detectors());
    d.watch_itself();
    let (finding, _) = the_missed(&d, CORE);
    assert_eq!(finding.state, State::VerifiedFixed, "{finding:?}");
    assert!(late(&d).is_empty());
}

/// A clock jump (the wall clock moved an hour, the monotonic clock didn't) is a marker in the
/// event log and counted in the health: no finding, and no heartbeat late for it. A sleep moves
/// both clocks and is no jump.
#[test] // spec: QA-117
fn clock_jump_is_a_marker_not_a_finding() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, _bus) = diagnostics(&env, &clock);
    d.watch_detectors();
    block(d.run_detectors());
    d.watch_itself();

    clock.shift_utc(3600);
    d.watch_itself();
    assert_eq!(d.health().clock_jumps, 1);
    assert!(d.findings(None, None).findings.is_empty());
    assert!(late(&d).is_empty());
    // The same clocks again: no second jump. A sleep moves both.
    d.watch_itself();
    clock.sleep(Duration::from_secs(3600));
    d.watch_itself();
    assert_eq!(d.health().clock_jumps, 1);
    // Back by an hour: a jump too.
    clock.shift_utc(-3600);
    d.watch_itself();
    assert_eq!(d.health().clock_jumps, 2);
    assert!(d.findings(None, None).findings.is_empty());

    // Each is one `clock_jump` in the event log, with how far each clock moved; each changed
    // the health, which was published.
    let history = d.event_history(None, Some(&[DIAGNOSTICS_TOPIC.to_string()][..]), 1000);
    let of = |kind: &str| -> Vec<Value> {
        history
            .events
            .iter()
            .filter(|e| e.event.data["kind"] == kind)
            .map(|e| e.event.data.clone())
            .collect()
    };
    assert_eq!(
        of("clock_jump"),
        [
            json!({"kind": "clock_jump", "wall_ms": 3_600_000, "monotonic_ms": 0}),
            json!({"kind": "clock_jump", "wall_ms": -3_600_000, "monotonic_ms": 0}),
        ]
    );
    let healths = of("health");
    assert_eq!(healths.len(), 2, "{healths:?}");
    assert_eq!(healths[0]["clock_jumps"], 1);
    assert_eq!(healths[1]["clock_jumps"], 2);
    assert_eq!(healths[1]["store"], "ok");
}

/// `diagnostics.health` counts the store's writes that didn't reach its file, gives its size and
/// its pinned evidence against their caps, and says `memory_only` once a write failed; the tool
/// answers the same shape, with every detector's and check's heartbeat.
#[test] // spec: QA-117, QA-105
fn health_counts_failed_writes_and_size() {
    let env = TestEnv::new();
    let path = env.env.local_dir().join(STORE_FILE);
    let clock = FakeClock::new();
    let (d, _bus) = diagnostics(&env, &clock);
    assert_eq!(d.health().pinned_bytes, 0);
    // An open finding: its evidence is pinned.
    d.report(
        &codes::STORE_IO,
        lil_core::diagnostics::Place::new(lil_core::diagnostics::Component::Process, "lil-core"),
        &"x".repeat(1000),
        Value::Null,
    );
    d.store().flush();
    let health = d.health();
    assert_eq!(health.store, StoreState::Ok);
    assert_eq!(health.store_write_failures, 0);
    assert!(health.store_bytes > 0, "{health:?}");
    assert_eq!(health.store_bytes, d.store().bytes());
    assert_eq!(health.store_cap, 100_000_000);
    assert_eq!(health.pinned_cap, 50_000_000);
    // Its evidence is pinned: at least its message.
    assert!(health.pinned_bytes >= 1000, "{health:?}");
    assert!(health.pinned_bytes <= health.store_bytes, "{health:?}");
    let fields: BTreeSet<String> = serde_json::to_value(&health)
        .unwrap()
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    assert_eq!(
        fields,
        ids(&[
            "dropped",
            "unknown_kinds",
            "store_write_failures",
            "store_bytes",
            "store_cap",
            "pinned_bytes",
            "pinned_cap",
            "heartbeats",
            "clock_jumps",
            "store",
        ])
    );

    // From now the file refuses one error: that write fails, and the store keeps the run in
    // memory, each batch after it a failed write too.
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TRIGGER refuse BEFORE INSERT ON errors WHEN NEW.message = 'refused' \
             BEGIN SELECT RAISE(ABORT, 'injected failure'); END;",
        )
        .unwrap();
    d.record_error("job.failed", None, "refused", 1);
    d.recent(50);
    d.recent(50);
    let health = d.health();
    assert_eq!(health.store, StoreState::MemoryOnly);
    assert!(health.store_write_failures >= 1, "{health:?}");
    assert_eq!(health.store_write_failures, d.store().failed_writes());
    assert!(health.store_bytes > 0, "{health:?}");
    let failed = health.store_write_failures;
    d.record_error("store.io", None, "in memory", 2);
    d.recent(50);
    assert_eq!(d.health().store_write_failures, failed + 1);
    assert_eq!(
        serde_json::to_value(d.health()).unwrap()["store"],
        "memory_only"
    );
    drop(d);

    // The tool, on a core of its own.
    let env = TestEnv::new();
    let _core = CoreFixture::start(&env);
    let mut pipe = RawPipe::connect(&env);
    let hello = pipe.hello(json!({ "workspace": "none" }));
    assert_eq!(hello["result"]["status"], "ok", "hello: {hello}");
    let health = pipe.tool_ok("diagnostics.health", json!({}), None);
    assert_eq!(health["store"], "ok", "{health}");
    assert_eq!(health["store_write_failures"], 0, "{health}");
    assert_eq!(health["store_cap"], 100_000_000, "{health}");
    assert_eq!(health["clock_jumps"], 0, "{health}");
    assert!(health["store_bytes"].as_u64().unwrap() > 0, "{health}");
    let beats = health["heartbeats"].as_array().unwrap();
    for id in ["disk_filling", "git_floor", "torch_build"] {
        let beat = beats.iter().find(|b| b["id"] == id).expect(id);
        assert_eq!(beat["late"], false, "{beat}");
        assert!(beat["interval_s"].as_u64().unwrap() > 0, "{beat}");
        assert!(beat.get("last_run").is_some(), "{beat}");
    }
}

/// Once the checks run by themselves, a check is late after twice its interval of quiet time
/// (the core quiet for `IDLE_AFTER` with an app connected, when the idle checks may run): a day
/// with no app open makes none late, a try that was `skipped` (it writes no heartbeat) counts as
/// a try, and a `doctor_only` check is never late.
#[test] // spec: QA-117, QA-108
fn a_check_is_late_only_in_quiet_time() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, _bus) = diagnostics(&env, &clock);
    let mut torch = Check::new("torch_build", Runs::Start, CheckRun::TorchBuild).unwrap();
    torch.needs_engine = true;
    d.set_checks(
        vec![
            Check::new("git_floor", Runs::Start, ok()).unwrap(),
            Check::new("workspace.orphans", Runs::Idle, ok()).unwrap(),
            Check::new("legacy.names", Runs::DoctorOnly, ok()).unwrap(),
            torch,
        ],
        CheckSources::default(),
    );
    let quiet = QuietSince::new(&clock);
    d.watch_checks(quiet.quiet());
    for id in ["git_floor", "workspace.orphans", "torch_build"] {
        block(d.run_check(id)).unwrap();
    }

    // Days with no app open: never quiet, none late.
    clock.advance(4 * CHECK_INTERVAL);
    d.watch_itself();
    assert!(late(&d).is_empty());

    // An app connected and the core quiet: past its first `IDLE_AFTER`, all but a second of
    // twice the interval, and none late yet. torch_build is skipped (the engine is stopped),
    // which counts as a try.
    quiet.begins();
    clock.advance(IDLE_AFTER + 2 * CHECK_INTERVAL - Duration::from_secs(1));
    let skipped = block(d.run_check("torch_build")).unwrap();
    assert_eq!(skipped.check.state, CheckState::Skipped);
    d.watch_itself();
    assert!(late(&d).is_empty());
    // The app closes: the hours without it don't count.
    quiet.busy();
    clock.advance(Duration::from_secs(10 * 3600));
    d.watch_itself();
    assert!(late(&d).is_empty());

    // Back, and quiet for `IDLE_AFTER` and one second more: the two not tried are late, at the
    // core's place; legacy.names, `doctor_only`, never is.
    quiet.begins();
    clock.advance(IDLE_AFTER + Duration::from_secs(1));
    d.watch_itself();
    assert_eq!(late(&d), ids(&["git_floor", "workspace.orphans"]));
    let (_, data) = the_missed(&d, CORE);
    assert_eq!(
        data[0]["heartbeats"],
        json!(["git_floor", "workspace.orphans"])
    );
    let legacy = d.health().heartbeats;
    let legacy = legacy.iter().find(|h| h.id == "legacy.names").unwrap();
    assert!(!legacy.late, "{legacy:?}");
}

/// A long batch with an app open keeps the core busy, so the idle checks can't run: it makes
/// no check late, however long (QA-108). Lateness counts again once the core is quiet.
#[test] // spec: QA-117, QA-108
fn a_long_busy_stretch_makes_no_check_late() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, _bus) = diagnostics(&env, &clock);
    set_checks(&d);
    let quiet = QuietSince::new(&clock);
    d.watch_checks(quiet.quiet());
    for id in ["git_floor", "workspace.orphans"] {
        block(d.run_check(id)).unwrap();
    }
    d.said_hello(1, &app("image"), "b1");

    // A day of jobs, the app open throughout, a watch every hour: none late, nothing raised.
    quiet.busy();
    for _ in 0..24 {
        clock.advance(Duration::from_secs(3600));
        d.watch_itself();
    }
    assert!(late(&d).is_empty());
    assert!(missed(&d).is_empty());

    // The batch ends: twice the interval of quiet past `IDLE_AFTER`, and they are late.
    quiet.begins();
    clock.advance(IDLE_AFTER + 2 * CHECK_INTERVAL - Duration::from_secs(1));
    d.watch_itself();
    assert!(late(&d).is_empty());
    clock.advance(Duration::from_secs(1));
    d.watch_itself();
    assert_eq!(late(&d), ids(&["git_floor", "workspace.orphans"]));
}

/// After the core restarts, an open `heartbeat_missed` finding at the core's place (here
/// claimed, as `restart_core` claims it) isn't verified by time alone: only once each detector
/// and each watched check has run again in the new core (QA-114). A `doctor_only` check has no
/// say.
#[test] // spec: QA-117, QA-114
fn a_core_restart_verifies_only_after_each_runs_again() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let id = {
        let (d, _bus) = diagnostics(&env, &clock);
        d.watch_detectors();
        // No detector runs: late twice the interval after the watch began.
        clock.advance(2 * DETECTOR_INTERVAL - Duration::from_secs(1));
        d.watch_itself();
        assert!(missed(&d).is_empty());
        clock.advance(Duration::from_secs(1));
        d.watch_itself();
        let (finding, _) = the_missed(&d, CORE);
        d.mark_fixed(&finding.id).unwrap();
        d.store().flush();
        finding.id
    };

    // A new core over the same store: its loops start, nothing has run in it yet.
    let (d, _bus) = diagnostics(&env, &clock);
    set_checks(&d);
    d.watch_detectors();
    d.watch_checks(Arc::new(|| None));
    d.watch_itself();
    assert_eq!(state_of(&d, &id), State::Verifying);
    clock.advance(DETECTOR_INTERVAL);
    d.watch_itself();
    assert_eq!(state_of(&d, &id), State::Verifying);

    // The detectors run: still the checks to go.
    block(d.run_detectors());
    d.watch_itself();
    assert_eq!(state_of(&d, &id), State::Verifying);
    block(d.run_check("git_floor")).unwrap();
    d.watch_itself();
    assert_eq!(state_of(&d, &id), State::Verifying);

    // The last watched check runs: verified.
    block(d.run_check("workspace.orphans")).unwrap();
    d.watch_itself();
    assert_eq!(state_of(&d, &id), State::VerifiedFixed);
}

/// A stretch with no watch for more than twice the watch's interval (the core suspended or
/// starved, or a sleep it couldn't see) counts as one interval: the loops get one interval to
/// run again, and nothing is late for the stretch itself.
#[test] // spec: QA-117
fn a_stretch_with_no_watch_counts_as_one_interval() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, _bus) = diagnostics(&env, &clock);
    d.watch_every(DETECTOR_INTERVAL);
    d.watch_detectors();
    block(d.run_detectors());
    d.watch_itself();

    // An hour with no watch, and a sleep the clock couldn't tell: one interval each, the
    // detectors running after each as their loop does.
    clock.advance(Duration::from_secs(3600));
    d.watch_itself();
    block(d.run_detectors());
    clock.set_slept_unreadable(true);
    clock.sleep(Duration::from_secs(3600));
    d.watch_itself();
    clock.set_slept_unreadable(false);
    assert!(missed(&d).is_empty());
    assert!(late(&d).is_empty());

    block(d.run_detectors());
    d.watch_itself();
    // Then the detectors stop: late twice the interval later, the watch running on time.
    clock.advance(DETECTOR_INTERVAL);
    d.watch_itself();
    clock.advance(DETECTOR_INTERVAL - Duration::from_secs(1));
    d.watch_itself();
    assert!(late(&d).is_empty());
    clock.advance(Duration::from_secs(1));
    d.watch_itself();
    assert_eq!(late(&d), detector_ids());
}

/// A clock jump tells the snooze timer the clock moved: a snooze the jump passed ends now, not
/// at the timer's next look a minute later (`SNOOZE_RECHECK`).
#[test] // spec: QA-117, QA-113
fn a_clock_jump_wakes_the_snooze_timer() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, _bus) = diagnostics(&env, &clock);
    d.watch_itself();
    let place = Place::new(Component::Process, "lil-core");
    d.report(&codes::STORE_IO, place, "m", Value::Null);
    let id = d.findings(None, None).findings[0].id.clone();
    let now_ms = i64::try_from(
        clock
            .utc_now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    d.snooze(&id, now_ms + 1_800_000).unwrap();
    assert_eq!(state_of(&d, &id), State::Snoozed);

    // The wall clock jumps an hour: the watch marks it, and the snooze ends at once.
    let jumped = Instant::now();
    clock.shift_utc(3600);
    d.watch_itself();
    while state_of(&d, &id) == State::Snoozed {
        assert!(
            jumped.elapsed() < SNOOZE_RECHECK / 2,
            "the snooze timer wasn't told"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(state_of(&d, &id), State::Ongoing);
}

/// An app detector's heartbeat (`frozen_interface`, every 10 minutes) is watched from the first
/// one, while its app is connected: late after twice its interval, at the app's process; a
/// closed app neither keeps it late nor clears it, and its next heartbeat verifies it.
#[test] // spec: QA-117
fn an_app_heartbeat_is_late_only_while_its_app_is_connected() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics(&env, &clock);
    let every = Duration::from_secs(600);
    let beat = || {
        bus.app_heartbeats().beat(
            "ui:image",
            "frozen_interface",
            every,
            clock.monotonic(),
            clock.utc_now(),
        );
    };
    let id = "ui:image/frozen_interface";

    // Connected, but no heartbeat yet: nothing is watched.
    d.said_hello(1, &app("image"), "b1");
    clock.advance(Duration::from_secs(3600));
    d.watch_itself();
    assert!(!d.health().heartbeats.iter().any(|h| h.id == id));

    beat();
    d.watch_itself();
    clock.advance(2 * every - Duration::from_secs(1));
    d.watch_itself();
    assert!(late(&d).is_empty());
    clock.advance(Duration::from_secs(1));
    d.watch_itself();
    assert_eq!(late(&d), ids(&[id]));
    let (finding, data) = the_missed(&d, IMAGE);
    assert_eq!(finding.state, State::New, "{finding:?}");
    assert_eq!(data[0]["heartbeats"], json!([id]));

    // The app closes: the finding stays as it is, also once claimed ("Mark as fixed"): no
    // occurrence while the app is closed.
    d.closed(1);
    clock.advance(Duration::from_secs(3600));
    d.watch_itself();
    let (finding, _) = the_missed(&d, IMAGE);
    assert_eq!(finding.state, State::New, "{finding:?}");
    d.mark_fixed(&finding.id).unwrap();
    clock.advance(Duration::from_secs(3600));
    d.watch_itself();
    let (finding, _) = the_missed(&d, IMAGE);
    assert_eq!(
        (finding.state, finding.occurrences),
        (State::Verifying, 1),
        "{finding:?}"
    );

    // It comes back without a heartbeat: not verified by its reconnection alone (QA-114).
    d.said_hello(2, &app("image"), "b1");
    d.watch_itself();
    clock.advance(every);
    d.watch_itself();
    let (finding, _) = the_missed(&d, IMAGE);
    assert_eq!(finding.state, State::Verifying, "{finding:?}");
    assert_eq!(late(&d), ids(&[id]));

    // It beats: on time, and verified.
    beat();
    d.watch_itself();
    let (finding, _) = the_missed(&d, IMAGE);
    assert_eq!(finding.state, State::VerifiedFixed, "{finding:?}");
    assert!(late(&d).is_empty());
}

/// A core where `ui:image`'s heartbeat went late, its finding at the app's place then marked
/// fixed (claimed): the finding's id, the store left on `env`'s folder for a new core.
fn claimed_app_finding(env: &TestEnv, clock: &Arc<FakeClock>, every: Duration) -> String {
    let (d, bus) = diagnostics(env, clock);
    d.said_hello(1, &app("image"), "b1");
    bus.app_heartbeats().beat(
        "ui:image",
        "frozen_interface",
        every,
        clock.monotonic(),
        clock.utc_now(),
    );
    d.watch_itself();
    clock.advance(2 * every);
    d.watch_itself();
    let (finding, _) = the_missed(&d, IMAGE);
    d.mark_fixed(&finding.id).unwrap();
    d.store().flush();
    finding.id
}

/// A late app heartbeat's finding, at the app's place, offers no core restart (restarting the
/// core can't restart the app's detector). After the core restarts, its claimed finding waits
/// on the app: nothing is judged while no app of its kind is connected, and once one connects
/// it is watched from that connection and verified when the app beats on time.
#[test] // spec: QA-117, QA-114, QA-112
fn an_app_heartbeat_finding_verifies_after_a_core_restart() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let every = Duration::from_secs(600);
    let id = claimed_app_finding(&env, &clock, every);
    assert!(fixes_at(HEARTBEAT_MISSED, IMAGE).is_empty());
    assert_eq!(fixes_at(HEARTBEAT_MISSED, CORE), [FixId::RestartCore]);

    // A new core, no app connected: nothing is judged, however long.
    let (d, bus) = diagnostics(&env, &clock);
    clock.advance(4 * every);
    d.watch_itself();
    assert_eq!(state_of(&d, &id), State::Verifying);
    assert!(late(&d).is_empty());

    // The app connects, with no heartbeat yet in this core: waited on, not verified.
    d.said_hello(1, &app("image"), "b1");
    d.watch_itself();
    clock.advance(every);
    d.watch_itself();
    assert_eq!(state_of(&d, &id), State::Verifying);
    let waited = d.health().heartbeats;
    let waited = waited
        .iter()
        .find(|h| h.id == "ui:image/frozen_interface")
        .expect("the heartbeat the finding waits on");
    assert!(!waited.late, "{waited:?}");

    // It beats on time: verified.
    bus.app_heartbeats().beat(
        "ui:image",
        "frozen_interface",
        every,
        clock.monotonic(),
        clock.utc_now(),
    );
    d.watch_itself();
    assert_eq!(state_of(&d, &id), State::VerifiedFixed);
}

/// After the core restarts, an app that connects and doesn't beat for twice its heartbeat's
/// interval brings its claimed finding back (`came_back`), rather than leaving it verifying.
#[test] // spec: QA-117, QA-114
fn a_silent_app_after_a_core_restart_brings_its_finding_back() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let every = Duration::from_secs(600);
    let id = claimed_app_finding(&env, &clock, every);

    let (d, _bus) = diagnostics(&env, &clock);
    d.said_hello(1, &app("image"), "b1");
    d.watch_itself();
    clock.advance(2 * every - Duration::from_secs(1));
    d.watch_itself();
    assert_eq!(state_of(&d, &id), State::Verifying);
    clock.advance(Duration::from_secs(1));
    d.watch_itself();
    let (finding, data) = the_missed(&d, IMAGE);
    assert_eq!(
        (finding.state, finding.occurrences),
        (State::CameBack, 2),
        "{finding:?}"
    );
    assert_eq!(
        data.last().unwrap()["heartbeats"],
        json!(["ui:image/frozen_interface"])
    );
}

/// A claimed finding at an app's place waits after a core restart only on the heartbeats its
/// occurrences name: one an app may not send (here a name no app sends yet) brings nothing back
/// when the app stays silent. A finding whose occurrences name none waits on every app
/// heartbeat.
#[test] // spec: QA-117, QA-114
fn a_claimed_app_finding_waits_only_on_the_heartbeats_it_names() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let every = Duration::from_secs(600);
    let ids = {
        let (d, _bus) = diagnostics(&env, &clock);
        let image = Place::new(Component::Process, "lil-image");
        let video = Place::new(Component::Process, "lil-video");
        d.report(
            &codes::DIAGNOSTICS_HEARTBEAT_MISSED,
            image.clone(),
            "late",
            json!({"heartbeats": ["ui:image/a_later_heartbeat"]}),
        );
        d.report(
            &codes::DIAGNOSTICS_HEARTBEAT_MISSED,
            video.clone(),
            "late",
            Value::Null,
        );
        let ids: Vec<String> = [&image, &video]
            .iter()
            .map(|place| {
                let id = lil_core::diagnostics::finding_id(HEARTBEAT_MISSED, place);
                d.mark_fixed(&id).unwrap();
                id
            })
            .collect();
        d.store().flush();
        ids
    };

    // A new core: both apps connect and stay silent for twice the interval.
    let (d, _bus) = diagnostics(&env, &clock);
    d.said_hello(1, &app("image"), "b1");
    d.said_hello(2, &app("video"), "b1");
    d.watch_itself();
    clock.advance(2 * every);
    d.watch_itself();
    // The image app's finding named a heartbeat it doesn't send: nothing waited on, unchanged.
    assert_eq!(state_of(&d, &ids[0]), State::Verifying);
    // The video app's named none: it waited on frozen_interface, and came back.
    assert_eq!(state_of(&d, &ids[1]), State::CameBack);
}

/// Once a finding that waited on an app's heartbeat came back, that heartbeat is late no
/// longer: claimed again, it starts not late, until a watch judges it.
#[test] // spec: QA-117
fn a_reclaimed_finding_starts_not_late() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let every = Duration::from_secs(600);
    let id = claimed_app_finding(&env, &clock, every);
    let beat = "ui:image/frozen_interface";

    let (d, _bus) = diagnostics(&env, &clock);
    d.said_hello(1, &app("image"), "b1");
    d.watch_itself();
    clock.advance(2 * every);
    d.watch_itself();
    assert_eq!(state_of(&d, &id), State::CameBack);

    // The claim is gone, so is what it waited on, at the next watch; claimed again, it is
    // waited on anew, not late.
    d.watch_itself();
    assert!(late(&d).is_empty());
    d.mark_fixed(&id).unwrap();
    let health = d.health().heartbeats;
    let waited = health
        .iter()
        .find(|h| h.id == beat)
        .expect("waited on again");
    assert!(!waited.late, "{waited:?}");
}

/// The skip after a stall is bounded: with every step between watches 3 s past the interval
/// (more than the stall's 2 s) and the detectors not running, the watch after a skipped one
/// judges, and they are late within two watches.
#[test] // spec: QA-117
fn a_watch_after_a_skipped_one_judges() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, _bus) = diagnostics(&env, &clock);
    d.watch_every(DETECTOR_INTERVAL);
    d.watch_detectors();
    block(d.run_detectors());
    d.watch_itself();

    let step = DETECTOR_INTERVAL + Duration::from_secs(3);
    clock.advance(step);
    d.watch_itself();
    assert!(missed(&d).is_empty());
    clock.advance(step);
    d.watch_itself();
    let (finding, _) = the_missed(&d, CORE);
    assert_eq!(finding.state, State::New, "{finding:?}");
    assert_eq!(late(&d), detector_ids());
}

/// A freeze shorter than twice the watch's interval (90 s, the watch every 60 s) is a stall: the
/// first watch after it judges nothing, so a detector that ran a minute before it isn't late.
#[test] // spec: QA-117
fn a_short_freeze_raises_nothing() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, _bus) = diagnostics(&env, &clock);
    d.watch_every(DETECTOR_INTERVAL);
    d.watch_detectors();
    block(d.run_detectors());
    d.watch_itself();
    clock.advance(DETECTOR_INTERVAL);
    d.watch_itself();

    // Frozen for 90 s: the detectors last ran 150 s ago, but nothing is judged at this watch,
    // and they run again before the next.
    clock.advance(Duration::from_secs(90));
    d.watch_itself();
    assert!(missed(&d).is_empty());
    assert!(late(&d).is_empty());
    block(d.run_detectors());
    clock.advance(DETECTOR_INTERVAL);
    d.watch_itself();
    assert!(missed(&d).is_empty());
    assert!(late(&d).is_empty());
}
