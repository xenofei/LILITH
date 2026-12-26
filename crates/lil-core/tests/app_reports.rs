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

/// A finished session of the app that began at `began_ms`, as an app of this build sends it at
/// its next start: `qml:Main.qml` was loaded and the core answered; `with` adds to it.
fn session(app: &mut TestApp, began_ms: i64, with: Value) {
    let mut run = json!({
        "build": lil_protocol::BUILD_ID,
        "began_ms": began_ms,
        "core_answered": true,
        "files": ["Main.qml"],
    });
    for (key, value) in with.as_object().expect("an object") {
        run[key] = value.clone();
    }
    let answer = app.call("app/diagnostics.report", json!({"session": run}));
    assert_eq!(answer["result"], json!({"status": "ok"}), "{answer}");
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
    let answer = cli.call("app/diagnostics.report", frozen("process:lil-test"));
    assert_eq!(refused_with(&answer), "caller.not_allowed", "{answer}");

    // An app whose hello didn't offer `diagnostics.v1`.
    let mut older = TestApp::start(&env, None, &[]);
    let answer = older.call("app/diagnostics.report", frozen("process:lil-test"));
    assert_eq!(refused_with(&answer), "caller.not_allowed", "{answer}");

    // An app that shares it, with a code an app may not raise, or a place that isn't one.
    let mut app = app(&env);
    let mut other = frozen("process:lil-test");
    other["code"] = json!("core.bug");
    let answer = app.call("app/diagnostics.report", other);
    assert_eq!(refused_with(&answer), "params.invalid", "{answer}");
    for place in ["lil-test", "window:main", "process:", "process:  "] {
        let answer = app.call("app/diagnostics.report", frozen(place));
        assert_eq!(refused_with(&answer), "params.invalid", "{place}: {answer}");
    }
    // A count of the limit's own is the core's to make.
    let mut limited = frozen("process:lil-test");
    limited["data"]["limited"] = json!(7);
    let answer = app.call("app/diagnostics.report", limited);
    assert_eq!(refused_with(&answer), "params.invalid", "{answer}");
    // An unknown field, or a heartbeat that is also a report, is a malformed request.
    let mut extra = frozen("process:lil-test");
    extra["severity"] = json!("high");
    let answer = app.call("app/diagnostics.report", extra);
    assert_eq!(answer["error"]["code"], -32602, "{answer}");
    let mut both = frozen("process:lil-test");
    both["heartbeat"] = json!("frozen_interface");
    let answer = app.call("app/diagnostics.report", both);
    assert_eq!(answer["error"]["code"], -32602, "{answer}");
    // None of them made a finding.
    assert!(findings(&mut app).is_empty(), "{:?}", findings(&mut app));

    // The app's report goes on: a finding at its place, answered `{}`.
    let answer = app.call("app/diagnostics.report", frozen("process:lil-test"));
    assert_eq!(answer["result"], json!({"status": "ok"}), "{answer}");
    let detail = finding_at(&mut app, "process:lil-test");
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
        report(&mut app, "process:lil-test");
    }
    clock.advance(Duration::from_millis(999));
    report(&mut app, "process:lil-test");
    report(&mut app, "qml:Main.qml");
    let own = finding_at(&mut app, "process:lil-test");
    assert_eq!(own["finding"]["occurrences"], 1, "{own}");
    assert_eq!(own["occurrences"][0]["data"], json!({"ms": 6000}), "{own}");
    let qml = finding_at(&mut app, "qml:Main.qml");
    assert_eq!(qml["finding"]["occurrences"], 1, "{qml}");

    // The other place's second ends: its next report goes on, with nothing to carry.
    clock.advance(Duration::from_secs(1));
    report(&mut app, "qml:Main.qml");
    let qml = finding_at(&mut app, "qml:Main.qml");
    assert_eq!(qml["finding"]["occurrences"], 2, "{qml}");
    assert_eq!(qml["occurrences"][1]["data"], json!({"ms": 6000}), "{qml}");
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
        report(&mut app, "process:lil-test");
    }
    let own = finding_at(&mut app, "process:lil-test");
    assert_eq!(own["finding"]["occurrences"], 1, "{own}");

    clock.advance(Duration::from_secs(1));
    let deadline = Instant::now() + Duration::from_secs(10);
    let own = loop {
        let own = finding_at(&mut app, "process:lil-test");
        if own["finding"]["occurrences"] == 2 {
            break own;
        }
        assert!(
            Instant::now() < deadline,
            "the count wasn't recorded: {own}"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(
        own["occurrences"][1]["data"],
        json!({"ms": 6000, "limited": 3}),
        "{own}"
    );

    // Nothing is held back now: the next report goes on as it is.
    clock.advance(Duration::from_secs(1));
    report(&mut app, "process:lil-test");
    let own = finding_at(&mut app, "process:lil-test");
    assert_eq!(own["finding"]["occurrences"], 3, "{own}");
    assert_eq!(own["occurrences"][2]["data"], json!({"ms": 6000}), "{own}");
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
    let limited = |detail: &Value| -> u64 {
        let rows = detail["occurrences"].as_array().expect("rows");
        rows.iter()
            .map(|r| r["data"]["limited"].as_u64().unwrap_or(0))
            .sum()
    };
    // Waits until a count held back at `place` is recorded, by a report or by the flush.
    let recorded = |app: &mut TestApp, place: &str| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let detail = finding_at(app, place);
            if limited(&detail) > 0 {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "the count wasn't recorded: {detail}"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let places: Vec<String> = ('A'..='E').map(|c| format!("qml:Race{c}.qml")).collect();
    for place in &places {
        for _ in 0..4 {
            report(&mut app, place);
        }
        // The second passes; a report comes at once, while the flush may run.
        clock.advance(Duration::from_secs(1));
        report(&mut app, place);
        recorded(&mut app, place);
    }
    // A count left behind goes with the first flush after its place's next second. One flush
    // takes every place's counts, in no fixed order, and sends them before the next flush's: so
    // once a second marker's count is recorded, one left behind is too.
    for marker in ["qml:MarkerA.qml", "qml:MarkerB.qml"] {
        report(&mut app, marker);
        report(&mut app, marker);
        clock.advance(Duration::from_secs(1));
        recorded(&mut app, marker);
    }
    // Once each.
    for place in &places {
        let detail = finding_at(&mut app, place);
        assert_eq!(limited(&detail), 3, "{detail}");
        // Two occurrences when the report carried the count; three when the flush took it (the
        // report then falls in the flush's row as a repeat, with nothing to carry).
        let occurrences = detail["finding"]["occurrences"].as_u64().unwrap();
        assert!(occurrences == 2 || occurrences == 3, "{detail}");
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

/// APP-034, QA-112 (Appendix M "Fixes"): "Not answering", reported by the app once the core
/// answers again, is a finding whose button is "Restart the core". It asks first, its words naming
/// its cost, which is what the core is running when you ask: nothing while it is idle, its jobs
/// once one runs. Nothing restarts before you answer, and a deny restarts nothing.
#[test] // spec: APP-034, QA-112
fn restart_names_its_cost_and_asks() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let core = core(&env, &clock);
    let lifecycle = core.core().lifecycle().clone();
    let mut app = app(&env);

    let place = "process:lil-test";
    let answer = app.call(
        "app/diagnostics.report",
        json!({
            "code": "core.not_answering",
            "place": place,
            "message": "The core didn't answer the app for 21 s.",
            "data": {"ms": 21_000, "by": "oldest_call"},
        }),
    );
    assert_eq!(answer["result"], json!({"status": "ok"}), "{answer}");
    let detail = finding_at(&mut app, place);
    assert_eq!(detail["finding"]["code"], "core.not_answering", "{detail}");
    let id = detail["finding"]["id"].clone();

    // Asked while the core is idle, then denied; asked again while a job runs, then denied.
    let cost = "What the core is running is interrupted and not run again: ";
    let after = " Open documents keep working and keep autosaving; AI and workspace actions wait \
                 until the core is back.";
    let (idle, will) = ask_restart(&mut app, &id, "k_restart_idle");
    assert!(
        will.ends_with(&format!(
            "{cost}nothing, since no job is queued or running.{after}"
        )),
        "{will}"
    );
    deny(&mut app, &idle);
    assert!(!lifecycle.is_draining(), "a deny restarts nothing");

    let job = app.tool(
        "test.job",
        json!({"lane": "cpu", "gated": true}),
        Some("gated"),
    );
    assert_eq!(job["status"], "ok", "{job}");
    let (busy, will) = ask_restart(&mut app, &id, "k_restart_busy");
    assert!(
        will.ends_with(&format!("{cost}the queued and running jobs.{after}")),
        "{will}"
    );
    assert!(!lifecycle.is_draining(), "not before you answer");
    deny(&mut app, &busy);
    let echo = app.tool("test.echo", json!({"text": "still here"}), None);
    assert_eq!(echo["status"], "ok", "{echo}");
    assert!(!lifecycle.is_draining(), "a deny restarts nothing");
}

/// `diagnostics.fix restart_core` on `finding`: it asks first. The confirmation's id and the
/// words of what it will do, as the pending list shows them.
fn ask_restart(app: &mut TestApp, finding: &Value, key: &str) -> (Value, String) {
    let asked = app.tool(
        "diagnostics.fix",
        json!({"finding": finding, "fix": "restart_core"}),
        Some(key),
    );
    assert_eq!(asked["status"], "ok", "{asked}");
    let confirmation = asked["structured"]["pending_confirmation"]["confirmation_id"].clone();
    assert!(confirmation.is_string(), "it asks first: {asked}");
    let pending = app.call("app/confirmations.list", json!({"state": "pending"}));
    let listed = pending["result"]["confirmations"]
        .as_array()
        .expect("the pending confirmations")
        .clone();
    let ask = listed
        .iter()
        .find(|c| c["id"] == confirmation)
        .unwrap_or_else(|| panic!("not listed: {pending}"));
    assert_eq!(ask["arguments"]["fix"], "restart_core", "{ask}");
    let will = ask["arguments"]["will"]
        .as_str()
        .expect("what it will do")
        .to_string();
    // Plain words only: no code name, no place and no id (Appendix M "Asking").
    assert!(will.starts_with("Restart the core. "), "{will}");
    (confirmation, will)
}

/// Denies the confirmation `confirmation`.
fn deny(app: &mut TestApp, confirmation: &Value) {
    let denied = app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": confirmation, "answer": "deny"}),
    );
    assert_eq!(denied["result"]["status"], "ok", "{denied}");
}

/// The Qt and QML warnings an app reports: each the log bridge's line and the report the app
/// makes of it, or `null` for a line below warning level (lil_qt's `diagnostics::tests` checks
/// the app makes these).
const QT_WARNINGS: &str = include_str!("../../lil-protocol/tests/fixtures/qt_warnings.json");

/// QA-118: an app's Qt and QML warnings are occurrences of findings grouped by their place,
/// a QML warning's file and line with its category (warnings of one category on one line, at
/// other columns and with other words, its context naming the file or only its text, are one
/// finding; two categories there are two) or a Qt message's category, and never their message's
/// words.
#[test] // spec: QA-118, QA-113
fn qml_warning_becomes_one_finding_per_category_file_and_line() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let _core = core(&env, &clock);
    let mut app = app(&env);
    let all: Value = serde_json::from_str(QT_WARNINGS).expect("qt_warnings.json is JSON");
    let reports: Vec<&Value> = all
        .as_array()
        .expect("an array")
        .iter()
        .map(|case| &case["report"])
        .filter(|r| r.is_object())
        .collect();
    for r in &reports {
        // Past the limit's second, so every report goes on.
        clock.advance(Duration::from_secs(1));
        let answer = app.call("app/diagnostics.report", (*r).clone());
        assert_eq!(answer["result"], json!({"status": "ok"}), "{r}: {answer}");
    }

    let line_40 = "qml:apps/lil-ui-kit/qml/shell/ShellWindow.qml:40 (default)";
    let wanted = [
        (line_40, 3),
        (
            "qml:apps/lil-ui-kit/qml/shell/ShellWindow.qml:40 (qt.qml.binding)",
            1,
        ),
        (
            "qml:apps/lil-ui-kit/qml/shell/ShellWindow.qml:41 (default)",
            1,
        ),
        ("qml:Main.qml:7 (js)", 1),
        ("qt:qt.qpa.fonts", 1),
        ("qt:default", 1),
    ];
    let mut places: Vec<(String, u64)> = findings(&mut app)
        .iter()
        .map(|f| {
            assert_eq!(f["code"], "ui.qt_warning", "{f}");
            (f["place"].as_str().unwrap_or_default().to_string(), 0)
        })
        .collect();
    for (place, n) in &mut places {
        *n = finding_at(&mut app, place)["finding"]["occurrences"]
            .as_u64()
            .unwrap_or_default();
    }
    places.sort();
    let mut wanted: Vec<(String, u64)> = wanted.iter().map(|(p, n)| (p.to_string(), *n)).collect();
    wanted.sort();
    assert_eq!(places, wanted);

    // The line's finding keeps each warning's own words, with the category in its data.
    let detail = finding_at(&mut app, line_40);
    let rows = detail["occurrences"].as_array().expect("occurrence rows");
    let messages: Vec<&str> = rows.iter().filter_map(|r| r["message"].as_str()).collect();
    assert!(messages.iter().any(|m| m.contains("'width'")), "{detail}");
    assert!(messages.iter().any(|m| m.contains("'height'")), "{detail}");
    assert!(messages.iter().any(|m| m.contains("'x'")), "{detail}");
    assert!(
        rows.iter().all(|r| r["data"]["category"] == "default"),
        "{detail}"
    );
}

/// A frozen interface's report at `place`, sent; it is answered `{}`.
fn report(app: &mut TestApp, place: &str) {
    let answer = app.call("app/diagnostics.report", frozen(place));
    assert_eq!(answer["result"], json!({"status": "ok"}), "{answer}");
}

/// An app's background failure at `place`, met in its operation `op`, as an app sends it.
fn state_unusable(place: &str, op: Option<&str>) -> Value {
    let mut report = json!({
        "code": "app.state_unusable",
        "place": place,
        "message": "The app's state file couldn't be read.",
        "data": {"error_kind": "permission denied"},
    });
    if let Some(op) = op {
        report["op"] = json!(op);
    }
    report
}

/// An app's pass of `code` at `place` in its operation `op`, answered `{}`.
fn pass(app: &mut TestApp, code: &str, place: &str, op: &str) {
    let answer = app.call(
        "app/diagnostics.report",
        json!({"pass": code, "place": place, "op": op}),
    );
    assert_eq!(answer["result"], json!({"status": "ok"}), "{answer}");
}

/// Appendix M "App sessions" (QA-114): the three codes an app reports with no pass of their own
/// are verified by five sessions of the app that began after the claim, in a build that holds the
/// fix, ran what failed and didn't meet it.
#[test] // spec: QA-114, QA-118
fn an_apps_sessions_verify_its_claimed_findings() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let _core = core(&env, &clock);
    let mut app = app(&env);
    let process = "process:lil-test";
    let codes = [
        ("ui.frozen", process),
        ("core.not_answering", process),
        ("ui.qt_warning", "qml:Main.qml:3 (qml)"),
    ];
    let problem = |app: &mut TestApp, (code, place): (&str, &str)| {
        // Past the place's second.
        clock.advance(Duration::from_secs(2));
        let report = json!({"code": code, "place": place, "message": "It happened.", "data": {}});
        let answer = app.call("app/diagnostics.report", report);
        assert_eq!(answer["result"], json!({"status": "ok"}), "{answer}");
    };
    let states = |app: &mut TestApp| -> Vec<String> {
        let found = findings(app);
        let state = |(code, _)| {
            let f = found.iter().find(|f| f["code"] == code);
            f.unwrap()["state"].as_str().unwrap().to_string()
        };
        codes.map(state).to_vec()
    };
    let all = |state: &str| vec![state.to_string(); 3];
    let now = || {
        clock.advance(Duration::from_secs(60));
        lil_core::diagnostics::store::ms(clock.utc_now())
    };
    let claim = |app: &mut TestApp, n: u32| {
        for f in findings(app) {
            let key = format!("k{n}_{}", f["id"]).replace(['"', '-'], "");
            let marked = app.tool("diagnostics.mark_fixed", json!({"id": f["id"]}), Some(&key));
            assert_eq!(marked["status"], "ok", "{marked}");
        }
    };

    // Unclaimed, no session closes them.
    let before = now();
    for at in codes {
        problem(&mut app, at);
    }
    for _ in 0..5 {
        session(&mut app, now(), json!({}));
    }
    assert_eq!(states(&mut app), all("new"));

    // Claimed, none of these counts: one that began before the claim, one of another build, one
    // that met the problem (its report may have been dropped); nor one twice.
    claim(&mut app, 1);
    let met = codes.map(|(code, place)| json!({"code": code, "place": place}));
    let once = now();
    for _ in 0..5 {
        session(&mut app, before, json!({}));
        session(&mut app, now(), json!({"build": "0.0.1+another"}));
        session(&mut app, now(), json!({"met": met.clone()}));
        session(&mut app, once, json!({}));
    }
    // One that never loaded the file, or whose core didn't answer throughout, counts for the
    // others alone.
    for _ in 0..3 {
        session(
            &mut app,
            now(),
            json!({"files": [], "core_answered": false}),
        );
    }
    assert_eq!(states(&mut app), all("verifying"), "four good sessions");
    session(
        &mut app,
        now(),
        json!({"files": ["Main"], "core_answered": false}),
    );
    assert_eq!(
        states(&mut app),
        ["verified_fixed", "verifying", "verifying"]
    );
    for _ in 0..3 {
        session(&mut app, now(), json!({}));
    }
    assert_eq!(
        states(&mut app),
        ["verified_fixed", "verifying", "verifying"]
    );
    session(&mut app, now(), json!({}));
    assert_eq!(states(&mut app), all("verified_fixed"));

    // A session with the problem brings it back, and a claimed one too.
    for at in codes {
        problem(&mut app, at);
    }
    assert_eq!(states(&mut app), all("came_back"));
    claim(&mut app, 2);
    session(&mut app, now(), json!({}));
    now();
    for at in codes {
        problem(&mut app, at);
    }
    assert_eq!(states(&mut app), all("came_back"));
}

/// The core's side of the desktop test `desktop_a_used_session_counts_at_the_next_start`, which
/// runs the real app and only in Windows Sandbox: a warning reported, marked as fixed over a
/// `cli` connection, and a session that loaded its file, which counts once, though told twice.
#[test] // spec: QA-114
fn a_session_told_at_the_next_start_counts_once() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let _core = core(&env, &clock);
    let mut app = app(&env);
    let file = "apps/lil-ui-kit/qml/shell/TopBar.qml";
    let place = format!("qml:{file}:1 (qml)");
    let report =
        json!({"code": "ui.qt_warning", "place": place, "message": "a warning", "data": {}});
    let answer = app.call("app/diagnostics.report", report);
    assert_eq!(answer["result"], json!({"status": "ok"}), "{answer}");

    let mut cli = RawPipe::connect(&env);
    cli.hello(json!({}));
    let finding = |cli: &mut RawPipe| {
        let listed = cli.tool_ok("diagnostics.findings", json!({}), None);
        let found = listed["findings"].as_array().unwrap().iter();
        found.into_iter().find(|f| f["place"] == *place).cloned()
    };
    let id = finding(&mut cli).expect("the finding")["id"].clone();
    cli.tool_ok("diagnostics.mark_fixed", json!({"id": id}), Some("k-fixed"));
    clock.advance(Duration::from_secs(1));
    let began = lil_core::diagnostics::store::ms(clock.utc_now());
    clock.advance(Duration::from_secs(5 * 60));
    assert!(finding(&mut cli).unwrap()["claim"]["good_runs"].is_null());
    for _ in 0..2 {
        session(&mut app, began, json!({"files": [file]}));
        let found = finding(&mut cli).unwrap();
        assert_eq!(found["state"], "verifying", "{found}");
        assert_eq!(found["claim"]["good_runs"], 1, "{found}");
    }
}

/// An app's settled pass of `code` at `place` in its operation `op`: the operation ran once
/// for good there. Answered `{}`.
fn settled(app: &mut TestApp, code: &str, place: &str, op: &str) {
    let answer = app.call(
        "app/diagnostics.report",
        json!({"pass": code, "place": place, "op": op, "settled": true}),
    );
    assert_eq!(answer["result"], json!({"status": "ok"}), "{answer}");
}

/// Appendix M "App reports" (QA-106, QA-114, QA-118): an app reports exactly the codes
/// `codes_meta` marks `app`; the core's own background codes are refused. A background code's
/// report names its operation, at a file it keeps or its own process, and the app's passes of
/// that operation verify a claimed finding there; another operation's passes at the same place
/// don't. A settled pass, of an operation that runs once for good, verifies at once. No app
/// reports at a process that isn't an app's.
#[test] // spec: QA-106, QA-114, QA-118
fn an_app_background_failure_is_reported_and_its_passes_verify_it() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let _core = core(&env, &clock);
    let mut app = app(&env);
    let place = "file:state.json";

    // A code that isn't an app's, though a background failure the core reports itself.
    let mut core_own = state_unusable(place, Some("app_state.load"));
    core_own["code"] = json!("store.file_unusable");
    let answer = app.call("app/diagnostics.report", core_own);
    assert_eq!(refused_with(&answer), "params.invalid", "{answer}");
    // A background report without its operation, or with one that isn't an id.
    for op in [None, Some(""), Some("App State"), Some("a/b")] {
        let answer = app.call("app/diagnostics.report", state_unusable(place, op));
        assert_eq!(refused_with(&answer), "params.invalid", "{op:?}: {answer}");
    }
    // A place an app's background failure isn't at: a component other than file and
    // process, or a process that isn't the app's own (`lil-test` for `ui:test`).
    for at in [
        "cap:monthly",
        "hardware:gpu_spill",
        "qml:Main.qml:3",
        "workspace:w_1",
        "process:lil-core",
        "process:lil-mcp",
        "process:lil",
        "process:explorer.exe",
        "process:lil-Image",
        "process:lil-image",
        "process:lil-Test",
    ] {
        let answer = app.call(
            "app/diagnostics.report",
            state_unusable(at, Some("app_state.load")),
        );
        assert_eq!(refused_with(&answer), "params.invalid", "{at}: {answer}");
        let answer = app.call(
            "app/diagnostics.report",
            json!({"pass": "app.state_unusable", "place": at, "op": "app_state.load"}),
        );
        assert_eq!(refused_with(&answer), "params.invalid", "{at}: {answer}");
    }
    // Nor is any app's report at the core's process, or at another app's.
    for at in ["process:lil-core", "process:lil-image"] {
        let answer = app.call("app/diagnostics.report", frozen(at));
        assert_eq!(refused_with(&answer), "params.invalid", "{at}: {answer}");
    }
    // A pass of a code that is no background failure, or not an app's.
    for code in ["ui.frozen", "store.file_unusable"] {
        let answer = app.call(
            "app/diagnostics.report",
            json!({"pass": code, "place": place, "op": "app_state.load"}),
        );
        assert_eq!(refused_with(&answer), "params.invalid", "{code}: {answer}");
    }
    // A pass with no finding to verify does nothing.
    pass(&mut app, "app.state_unusable", place, "app_state.load");
    assert!(findings(&mut app).is_empty(), "{:?}", findings(&mut app));

    // The report: a finding at the file's place.
    let answer = app.call(
        "app/diagnostics.report",
        state_unusable(place, Some("app_state.load")),
    );
    assert_eq!(answer["result"], json!({"status": "ok"}), "{answer}");
    let detail = finding_at(&mut app, place);
    assert_eq!(detail["finding"]["code"], "app.state_unusable", "{detail}");
    let id = detail["finding"]["id"].clone();

    // Claimed: five passes of another operation at the place don't verify it; five of its own
    // do.
    let marked = app.tool(
        "diagnostics.mark_fixed",
        json!({"id": id}),
        Some("k_mark_fixed"),
    );
    assert_eq!(marked["status"], "ok", "{marked}");
    let state = |app: &mut TestApp| finding_at(app, place)["finding"]["state"].clone();
    assert_eq!(state(&mut app), "verifying");
    for _ in 0..5 {
        pass(&mut app, "app.state_unusable", place, "layout.load");
    }
    assert_eq!(state(&mut app), "verifying");
    for _ in 0..5 {
        pass(&mut app, "app.state_unusable", place, "app_state.load");
    }
    assert_eq!(state(&mut app), "verified_fixed");

    // An operation that runs once for good: its one settled pass verifies the claim.
    let once = "file:layout.json";
    let answer = app.call(
        "app/diagnostics.report",
        json!({"code": "app.upkeep_failed", "place": once, "op": "set_aside.prune",
               "message": "An old set-aside copy of the file couldn't be removed.",
               "data": {}}),
    );
    assert_eq!(answer["result"], json!({"status": "ok"}), "{answer}");
    let id = finding_at(&mut app, once)["finding"]["id"].clone();
    let marked = app.tool(
        "diagnostics.mark_fixed",
        json!({"id": id}),
        Some("k_mark_fixed_once"),
    );
    assert_eq!(marked["status"], "ok", "{marked}");
    assert_eq!(finding_at(&mut app, once)["finding"]["state"], "verifying");
    settled(&mut app, "app.upkeep_failed", once, "set_aside.prune");
    assert_eq!(
        finding_at(&mut app, once)["finding"]["state"],
        "verified_fixed"
    );
}
