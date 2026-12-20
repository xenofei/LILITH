//! `tools/call` over the real pipe of an in-process core (ARCH-031, CORE-016, QA-010): the
//! `app/*` gate, concurrent calls with one idempotency key, and a client killed mid-call.
//!
//! Wall-clock durations here are failure deadlines and retry pauses only, never measurements
//! (QA-031).

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use lil_core::{CoreConfig, CoreThread, start_in_thread};
use lil_testkit::{FakeClock, RawPipe, SeqIds, TestEnv};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};

/// Failure deadline for anything the test waits on.
const DEADLINE: Duration = Duration::from_secs(30);
/// How long a client retries while its call is `idempotency.in_progress` (ruling I16).
const RETRY_FOR: Duration = Duration::from_secs(10);
/// The pause between those retries.
const RETRY_EVERY: Duration = Duration::from_millis(50);

/// An in-process core with the fake clock and ids (QA-031), on a test channel.
fn core(env: &TestEnv) -> CoreThread {
    start_in_thread(CoreConfig {
        clock: FakeClock::new(),
        ids: Arc::new(SeqIds::new()),
        test_parent_pid: None,
        ..CoreConfig::for_env(env.env.clone()).expect("core config")
    })
}

/// A connection that has said hello with the test defaults merged with `hello`.
fn connect(env: &TestEnv, hello: Value) -> RawPipe {
    let mut pipe = RawPipe::connect(env);
    let response = pipe.hello(hello);
    assert_eq!(response["result"]["status"], "ok", "hello: {response}");
    pipe
}

/// Sends a `tools/call` without waiting for its response.
fn send_call(pipe: &mut RawPipe, id: u64, name: &str, args: Value, key: &str) {
    let request = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": "tools/call",
        "params": {"name": name, "arguments": args, "idempotency_key": key},
    });
    pipe.send_line(&request.to_string());
}

/// The `result` of the response with `id`, reading past anything else.
fn response_for(pipe: &mut RawPipe, id: u64) -> Value {
    let deadline = Instant::now() + DEADLINE;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let line = pipe
            .read_line(left)
            .unwrap_or_else(|| panic!("no response to request {id} within {DEADLINE:?}"));
        let message: Value =
            serde_json::from_str(&line).unwrap_or_else(|e| panic!("not JSON ({e}): {line}"));
        if message["id"] == json!(id) {
            return message["result"].clone();
        }
    }
}

/// Waits until the suite `state.db` holds a `running` row for `key` (read-only, ruling P8).
fn wait_for_running_row(db: &Path, key: &str) {
    let deadline = Instant::now() + DEADLINE;
    loop {
        let running = db.exists()
            && Connection::open_with_flags(
                db,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .and_then(|c| {
                c.query_row(
                    "SELECT count(*) FROM idempotency WHERE key = ?1 AND state = 'running'",
                    [key],
                    |r| r.get::<_, i64>(0),
                )
            })
            .is_ok_and(|n| n == 1);
        if running {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "no running row for {key:?} within {DEADLINE:?}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test] // spec: ARCH-031, APP-040
fn app_namespace_refuses_non_ui() {
    let env = TestEnv::new();
    let _core = core(&env);
    for caller in ["cli", "mcp"] {
        let mut pipe = connect(&env, json!({"caller_kind": caller}));
        let response = pipe.call("app/set_context", json!({}));
        let result = &response["result"];
        assert_eq!(result["status"], "error", "{response}");
        assert_eq!(result["error"]["code"], "caller.not_allowed", "{response}");
        assert_eq!(result["error"]["category"], "declined", "{response}");
        assert_eq!(result["error"]["retry"], "never", "{response}");
        // Not a JSON-RPC error (QA-010).
        assert!(response.get("error").is_none(), "{response}");
        // Other unknown methods are still -32601.
        let response = pipe.call("nope/nothing", json!({}));
        assert_eq!(response["error"]["code"], -32601, "{response}");
    }
}

/// An in-process core that trusts the test binaries' folder for apps (`lil-test-app.exe`).
fn app_core(env: &TestEnv) -> CoreThread {
    let base = CoreConfig::for_env(env.env.clone()).expect("core config");
    start_in_thread(CoreConfig {
        clock: FakeClock::new(),
        ids: Arc::new(SeqIds::new()),
        test_parent_pid: None,
        trusted: lil_core::identity::TrustedDirs {
            app_dirs: vec![lil_testkit::ensure_built().dir.clone()],
            test_app: true,
            ..base.trusted.clone()
        },
        ..base
    })
}

/// Protocol 1.2's capabilities (Appendix D), as a plan-4a app offers them.
const CAPS_1_2: &[&str] = &[
    "events.v1",
    "tools.v1",
    "jobs.v1",
    "confirmations.v1",
    "caps.v1",
    "queue.v1",
    "desktop.v1",
    "context.v1",
];

/// The fixture workspace (its `sketchbook` project) with a second project `harbor`, registered
/// as the default.
fn context_workspace(env: &TestEnv) -> std::path::PathBuf {
    let ws = env.copy_fixture_workspace("context");
    lil_testkit::files::write_file(
        &ws.join(r"projects\harbor\project.yaml"),
        b"name: Harbor\nslug: harbor\nstatus: active\n",
    );
    env.register_workspace(&ws, true);
    ws
}

/// `app/set_context` (ARCH-088; Appendix G "Session and listing tools"): the slug becomes the
/// session's project, so a later call naming none works in it; `null` forgets it; the result
/// names the session's workspace.
#[test] // spec: ARCH-088, APP-043
fn set_context_changes_the_session_project() {
    let env = TestEnv::new();
    let ws = context_workspace(&env);
    let _core = app_core(&env);
    let mut app = lil_testkit::TestApp::start_with_capabilities(&env, Some(&ws), &[], CAPS_1_2);
    let context = |app: &mut lil_testkit::TestApp| {
        let out = app.tool("project.context", json!({}), None);
        assert_eq!(out["status"], "ok", "{out}");
        out["structured"]["project"].as_str().unwrap().to_string()
    };
    assert_eq!(context(&mut app), "sketchbook");

    let set = app.call("app/set_context", json!({"project": "harbor"}));
    let id = env.workspace_id(&ws);
    assert_eq!(set["result"]["status"], "ok", "{set}");
    assert_eq!(set["result"]["project"], "harbor", "{set}");
    assert_eq!(set["result"]["effective_project"], "harbor", "{set}");
    assert_eq!(set["result"]["workspace"]["id"], id.as_str(), "{set}");
    let path = set["result"]["workspace"]["path"].as_str().unwrap();
    assert!(
        path.eq_ignore_ascii_case(&std::fs::canonicalize(&ws).unwrap().to_string_lossy()[4..]),
        "{set}"
    );
    assert_eq!(context(&mut app), "harbor");
    // As a call naming it would, it left the workspace's hint, which a new session starts from.
    let hint = std::fs::read_to_string(ws.join(r".lilith\state.json")).unwrap();
    assert!(hint.contains("\"harbor\""), "{hint}");
    let mut other = lil_testkit::TestApp::start_with_capabilities(&env, Some(&ws), &[], CAPS_1_2);
    assert_eq!(context(&mut other), "harbor");
    other.call("app/set_context", json!({"project": "sketchbook"}));
    assert_eq!(context(&mut other), "sketchbook");
    // The first session keeps its own.
    assert_eq!(context(&mut app), "harbor");

    // `{}` changes nothing (review M3): it answers the session's project.
    let unchanged = app.call("app/set_context", json!({}));
    assert_eq!(unchanged["result"]["status"], "ok", "{unchanged}");
    assert_eq!(unchanged["result"]["project"], "harbor", "{unchanged}");
    assert_eq!(
        unchanged["result"]["effective_project"], "harbor",
        "{unchanged}"
    );
    assert_eq!(context(&mut app), "harbor");

    // `null` forgets the session's project: it falls back to the hint.
    let cleared = app.call("app/set_context", json!({"project": null}));
    assert_eq!(cleared["result"]["status"], "ok", "{cleared}");
    assert_eq!(cleared["result"]["project"], Value::Null, "{cleared}");
    assert_eq!(
        cleared["result"]["effective_project"], "sketchbook",
        "{cleared}"
    );
    assert_eq!(context(&mut app), "sketchbook");
    let unchanged = app.call("app/set_context", json!({}));
    assert_eq!(unchanged["result"]["project"], Value::Null, "{unchanged}");
    assert_eq!(
        unchanged["result"]["effective_project"], "sketchbook",
        "{unchanged}"
    );

    // A session without a workspace has no project to set; it can still clear.
    let mut bare = lil_testkit::TestApp::start_with_capabilities(&env, None, &[], CAPS_1_2);
    let refused = bare.call("app/set_context", json!({"project": "harbor"}));
    assert_eq!(
        refused["result"]["error"]["code"], "workspace.required",
        "{refused}"
    );
    let cleared = bare.call("app/set_context", json!({"project": null}));
    assert_eq!(
        cleared["result"],
        json!({"status": "ok", "workspace": null, "project": null, "effective_project": null}),
        "{cleared}"
    );
    let unchanged = bare.call("app/set_context", json!({}));
    assert_eq!(
        unchanged["result"]["effective_project"],
        Value::Null,
        "{unchanged}"
    );
}

/// The answer's `effective_project` is what a call naming none would use: the hint before
/// `sketchbook`. Reading it pins nothing and writes no hint (Appendix G; review I8).
#[test] // spec: ARCH-088, ARCH-098
fn set_context_answers_the_effective_project_and_writes_nothing() {
    let env = TestEnv::new();
    let ws = context_workspace(&env);
    let _core = app_core(&env);
    let hint = ws.join(r".lilith\state.json");

    let mut first = lil_testkit::TestApp::start_with_capabilities(&env, Some(&ws), &[], CAPS_1_2);
    let read = first.call("app/set_context", json!({}));
    assert_eq!(read["result"]["project"], Value::Null, "{read}");
    assert_eq!(read["result"]["effective_project"], "sketchbook", "{read}");
    first.call("app/set_context", json!({"project": "harbor"}));
    let written = std::fs::read(&hint).unwrap();

    // A new session has no project of its own: it would use the hint, and says so.
    let mut second = lil_testkit::TestApp::start_with_capabilities(&env, Some(&ws), &[], CAPS_1_2);
    let read = second.call("app/set_context", json!({}));
    assert_eq!(
        read["result"]["project"],
        Value::Null,
        "the fallback isn't pinned: {read}"
    );
    assert_eq!(read["result"]["effective_project"], "harbor", "{read}");
    let out = second.tool("project.context", json!({}), None);
    assert_eq!(
        out["structured"]["project"], "harbor",
        "what a call really uses: {out}"
    );
    assert_eq!(
        std::fs::read(&hint).unwrap(),
        written,
        "reading writes no hint"
    );

    // Another client moves the hint: the next read says so.
    first.call("app/set_context", json!({"project": "sketchbook"}));
    let read = second.call("app/set_context", json!({}));
    assert_eq!(read["result"]["effective_project"], "sketchbook", "{read}");
}

#[test] // spec: ARCH-088, APP-043
fn set_context_unknown_project_is_project_unknown() {
    let env = TestEnv::new();
    let ws = context_workspace(&env);
    let _core = app_core(&env);
    let mut app = lil_testkit::TestApp::start_with_capabilities(&env, Some(&ws), &[], CAPS_1_2);
    let refused = app.call("app/set_context", json!({"project": "nowhere"}));
    assert_eq!(
        refused["result"]["error"]["code"], "project.unknown",
        "{refused}"
    );
    let refused = app.call("app/set_context", json!({"project": "Not A Slug"}));
    assert_eq!(
        refused["result"]["error"]["code"], "params.invalid",
        "{refused}"
    );
    // Nothing changed.
    let out = app.tool("project.context", json!({}), None);
    assert_eq!(out["structured"]["project"], "sketchbook", "{out}");
    assert!(!ws.join(r".lilith\state.json").exists());
}

#[test] // spec: ARCH-031, APP-039, APP-043
fn set_context_needs_context_v1() {
    let env = TestEnv::new();
    let ws = context_workspace(&env);
    let _core = app_core(&env);
    let change = json!({"project": "harbor"});
    for caller in ["cli", "mcp"] {
        let mut pipe = connect(&env, json!({"caller_kind": caller}));
        let refused = pipe.call("app/set_context", change.clone());
        assert_eq!(
            refused["result"]["error"]["code"], "caller.not_allowed",
            "{caller}: {refused}"
        );
    }
    let without: Vec<&str> = CAPS_1_2
        .iter()
        .copied()
        .filter(|c| *c != "context.v1")
        .collect();
    let mut old = lil_testkit::TestApp::start_with_capabilities(&env, Some(&ws), &[], &without);
    let refused = old.call("app/set_context", change.clone());
    assert_eq!(
        refused["result"]["error"]["code"], "caller.not_allowed",
        "an app without context.v1: {refused}"
    );
    let mut app = lil_testkit::TestApp::start_with_capabilities(&env, Some(&ws), &[], CAPS_1_2);
    for bad in [
        json!({"project": "harbor", "workspace": "x"}),
        json!({"project": 7}),
    ] {
        let refused = app.call("app/set_context", bad.clone());
        assert_eq!(refused["error"]["code"], -32602, "{bad}: {refused}");
    }
    let set = app.call("app/set_context", change);
    assert_eq!(set["result"]["status"], "ok", "{set}");
}

/// `app/desktop.set` (APP-039, APP-146; Appendix D): a verified app only, and only with
/// `desktop.v1` in the shared capabilities; then `DesktopSettings`. Its params are strict, and a
/// category `desktop.get` doesn't list is -32602 (plan 4a ruling, 2026-10-25).
#[test] // spec: APP-039, APP-146
fn desktop_set_needs_a_verified_app_and_the_capability() {
    let env = TestEnv::new();
    let _core = app_core(&env);
    let change = json!({"keep_awake_gpu": false});
    for caller in ["cli", "mcp"] {
        let mut pipe = connect(&env, json!({"caller_kind": caller}));
        let refused = pipe.call("app/desktop.set", change.clone());
        assert_eq!(
            refused["result"]["error"]["code"], "caller.not_allowed",
            "{caller}: {refused}"
        );
    }
    let without: Vec<&str> = CAPS_1_2
        .iter()
        .copied()
        .filter(|c| *c != "desktop.v1")
        .collect();
    let mut old = lil_testkit::TestApp::start_with_capabilities(&env, None, &[], &without);
    let refused = old.call("app/desktop.set", change.clone());
    assert_eq!(
        refused["result"]["error"]["code"], "caller.not_allowed",
        "an app without desktop.v1: {refused}"
    );
    let mut app = lil_testkit::TestApp::start_with_capabilities(&env, None, &[], CAPS_1_2);
    let set = app.call("app/desktop.set", change);
    assert_eq!(set["result"]["status"], "ok", "{set}");
    assert_eq!(set["result"]["keep_awake_gpu"], false, "{set}");
    assert_eq!(set["result"]["keep_awake_available"], true, "{set}");
    assert_eq!(
        set["result"]["notification_path"]["toasts"], "ready",
        "{set}"
    );
    assert_eq!(set["result"]["notifications"]["job_failed"], true, "{set}");
    for bad in [
        json!({"keep_awake_available": false}),
        json!({"notifications": {"job_progress": true}}),
        json!({"notifications": {"later_category": false}}),
        json!({"fullscreen_autopause": "yes"}),
    ] {
        let refused = app.call("app/desktop.set", bad.clone());
        assert_eq!(refused["error"]["code"], -32602, "{bad}: {refused}");
    }
    // Nothing of the refused calls was written.
    let text = std::fs::read_to_string(env.env.suite_toml()).unwrap_or_default();
    assert!(!text.contains("job_progress"), "{text}");
    assert!(!text.contains("later_category"), "{text}");
}

/// `app/desktop.set` edits `suite.toml` with targeted edits (APP-146, CORE-007): comments and
/// every other key stay; `desktop.get` reads the new values, and the `desktop` topic gets
/// `{kind: "settings", settings}`.
#[test] // spec: APP-146, CORE-007, QA-091
fn desktop_set_edits_suite_toml_keeping_comments() {
    let env = TestEnv::new();
    let file = env.env.suite_toml();
    let before = std::fs::read_to_string(&file).unwrap_or_default();
    let mine = "# my desktop settings, by hand\n[notifications]\n# loud, please\n\
                job_finished = true # on\njob_progress = true\n\n[jobs]\n\
                preempt_agent_batches = false\n";
    lil_testkit::files::write_file(&file, format!("{before}\n{mine}").as_bytes());
    let _core = app_core(&env);
    let mut cli = connect(&env, json!({}));
    let got = cli.tool("desktop.get", json!({}), None);
    assert_eq!(got["status"], "ok", "{got}");
    assert_eq!(
        got["structured"]["notifications"]["job_finished"], true,
        "{got}"
    );
    assert!(
        got["structured"]["notifications"]
            .get("job_progress")
            .is_none(),
        "an old job_progress is kept and ignored: {got}"
    );

    let mut app = lil_testkit::TestApp::start_with_capabilities(&env, None, &["desktop"], CAPS_1_2);
    let set = app.call(
        "app/desktop.set",
        json!({"notifications": {"job_finished": false}, "fullscreen_autopause": true,
               "quiet_while_fullscreen": false, "show_point_and_note": false}),
    );
    assert_eq!(set["result"]["status"], "ok", "{set}");
    let deadline = Instant::now() + DEADLINE;
    let event = loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let event = app
            .next_event(left)
            .unwrap_or_else(|| panic!("no desktop settings event within {DEADLINE:?}"));
        if event["topic"] == "desktop" && event["data"]["kind"] == "settings" {
            break event;
        }
    };
    assert_eq!(
        event["data"]["settings"]["fullscreen_autopause"], true,
        "{event}"
    );
    assert_eq!(
        event["data"]["settings"]["show_point_and_note"], false,
        "{event}"
    );

    let text = std::fs::read_to_string(&file).unwrap();
    for kept in [
        "# my desktop settings, by hand\n",
        "# loud, please\n",
        "job_finished = false # on\n",
        "job_progress = true\n",
        "preempt_agent_batches = false\n",
        "quiet_while_fullscreen = false\n",
        "fullscreen_autopause = true\n",
        "[notes]\nshow_point_and_note = false\n",
    ] {
        assert!(text.contains(kept), "{kept:?} is missing:\n{text}");
    }
    assert!(text.starts_with(&before), "{text}");
    let got = cli.tool("desktop.get", json!({"fresh": true}), None);
    let s = &got["structured"];
    assert_eq!(s["notifications"]["job_finished"], false, "{got}");
    assert_eq!(s["fullscreen_autopause"], true, "{got}");
    assert_eq!(s["quiet_while_fullscreen"], false, "{got}");
    assert_eq!(s["keep_awake_gpu"], true, "{got}");
    assert_eq!(s["show_point_and_note"], false, "{got}");
}

/// `app/queue.pause` and `app/queue.resume` (CORE-160, APP-040; Appendix D): a verified app
/// only, and only with `queue.v1` in the shared capabilities; then a `QueueState`.
#[test] // spec: APP-040, APP-039, CORE-160
fn queue_methods_need_a_verified_app_and_the_capability() {
    let env = TestEnv::new();
    let _core = app_core(&env);
    let mut cli = connect(&env, json!({}));
    for m in ["app/queue.pause", "app/queue.resume"] {
        let refused = cli.call(m, json!({}));
        assert_eq!(
            refused["result"]["error"]["code"], "caller.not_allowed",
            "{refused}"
        );
    }
    let mut old = lil_testkit::TestApp::start(&env, None, &[]);
    assert_eq!(old.hello()["caller_kind"], "ui:test");
    let refused = old.call("app/queue.pause", json!({}));
    assert_eq!(
        refused["result"]["error"]["code"], "caller.not_allowed",
        "an app without queue.v1: {refused}"
    );
    let mut app = lil_testkit::TestApp::start_with_capabilities(&env, None, &[], CAPS_1_2);
    let paused = app.call("app/queue.pause", json!({}));
    assert_eq!(paused["result"]["status"], "ok", "{paused}");
    assert_eq!(
        paused["result"]["lane"], "gpu-heavy",
        "the default lane: {paused}"
    );
    assert_eq!(paused["result"]["paused"], true, "{paused}");
    assert_eq!(paused["result"]["reasons"], json!(["manual"]), "{paused}");
    for key in ["held", "restart_held", "withdrawn"] {
        assert_eq!(paused["result"][key], 0, "{paused}");
    }
    // `held_only` is for a resume; the params are strict.
    for (m, params) in [
        ("app/queue.pause", json!({"held_only": true})),
        ("app/queue.pause", json!({"lane": "gpu-light"})),
        ("app/queue.resume", json!({"reason": "fullscreen"})),
    ] {
        let bad = app.call(m, params.clone());
        assert_eq!(bad["error"]["code"], -32602, "{m} {params}: {bad}");
    }
    let held_only = app.call("app/queue.resume", json!({"held_only": true}));
    assert_eq!(
        held_only["result"]["reasons"],
        json!(["manual"]),
        "{held_only}"
    );
    let resumed = app.call("app/queue.resume", json!({}));
    assert_eq!(resumed["result"]["paused"], false, "{resumed}");
    assert_eq!(resumed["result"]["reasons"], json!([]), "{resumed}");
    let cpu = app.call("app/queue.pause", json!({"lane": "cpu"}));
    assert_eq!(cpu["result"]["lane"], "cpu", "{cpu}");
    // The pause shows in `jobs.list`'s lanes.
    let listed = cli.tool("jobs.list", json!({}), None);
    let lanes = listed["structured"]["lanes"].as_array().unwrap();
    assert_eq!(lanes[1]["lane"], "cpu", "{listed}");
    assert_eq!(lanes[1]["paused"], true, "{listed}");
    assert_eq!(lanes[0]["paused"], false, "{listed}");
}

/// Protocol 1.4's three `app/*` methods (APP-039; Appendix D): only for a verified app whose
/// session shares `assets.v1` (else `caller.not_allowed`, the shape of the earlier capability
/// refusals); with it, `app/thumbs.request` is answered (Task 12), and `app/asset.ai_edit`
/// (Task 15) and `app/asset.trust` (Task 16) are routed (this app has no workspace).
#[test] // spec: APP-039, APP-040, APP-043
fn app_assets_methods_need_the_capability() {
    let env = TestEnv::new();
    let _core = app_core(&env);
    let methods = [
        (
            "app/thumbs.request",
            json!({"items": [{"path": "projects/p/assets/a/x.png"}], "tier": 96}),
        ),
        ("app/asset.trust", json!({"asset_id": "a"})),
        (
            "app/asset.ai_edit",
            json!({"asset_id": "a", "path": "work/x.png", "sha256": "ab".repeat(32)}),
        ),
    ];
    let refused = |response: &Value| {
        assert!(response.get("error").is_none(), "{response}");
        assert_eq!(
            response["result"]["error"]["code"], "caller.not_allowed",
            "{response}"
        );
    };
    // An agent, even one that offers `assets.v1`.
    let mut cli = connect(&env, json!({}));
    for (m, params) in &methods {
        refused(&cli.call(m, params.clone()));
    }
    // An app of protocol 1.3: its shared capabilities lack `assets.v1`.
    let caps_1_3 = &lil_protocol::CAPABILITIES[..9];
    assert!(!caps_1_3.contains(&"assets.v1"));
    let mut older = lil_testkit::TestApp::start_with_capabilities(&env, None, &[], caps_1_3);
    assert_eq!(older.hello()["caller_kind"], "ui:test");
    for (m, params) in &methods {
        refused(&older.call(m, params.clone()));
    }
    // An app that shares it: `app/thumbs.request` is answered (no default workspace here, so
    // the item is the icon), and the other two are routed.
    let mut app =
        lil_testkit::TestApp::start_with_capabilities(&env, None, &[], lil_protocol::CAPABILITIES);
    let shared = app.hello()["capabilities"].clone();
    assert!(
        shared.as_array().unwrap().contains(&json!("assets.v1")),
        "{shared}"
    );
    for (m, params) in &methods {
        let response = app.call(m, params.clone());
        if *m == "app/thumbs.request" {
            assert_eq!(response["result"]["status"], "ok", "{m}: {response}");
            let thumb = &response["result"]["thumbs"][0];
            assert_eq!(thumb["state"], "icon", "{response}");
        } else {
            assert_eq!(
                response["result"]["error"]["code"], "workspace.required",
                "{m}: {response}"
            );
        }
    }
}

/// What is wrong with a touch placeholder naming `field` of an input schema whose properties are
/// `props` (`many`: an array placeholder `{field[]}`), or `None`. `fill_touches` fills `{field}`
/// only from a string and `{field[]}` only from an array of strings, so the property must have
/// that type (`["string", "null"]` for an optional one; likewise `["array", "null"]`). `{project}`
/// may name no property: it falls back to the call's project.
fn touch_field_problem(
    props: &serde_json::Map<String, Value>,
    field: &str,
    many: bool,
) -> Option<String> {
    let Some(schema) = props.get(field) else {
        return (field != "project").then(|| format!("{field:?} isn't an argument"));
    };
    let is = |ty: &str| schema["type"] == ty || schema["type"] == json!([ty, "null"]);
    match many {
        false if !is("string") => Some(format!("{{{field}}} is not a string: {schema}")),
        true if !is("array") || schema["items"]["type"] != "string" => Some(format!(
            "{{{field}[]}} is not an array of strings: {schema}"
        )),
        _ => None,
    }
}

/// P4b-R33 and ruling T10-S1: over the server's full registry, every touch template names only
/// fields of its tool's input schema (or `{project}`, which falls back to the call's project),
/// each of the type `fill_touches` fills from (review M4), only `destructive` and `exec` tools
/// declare touches, and at least one does.
#[test] // spec: APP-115, CORE-157
fn touch_templates_name_only_input_fields() {
    // The check itself: wrong types and a missing field are caught.
    let props = json!({
        "asset_id": {"type": "string"},
        "project": {"type": ["string", "null"]},
        "take": {"type": "integer"},
        "files": {"type": "array", "items": {"type": "string"}},
        "takes": {"type": "array", "items": {"type": "integer"}},
    });
    let props = props.as_object().unwrap();
    assert_eq!(touch_field_problem(props, "asset_id", false), None);
    assert_eq!(touch_field_problem(props, "project", false), None);
    assert_eq!(
        touch_field_problem(&serde_json::Map::new(), "project", false),
        None
    );
    assert_eq!(touch_field_problem(props, "files", true), None);
    for (field, many) in [
        ("take", false),
        ("files", false),
        ("asset_id", true),
        ("takes", true),
        ("nope", false),
    ] {
        assert!(
            touch_field_problem(props, field, many).is_some(),
            "{field} {many}"
        );
    }

    let env = TestEnv::new();
    let core = core(&env);
    let reg = core.core().registry();
    let mut checked = Vec::new();
    for d in reg.descriptors() {
        let meta = reg.meta(&d.name);
        if meta.touches.is_empty() {
            continue;
        }
        assert!(
            matches!(
                d.effect,
                lil_protocol::EffectClass::Destructive | lil_protocol::EffectClass::Exec
            ),
            "{} declares touches but is {:?}",
            d.name,
            d.effect
        );
        let props = d.input_schema["properties"]
            .as_object()
            .unwrap_or_else(|| panic!("{} has no input properties", d.name));
        for decl in &meta.touches {
            for (field, many) in decl.placeholders() {
                if let Some(problem) = touch_field_problem(props, field, many) {
                    panic!("{}: {:?}: {problem}", d.name, decl.template);
                }
            }
        }
        checked.push(d.name.clone());
    }
    assert!(
        checked.contains(&"test.ask_everyone".to_string()),
        "{checked:?}"
    );
}

#[test] // spec: CORE-016
fn concurrent_same_key_gets_in_progress() {
    let env = TestEnv::new();
    let core = core(&env);
    let mut a = connect(&env, json!({}));
    let mut b = connect(&env, json!({}));
    let args = json!({"gate": "concurrent"});
    send_call(&mut a, 100, "test.block", args.clone(), "k");
    wait_for_running_row(&env.env.suite_state_db(), "k");

    let busy = b.tool("test.block", args.clone(), Some("k"));
    assert_eq!(busy["status"], "error", "{busy}");
    assert_eq!(busy["error"]["code"], "idempotency.in_progress", "{busy}");
    assert_eq!(busy["error"]["category"], "transient", "{busy}");
    assert_eq!(busy["error"]["retry"], "same_idempotency_key", "{busy}");

    core.core().test_gates().open("concurrent");
    let first = response_for(&mut a, 100);
    assert_eq!(first["status"], "ok", "{first}");
    assert_eq!(
        first["structured"],
        json!({"gate": "concurrent", "executions": 1})
    );
    // Now the same key replays the stored result.
    let replay = b.tool("test.block", args, Some("k"));
    assert_eq!(replay, first);
}

#[test] // spec: CORE-016, QA-012, ARCH-033
fn client_killed_mid_call_leaves_core_healthy() {
    let env = TestEnv::new();
    let core = core(&env);
    let args = json!({"gate": "g"});

    // 1. Connection A starts a blocked write, then goes away.
    let mut a = connect(&env, json!({}));
    send_call(&mut a, 100, "test.block", args.clone(), "k");
    wait_for_running_row(&env.env.suite_state_db(), "k");
    drop(a);

    // 2. The core still serves others.
    let mut b = connect(&env, json!({}));
    let echo = b.tool("test.echo", json!({"text": "x"}), None);
    assert_eq!(echo["status"], "ok", "{echo}");

    // 3. A's call is still running, and still in flight although its caller has gone.
    let mut c = connect(&env, json!({}));
    let busy = c.tool("test.block", args.clone(), Some("k"));
    assert_eq!(busy["error"]["code"], "idempotency.in_progress", "{busy}");
    let lifecycle = core.core().lifecycle();
    assert_eq!(lifecycle.in_flight(), 1);

    // 4. Open the gate; 5. C's retry gets the stored result of A's call.
    core.core().test_gates().open("g");
    let deadline = Instant::now() + RETRY_FOR;
    let result = loop {
        let outcome = c.tool("test.block", args.clone(), Some("k"));
        if outcome["status"] == "error" && outcome["error"]["code"] == "idempotency.in_progress" {
            assert!(
                Instant::now() < deadline,
                "still in progress after {RETRY_FOR:?}: {outcome}"
            );
            std::thread::sleep(RETRY_EVERY);
            continue;
        }
        break outcome;
    };
    assert_eq!(result["status"], "ok", "{result}");
    assert_eq!(result["structured"], json!({"gate": "g", "executions": 1}));

    // 6. Nothing is left behind: with B and C gone, no connection is counted and no call is
    // in flight, so the core can go idle (ARCH-020).
    drop((b, c));
    wait_until_idle(lifecycle);
}

/// Waits until `lifecycle` counts no connection and no call in flight. The deadline is a hang
/// guard only, never a measurement (QA-031).
fn wait_until_idle(lifecycle: &lil_core::Lifecycle) {
    let deadline = Instant::now() + DEADLINE;
    while lifecycle.connections() != 0 || lifecycle.in_flight() != 0 {
        assert!(
            Instant::now() < deadline,
            "still {} connection(s) and {} call(s) in flight after {DEADLINE:?}",
            lifecycle.connections(),
            lifecycle.in_flight()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test] // spec: ARCH-025, CORE-016
fn oversized_write_result_is_cut_ok_that_replays_and_connection_stays() {
    let env = TestEnv::new();
    let _core = core(&env);
    let mut pipe = connect(&env, json!({}));
    let big = json!({"label": "big", "pad": lil_protocol::MAX_LINE_BYTES});

    // The result of a write would not fit in a line: the work is done, so the caller gets
    // `ok` cut to `structured: {truncated: true}`, never core.bug.
    let first = pipe.tool("test.write", big.clone(), Some("k-big"));
    // (Only the status and structured are printed: a failing result is 4 MiB.)
    assert_eq!(first["status"], "ok", "status: {}", first["status"]);
    assert_eq!(
        first["structured"],
        json!({"truncated": true}),
        "{}",
        first["structured"]
    );
    assert_eq!(first["artifacts"], json!([]));

    // The stored outcome is the cut one: a retry with the same key replays it, byte for byte,
    // and does not run the tool again.
    let replay = pipe.tool("test.write", big, Some("k-big"));
    assert_eq!(replay, first);
    let after = pipe.tool("test.write", json!({"label": "big"}), Some("k-after"));
    assert_eq!(after["status"], "ok", "{after}");
    assert_eq!(
        after["structured"],
        json!({"label": "big", "executions": 2})
    );

    // The connection stayed open throughout.
    let echo = pipe.tool("test.echo", json!({"text": "still open"}), None);
    assert_eq!(echo["status"], "ok", "{echo}");
}

// ---------------------------------------------------------------------------------------------
// The dispatcher built directly, with tools of the test's own (plan 2b hardening).
// ---------------------------------------------------------------------------------------------

/// A session of `caller` in `workspace` (or none).
fn direct_session(
    workspace: Option<lil_core::workspace::WorkspaceRef>,
) -> Arc<lil_core::session::Session> {
    Arc::new(lil_core::session::Session {
        id: "s_1".into(),
        caller: lil_protocol::CallerKind::Cli,
        non_interactive: false,
        workspace,
        capabilities: Vec::new(),
        client_pid: 1,
        profile_id: None,
    })
}

fn call_params(name: &str, args: Value, key: Option<&str>) -> lil_protocol::ToolCallParams {
    let Value::Object(arguments) = args else {
        panic!("arguments must be an object");
    };
    lil_protocol::ToolCallParams {
        name: name.into(),
        arguments,
        idempotency_key: key.map(str::to_string),
        trace_id: None,
    }
}

/// The error code of an outcome, after checking it is an error.
fn code_of(outcome: &lil_protocol::Outcome<lil_protocol::ToolOutput>) -> String {
    match outcome {
        lil_protocol::Outcome::Error { error } => error.code.clone(),
        other => panic!("expected an error, got {other:?}"),
    }
}

/// The idempotency rows of `path` as `(scope, key, state)`, read-only.
fn idem_rows(path: &Path) -> Vec<(String, String, String)> {
    let db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .unwrap_or_else(|e| panic!("cannot open {}: {e}", path.display()));
    let mut stmt = db
        .prepare("SELECT scope, key, state FROM idempotency ORDER BY scope, key")
        .unwrap();
    stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// A dispatcher over `env` with the test tools and `extra`, its state registry (closed when
/// dropped) and its hub.
fn direct(
    env: &TestEnv,
    extra: Vec<Arc<dyn lil_core::tools::Tool>>,
) -> (
    lil_core::tools::Dispatcher,
    ClosesStates,
    Arc<lil_core::workspace::WorkspaceHub>,
) {
    direct_with(
        env,
        extra,
        lil_core::tools::PipelineHooks::plan2(),
        FakeClock::new(),
    )
}

/// [`direct`] with `hooks` and `clock`.
fn direct_with(
    env: &TestEnv,
    extra: Vec<Arc<dyn lil_core::tools::Tool>>,
    hooks: lil_core::tools::PipelineHooks,
    clock: Arc<FakeClock>,
) -> (
    lil_core::tools::Dispatcher,
    ClosesStates,
    Arc<lil_core::workspace::WorkspaceHub>,
) {
    use lil_core::tools::{TestGates, core_registry};
    let states = Arc::new(
        lil_core::state::StateRegistry::open(
            &env.env,
            Arc::new(|what: &str| panic!("unexpected fatal report: {what}")),
        )
        .expect("the suite state.db"),
    );
    let gates = Arc::new(TestGates::new());
    let clock: Arc<dyn lil_platform::Clock> = clock;
    let events = Arc::new(lil_core::events::EventBus::new(clock.clone()));
    let ids: Arc<dyn lil_platform::IdSource> = Arc::new(SeqIds::new());
    let probe: Arc<dyn lil_platform::fs::Probe> = Arc::new(lil_platform::fs::SystemProbe);
    let hub = lil_core::workspace::WorkspaceHub::new(
        env.env.clone(),
        states.clone(),
        events.clone(),
        clock.clone(),
        ids.clone(),
        lil_core::store::FailPoints::none(),
        probe.clone(),
        lil_core::watch::WatchConfig::default(),
    );
    let mut reg = core_registry(
        true,
        &gates,
        &states,
        &hub,
        &env.env,
        &probe,
        Arc::default(),
        &lil_core::tools::AssetServices::unwired(),
    );
    for tool in extra {
        reg.register(tool);
    }
    let lifecycle = lil_core::Lifecycle::new(clock.clone(), lil_core::lifecycle::IDLE_EXIT_AFTER);
    let dispatcher = lil_core::tools::Dispatcher::new(
        reg,
        hooks,
        states.clone(),
        events,
        hub.clone(),
        ids,
        clock,
        lifecycle,
    );
    (dispatcher, ClosesStates(states), hub)
}

/// A direct dispatcher's state registry, closed when this drops. A test binds it after its
/// `TestEnv`, so it drops first: no state database is still open (a running job's task can
/// outlive the test's body) when the env removes its folder.
struct ClosesStates(Arc<lil_core::state::StateRegistry>);

impl std::ops::Deref for ClosesStates {
    type Target = Arc<lil_core::state::StateRegistry>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Drop for ClosesStates {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// `ws` as a resolved workspace: its canonical path without `\\?\`, and its id.
fn ws_ref(ws: &Path) -> lil_core::workspace::WorkspaceRef {
    let canonical = std::fs::canonicalize(ws).expect("canonicalize");
    let text = canonical.to_string_lossy().into_owned();
    lil_core::workspace::WorkspaceRef {
        id: lil_platform::Env::workspace_hash(&canonical),
        path: std::path::PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)),
    }
}

/// A write tool that panics on its first run and succeeds after.
fn panics_once() -> Arc<dyn lil_core::tools::Tool> {
    use std::sync::atomic::{AtomicU64, Ordering};
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    #[serde(deny_unknown_fields)]
    struct NoArgs {}
    #[derive(serde::Serialize, schemars::JsonSchema)]
    struct Runs {
        executions: u64,
    }
    let runs = Arc::new(AtomicU64::new(0));
    lil_core::tools::typed_tool(
        "rec.panic_write",
        "A write that panics on its first run.",
        lil_protocol::EffectClass::Write,
        "test",
        move |_ctx, _args: NoArgs| {
            let executions = runs.fetch_add(1, Ordering::SeqCst) + 1;
            Box::pin(async move {
                assert!(executions > 1, "rec.panic_write panics on its first run");
                Ok((Runs { executions }, format!("run {executions}")))
            })
        },
    )
}

#[tokio::test] // spec: QA-012, CORE-016, ARCH-060
async fn write_tool_panic_is_core_bug_and_releases_the_key() {
    let env = TestEnv::new();
    let (dispatcher, _states, _hub) = direct(&env, vec![panics_once()]);
    let first = dispatcher
        .call(
            direct_session(None),
            call_params("rec.panic_write", json!({}), Some("k")),
        )
        .await;
    assert_eq!(code_of(&first), "core.bug");
    let lil_protocol::Outcome::Error { error } = &first else {
        unreachable!()
    };
    let detail = error.detail.as_ref().expect("the panic text as detail");
    assert!(detail.untrusted, "{detail:?}");
    assert!(
        detail.text.contains("panics on its first run"),
        "{detail:?}"
    );
    assert!(
        idem_rows(&env.env.suite_state_db()).is_empty(),
        "the key was kept after a panic"
    );
    // The key was released: the retry runs the tool again.
    let retry = dispatcher
        .call(
            direct_session(None),
            call_params("rec.panic_write", json!({}), Some("k")),
        )
        .await;
    let lil_protocol::Outcome::Ok(output) = &retry else {
        panic!("the retry runs: {retry:?}");
    };
    assert_eq!(output.structured, json!({"executions": 2}));
}

#[tokio::test] // spec: CORE-016, QA-012
async fn state_errors_map_to_state_unavailable() {
    // A workspace whose state.db is from a newer version can't be opened: its calls get
    // `state.unavailable`, and the file is untouched.
    let env = TestEnv::new();
    let ws_path = env.make_workspace("newer");
    env.register_workspace(&ws_path, true);
    let ws = ws_ref(&ws_path);
    let db = env
        .env
        .workspace_local_dir(&ws.path)
        .unwrap()
        .join("state.db");
    env.write_state_db_version(&db, 99, true);
    let before = lil_testkit::sha256_file(&db);
    let (dispatcher, states, _hub) = direct(&env, Vec::new());
    for (tool, args, key) in [
        ("test.echo", json!({"text": "x"}), None),
        ("test.write", json!({"label": "w"}), Some("k-ws")),
    ] {
        let out = dispatcher
            .call(
                direct_session(Some(ws.clone())),
                call_params(tool, args, key),
            )
            .await;
        assert_eq!(code_of(&out), "state.unavailable", "{tool}");
    }
    assert_eq!(
        lil_testkit::sha256_file(&db),
        before,
        "the newer state.db changed"
    );

    // A closed registry: every database call fails (ActorGone).
    let states_closing = states.clone();
    tokio::task::spawn_blocking(move || states_closing.close())
        .await
        .unwrap();
    let out = dispatcher
        .call(
            direct_session(None),
            call_params("test.write", json!({"label": "s"}), Some("k")),
        )
        .await;
    assert_eq!(code_of(&out), "state.unavailable");
    let lil_protocol::Outcome::Error { error } = &out else {
        unreachable!()
    };
    assert_eq!(error.category, lil_protocol::ErrorCategory::Transient);
    assert_eq!(error.retry, lil_protocol::RetryPolicy::SameIdempotencyKey);
}

/// A read tool that needs the session's workspace and returns its folder.
fn needs_workspace() -> Arc<dyn lil_core::tools::Tool> {
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    #[serde(deny_unknown_fields)]
    struct NoArgs {}
    #[derive(serde::Serialize, schemars::JsonSchema)]
    struct Folder {
        path: String,
        read_only: bool,
    }
    lil_core::tools::typed_tool(
        "rec.needs_workspace",
        "A read that needs the session's workspace.",
        lil_protocol::EffectClass::Read,
        "test",
        |ctx, _args: NoArgs| {
            Box::pin(async move {
                let open = ctx.workspace()?;
                let folder = Folder {
                    path: open.ws.path.display().to_string(),
                    read_only: open.access == lil_core::workspace::Access::ReadOnly,
                };
                Ok((folder, "found the workspace".to_string()))
            })
        },
    )
}

#[tokio::test] // spec: ARCH-028, CORE-016
async fn read_only_workspace_refuses_writes_before_idempotency() {
    // Two cores whose local folder for the workspace is one folder (two channels share
    // `<volume>\.lilith-local\<hash>\` for a workspace on another volume, ARCH-097; the
    // harness guard keeps tests out of those folders, so both dispatchers here are on one
    // env). The second core's `state.db` connection is read-only, so an `idem_begin` there
    // would fail with `state.unavailable`: the refusal must come first.
    let a = TestEnv::new();
    let ws_path = a.make_workspace("shared");
    a.register_workspace(&ws_path, true);
    let ws = ws_ref(&ws_path);
    let db = a
        .env
        .workspace_local_dir(&ws.path)
        .unwrap()
        .join("state.db");

    let (first, _states_a, hub_a) = direct(&a, Vec::new());
    let open = hub_a.open(&ws).await.unwrap();
    assert_eq!(open.access, lil_core::workspace::Access::ReadWrite);
    let ok = first
        .call(
            direct_session(Some(ws.clone())),
            call_params("test.write", json!({"label": "a"}), Some("k-a")),
        )
        .await;
    assert!(matches!(ok, lil_protocol::Outcome::Ok(_)), "{ok:?}");
    let rows_before = idem_rows(&db);

    let (second, _states_b, _hub_b) = direct(&a, vec![needs_workspace()]);
    for (tool, args) in [
        ("test.write", json!({"label": "b"})),
        (
            "test.store_write",
            json!({"path": "notes/b.txt", "text": "b", "expect": "new"}),
        ),
        ("test.destructive", json!({})),
    ] {
        let out = second
            .call(
                direct_session(Some(ws.clone())),
                call_params(tool, args, Some("k-b")),
            )
            .await;
        assert_eq!(code_of(&out), "workspace.read_only", "{tool}");
        let lil_protocol::Outcome::Error { error } = &out else {
            unreachable!()
        };
        assert_eq!(error.category, lil_protocol::ErrorCategory::UserFixable);
    }
    assert_eq!(
        idem_rows(&db),
        rows_before,
        "no idempotency row was touched"
    );
    assert!(!ws.path.join("notes").exists());
    // Reads still work there.
    let read = second
        .call(
            direct_session(Some(ws.clone())),
            call_params("rec.needs_workspace", json!({}), None),
        )
        .await;
    let lil_protocol::Outcome::Ok(output) = &read else {
        panic!("a read works on a read-only workspace: {read:?}");
    };
    assert_eq!(output.structured["read_only"], true);
}

#[tokio::test] // spec: ARCH-090, QA-003
async fn default_switch_makes_old_sessions_unsupported() {
    let env = TestEnv::new();
    let (old_path, new_path) = (env.make_workspace("old"), env.make_workspace("new"));
    env.register_workspace(&old_path, true);
    env.register_workspace(&new_path, false);
    let (old, new) = (ws_ref(&old_path), ws_ref(&new_path));
    let (dispatcher, _states, hub) = direct(&env, vec![needs_workspace()]);
    assert_eq!(hub.default_id().as_deref(), Some(old.id.as_str()));
    let before = dispatcher
        .call(
            direct_session(Some(old.clone())),
            call_params("rec.needs_workspace", json!({}), None),
        )
        .await;
    assert!(matches!(before, lil_protocol::Outcome::Ok(_)), "{before:?}");

    // The default switches (as `workspace.set_default` does): the old session is refused,
    // with the way back.
    env.register_workspace(&new_path, true);
    hub.refresh_default();
    assert_eq!(hub.default_id().as_deref(), Some(new.id.as_str()));
    for (tool, args, key) in [
        ("rec.needs_workspace", json!({}), None),
        ("test.write", json!({"label": "x"}), Some("k-old")),
    ] {
        let out = dispatcher
            .call(
                direct_session(Some(old.clone())),
                call_params(tool, args, key),
            )
            .await;
        assert_eq!(code_of(&out), "workspace.unsupported", "{tool}");
        let lil_protocol::Outcome::Error { error } = &out else {
            unreachable!()
        };
        assert!(
            error.message.contains("lil workspace use"),
            "{}",
            error.message
        );
        let fix = error.fix.as_ref().expect("a fix");
        assert_eq!(fix.ui_action.id, "workspace.set_default");
    }
    // A session in the new default works.
    let after = dispatcher
        .call(
            direct_session(Some(new.clone())),
            call_params("rec.needs_workspace", json!({}), None),
        )
        .await;
    assert!(matches!(after, lil_protocol::Outcome::Ok(_)), "{after:?}");
}

#[tokio::test] // spec: QA-005, CORE-016
async fn no_workspace_tool_gets_workspace_required() {
    let env = TestEnv::new();
    let ws_path = env.make_workspace("alpha");
    env.register_workspace(&ws_path, true);
    let (dispatcher, _states, _hub) = direct(&env, vec![needs_workspace()]);
    let out = dispatcher
        .call(
            direct_session(None),
            call_params("rec.needs_workspace", json!({}), None),
        )
        .await;
    assert_eq!(code_of(&out), "workspace.required");
    let lil_protocol::Outcome::Error { error } = &out else {
        unreachable!()
    };
    assert_eq!(error.category, lil_protocol::ErrorCategory::UserFixable);
    assert_eq!(error.retry, lil_protocol::RetryPolicy::AfterResolve);
    // The test-channel store tools need one too.
    let out = dispatcher
        .call(
            direct_session(None),
            call_params(
                "test.store_write",
                json!({"path": "a.txt", "text": "a", "expect": "new"}),
                Some("k"),
            ),
        )
        .await;
    assert_eq!(code_of(&out), "workspace.required");

    let ws = ws_ref(&ws_path);
    let found = dispatcher
        .call(
            direct_session(Some(ws.clone())),
            call_params("rec.needs_workspace", json!({}), None),
        )
        .await;
    let lil_protocol::Outcome::Ok(output) = &found else {
        panic!("{found:?}");
    };
    assert_eq!(output.structured["path"], ws.path.display().to_string());
    assert_eq!(output.structured["read_only"], false);
}

// ---------------------------------------------------------------------------------------------
// `job.retry` and confirmations (CORE-146, ARCH-052, ruling P3-R21).
// ---------------------------------------------------------------------------------------------

/// A `destructive` tool that submits a `test.job` job with its arguments
/// (`{lane: "cpu", fail?}`).
fn destructive_job_tool() -> Arc<dyn lil_core::tools::Tool> {
    #[derive(serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
    #[serde(deny_unknown_fields)]
    struct JobArgs {
        lane: String,
        #[serde(default)]
        fail: Option<String>,
    }
    #[derive(serde::Serialize, schemars::JsonSchema)]
    struct Submitted {
        job: lil_core::jobs::JobSummary,
    }
    lil_core::tools::typed_tool(
        "x.destructive_job",
        "A destructive tool that submits a test.job job.",
        lil_protocol::EffectClass::Destructive,
        "test",
        |ctx, args: JobArgs| {
            Box::pin(async move {
                let spec = lil_core::jobs::JobSpec {
                    kind: lil_core::tools::TEST_JOB_KIND,
                    lane: lil_core::jobs::Lane::Cpu,
                    priority: lil_core::jobs::Priority::for_caller(&ctx.session.caller, false),
                    module: "test".into(),
                    args: serde_json::to_value(&args).unwrap(),
                    project: None,
                    asset_id: None,
                    doc_id: None,
                    expected_secs: 10,
                    expected_output_bytes: 0,
                    vram_need_mib: None,
                    engine: None,
                    group: None,
                    external_side_effects: false,
                };
                let job = ctx.jobs.submit(&ctx.job_caller(), spec).await?;
                Ok((Submitted { job }, "submitted".to_string()))
            })
        },
    )
}

/// A dispatcher over `env` with the test tools, `x.destructive_job`, the `test.job` handler
/// and the confirm stage of a [`lil_core::confirm::Confirm`] (no app connected yet), and its
/// state registry.
fn confirming(
    env: &TestEnv,
) -> (
    lil_core::tools::Dispatcher,
    Arc<lil_core::confirm::Confirm>,
    ClosesStates,
) {
    use lil_core::confirm::{
        AgentConfirm, Confirm, McpConfirmation, NoNotificationPath, UiPresence,
    };
    use lil_core::tools::{PipelineHooks, TestGates, TestJobHandler, core_registry};
    let states = Arc::new(
        lil_core::state::StateRegistry::open(
            &env.env,
            Arc::new(|what: &str| panic!("unexpected fatal report: {what}")),
        )
        .expect("the suite state.db"),
    );
    let gates = Arc::new(TestGates::new());
    let clock: Arc<dyn lil_platform::Clock> = FakeClock::new();
    let events = Arc::new(lil_core::events::EventBus::new(clock.clone()));
    let ids: Arc<dyn lil_platform::IdSource> = Arc::new(SeqIds::new());
    let probe: Arc<dyn lil_platform::fs::Probe> = Arc::new(lil_platform::fs::SystemProbe);
    let hub = lil_core::workspace::WorkspaceHub::new(
        env.env.clone(),
        states.clone(),
        events.clone(),
        clock.clone(),
        ids.clone(),
        lil_core::store::FailPoints::none(),
        probe.clone(),
        lil_core::watch::WatchConfig::default(),
    );
    let mut reg = core_registry(
        true,
        &gates,
        &states,
        &hub,
        &env.env,
        &probe,
        Arc::default(),
        &lil_core::tools::AssetServices::unwired(),
    );
    reg.register(destructive_job_tool());
    let confirm = Confirm::new(
        states.clone(),
        events.clone(),
        clock.clone(),
        ids.clone(),
        UiPresence::new(),
        Arc::new(NoNotificationPath),
        Duration::from_secs(30 * 60),
        McpConfirmation::Core,
        lil_core::store::FailPoints::none(),
    );
    let hooks = PipelineHooks {
        confirm: AgentConfirm::new(confirm.clone()),
        ..PipelineHooks::plan2()
    };
    let lifecycle = lil_core::Lifecycle::new(clock.clone(), lil_core::lifecycle::IDLE_EXIT_AFTER);
    let dispatcher = lil_core::tools::Dispatcher::new(
        reg,
        hooks,
        states.clone(),
        events,
        hub,
        ids,
        clock,
        lifecycle,
    );
    dispatcher
        .jobs()
        .register(Arc::new(TestJobHandler::new(gates)));
    (dispatcher, confirm, ClosesStates(states))
}

fn ui_session() -> Arc<lil_core::session::Session> {
    Arc::new(lil_core::session::Session {
        id: "s_app".into(),
        caller: lil_protocol::CallerKind::Ui("test".into()),
        non_interactive: false,
        workspace: None,
        capabilities: lil_protocol::CAPABILITIES
            .iter()
            .map(|c| (*c).to_string())
            .collect(),
        client_pid: 1,
        profile_id: None,
    })
}

/// The structured result of an `ok` outcome.
fn ok_of(outcome: &lil_protocol::Outcome<lil_protocol::ToolOutput>) -> Value {
    match outcome {
        lil_protocol::Outcome::Ok(out) => out.structured.clone(),
        other => panic!("expected ok, got {other:?}"),
    }
}

/// The pending confirmation of an outcome.
fn pending_of(
    outcome: &lil_protocol::Outcome<lil_protocol::ToolOutput>,
) -> lil_protocol::PendingConfirmation {
    match outcome {
        lil_protocol::Outcome::PendingConfirmation(p) => p.clone(),
        other => panic!("expected pending_confirmation, got {other:?}"),
    }
}

async fn approve(confirm: &lil_core::confirm::Confirm, id: &str) {
    confirm
        .answer(
            &ui_session(),
            lil_protocol::app::ConfirmationAnswerParams {
                confirmation_id: id.into(),
                answer: lil_protocol::app::Answer::Approve,
                toast_token: None,
                cap: None,
            },
        )
        .await
        .expect("the app approves");
}

/// Waits (failure deadline 30 s) until job `id` ends: its summary.
async fn job_done(d: &lil_core::tools::Dispatcher, id: &str) -> Value {
    let out = d
        .call(
            direct_session(None),
            call_params("job.wait", json!({"job_id": id, "timeout_s": 30}), None),
        )
        .await;
    let waited = ok_of(&out);
    assert_eq!(waited["done"], true, "{waited}");
    waited["job"].clone()
}

async fn job_count(d: &lil_core::tools::Dispatcher) -> usize {
    let out = d
        .call(
            direct_session(None),
            call_params("jobs.list", json!({}), None),
        )
        .await;
    ok_of(&out)["jobs"].as_array().unwrap().len()
}

#[tokio::test] // spec: CORE-146, ARCH-052, ARCH-055, QA-016
async fn job_retry_of_a_confirm_tool_is_pending_and_runs_once() {
    let env = TestEnv::new();
    let (d, confirm, _states) = confirming(&env);
    let made = d
        .call(
            ui_session(),
            call_params(
                "x.destructive_job",
                json!({"lane": "cpu", "fail": "final"}),
                Some("make"),
            ),
        )
        .await;
    let id = ok_of(&made)["job"]["job_id"].as_str().unwrap().to_string();
    assert_eq!(job_done(&d, &id).await["status"], "failed");
    let jobs = job_count(&d).await;
    let retry = |key: &str| call_params("job.retry", json!({"job_id": id}), Some(key));

    // No app: the agent's retry can't be confirmed.
    let out = d.call(direct_session(None), retry("no-app")).await;
    assert_eq!(code_of(&out), "confirm.unavailable");

    // With an app, the retry call itself waits; again with its token, the same.
    confirm.presence().opened();
    let p = pending_of(&d.call(direct_session(None), retry("r")).await);
    assert_eq!(p.retry_token, "r");
    assert_eq!(
        pending_of(&d.call(direct_session(None), retry("r")).await),
        p
    );
    let shown = confirm
        .list(lil_core::confirm::ListState::Pending, 10)
        .await
        .unwrap();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].tool, "x.destructive_job", "you see the job's tool");
    assert_eq!(shown[0].arguments, json!({"lane": "cpu", "fail": "final"}));
    assert_eq!(job_count(&d).await, jobs, "nothing ran yet");

    // Approved: the same call submits exactly one new job, with `retry_of`.
    approve(&confirm, &p.confirmation_id).await;
    let out = d.call(direct_session(None), retry("r")).await;
    let retried = ok_of(&out);
    assert_eq!(retried["retry_of"], id.as_str(), "{retried}");
    assert_eq!(retried["job"]["retry_of"], id.as_str(), "{retried}");
    let replay = d.call(direct_session(None), retry("r")).await;
    assert_eq!(replay, out, "the stored outcome");
    assert_eq!(job_count(&d).await, jobs + 1, "exactly one new job");
    let again = retried["job"]["job_id"].as_str().unwrap();
    assert_eq!(job_done(&d, again).await["status"], "failed");
}

#[tokio::test] // spec: CORE-128, CORE-146, ARCH-052
async fn job_retry_of_an_interrupted_job_with_side_effects_needs_a_confirmation() {
    let env = TestEnv::new();
    let (d, confirm, _states) = confirming(&env);
    let mut ids = Vec::new();
    // A job is retried once (Appendix G): the third is yours to retry.
    for (n, external) in [false, true, true].into_iter().enumerate() {
        let made = d
            .call(
                ui_session(),
                call_params(
                    "test.job",
                    json!({"lane": "cpu", "fail": "final", "external_side_effects": external}),
                    Some(&format!("make-{n}")),
                ),
            )
            .await;
        let id = ok_of(&made)["job"]["job_id"].as_str().unwrap().to_string();
        assert_eq!(job_done(&d, &id).await["status"], "failed");
        ids.push(id);
    }
    // Both as an interrupted job is left (CORE-128): failed, substatus `interrupted`.
    let db = Connection::open(env.env.suite_state_db()).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    for id in &ids {
        db.execute(
            "UPDATE jobs SET substatus = 'interrupted' WHERE job_id = ?1",
            [id],
        )
        .unwrap();
    }
    drop(db);
    let retry = |id: &str, key: &str| call_params("job.retry", json!({"job_id": id}), Some(key));
    // A local job's retry is an agent's write: it runs.
    let plain = d.call(direct_session(None), retry(&ids[0], "plain")).await;
    assert_eq!(ok_of(&plain)["retry_of"], ids[0].as_str());
    // One that may have run elsewhere (P3-R21) waits for you, or can't be confirmed.
    let out = d.call(direct_session(None), retry(&ids[1], "no-app")).await;
    assert_eq!(code_of(&out), "confirm.unavailable");
    confirm.presence().opened();
    let p = pending_of(&d.call(direct_session(None), retry(&ids[1], "r")).await);
    approve(&confirm, &p.confirmation_id).await;
    let out = d.call(direct_session(None), retry(&ids[1], "r")).await;
    assert_eq!(ok_of(&out)["retry_of"], ids[1].as_str());
    // Yours never asks.
    let yours = d.call(ui_session(), retry(&ids[2], "yours")).await;
    assert_eq!(ok_of(&yours)["retry_of"], ids[2].as_str());
    // A job retried already is never retried again, by anyone.
    let again = d.call(ui_session(), retry(&ids[1], "again")).await;
    assert_eq!(code_of(&again), "job.not_retryable");
}

/// An `app/*` method's error outcome is one of the core's recent errors, as a tool call's is,
/// with the method as its tool (APP-041; Appendix G "Connections").
#[test] // spec: APP-041, QA-083
fn app_method_errors_are_recent_errors() {
    let env = TestEnv::new();
    let _core = core(&env);
    let mut pipe = connect(&env, json!({}));
    let refused = pipe.call("app/caps.set", json!({"monthly": "5"}));
    assert_eq!(
        refused["result"]["error"]["code"], "caller.not_allowed",
        "{refused}"
    );
    let recent = pipe.tool("diagnostics.recent", json!({}), None);
    assert_eq!(recent["status"], "ok", "{recent}");
    let errors = recent["structured"]["errors"].as_array().expect("errors");
    let row = errors
        .iter()
        .find(|e| e["code"] == "caller.not_allowed")
        .unwrap_or_else(|| panic!("the app/* error is not a recent error: {recent}"));
    assert_eq!(row["last_tool"], "app/caps.set", "{row}");
}

// ---------------------------------------------------------------------------------------------
// Spans (QA-107, PDF-R5; Appendix M "Spans").
// ---------------------------------------------------------------------------------------------

/// A client of `events` subscribed to the `diagnostics` topic: what it receives.
async fn diagnostics_feed(
    events: &lil_core::events::EventBus,
) -> tokio::sync::mpsc::Receiver<String> {
    let (tx, rx) = tokio::sync::mpsc::channel::<String>(64);
    events.attach(7, tx);
    events
        .subscribe(
            7,
            &["diagnostics".to_string()],
            &std::collections::BTreeMap::new(),
        )
        .await;
    rx
}

/// The next `diagnostics` event `rx` receives (failure deadline 30 s), as `(data, span)`.
async fn next_diagnostic(rx: &mut tokio::sync::mpsc::Receiver<String>) -> (Value, Value) {
    let line = tokio::time::timeout(DEADLINE, rx.recv())
        .await
        .expect("an event in time")
        .expect("the bus is open");
    let message: Value = serde_json::from_str(&line).unwrap();
    let params = &message["params"];
    (params["data"].clone(), params["span"].clone())
}

/// The `diagnostics` events before the `error` of a call of an unknown tool, made now: the
/// bus delivers in order, so these are all that was published before it.
async fn before_a_marker(
    d: &lil_core::tools::Dispatcher,
    rx: &mut tokio::sync::mpsc::Receiver<String>,
) -> Vec<Value> {
    let out = d
        .call(
            direct_session(None),
            call_params("no.marker", json!({}), None),
        )
        .await;
    assert_eq!(code_of(&out), "tool.unknown");
    let mut before = Vec::new();
    loop {
        let (data, _) = next_diagnostic(rx).await;
        if data["kind"] == "error" && data["tool"] == "no.marker" {
            return before;
        }
        before.push(data);
    }
}

/// `d`'s error sink: the core's diagnostics, over `env`. Its store closes when the returned
/// guard drops (bound after the `TestEnv`, as [`ClosesStates`] is).
fn wire_diagnostics(env: &TestEnv, d: &lil_core::tools::Dispatcher) -> ClosesStore {
    use lil_core::diagnostics::{Diagnostics, DiagnosticsSources, STORE_FILE, Store};
    let clock: Arc<dyn lil_platform::Clock> = FakeClock::new();
    let diagnostics = Diagnostics::new(
        env.env.clone(),
        clock.clone(),
        d.events().clone(),
        DiagnosticsSources::default(),
        Store::open(&env.env.local_dir().join(STORE_FILE), clock),
    );
    d.set_error_sink(diagnostics.clone());
    ClosesStore(diagnostics)
}

/// Closes the diagnostics' store when it drops ([`wire_diagnostics`]).
struct ClosesStore(Arc<lil_core::diagnostics::Diagnostics>);

impl Drop for ClosesStore {
    fn drop(&mut self) {
        self.0.store().close();
    }
}

/// A read that waits `secs` seconds and does not wait by design.
fn sleeps() -> Arc<dyn lil_core::tools::Tool> {
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    #[serde(deny_unknown_fields)]
    struct Secs {
        secs: u64,
    }
    #[derive(serde::Serialize, schemars::JsonSchema)]
    struct Nothing {}
    lil_core::tools::typed_tool(
        "rec.sleep",
        "A read that sleeps.",
        lil_protocol::EffectClass::Read,
        "test",
        |_ctx, args: Secs| {
            Box::pin(async move {
                tokio::time::sleep(Duration::from_secs(args.secs)).await;
                Ok((Nothing {}, "slept".to_string()))
            })
        },
    )
}

/// Makes the call `params`, during which the fake clock moves on by `by`. A call opens its span
/// at its start, before its first await, and runs its pipeline in a task of its own, which a
/// current-thread test runtime doesn't run until the test awaits. So after one poll the span
/// is open and nothing has run in it, and the advance falls inside the span alone, however
/// slow the machine is.
async fn call_lasting(
    d: &lil_core::tools::Dispatcher,
    params: lil_protocol::ToolCallParams,
    clock: &FakeClock,
    by: Duration,
) -> lil_protocol::Outcome<lil_protocol::ToolOutput> {
    use std::task::Poll;
    let mut call = std::pin::pin!(d.call(direct_session(None), params));
    let first = std::future::poll_fn(|cx| Poll::Ready(call.as_mut().poll(cx))).await;
    assert!(
        first.is_pending(),
        "the call ended before it was polled again"
    );
    clock.advance(by);
    call.await
}

/// `job.wait` waits by design: past the 5 s budget of a tool call it publishes no
/// `slow_operation`, where a call that doesn't wait by design does. Only the fake clock
/// decides how long a call took ([`call_lasting`]).
#[tokio::test] // spec: QA-107
async fn a_job_wait_past_the_budget_publishes_no_slow_operation() {
    use lil_core::tools::{TestGates, TestJobHandler};
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, _states, _hub) = direct_with(
        &env,
        vec![sleeps()],
        lil_core::tools::PipelineHooks::plan2(),
        clock.clone(),
    );
    d.jobs()
        .register(Arc::new(TestJobHandler::new(Arc::new(TestGates::new()))));
    let _diagnostics = wire_diagnostics(&env, &d);
    let mut feed = diagnostics_feed(d.events()).await;
    let watchdog = tokio::spawn(lil_core::events::span::watch_span_budgets(
        d.events().clone(),
    ));
    // Each long call below takes 40 s on the fake clock, well past the 5 s budget; every
    // other call takes none.
    let long = Duration::from_secs(40);
    let made = d
        .call(
            direct_session(None),
            call_params(
                "test.job",
                json!({"lane": "cpu", "gated": true}),
                Some("job"),
            ),
        )
        .await;
    let id = ok_of(&made)["job"]["job_id"].as_str().unwrap().to_string();
    let waited = call_lasting(
        &d,
        call_params("job.wait", json!({"job_id": id, "timeout_s": 1}), None),
        &clock,
        long,
    )
    .await;
    assert_eq!(ok_of(&waited)["done"], false, "the gated job still runs");
    let before = before_a_marker(&d, &mut feed).await;
    assert!(before.is_empty(), "job.wait has no budget: {before:?}");

    // The control: a call that doesn't wait by design, as long, reports once.
    let slept = call_lasting(
        &d,
        call_params("rec.sleep", json!({"secs": 0}), None),
        &clock,
        long,
    )
    .await;
    ok_of(&slept);
    let (data, span) = next_diagnostic(&mut feed).await;
    assert_eq!(data["kind"], "slow_operation", "{data}");
    assert_eq!(data["span_kind"], "server", "{data}");
    assert_eq!(
        data["span"], span["id"],
        "published in its own span: {span}"
    );
    let before = before_a_marker(&d, &mut feed).await;
    assert!(before.is_empty(), "once: {before:?}");
    watchdog.abort();
    let cancelled = d
        .call(
            direct_session(None),
            call_params("job.cancel", json!({"job_id": id}), Some("cancel")),
        )
        .await;
    ok_of(&cancelled);
    assert_eq!(job_done(&d, &id).await["status"], "cancelled");
}

/// Estimates every call by panicking: the pipeline itself panics, outside the tool.
struct PanickingEstimate;

impl lil_core::tools::EstimateStage for PanickingEstimate {
    fn estimate(
        &self,
        _d: &lil_protocol::ToolDescriptor,
        _args: &Value,
        _s: &lil_core::tools::Settings,
    ) -> lil_core::tools::Estimate {
        panic!("the estimate stage panicked")
    }
}

/// A call's final status reaches its error event: a failed call's `error` and a panicked
/// tool's or pipeline's `core.bug` are published in the call's span, ended `error`.
#[tokio::test] // spec: QA-107, QA-012
async fn a_failed_or_panicked_calls_error_event_carries_its_span_ended_error() {
    let env = TestEnv::new();
    let (d, _states, _hub) = direct(&env, Vec::new());
    let _diagnostics = wire_diagnostics(&env, &d);
    let mut feed = diagnostics_feed(d.events()).await;
    for (tool, code) in [("no.such_tool", "tool.unknown"), ("test.panic", "core.bug")] {
        let out = d
            .call(direct_session(None), call_params(tool, json!({}), None))
            .await;
        assert_eq!(code_of(&out), code);
        let (data, span) = next_diagnostic(&mut feed).await;
        assert_eq!(
            (&data["kind"], &data["code"]),
            (&json!("error"), &json!(code))
        );
        assert_eq!(span["kind"], "server", "{span}");
        assert_eq!(span["status"], "error", "{span}");
    }
    drop(d);

    // The pipeline itself panics (its estimate stage): the same, from the dispatcher's own
    // catch.
    let hooks = lil_core::tools::PipelineHooks {
        estimate: Arc::new(PanickingEstimate),
        ..lil_core::tools::PipelineHooks::plan2()
    };
    let (d, _states, _hub) = direct_with(&env, Vec::new(), hooks, FakeClock::new());
    let _diagnostics = wire_diagnostics(&env, &d);
    let mut feed = diagnostics_feed(d.events()).await;
    let out = d
        .call(
            direct_session(None),
            call_params("test.echo", json!({"text": "x"}), None),
        )
        .await;
    assert_eq!(code_of(&out), "core.bug");
    let (data, span) = next_diagnostic(&mut feed).await;
    assert_eq!(data["code"], "core.bug", "{data}");
    assert_eq!(span["kind"], "server", "{span}");
    assert_eq!(span["status"], "error", "{span}");
}
