//! Findings, their occurrences and states (QA-113, QA-114; PDF-R7; Appendix M "A finding", "An
//! occurrence", "The `diagnostics` topic", "Tools"): `Diagnostics::report` in process with a
//! fake clock, the store's rows and the topic's events it leaves, a finding loaded back from
//! the store, and the `diagnostics.findings`, `.finding`, `.seen`, `.snooze` and `.dismiss`
//! tools through a real test-channel core. Review Focus 2's burst is
//! `ten_thousand_reports_in_a_second_are_one_finding`. The core's reporting route (QA-106):
//! a module other than the server reports through the bus and opens a finding, and a report
//! with no route is logged and dropped.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lil_core::diagnostics::store::{FindingRow, Row, ms};
use lil_core::diagnostics::{
    Component, DIAGNOSTICS_TOPIC, Diagnostics, DiagnosticsSources, MAX_OPEN_ROWS,
    OCCURRENCE_WINDOW, Place, Refused, STORE_FILE, State, Store, finding_key,
};
use lil_core::events::{
    CORE_PROCESS, EventBus, EventSink, FailureLatch, Op, PlaceComponent, Reporter,
};
use lil_core::store::personal::Personal;
use lil_platform::fs::{Probe, SystemProbe};
use lil_platform::{Clock, IdSource, SystemClock};
use lil_protocol::{SpanKind, codes};
use lil_testkit::files::write_file;
use lil_testkit::{CoreFixture, FakeClock, RawPipe, SeqIds, TestEnv};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};

/// A workspace id, as a place's subject.
const WS: &str = "0123456789abcdef";

fn store_path(env: &TestEnv) -> PathBuf {
    env.env.local_dir().join(STORE_FILE)
}

/// Diagnostics over `env`'s store with `clock`, its bus's events kept in the same store.
fn diagnostics(env: &TestEnv, clock: &Arc<FakeClock>) -> Arc<Diagnostics> {
    diagnostics_on(env, clock.clone())
}

fn diagnostics_on(env: &TestEnv, clock: Arc<dyn Clock>) -> Arc<Diagnostics> {
    diagnostics_with_bus(env, clock).0
}

/// Diagnostics as [`diagnostics_on`], and its bus.
fn diagnostics_with_bus(env: &TestEnv, clock: Arc<dyn Clock>) -> (Arc<Diagnostics>, Arc<EventBus>) {
    let bus = Arc::new(EventBus::new(clock.clone()));
    let d = Diagnostics::new(
        env.env.clone(),
        clock.clone(),
        bus.clone(),
        DiagnosticsSources::default(),
        Store::open(&store_path(env), clock),
    );
    bus.set_sink(d.store().event_sink());
    (d, bus)
}

/// Waits until `done`, failing past a deadline (never a measurement, QA-031).
fn wait_for(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < deadline, "never: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn place(subject: &str) -> Place {
    Place::new(Component::Workspace, subject)
}

/// Rows of `sql`, each its columns as JSON, read from the file after `d`'s writer commits.
fn rows(d: &Diagnostics, path: &Path, sql: &str) -> Vec<Vec<Value>> {
    d.store().flush();
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let mut stmt = conn.prepare(sql).unwrap();
    let n = stmt.column_count();
    stmt.query_map([], |r| {
        (0..n)
            .map(|i| {
                Ok(match r.get_ref(i)? {
                    rusqlite::types::ValueRef::Null => Value::Null,
                    rusqlite::types::ValueRef::Integer(v) => json!(v),
                    rusqlite::types::ValueRef::Text(t) => json!(String::from_utf8_lossy(t)),
                    other => panic!("{other:?}"),
                })
            })
            .collect()
    })
    .unwrap()
    .collect::<rusqlite::Result<_>>()
    .unwrap()
}

/// The `diagnostics` events of `kind` the store kept, their data, oldest first.
fn events(d: &Diagnostics, path: &Path, kind: &str) -> Vec<Value> {
    rows(
        d,
        path,
        &format!(
            "SELECT data FROM events WHERE topic = '{DIAGNOSTICS_TOPIC}' AND kind = '{kind}' \
             ORDER BY seq"
        ),
    )
    .into_iter()
    .map(|r| {
        // The column holds the event's `lil/event` line.
        let line: Value = serde_json::from_str(r[0].as_str().unwrap()).unwrap();
        line["params"]["data"].clone()
    })
    .collect()
}

/// `(state, was)` of each `finding_changed`, oldest first.
fn changes(d: &Diagnostics, path: &Path) -> Vec<(String, Value)> {
    events(d, path, "finding_changed")
        .into_iter()
        .map(|e| (e["state"].as_str().unwrap().to_string(), e["was"].clone()))
        .collect()
}

#[test] // spec: QA-113
fn a_repeat_is_an_occurrence_not_a_finding() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    d.report(&codes::STORE_IO, place(WS), "the first", json!({"n": 1}));
    clock.advance(Duration::from_secs(1));
    d.report(&codes::STORE_IO, place(WS), "the second", Value::Null);

    let listed = d.findings(None, None);
    assert_eq!(listed.findings.len(), 1, "{listed:?}");
    let f = &listed.findings[0];
    assert_eq!(
        (f.code.as_str(), f.place.as_str(), f.occurrences),
        ("store.io", "workspace:0123456789abcdef", 2)
    );
    assert_eq!(
        f.id,
        format!("F-{}", &finding_key("store.io", &place(WS))[..6])
    );
    assert_eq!(f.first_at, "2027-01-15T08:00:00.000Z");
    assert_eq!(f.last_at, "2027-01-15T08:00:01.000Z");
    assert_eq!(f.explanation, "store.io");
    assert!(f.causes.is_empty());

    // Two occurrence rows, a second apart, each one occurrence, with its message and data.
    let detail = d.finding(&f.id).unwrap();
    let shown: Vec<(&str, u64, u64, Option<&Value>)> = detail
        .occurrences
        .iter()
        .map(|o| (o.message.as_str(), o.seq, o.repeats, o.data.as_ref()))
        .collect();
    assert_eq!(
        shown,
        [
            ("the first", 1, 1, Some(&json!({"n": 1}))),
            ("the second", 2, 1, None)
        ]
    );
    assert_eq!(detail.left_out, 0);
    // One `failure` per occurrence row.
    let failures = events(&d, &store_path(&env), "failure");
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert_eq!(
        failures[0],
        json!({"kind": "failure", "code": "store.io", "place": "workspace:0123456789abcdef",
               "finding": f.id, "message": "the first"})
    );

    // The same code at another place is another finding.
    d.report(
        &codes::STORE_IO,
        place("fedcba9876543210"),
        "elsewhere",
        Value::Null,
    );
    assert_eq!(d.findings(None, None).findings.len(), 2);
}

#[test] // spec: QA-113
fn new_until_seen_then_ongoing() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    d.report(&codes::STORE_IO, place(WS), "m", Value::Null);
    let id = d.findings(None, None).findings[0].id.clone();
    assert_eq!(d.findings(None, None).findings[0].state, State::New);
    // Occurring again leaves it new.
    clock.advance(Duration::from_secs(1));
    d.report(&codes::STORE_IO, place(WS), "m", Value::Null);
    assert_eq!(d.findings(None, None).findings[0].state, State::New);

    let seen = d.seen(std::slice::from_ref(&id)).unwrap();
    assert_eq!(seen[0].state, State::Ongoing);
    // Seen again, and occurring again, it stays ongoing.
    d.seen(std::slice::from_ref(&id)).unwrap();
    d.report(&codes::STORE_IO, place(WS), "m", Value::Null);
    assert_eq!(d.findings(None, None).findings[0].state, State::Ongoing);
    assert_eq!(
        changes(&d, &store_path(&env)),
        [
            ("new".to_string(), Value::Null),
            ("ongoing".to_string(), json!("new"))
        ]
    );
    // An id no finding has changes nothing.
    assert_eq!(
        d.seen(&[id.clone(), "F-000000".to_string()]),
        Err(Refused::Unknown("F-000000".to_string()))
    );
    // The store holds the state.
    let state = rows(&d, &store_path(&env), "SELECT state FROM findings");
    assert_eq!(state, [[json!("ongoing")]]);
}

#[test] // spec: QA-113, QA-114
fn occurring_after_close_is_came_back() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    d.report(&codes::STORE_IO, place(WS), "m", Value::Null);
    let id = d.findings(None, None).findings[0].id.clone();
    assert_eq!(d.dismiss(&id).unwrap()[0].state, State::Dismissed);
    clock.advance(Duration::from_secs(1));
    d.report(&codes::STORE_IO, place(WS), "m", Value::Null);
    let f = d.findings(None, None).findings[0].clone();
    assert_eq!((f.state, f.occurrences), (State::CameBack, 2));
    assert_eq!(f.came_back_after, None, "no fix was claimed");
    assert_eq!(
        changes(&d, &store_path(&env)),
        [
            ("new".to_string(), Value::Null),
            ("dismissed".to_string(), json!("new")),
            ("came_back".to_string(), json!("dismissed")),
        ]
    );
    drop(d);

    // A finding verified fixed after a build's claim, loaded from the store at the next
    // start, comes back after that build.
    let env = TestEnv::new();
    let d = came_back_after_a_build(&env, &FakeClock::new());
    let f = d.findings(None, None).findings[0].clone();
    assert_eq!((f.state, f.occurrences), (State::CameBack, 4));
    assert_eq!(f.came_back_after, Some(json!({"build": "abc1234"})));
    assert_eq!(f.claim, None);
    let pinned = rows(
        &d,
        &store_path(&env),
        "SELECT state, verified_fixed_at, came_back_after FROM findings",
    );
    assert_eq!(
        pinned,
        [[
            json!("came_back"),
            Value::Null,
            json!(r#"{"build":"abc1234"}"#)
        ]]
    );
}

/// Diagnostics over a store holding a finding verified fixed after build `abc1234`'s claim,
/// loaded at start, which then occurs again.
fn came_back_after_a_build(env: &TestEnv, clock: &Arc<FakeClock>) -> Arc<Diagnostics> {
    let d = claimed(env, clock, State::VerifiedFixed);
    d.report(&codes::STORE_IO, place(CLAIMED), "again", Value::Null);
    d
}

/// The workspace of [`claimed`]'s finding.
const CLAIMED: &str = "fedcba9876543210";

/// Diagnostics over a store holding a `store.io` finding in `state` (`verifying` or
/// `verified_fixed`) that carries build `abc1234`'s claim of a fix, loaded at start. The claim
/// is set as the fix lifecycle (plan DF Task 23) will keep it: in the store's row.
fn claimed(env: &TestEnv, clock: &Arc<FakeClock>, state: State) -> Arc<Diagnostics> {
    let other = place(CLAIMED);
    let key = finding_key("store.io", &other);
    let start_ms = ms(clock.utc_now());
    {
        let store = Store::open(&store_path(env), clock.clone());
        store.write(vec![Row::Finding(FindingRow {
            id: format!("F-{}", &key[..6]),
            key: key.clone(),
            code: "store.io".into(),
            place: other.to_string(),
            state: state.as_str().into(),
            first_at_ms: start_ms - 60_000,
            last_at_ms: start_ms - 60_000,
            occurrences: 3,
            verified_fixed_at_ms: (state == State::VerifiedFixed).then_some(start_ms - 1000),
            snoozed_until_ms: None,
            claim: Some(r#"{"by":"build","build":"abc1234","at":"2027-01-15T07:00:00Z"}"#.into()),
            came_back_after: None,
            ops: None,
            dismissed_at_ms: None,
            notified: true,
        })]);
    }
    let d = diagnostics(env, clock);
    let before = d.findings(None, None).findings[0].clone();
    assert_eq!((before.state, before.occurrences), (state, 3));
    d
}

/// A snooze keeps a claim: it ends as `verifying`, and when the finding occurs again it comes
/// back after that claim's build (QA-114).
#[test] // spec: QA-113, QA-114
fn a_claim_outlasts_a_snooze() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = claimed(&env, &clock, State::Verifying);
    let id = d.findings(None, None).findings[0].id.clone();
    let snoozed = d.snooze(&id, ms(clock.utc_now()) + 60_000).unwrap();
    assert!(snoozed[0].claim.is_some());
    clock.advance(Duration::from_secs(60));
    d.clock_moved();
    wait_for("the snooze ends", || {
        d.findings(None, None).findings[0].state != State::Snoozed
    });
    // It ends where the claim left it: verifying, the claim kept.
    let f = d.findings(None, None).findings[0].clone();
    assert_eq!((f.state, f.snoozed_until), (State::Verifying, None));
    assert!(f.claim.is_some());
    d.report(&codes::STORE_IO, place(CLAIMED), "again", Value::Null);
    let f = d.findings(None, None).findings[0].clone();
    assert_eq!((f.state, f.occurrences), (State::CameBack, 4));
    assert_eq!(f.came_back_after, Some(json!({"build": "abc1234"})));
    assert_eq!(f.claim, None);
}

/// A finding that came back asks for you as a new one does; seen, it is ongoing, and still
/// says what it came back after.
#[test] // spec: QA-113, QA-114
fn a_came_back_finding_seen_is_ongoing() {
    let env = TestEnv::new();
    let d = came_back_after_a_build(&env, &FakeClock::new());
    let id = d.findings(None, None).findings[0].id.clone();
    let seen = d.seen(std::slice::from_ref(&id)).unwrap();
    assert_eq!(seen[0].state, State::Ongoing);
    assert_eq!(seen[0].came_back_after, Some(json!({"build": "abc1234"})));
    assert_eq!(
        changes(&d, &store_path(&env)),
        [
            ("came_back".to_string(), json!("verified_fixed")),
            ("ongoing".to_string(), json!("came_back"))
        ]
    );
}

#[test] // spec: QA-113
fn snoozed_until_the_time_picked() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    d.report(&codes::STORE_IO, place(WS), "m", Value::Null);
    let id = d.findings(None, None).findings[0].id.clone();
    let until = ms(clock.utc_now()) + 3_600_000;
    let snoozed = d.snooze(&id, until).unwrap();
    assert_eq!(snoozed[0].state, State::Snoozed);
    assert_eq!(
        snoozed[0].snoozed_until.as_deref(),
        Some("2027-01-15T09:00:00.000Z")
    );
    // It is counted while snoozed, and stays snoozed until the time picked.
    clock.advance(Duration::from_secs(3599));
    d.report(&codes::STORE_IO, place(WS), "m", Value::Null);
    let f = d.findings(None, None).findings[0].clone();
    assert_eq!((f.state, f.occurrences), (State::Snoozed, 2));
    // At the time picked the snooze timer ends it, with nothing read: the fake clock moved
    // without time passing, so it is told so.
    clock.advance(Duration::from_secs(1));
    d.clock_moved();
    wait_for("the snooze ends", || {
        changes(&d, &store_path(&env)).len() == 3
    });
    let f = d.findings(None, None).findings[0].clone();
    assert_eq!((f.state, f.snoozed_until), (State::Ongoing, None));
    assert_eq!(
        changes(&d, &store_path(&env)),
        [
            ("new".to_string(), Value::Null),
            ("snoozed".to_string(), json!("new")),
            ("ongoing".to_string(), json!("snoozed")),
        ]
    );
    // Nor can a snooze end now or before.
    assert_eq!(
        d.snooze(&id, ms(clock.utc_now())),
        Err(Refused::NotFuture(ms(clock.utc_now())))
    );
    // A closed finding can't be snoozed.
    d.dismiss(&id).unwrap();
    assert_eq!(
        d.snooze(&id, ms(clock.utc_now()) + 1000),
        Err(Refused::Closed(id.clone()))
    );
}

/// On the real clock the snooze timer ends a snooze at its time by itself: nothing reads the
/// findings, reports or moves the clock.
#[test] // spec: QA-113
fn a_snooze_ends_at_its_time_with_nothing_read() {
    let env = TestEnv::new();
    let clock: Arc<dyn Clock> = Arc::new(SystemClock::new());
    let d = diagnostics_on(&env, clock.clone());
    d.report(&codes::STORE_IO, place(WS), "m", Value::Null);
    let id = d.findings(None, None).findings[0].id.clone();
    d.snooze(&id, ms(clock.utc_now()) + 300).unwrap();
    wait_for("the snooze ends", || {
        changes(&d, &store_path(&env)).last() == Some(&("ongoing".to_string(), json!("snoozed")))
    });
}

/// A report made in a span (a tool call's, a job's) is an occurrence row of that span, and its
/// `failure` event carries it.
#[test] // spec: QA-107, QA-113
fn a_report_in_a_span_keeps_the_span() {
    struct Keep(Arc<Mutex<Vec<Value>>>);
    impl EventSink for Keep {
        fn published(
            &self,
            _topic: &Arc<str>,
            _seq: u64,
            _kind: Option<&str>,
            _left_out: bool,
            line: &Arc<str>,
        ) -> bool {
            self.0
                .lock()
                .unwrap()
                .push(serde_json::from_str(line).unwrap());
            true
        }
    }
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let bus = Arc::new(EventBus::new(clock.clone()));
    let d = Diagnostics::new(
        env.env.clone(),
        clock.clone(),
        bus.clone(),
        DiagnosticsSources::default(),
        Store::open(&store_path(&env), clock.clone()),
    );
    let lines = Arc::new(Mutex::new(Vec::new()));
    bus.set_sink(Arc::new(Keep(lines.clone())));
    let span = bus.open_span(SpanKind::Server, Vec::new());
    span.enter(|| d.report(&codes::STORE_IO, place(WS), "m", Value::Null));
    bus.end_span(&span);
    let failure = lines
        .lock()
        .unwrap()
        .iter()
        .find(|l| l["params"]["data"]["kind"] == "failure")
        .cloned()
        .expect("a failure event");
    assert_eq!(failure["params"]["span"]["id"], span.id(), "{failure}");
    let id = d.findings(None, None).findings[0].id.clone();
    let detail = d.finding(&id).unwrap();
    assert_eq!(detail.occurrences[0].span.as_deref(), Some(span.id()));
}

#[test] // spec: QA-113
fn needs_you_first_in_the_list() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    // `store.io` doesn't need you; `store.disk_full` does.
    d.report(
        &codes::STORE_IO,
        place("aaaaaaaaaaaaaaa1"),
        "m",
        Value::Null,
    );
    d.report(
        &codes::STORE_IO,
        place("aaaaaaaaaaaaaaa0"),
        "m",
        Value::Null,
    );
    d.report(&codes::STORE_DISK_FULL, place(WS), "m", Value::Null);
    let listed = |state, needs_you| -> Vec<(String, String, bool)> {
        d.findings(state, needs_you)
            .findings
            .into_iter()
            .map(|f| (f.code, f.place, f.needs_you))
            .collect()
    };
    let row = |code: &str, subject: &str, needs_you| {
        (code.to_string(), format!("workspace:{subject}"), needs_you)
    };
    assert_eq!(
        listed(None, None),
        [
            row("store.disk_full", WS, true),
            row("store.io", "aaaaaaaaaaaaaaa0", false),
            row("store.io", "aaaaaaaaaaaaaaa1", false),
        ]
    );
    assert_eq!(listed(None, Some(true)), [row("store.disk_full", WS, true)]);
    assert_eq!(listed(Some(State::New), Some(false)).len(), 2);
    assert_eq!(listed(Some(State::Ongoing), None), []);
    assert_eq!(d.findings(None, None).left_out, 0);
}

/// Review Focus 2: a fault that repeats 10,000 times in a second is one finding counting
/// 10,000, stored as at most one occurrence row per 100 ms, each row counting the repeats it
/// stands for, with one `failure` event per row.
#[test] // spec: QA-113, QA-105
fn ten_thousand_reports_in_a_second_are_one_finding() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    for i in 0..10_000 {
        d.report(
            &codes::STORE_IO,
            Place::new(Component::Process, &format!("worker-j_{i:016x}")),
            &format!("attempt {i} failed"),
            Value::Null,
        );
        clock.advance(Duration::from_micros(100));
    }
    let listed = d.findings(None, None);
    assert_eq!(listed.findings.len(), 1, "{listed:?}");
    let f = &listed.findings[0];
    assert_eq!(
        (f.place.as_str(), f.occurrences),
        ("process:worker-j", 10_000)
    );

    let path = store_path(&env);
    let stored = rows(
        &d,
        &path,
        "SELECT at, repeats FROM occurrences ORDER BY at, seq",
    );
    let window = i64::try_from(OCCURRENCE_WINDOW.as_millis()).unwrap();
    assert!(stored.len() <= 10, "{} rows", stored.len());
    let ats: Vec<i64> = stored.iter().map(|r| r[0].as_i64().unwrap()).collect();
    assert!(
        ats.windows(2).all(|w| w[1] - w[0] >= window),
        "rows closer than {window} ms: {ats:?}"
    );
    let repeats: i64 = stored.iter().map(|r| r[1].as_i64().unwrap()).sum();
    assert_eq!(repeats, 10_000);
    assert_eq!(
        rows(&d, &path, "SELECT occurrences FROM findings"),
        [[json!(10_000)]]
    );
    // The tool shows the same rows; one `failure` each.
    let detail = d.finding(&f.id).unwrap();
    assert_eq!(detail.occurrences.len(), stored.len());
    assert_eq!(
        detail.occurrences.iter().map(|o| o.repeats).sum::<u64>(),
        10_000
    );
    assert_eq!(events(&d, &path, "failure").len(), stored.len());
}

/// Repeats that name another project or asset aren't folded into a row that names the first:
/// each named one has its row, even when they alternate, and a storm of them still makes one
/// row for each in 100 ms.
#[test] // spec: QA-113, QA-105
fn repeats_about_another_project_have_a_row_of_their_own() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    let at = Place::new(Component::File, "project.yaml");
    let about = [
        json!({"project": "first"}),
        json!({"project": "second"}),
        json!({"project": "second", "asset_id": "kite"}),
    ];
    let report = |data: &Value| {
        d.report(
            &codes::STORE_FILE_UNUSABLE,
            at.clone(),
            "It can't be read.",
            data.clone(),
        );
        clock.advance(Duration::from_micros(100));
    };
    // 99.9 ms of them, in turn; one that names nothing counts in a row that is open.
    for data in about.iter().cycle().take(998) {
        report(data);
    }
    report(&Value::Null);

    let detail = d.finding(&d.findings(None, None).findings[0].id).unwrap();
    let mut rows: Vec<(Value, u64)> = detail
        .occurrences
        .iter()
        .map(|o| (o.data.clone().unwrap_or_default(), o.repeats))
        .collect();
    rows.sort_by_key(|(data, _)| data.to_string());
    assert_eq!(rows.iter().map(|(_, n)| n).sum::<u64>(), 999, "{rows:?}");
    let named: Vec<Value> = rows.into_iter().map(|(data, _)| data).collect();
    let mut wanted = about.to_vec();
    wanted.sort_by_key(Value::to_string);
    assert_eq!(named, wanted);
}

/// A fault at one place that names 1,000 assets at once opens 16 rows, and none of its reports
/// is lost from the finding's count or from the rows'.
#[test] // spec: QA-113, QA-105
fn a_storm_of_many_names_opens_a_bounded_number_of_rows() {
    let env = TestEnv::new();
    let d = diagnostics(&env, &FakeClock::new());
    for i in 0..1_000 {
        d.report(
            &codes::CORE_UPKEEP_FAILED,
            Place::new(Component::File, "candidates"),
            "It can't be listed.",
            json!({"project": "sample", "asset_id": format!("asset_{i}")}),
        );
    }
    let listed = d.findings(None, None).findings;
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].occurrences, 1_000);
    let rows = d.finding(&listed[0].id).unwrap().occurrences;
    assert_eq!(rows.len(), MAX_OPEN_ROWS);
    assert_eq!(rows.iter().map(|o| o.repeats).sum::<u64>(), 1_000);
}

/// Appendix M "An occurrence", "App reports": a repeat's `data.limited` (an app report's
/// held-back count) adds to its row's, a missing one counting 0, so a count that falls in a
/// row as a repeat isn't lost; the row's other data stays its first report's.
#[test] // spec: QA-113, QA-118
fn a_repeat_adds_its_limited_count_to_its_row() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    let at = Place::new(Component::Process, "lil-image");
    d.report(
        &codes::UI_FROZEN,
        at.clone(),
        "first",
        json!({"ms": 6000, "limited": 2}),
    );
    clock.advance(Duration::from_millis(40));
    d.report(
        &codes::UI_FROZEN,
        at.clone(),
        "second",
        json!({"ms": 7000, "limited": 3}),
    );
    clock.advance(Duration::from_millis(40));
    d.report(&codes::UI_FROZEN, at.clone(), "third", json!({"ms": 8000}));

    let path = store_path(&env);
    let stored = rows(&d, &path, "SELECT message, data, repeats FROM occurrences");
    let data: Value = serde_json::from_str(stored[0][1].as_str().unwrap()).unwrap();
    assert_eq!(
        (stored.len(), &stored[0][0], data, &stored[0][2]),
        (
            1,
            &json!("first"),
            json!({"ms": 6000, "limited": 5}),
            &json!(3)
        )
    );
    // A row whose first report had no data takes a repeat's count as its `limited`.
    let other = Place::new(Component::Process, "lil-video");
    d.report(&codes::UI_FROZEN, other.clone(), "first", Value::Null);
    d.report(
        &codes::UI_FROZEN,
        other.clone(),
        "second",
        json!({"limited": 4}),
    );
    let listed = d.findings(None, None);
    let f = listed
        .findings
        .iter()
        .find(|f| f.place == "process:lil-video")
        .unwrap();
    let detail = d.finding(&f.id).unwrap();
    let shown: Vec<(u64, Option<&Value>)> = detail
        .occurrences
        .iter()
        .map(|o| (o.repeats, o.data.as_ref()))
        .collect();
    assert_eq!(shown, [(2, Some(&json!({"limited": 4})))]);
}

// ---------------------------------------------------------------------------------------------
// The tools, through a core.
// ---------------------------------------------------------------------------------------------

/// A test's own fixture file, made read-only or writable again.
#[allow(clippy::disallowed_methods)]
fn set_readonly(path: &Path, readonly: bool) {
    let mut perms = std::fs::metadata(path).unwrap().permissions();
    perms.set_readonly(readonly);
    std::fs::set_permissions(path, perms).unwrap();
}

/// A `cli` session of `env`'s core, with no workspace.
fn session(env: &TestEnv) -> RawPipe {
    let mut pipe = RawPipe::connect(env);
    let hello = pipe.hello(json!({ "workspace": "none" }));
    assert_eq!(hello["result"]["status"], "ok", "hello: {hello}");
    pipe
}

/// The tools over a core whose store can't be written, the one way a finding opens in a core
/// before plan DF Task 10 codes the background failures: `diagnostics.store_unavailable`.
#[test] // spec: QA-113, QA-105
fn the_findings_tools_read_and_change_a_finding() {
    let env = TestEnv::new();
    let path = store_path(&env);
    write_file(&path, b"");
    set_readonly(&path, true);
    {
        let _core = CoreFixture::start(&env);
        let mut pipe = session(&env);
        let listed = pipe.tool_ok("diagnostics.findings", json!({}), None);
        let f = &listed["findings"][0];
        assert_eq!(listed["findings"].as_array().unwrap().len(), 1, "{listed}");
        assert_eq!(f["code"], "diagnostics.store_unavailable", "{listed}");
        assert_eq!(
            (f["state"].as_str(), f["needs_you"].as_bool()),
            (Some("new"), Some(true))
        );
        let id = f["id"].as_str().unwrap().to_string();

        let detail = pipe.tool_ok("diagnostics.finding", json!({"id": id}), None);
        assert_eq!(detail["finding"]["id"], id.as_str());
        let occurrence = &detail["occurrences"][0];
        assert_eq!(occurrence["repeats"], 1, "{detail}");
        assert!(
            occurrence["message"]
                .as_str()
                .unwrap()
                .contains("read-only"),
            "{detail}"
        );

        let seen = pipe.tool_ok("diagnostics.seen", json!({"ids": [id]}), Some("k-seen"));
        assert_eq!(seen["findings"][0]["state"], "ongoing", "{seen}");

        for until in ["tomorrow", "2000-01-01T00:00:00Z"] {
            let refused = pipe.tool(
                "diagnostics.snooze",
                json!({"id": id, "until": until}),
                Some(&format!("k-snooze-{until}")),
            );
            assert_eq!(refused["error"]["code"], "params.invalid", "{refused}");
        }
        let snoozed = pipe.tool_ok(
            "diagnostics.snooze",
            json!({"id": id, "until": "2999-01-01T00:00:00Z"}),
            Some("k-snooze"),
        );
        assert_eq!(snoozed["findings"][0]["state"], "snoozed", "{snoozed}");
        assert_eq!(
            snoozed["findings"][0]["snoozed_until"],
            "2999-01-01T00:00:00.000Z"
        );
        let state = |pipe: &mut RawPipe, s: &str| {
            pipe.tool_ok("diagnostics.findings", json!({"state": s}), None)["findings"]
                .as_array()
                .unwrap()
                .len()
        };
        assert_eq!(state(&mut pipe, "snoozed"), 1);
        assert_eq!(state(&mut pipe, "new"), 0);

        let dismissed = pipe.tool_ok("diagnostics.dismiss", json!({"id": id}), Some("k-dismiss"));
        assert_eq!(
            dismissed["findings"][0]["state"], "dismissed",
            "{dismissed}"
        );

        // An id Diagnostics doesn't hold, read or changed; a state that isn't one.
        let unknown = pipe.tool("diagnostics.finding", json!({"id": "F-000000"}), None);
        assert_eq!(
            unknown["error"]["code"], "diagnostics.finding_unknown",
            "{unknown}"
        );
        let unknown = pipe.tool(
            "diagnostics.dismiss",
            json!({"id": "F-000000"}),
            Some("k-unknown"),
        );
        assert_eq!(
            unknown["error"]["code"], "diagnostics.finding_unknown",
            "{unknown}"
        );
        let bad = pipe.tool("diagnostics.findings", json!({"state": "open"}), None);
        assert_eq!(bad["error"]["code"], "params.invalid", "{bad}");
    }
    set_readonly(&path, false);
}

/// A finding's id is a detail (Appendix M "The panel"): a call refused over a finding, one no
/// longer held or one that is there, never puts the id in its message, which "Recent errors"
/// shows.
#[test] // spec: QA-113
fn a_refusal_over_a_finding_never_names_its_id() {
    let env = TestEnv::new();
    let path = store_path(&env);
    write_file(&path, b"");
    set_readonly(&path, true);
    {
        let _core = CoreFixture::start(&env);
        let mut pipe = session(&env);
        let listed = pipe.tool_ok("diagnostics.findings", json!({}), None);
        let id = listed["findings"][0]["id"].as_str().unwrap().to_string();
        let gone = "F-000000";
        let read = pipe.tool("diagnostics.finding", json!({"id": gone}), None);
        assert_eq!(
            read["error"]["code"], "diagnostics.finding_unknown",
            "{read}"
        );
        let recent = pipe.tool_ok("diagnostics.recent", json!({}), None);
        let shown = recent["errors"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["code"] == "diagnostics.finding_unknown")
            .unwrap_or_else(|| panic!("{recent}"));
        assert_eq!(
            shown["last_message"], "Diagnostics holds no finding with that id",
            "{recent}"
        );

        pipe.tool_ok("diagnostics.dismiss", json!({"id": id}), Some("k-dismiss"));
        let later = "2999-01-01T00:00:00Z";
        let calls = [
            ("diagnostics.dismiss", json!({"id": gone})),
            ("diagnostics.bundle", json!({"finding": gone})),
            (
                "diagnostics.fix",
                json!({"finding": gone, "fix": "show_job"}),
            ),
            ("diagnostics.snooze", json!({"id": id, "until": later})),
            ("diagnostics.fix", json!({"finding": id, "fix": "show_job"})),
            (
                "diagnostics.fix",
                json!({"finding": id, "fix": "restart_core"}),
            ),
        ];
        for (n, (tool, args)) in calls.into_iter().enumerate() {
            let refused = pipe.tool(tool, args.clone(), Some(&format!("k-{n}")));
            let message = refused["error"]["message"]
                .as_str()
                .unwrap_or_else(|| panic!("{tool} {args}: {refused}"));
            assert!(!message.contains("F-"), "{tool} {args}: {message}");
        }
    }
    set_readonly(&path, false);
}

/// The personal folder at `env`'s data dir, reporting through `bus`'s route at the core's
/// place, with one trash entry whose `restore.json` doesn't parse.
fn personal_with_a_broken_trash_entry(env: &TestEnv, bus: &EventBus) -> Personal {
    let root = env.env.data_dir().join("resources");
    write_file(
        &root
            .join(".trash")
            .join("2027-01-15")
            .join("entry")
            .join("restore.json"),
        b"not json",
    );
    let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new());
    let probe: Arc<dyn Probe> = Arc::new(SystemProbe);
    Personal::new(root, Arc::new(SystemClock::new()), ids, probe).with_diagnostics(
        bus.diagnostics_sink()
            .at(PlaceComponent::Process, CORE_PROCESS),
    )
}

#[tokio::test] // spec: QA-106, QA-113
async fn a_store_report_through_the_route_opens_a_finding() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_with_bus(&env, clock.clone());
    bus.set_reporter(&(d.clone() as Arc<dyn Reporter>));
    let personal = personal_with_a_broken_trash_entry(&env, &bus);

    assert!(personal.trash_list().await.unwrap().is_empty());

    let listed = d.findings(None, None);
    assert_eq!(listed.findings.len(), 1, "{listed:?}");
    let f = &listed.findings[0];
    assert_eq!(
        (f.code.as_str(), f.place.as_str(), f.occurrences),
        ("store.file_unusable", "file:restore.json", 1)
    );
    let detail = d.finding(&f.id).unwrap();
    assert_eq!(
        detail.occurrences[0].data.as_ref(),
        Some(&json!({"entry": "entry"}))
    );
}

#[tokio::test] // spec: QA-106
async fn a_report_before_the_route_is_logged_then_handed_over() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_with_bus(&env, clock.clone());
    let personal = personal_with_a_broken_trash_entry(&env, &bus);

    // No route yet: the call goes on (the entry is left out) and the report is only logged
    // and held; nothing reaches Diagnostics and nothing panics.
    assert!(personal.trash_list().await.unwrap().is_empty());
    assert!(d.findings(None, None).findings.is_empty());

    // Once the server installs the route, the held report is a finding.
    bus.set_reporter(&(d.clone() as Arc<dyn Reporter>));
    let listed = d.findings(None, None);
    assert_eq!(listed.findings.len(), 1, "{listed:?}");
    assert_eq!(listed.findings[0].code, "store.file_unusable");
}

/// A loop that fails on each of its 1 s passes reports through a [`FailureLatch`]: ten
/// failing passes are one finding with one occurrence.
#[test] // spec: QA-106, QA-113
fn a_loop_failing_every_second_is_one_occurrence() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_with_bus(&env, clock.clone());
    bus.set_reporter(&(d.clone() as Arc<dyn Reporter>));
    let diagnostics = bus.diagnostics_sink().at(PlaceComponent::Workspace, WS);
    let latch = FailureLatch::default();
    for _ in 0..10 {
        clock.advance(Duration::from_secs(1));
        if latch.failed() {
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED,
                Op::of("test.op"),
                "the pass failed",
                Value::Null,
            );
        }
    }
    let listed = d.findings(None, None);
    assert_eq!(listed.findings.len(), 1, "{listed:?}");
    assert_eq!(listed.findings[0].occurrences, 1, "{listed:?}");
}
