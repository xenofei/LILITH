//! App reports (Appendix M "App reports"; QA-117, QA-118, APP-034, PDF-R15): an app's
//! `app/diagnostics.report` becomes an occurrence of its finding through the core's one
//! reporting route. Only a verified `ui:*` session that shares `diagnostics.v1` may report, only
//! the codes an app may raise, and at most one report per place per second goes on; the rest
//! are counted, and the count is recorded as `limited` once the place's second has passed even
//! when no later report comes. A heartbeat `{heartbeat}` is recorded for its caller.
//!
//! An in-process core on the fake clock, so the limit's second is the test's to move (QA-031);
//! the test app (`lil-test-app`, `ui:test`) is the verified app. Wall-clock durations are
//! failure deadlines only.

use std::sync::Arc;
use std::time::{Duration, Instant};

use lil_core::identity::TrustedDirs;
use lil_core::{CoreConfig, CoreThread, start_in_thread};
use lil_platform::Clock as _;
use lil_testkit::{
    FakeClock, RawPipe, SeqIds, TEST_APP_CAPABILITIES, TestApp, TestEnv, ensure_built,
};
use serde_json::{Value, json};

/// An in-process core on `clock` that trusts the test app (`lil-test-app.exe`, in the test
/// binaries' folder) as `ui:test`.
fn core(env: &TestEnv, clock: &Arc<FakeClock>) -> CoreThread {
    let base = CoreConfig::for_env(env.env.clone()).expect("core config");
    start_in_thread(CoreConfig {
        clock: clock.clone(),
        ids: Arc::new(SeqIds::new()),
        test_parent_pid: None,
        trusted: TrustedDirs {
            app_dirs: vec![ensure_built().dir.clone()],
            test_app: true,
            ..base.trusted.clone()
        },
        ..base
    })
}

/// The test app, sharing `diagnostics.v1` with the core.
fn app(env: &TestEnv) -> TestApp {
    let mut capabilities = TEST_APP_CAPABILITIES.to_vec();
    capabilities.push("diagnostics.v1");
    let app = TestApp::start_with_capabilities(env, None, &[], &capabilities);
    assert_eq!(app.hello()["caller_kind"], "ui:test", "{}", app.hello());
    app
}

/// A frozen interface's report at `place`, as an app sends it.
fn frozen(place: &str) -> Value {
    json!({
        "code": "ui.frozen",
        "place": place,
        "message": "The interface didn't answer for 6 s.",
        "data": {"ms": 6000},
    })
}

/// The error code of an `app/*` answer that is an error outcome.
fn refused_with(answer: &Value) -> &str {
    assert_eq!(answer["result"]["status"], "error", "{answer}");
    answer["result"]["error"]["code"]
        .as_str()
        .unwrap_or_default()
}

/// Every finding, by place.
fn findings(app: &mut TestApp) -> Vec<Value> {
    let listed = app.tool("diagnostics.findings", json!({}), None);
    assert_eq!(listed["status"], "ok", "{listed}");
    listed["structured"]["findings"]
        .as_array()
        .expect("findings")
        .clone()
}

/// The finding at `place`, with its occurrence rows.
fn finding_at(app: &mut TestApp, place: &str) -> Value {
    let id = findings(app)
        .iter()
        .find(|f| f["place"] == place)
        .map(|f| f["id"].clone())
        .unwrap_or_else(|| panic!("no finding at {place}"));
    let detail = app.tool("diagnostics.finding", json!({"id": id}), None);
    assert_eq!(detail["status"], "ok", "{detail}");
    detail["structured"].clone()
}

#[test] // spec: QA-118, APP-034
fn report_from_a_non_ui_caller_is_refused() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let _core = core(&env, &clock);

    // A caller that isn't an app (an unverified claim resolves to `cli`), even one that shares
    // `diagnostics.v1`.
    let mut cli = RawPipe::connect(&env);
    let hello = cli.hello(json!({"capabilities": lil_protocol::CAPABILITIES}));
    assert_eq!(hello["result"]["caller_kind"], "cli", "{hello}");
    let answer = cli.call("app/diagnostics.report", frozen("process:lil-image"));
    assert_eq!(refused_with(&answer), "caller.not_allowed", "{answer}");

    // An app whose hello didn't offer `diagnostics.v1`.
    let mut older = TestApp::start(&env, None, &[]);
    let answer = older.call("app/diagnostics.report", frozen("process:lil-image"));
    assert_eq!(refused_with(&answer), "caller.not_allowed", "{answer}");

    // An app that shares it, with a code an app may not raise, or a place that isn't one.
    let mut app = app(&env);
    let mut other = frozen("process:lil-image");
    other["code"] = json!("core.bug");
    let answer = app.call("app/diagnostics.report", other);
    assert_eq!(refused_with(&answer), "params.invalid", "{answer}");
    for place in ["lil-image", "window:main", "process:", "process:  "] {
        let answer = app.call("app/diagnostics.report", frozen(place));
        assert_eq!(refused_with(&answer), "params.invalid", "{place}: {answer}");
    }
    // A count of the limit's own is the core's to make.
    let mut limited = frozen("process:lil-image");
    limited["data"]["limited"] = json!(7);
    let answer = app.call("app/diagnostics.report", limited);
    assert_eq!(refused_with(&answer), "params.invalid", "{answer}");
    // An unknown field, or a heartbeat that is also a report, is a malformed request.
    let mut extra = frozen("process:lil-image");
    extra["severity"] = json!("high");
    let answer = app.call("app/diagnostics.report", extra);
    assert_eq!(answer["error"]["code"], -32602, "{answer}");
    let mut both = frozen("process:lil-image");
    both["heartbeat"] = json!("frozen_interface");
    let answer = app.call("app/diagnostics.report", both);
    assert_eq!(answer["error"]["code"], -32602, "{answer}");
    // None of them made a finding.
    assert!(findings(&mut app).is_empty(), "{:?}", findings(&mut app));

    // The app's report goes on: a finding at its place, answered `{}`.
    let answer = app.call("app/diagnostics.report", frozen("process:lil-image"));
    assert_eq!(answer["result"], json!({"status": "ok"}), "{answer}");
    let detail = finding_at(&mut app, "process:lil-image");
    assert_eq!(detail["finding"]["code"], "ui.frozen", "{detail}");
    assert_eq!(detail["finding"]["occurrences"], 1, "{detail}");
    let row = &detail["occurrences"][0];
    assert_eq!(
        row["message"], "The interface didn't answer for 6 s.",
        "{detail}"
    );
    assert_eq!(row["data"], json!({"ms": 6000}), "{detail}");
}

#[test] // spec: QA-118
fn reports_are_rate_limited_per_place() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let _core = core(&env, &clock);
    let mut app = app(&env);

    // Within one second: the first report at each place goes on, the rest are held back.
    // Another place has its own second.
    for _ in 0..5 {
        report(&mut app, "process:lil-image");
    }
    clock.advance(Duration::from_millis(999));
    report(&mut app, "process:lil-image");
    report(&mut app, "process:lil-video");
    let image = finding_at(&mut app, "process:lil-image");
    assert_eq!(image["finding"]["occurrences"], 1, "{image}");
    assert_eq!(
        image["occurrences"][0]["data"],
        json!({"ms": 6000}),
        "{image}"
    );
    let video = finding_at(&mut app, "process:lil-video");
    assert_eq!(video["finding"]["occurrences"], 1, "{video}");

    // The other place's second ends: its next report goes on, with nothing to carry.
    clock.advance(Duration::from_secs(1));
    report(&mut app, "process:lil-video");
    let video = finding_at(&mut app, "process:lil-video");
    assert_eq!(video["finding"]["occurrences"], 2, "{video}");
    assert_eq!(
        video["occurrences"][1]["data"],
        json!({"ms": 6000}),
        "{video}"
    );
}

/// The count the limit held back is recorded once the place's second has passed on the core's
/// clock, though no later report comes to carry it: as the last report held back, with
/// `limited` the whole count. The count then starts again.
#[test] // spec: QA-118
fn a_held_back_count_is_recorded_without_a_later_report() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let _core = core(&env, &clock);
    let mut app = app(&env);
    for _ in 0..4 {
        report(&mut app, "process:lil-image");
    }
    let image = finding_at(&mut app, "process:lil-image");
    assert_eq!(image["finding"]["occurrences"], 1, "{image}");

    clock.advance(Duration::from_secs(1));
    let deadline = Instant::now() + Duration::from_secs(10);
    let image = loop {
        let image = finding_at(&mut app, "process:lil-image");
        if image["finding"]["occurrences"] == 2 {
            break image;
        }
        assert!(
            Instant::now() < deadline,
            "the count wasn't recorded: {image}"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(
        image["occurrences"][1]["data"],
        json!({"ms": 6000, "limited": 3}),
        "{image}"
    );

    // Nothing is held back now: the next report goes on as it is.
    clock.advance(Duration::from_secs(1));
    report(&mut app, "process:lil-image");
    let image = finding_at(&mut app, "process:lil-image");
    assert_eq!(image["finding"]["occurrences"], 3, "{image}");
    assert_eq!(
        image["occurrences"][2]["data"],
        json!({"ms": 6000}),
        "{image}"
    );
}

/// A report that comes as the place's second passes with a count still held back races the
/// flush for it: whichever takes it, the count is recorded once, never twice and never lost
/// (the flush and the report are decided and sent under one lock, so a later report never
/// overtakes the flush and swallows it as a repeat). Run for several rounds.
#[test] // spec: QA-118
fn a_count_held_back_as_the_second_passes_is_recorded_once() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let _core = core(&env, &clock);
    let mut app = app(&env);
    for round in 0..5 {
        let place = format!("process:lil-race-{round}");
        for _ in 0..4 {
            report(&mut app, &place);
        }
        // The second passes; a report comes at once, while the flush may run.
        clock.advance(Duration::from_secs(1));
        report(&mut app, &place);
        // The flush looks at the clock at least every 250 ms: after a second more, it has.
        std::thread::sleep(Duration::from_secs(1));
        let detail = finding_at(&mut app, &place);
        let rows = detail["occurrences"].as_array().expect("rows");
        let limited: u64 = rows
            .iter()
            .map(|r| r["data"]["limited"].as_u64().unwrap_or(0))
            .sum();
        assert_eq!(limited, 3, "round {round}: {detail}");
        // Two occurrences when the report carried the count; three when the flush took it (the
        // report then falls in the flush's row as a repeat, with nothing to carry).
        let occurrences = detail["finding"]["occurrences"].as_u64().unwrap();
        assert!(
            occurrences == 2 || occurrences == 3,
            "round {round}: {detail}"
        );
    }
}

/// A detector's heartbeat (Appendix D, Appendix M "App reports"; QA-117): `{heartbeat}` with
/// no code, recorded for its caller with its interval and the core's time, for Diagnostics to
/// tell a late one; it opens no finding. A name that isn't an app's heartbeat is
/// `params.invalid`, and a caller that isn't an app is refused.
#[test] // spec: QA-117, QA-118
fn a_heartbeat_is_recorded_for_its_caller() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let core = core(&env, &clock);
    let mut app = app(&env);

    let answer = app.call(
        "app/diagnostics.report",
        json!({"heartbeat": "frozen_monster"}),
    );
    assert_eq!(refused_with(&answer), "params.invalid", "{answer}");
    let mut cli = RawPipe::connect(&env);
    cli.hello(json!({"capabilities": lil_protocol::CAPABILITIES}));
    let answer = cli.call(
        "app/diagnostics.report",
        json!({"heartbeat": "frozen_interface"}),
    );
    assert_eq!(refused_with(&answer), "caller.not_allowed", "{answer}");
    assert!(core.core().events().app_heartbeats().all().is_empty());

    clock.advance(Duration::from_secs(5));
    let answer = app.call(
        "app/diagnostics.report",
        json!({"heartbeat": "frozen_interface"}),
    );
    assert_eq!(answer["result"], json!({"status": "ok"}), "{answer}");
    let beats = core.core().events().app_heartbeats().all();
    assert_eq!(beats.len(), 1, "{beats:?}");
    assert_eq!(beats[0].caller, "ui:test");
    assert_eq!(beats[0].name, "frozen_interface");
    assert_eq!(beats[0].interval, Duration::from_secs(600));
    assert_eq!(beats[0].last_monotonic, clock.monotonic());
    assert!(findings(&mut app).is_empty(), "{:?}", findings(&mut app));
}

/// A frozen interface's report at `place`, sent; it is answered `{}`.
fn report(app: &mut TestApp, place: &str) {
    let answer = app.call("app/diagnostics.report", frozen(place));
    assert_eq!(answer["result"], json!({"status": "ok"}), "{answer}");
}
