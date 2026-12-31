//! Diagnostics (ARCH-117–122, QA-082–085; P4a-R19, P4a-R20; Appendix G "Diagnostics"): the
//! redaction (scrub-word keys, Claude Code profile labels, e-mail addresses, Credential Manager
//! targets, Deny URL tokens, the profile folder and the computer name), recent errors by code,
//! the `diagnostics` topic, and a bundle run that opens no socket. The redactor is driven
//! directly with hostile fixtures; a job's failure, the refused and failed reads and the bundle
//! run go through a real test-channel core. What a bundle holds is `diagnostics_bundle.rs`'s.

mod common;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use common::diagnostics::{bundle, path_of, session_in as session, store_path, wait_done};
use lil_core::diagnostics::{
    DIAGNOSTICS_MODULE, DIAGNOSTICS_TOPIC, Diagnostics, DiagnosticsSources, RECENT_CAPACITY,
    Redactor, STORE_FILE, Store, register_diagnostics_tools,
};
use lil_core::events::EventBus;
use lil_core::tools::Registry;
use lil_platform::Clock;
use lil_protocol::EffectClass;
use lil_testkit::files::write_file;
use lil_testkit::{CoreFixture, FakeClock, TestEnv};
use serde_json::{Value, json};

/// A failure deadline only, never a measurement (QA-031).
const DEADLINE: Duration = Duration::from_secs(60);

// ---------------------------------------------------------------------------------------------
// The redactor.
// ---------------------------------------------------------------------------------------------

fn redactor(labels: &[&str]) -> Redactor {
    Redactor {
        labels: labels.iter().map(|l| (*l).to_string()).collect(),
        ..Redactor::default()
    }
}

#[test] // spec: ARCH-121, QA-084
fn redaction_covers_scrub_words_labels_emails_and_targets() {
    let r = redactor(&["Night Shift Profile", "Quote \"Me\" \\ Back"]);
    // A target under the suite's name before the rename.
    let legacy = format!("{}-dev/old", lil_platform::names::LEGACY_APP_NAME);
    let legacy_line = format!("and lilith-test-abc/name, {legacy}");
    let secrets = [
        "sk-live-0001",
        "tok-0002",
        "hunter2-0003",
        "bearer-0004",
        "query-0005",
        "nested-0006",
        "passwd-0007",
        "cred-0008",
        "esc-0009",
        "Night Shift Profile",
        "Quote",
        "first.last+tag@mail.example.org",
        "x@y.test",
        "providers/openai",
        "github/agent-token",
        "lilith-test-abc/name",
        legacy.as_str(),
    ];
    let hostile = [
        "API_KEY=sk-live-0001 and more",
        r#"{"fields":{"message":"call","auth_token":"tok-0002","trace_id":"t_1"}}"#,
        "password: hunter2-0003",
        "Authorization: Bearer bearer-0004",
        "GET /x?apiKey=query-0005&page=2",
        r#"{"credentials":{"user":"u","pass":"nested-0006"},"kept":"yes"}"#,
        "PASSWD = 'passwd-0007'",
        "my_credential=cred-0008;",
        r#"{"fields":{"message":"saw \"secret\":\"esc-0009\" in it"}}"#,
        "the profile Night Shift Profile is busy",
        r#"{"label":"Quote \"Me\" \\ Back"}"#,
        "mail first.last+tag@mail.example.org or x@y.test now",
        r"read LILITH/providers/openai and LILITH-dev/github/agent-token",
        legacy_line.as_str(),
    ]
    .join("\n");
    let (out, n) = r.text(&hostile);
    for secret in secrets {
        assert!(!out.contains(secret), "{secret:?} is still in:\n{out}");
    }
    assert!(n >= 17, "{n} redactions:\n{out}");
    // What isn't secret stays, and the JSON lines stay JSON.
    for kept in [
        "and more",
        r#""trace_id":"t_1""#,
        "page=2",
        r#""kept":"yes""#,
        "is busy",
        "mail ",
        " now",
    ] {
        assert!(out.contains(kept), "{kept:?} is gone:\n{out}");
    }
    for line in out.lines().filter(|l| l.starts_with('{')) {
        serde_json::from_str::<Value>(line).unwrap_or_else(|e| panic!("{e}: {line}"));
    }

    // Rust paths and source locations are not keys.
    let (same, none) = r.text(r"at crates\lil-platform\src\credentials.rs:120:5 in lil_platform::credentials::check_target");
    assert_eq!(none, 0, "{same}");
    assert!(same.contains("credentials.rs:120:5"), "{same}");

    // Exactly one replacement each.
    assert_eq!(r.text("token=abc").1, 1);
    assert_eq!(r.text("token=<redacted>").1, 0, "nothing is redacted twice");
    assert_eq!(r.text("x@y.test").0, "<redacted>");

    // suite.toml: values under a scrub-word key or table, the profile labels, and anything in
    // comments and keys.
    let doc = r#"# set up by owner@example.com
default_workspace = 'C:\w'

[providers.openai]
api_key = "sk-toml-0010"
model = "m"

[auth]
user = "toml-user-0011"
deep = { inner = "toml-inner-0012" }

[[claude_code.profiles]]
id = "p_1"
label = "Toml Label 0013"
config_dir = 'C:\c'

[accounts]
"who@example.org" = 1
"#;
    let (toml_out, toml_n) = r.toml(doc);
    for secret in [
        "owner@example.com",
        "sk-toml-0010",
        "toml-user-0011",
        "toml-inner-0012",
        "Toml Label 0013",
        "who@example.org",
    ] {
        assert!(
            !toml_out.contains(secret),
            "{secret:?} is still in:\n{toml_out}"
        );
    }
    // api_key, [auth], the label, the comment's and the key's addresses.
    assert!(toml_n >= 5, "{toml_n}:\n{toml_out}");
    let parsed: toml::Table = toml_out
        .parse()
        .unwrap_or_else(|e| panic!("the redacted suite.toml is not TOML ({e}):\n{toml_out}"));
    assert_eq!(parsed["providers"]["openai"]["model"].as_str(), Some("m"));
    assert_eq!(
        parsed["claude_code"]["profiles"][0]["id"].as_str(),
        Some("p_1")
    );
    assert_eq!(parsed["default_workspace"].as_str(), Some(r"C:\w"));

    // A suite.toml that doesn't parse is still redacted, line by line.
    let broken = "[auth]\nuser = \"broken-0014\"\n[[claude_code.profiles]]\nlabel = \"Broken Label 0015\"\nthis is = not toml = at all\n";
    let (broken_out, _) = r.toml(broken);
    for secret in ["broken-0014", "Broken Label 0015"] {
        assert!(!broken_out.contains(secret), "{secret:?}:\n{broken_out}");
    }
}

#[test] // spec: ARCH-121
fn the_redactor_cuts_deny_tokens() {
    let r = redactor(&[]);
    let line = r#"{"fields":{"message":"toast posted","launch":"lil-dev:deny/cf_0123456789abcdef/0123456789abcdef0123456789abcdef"}}"#;
    let (out, n) = r.text(line);
    assert!(
        out.contains("lil-dev:deny/cf_0123456789abcdef/<redacted>"),
        "{out}"
    );
    assert!(!out.contains("0123456789abcdef0123456789abcdef"), "{out}");
    assert_eq!(n, 1, "{out}");
    serde_json::from_str::<Value>(&out).unwrap_or_else(|e| panic!("{e}: {out}"));
    // A confirm URL holds no token and stays.
    let confirm = "lil-dev:confirm/cf_0123456789abcdef";
    assert_eq!(r.text(confirm), (confirm.to_string(), 0));
}

#[test] // spec: ARCH-121
fn profile_folder_and_machine_name_are_rewritten() {
    let env = TestEnv::new();
    let long = env.root().join("Profile Folder With A Long Name");
    write_file(&long.join("marker"), b"");
    let long_text = long.to_str().unwrap().to_string();
    let short = lil_platform::fs::short_name(&long).unwrap();
    let short_text = short.to_str().unwrap().to_string();
    let r = Redactor {
        labels: Vec::new(),
        profile_dir: Some(long_text.clone()),
        machine: Some("TESTBOX_7Q".to_string()),
        ..Redactor::default()
    };
    let json_escaped = serde_json::to_string(&format!(r"{long_text}\AppData\x.log")).unwrap();
    // A `Debug` path inside a JSON line: escaped twice.
    let debug_in_json =
        serde_json::to_string(&format!("{:?}", format!(r"{long_text}\AppData\x.log"))).unwrap();
    let forms = [
        format!(r"{long_text}\AppData\x.log"),
        format!(r"{short_text}\AppData\x.log"),
        format!(r"{long_text}\AppData\x.log").replace('\\', "/"),
        format!(r"\\?\{long_text}\AppData\x.log"),
        format!(r"{}\AppData\x.log", long_text.to_uppercase()),
        format!(r"{}\AppData\x.log", long_text.to_lowercase()),
        format!(r#"{{"fields":{{"path":{json_escaped}}}}}"#),
        format!(r#"{{"fields":{{"report":{debug_in_json}}}}}"#),
        format!(r"\\?\{}\AppData\x.log", long_text.replace('\\', r"\\")),
    ];
    for form in &forms {
        let (out, n) = r.text(form);
        assert!(out.contains("%USERPROFILE%"), "{form} -> {out}");
        assert!(n >= 1, "{form} -> {out}");
        let lower = out.to_lowercase();
        assert!(!lower.contains("profile folder with a long name"), "{out}");
        assert!(!lower.contains(r"\\?\"), "{out}");
        if short_text != long_text {
            let short_leaf = short.file_name().unwrap().to_str().unwrap().to_lowercase();
            assert!(!lower.contains(&short_leaf), "{out}");
        }
        assert!(
            out.contains("AppData") && out.contains("x.log"),
            "the rest of the path stays: {out}"
        );
        if form.starts_with('{') {
            serde_json::from_str::<Value>(&out).unwrap_or_else(|e| panic!("{e}: {out}"));
        }
    }

    // The computer name, in any case and as its machine id, as a whole word.
    let (out, n) =
        r.text("built on TESTBOX_7Q, logs jobs.testbox-7q.2026-10.jsonl, host testbox_7q.");
    assert_eq!(
        out,
        "built on <machine>, logs jobs.<machine>.2026-10.jsonl, host <machine>."
    );
    assert_eq!(n, 3);
    // A name of 6 characters or more goes inside a word too; a shorter one only whole.
    let (inside, n) = r.text("TESTBOX_7QX and XTESTBOX_7Q");
    assert_eq!((inside.as_str(), n), ("<machine>X and X<machine>", 2));
    let short = Redactor {
        machine: Some("PC7Q".to_string()),
        ..Redactor::default()
    };
    assert_eq!(
        short.text("PC7QX and XPC7Q and PC7Q").0,
        "PC7QX and XPC7Q and <machine>"
    );
}

// ---------------------------------------------------------------------------------------------
// Recent errors and the topic, in-process.
// ---------------------------------------------------------------------------------------------

fn diagnostics(env: &TestEnv, events: &Arc<EventBus>) -> Arc<Diagnostics> {
    let clock: Arc<dyn Clock> = FakeClock::new();
    Diagnostics::new(
        env.env.clone(),
        clock.clone(),
        events.clone(),
        DiagnosticsSources::default(),
        Store::open(&env.env.local_dir().join(STORE_FILE), clock),
    )
}

/// The diagnostics tools' rows (CORE-146, P4a-R24; Appendix M "Tools"): `diagnostics.recent`,
/// `.health`, `.events`, `.findings`, `.finding` and `.checks` read, and `diagnostics.bundle`,
/// `.seen`, `.snooze`, `.dismiss`, `.check_run`, `.fix`, `.undo` and `.mark_fixed` write, all in the always-available module `diagnostics`. Pinned here, not in the `tools` unit tests, so `tools` names no
/// `diagnostics` type.
#[test] // spec: ARCH-121, CORE-058, QA-117, QA-113, QA-108
fn the_diagnostics_tools_are_pinned() {
    let env = TestEnv::new();
    let mut reg = Registry::new();
    register_diagnostics_tools(
        &mut reg,
        &diagnostics(&env, &Arc::new(EventBus::new(FakeClock::new()))),
    );
    let tools: Vec<(String, EffectClass, String)> = reg
        .descriptors()
        .into_iter()
        .map(|d| (d.name, d.effect, d.module))
        .collect();
    let row = |name: &str, effect| (name.to_string(), effect, DIAGNOSTICS_MODULE.to_string());
    assert_eq!(
        tools,
        [
            row("diagnostics.bundle", EffectClass::Write),
            row("diagnostics.bundle_destination", EffectClass::Read),
            row("diagnostics.bundle_discard", EffectClass::Write),
            row("diagnostics.bundle_save", EffectClass::Write),
            row("diagnostics.check_run", EffectClass::Write),
            row("diagnostics.checks", EffectClass::Read),
            row("diagnostics.dismiss", EffectClass::Write),
            row("diagnostics.events", EffectClass::Read),
            row("diagnostics.finding", EffectClass::Read),
            row("diagnostics.findings", EffectClass::Read),
            row("diagnostics.fix", EffectClass::Write),
            row("diagnostics.health", EffectClass::Read),
            row("diagnostics.mark_fixed", EffectClass::Write),
            row("diagnostics.recent", EffectClass::Read),
            row("diagnostics.seen", EffectClass::Write),
            row("diagnostics.snooze", EffectClass::Write),
            row("diagnostics.undo", EffectClass::Write),
        ]
    );
}

#[test] // spec: ARCH-121, QA-083
fn recent_groups_by_code_newest_first_over_the_last_1000() {
    let env = TestEnv::new();
    let d = diagnostics(&env, &Arc::new(EventBus::new(FakeClock::new())));
    let at0: i64 = 1_790_000_000_000;
    // Five that the ring forgets, then 1,000 kept: a, b and c in turn, c the newest.
    for i in 0..5 {
        d.record_error("old.code", Some("old.tool"), "forgotten", at0 + i);
    }
    for i in 0..1000i64 {
        let code = ["a.code", "b.code", "c.code"][(i % 3) as usize];
        let tool = (code != "b.code").then_some("x.tool");
        d.record_error(code, tool, &format!("message {i}"), at0 + 5 + i);
    }
    assert_eq!(RECENT_CAPACITY, 1000);
    let rows = d.recent(200);
    let codes: Vec<&str> = rows.iter().map(|r| r.code.as_str()).collect();
    // The newest is i = 999 (a), then 998 (c), then 997 (b).
    assert_eq!(codes, ["a.code", "c.code", "b.code"]);
    let counts: Vec<u32> = rows.iter().map(|r| r.count).collect();
    assert_eq!(counts, [334, 333, 333]);
    let a = &rows[0];
    assert_eq!(a.last_message, "message 999");
    assert_eq!(a.last_tool.as_deref(), Some("x.tool"));
    assert_eq!(a.first_at, lil_core::telemetry::format_ts(at0 + 5));
    assert_eq!(a.last_at, lil_core::telemetry::format_ts(at0 + 5 + 999));
    assert_eq!(rows[2].last_tool, None, "b.code has no tool");
    let json = serde_json::to_value(&rows[2]).unwrap();
    assert!(json.get("last_tool").is_none(), "{json}");
    assert_eq!(d.recent(1).len(), 1);
}

/// A tool call's error message is kept redacted, as a job's is, so every row of
/// `diagnostics.recent` reads the same way, and with its paths cut by the rule the core and the
/// apps share (Appendix M "App reports").
#[test] // spec: ARCH-121, QA-083
fn a_tool_calls_error_message_is_kept_redacted() {
    let env = TestEnv::new();
    let d = diagnostics(&env, &Arc::new(EventBus::new(FakeClock::new())));
    let profile = env.env.user_profile().display().to_string();
    d.record_error(
        "store.io",
        Some("x.tool"),
        &format!("token: SECRET-PROBE-62 in {profile}\\notes.txt"),
        1_790_000_000_000,
    );
    let message = &d.recent(1)[0].last_message;
    assert!(!message.contains("SECRET-PROBE-62"), "{message}");
    assert!(!message.contains(&profile), "{message}");
    assert_eq!(message, "token: <redacted> in <path>");
}

#[tokio::test] // spec: ARCH-121, QA-083
async fn each_error_is_published_on_the_diagnostics_topic() {
    let env = TestEnv::new();
    let events = Arc::new(EventBus::new(FakeClock::new()));
    let (tx, mut rx) = tokio::sync::mpsc::channel::<String>(16);
    events.attach(7, tx);
    events
        .subscribe(7, &[DIAGNOSTICS_TOPIC.to_string()], &BTreeMap::new())
        .await;
    let d = diagnostics(&env, &events);
    let at = 1_790_000_000_123;
    d.record_error("tool.unknown", Some("no.such"), "There is no tool", at);
    d.record_error("params.invalid", None, "bad", at + 1);
    let mut seen = Vec::new();
    for _ in 0..2 {
        let line = tokio::time::timeout(DEADLINE, rx.recv())
            .await
            .expect("an event in time")
            .expect("the bus is open");
        let message: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(message["params"]["topic"], DIAGNOSTICS_TOPIC, "{message}");
        seen.push(message["params"]["data"].clone());
    }
    assert_eq!(
        seen[0],
        json!({"kind": "error", "code": "tool.unknown", "tool": "no.such",
               "at": lil_core::telemetry::format_ts(at)})
    );
    assert_eq!(
        seen[1],
        json!({"kind": "error", "code": "params.invalid",
               "at": lil_core::telemetry::format_ts(at + 1)})
    );
}

// ---------------------------------------------------------------------------------------------
// Recent errors, and no socket opened, through a real core.
// ---------------------------------------------------------------------------------------------

/// A job's final failure is a recent error, with its kind as the tool, its id and its message
/// redacted; a cancelled job adds none.
#[test] // spec: QA-083, ARCH-121
fn a_jobs_failure_is_a_recent_error_with_its_id_and_a_redacted_message() {
    let env = TestEnv::new();
    let _core = CoreFixture::start(&env);
    let mut pipe = session(&env, None);
    let failed = pipe.tool_ok(
        "test.job",
        json!({"lane": "cpu", "fail": "final",
               "fail_message": "the node said api_key=SECRET-PROBE-41 and gave up"}),
        Some("job-fail-1"),
    );
    let id = failed["job"]["job_id"].as_str().unwrap().to_string();
    assert_eq!(wait_done(&mut pipe, &id)["status"], "failed");
    let cancelled = pipe.tool_ok(
        "test.job",
        json!({"lane": "cpu", "gated": true}),
        Some("job-cancel-1"),
    );
    let gated = cancelled["job"]["job_id"].as_str().unwrap().to_string();
    pipe.tool_ok("job.cancel", json!({"job_id": gated}), Some("cancel-1"));
    assert_eq!(wait_done(&mut pipe, &gated)["status"], "cancelled");

    let recent = pipe.tool_ok("diagnostics.recent", json!({}), None);
    let errors = recent["errors"].as_array().unwrap();
    let job_rows: Vec<&Value> = errors
        .iter()
        .filter(|g| g.get("last_job_id").is_some())
        .collect();
    assert_eq!(job_rows.len(), 1, "only the failure: {recent}");
    let row = job_rows[0];
    assert_eq!(row["code"], "params.invalid", "{row}");
    assert_eq!(row["last_tool"], "test.job", "{row}");
    assert_eq!(row["last_job_id"], id.as_str(), "{row}");
    let message = row["last_message"].as_str().unwrap();
    assert!(!message.contains("SECRET-PROBE-41"), "{message}");
    assert!(message.contains("<redacted>"), "{message}");
}

/// A job that is done with a part of its work says why it stopped: an error is a recent error like
/// a failed job's, a cancel is none, and in both cases its run is one that didn't work.
#[test] // spec: QA-083, QA-110
fn a_job_that_stopped_early_is_a_recent_error_and_no_good_run() {
    let env = TestEnv::new();
    let _core = CoreFixture::start(&env);
    let mut pipe = session(&env, None);
    let mut start = |args: Value, key: &str| {
        let started = pipe.tool_ok("test.job", args, Some(key));
        started["job"]["job_id"].as_str().unwrap().to_string()
    };
    let failed = start(json!({"lane": "cpu", "fail": "stopped"}), "stopped-1");
    let cancelled = start(
        json!({"lane": "gpu-heavy", "fail": "stopped", "gated": true}),
        "stopped-2",
    );
    let whole = start(json!({"lane": "cpu"}), "whole-1");
    // Cancelled only once it runs: a job cancelled while it waits has done no part of its work.
    let deadline = Instant::now() + DEADLINE;
    let look = json!({"job_id": cancelled, "timeout_s": 1});
    while pipe.tool_ok("job.wait", look.clone(), None)["job"]["status"] != "running" {
        assert!(Instant::now() < deadline, "the gated job never ran");
    }
    pipe.tool_ok("job.cancel", json!({"job_id": cancelled}), Some("cancel-1"));
    for id in [&failed, &cancelled, &whole] {
        assert_eq!(wait_done(&mut pipe, id)["status"], "succeeded");
    }

    let recent = pipe.tool_ok("diagnostics.recent", json!({}), None);
    let rows: Vec<&Value> = recent["errors"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|g| g.get("last_job_id").is_some())
        .collect();
    assert_eq!(rows.len(), 1, "not the cancel: {recent}");
    assert_eq!(rows[0]["code"], "store.io");
    assert_eq!(rows[0]["last_job_id"], failed.as_str());
    let conn = rusqlite::Connection::open(store_path(&env)).unwrap();
    let ok = |id: &str| -> Option<bool> {
        conn.query_row("SELECT ok FROM runs WHERE key = ?1", [id], |r| r.get(0))
            .unwrap()
    };
    let ended = [&failed, &cancelled, &whole].map(|id| ok(id));
    assert_eq!(ended, [Some(false), Some(false), Some(true)]);
}

/// Polls the core's sockets on a thread until stopped; every socket table it saw that wasn't
/// empty is kept (the test network guard, ARCH-122).
struct NetworkGuard {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<Vec<String>>>,
}

impl NetworkGuard {
    fn watch(pid: u32) -> NetworkGuard {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = std::thread::spawn(move || {
            let mut seen = Vec::new();
            let mut polls = 0u64;
            while !flag.load(Ordering::SeqCst) || polls == 0 {
                match lil_platform::sockets::sockets_of(pid) {
                    Ok(sockets) if sockets.is_empty() => {}
                    Ok(sockets) => seen.push(format!("{sockets:?}")),
                    Err(e) => seen.push(format!("the socket tables can't be read: {e}")),
                }
                polls += 1;
            }
            seen
        });
        NetworkGuard {
            stop,
            thread: Some(thread),
        }
    }

    /// Stops polling; what it saw.
    fn finish(mut self) -> Vec<String> {
        self.stop.store(true, Ordering::SeqCst);
        self.thread.take().unwrap().join().unwrap()
    }
}

/// A session whose workspace is no longer the default has every call refused with
/// `workspace.unsupported`. The Diagnostics panel's own `diagnostics.recent` read is one of
/// them: recording it would publish a `diagnostics` event, which makes the panel read again,
/// until the ring held nothing else. So is the app's probe, `caps.get`, sent every 15 s while only
/// long calls wait (PDF-R22). The same refusal of another tool is still recorded.
#[test] // spec: ARCH-121, QA-083
fn a_refused_diagnostics_read_leaves_the_ring_unchanged() {
    let env = TestEnv::new();
    let (a, b) = (env.make_workspace("a"), env.make_workspace("b"));
    env.register_workspace(&a, true);
    let _core = CoreFixture::start(&env);
    let mut stale = session(&env, Some(&a));
    let mut watcher = session(&env, None);
    // The default moves to b, as `lil workspace use` does; the session in a stays connected.
    watcher.tool_ok(
        "workspace.set_default",
        json!({"path": b.display().to_string()}),
        Some("default-1"),
    );

    for tool in ["diagnostics.recent", "caps.get"] {
        for _ in 0..3 {
            let refused = stale.tool(tool, json!({}), None);
            assert_eq!(
                refused["error"]["code"], "workspace.unsupported",
                "{tool}: {refused}"
            );
        }
    }
    let recent = watcher.tool_ok("diagnostics.recent", json!({}), None);
    assert_eq!(
        recent["errors"].as_array().unwrap().len(),
        0,
        "a refused diagnostics read or probe is not a recent error: {recent}"
    );

    // The refusal of any other tool is a recent error, so the check above can fail.
    let refused = stale.tool("jobs.list", json!({}), None);
    assert_eq!(
        refused["error"]["code"], "workspace.unsupported",
        "{refused}"
    );
    let recent = watcher.tool_ok("diagnostics.recent", json!({}), None);
    let errors = recent["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 1, "{recent}");
    assert_eq!(errors[0]["last_tool"], "jobs.list", "{recent}");
    assert_eq!(errors[0]["count"], 1, "{recent}");
}

/// A `diagnostics.recent` that failed after it was let in (here an arguments error) is a recent
/// error like any tool's: only a refusal before it ran is left out (the test above).
#[test] // spec: ARCH-121, QA-083
fn a_failed_diagnostics_read_that_ran_is_a_recent_error() {
    let env = TestEnv::new();
    let _core = CoreFixture::start(&env);
    let mut pipe = session(&env, None);
    let refused = pipe.tool("diagnostics.recent", json!({"limit": 0}), None);
    assert_eq!(refused["error"]["code"], "params.invalid", "{refused}");
    let recent = pipe.tool_ok("diagnostics.recent", json!({}), None);
    let errors = recent["errors"].as_array().unwrap();
    assert_eq!(errors.len(), 1, "{recent}");
    assert_eq!(errors[0]["code"], "params.invalid", "{recent}");
    assert_eq!(errors[0]["last_tool"], "diagnostics.recent", "{recent}");
}

#[test] // spec: ARCH-122, QA-085
fn nothing_is_sent_anywhere() {
    let env = TestEnv::new();
    let core = CoreFixture::start(&env);
    let mut pipe = session(&env, None);
    pipe.tool_ok("diagnostics.recent", json!({}), None);
    let guard = NetworkGuard::watch(core.pid());
    let result = bundle(&mut pipe, json!({}), "net-1");
    let seen = guard.finish();
    assert!(seen.is_empty(), "the core opened sockets: {seen:?}");
    assert!(path_of(&result).exists(), "{result}");
    let after = lil_platform::sockets::sockets_of(core.pid()).unwrap();
    assert!(after.is_empty(), "{after:?}");
}

// ---------------------------------------------------------------------------------------------
// The log tail, and no network API in the source.
// ---------------------------------------------------------------------------------------------

#[test] // spec: ARCH-121
fn read_tail_keeps_the_newest_bytes_from_a_line_start() {
    use lil_core::store::fsops::read_tail;
    let env = TestEnv::new();
    let log = env.root().join("t.log");
    write_file(&log, b"aaaa\nbbbb\ncccc\n");
    let tail = |max| String::from_utf8(read_tail(&log, max).unwrap()).unwrap();
    assert_eq!(tail(100), "aaaa\nbbbb\ncccc\n", "a shorter file whole");
    assert_eq!(tail(15), "aaaa\nbbbb\ncccc\n", "exactly max");
    assert_eq!(tail(10), "bbbb\ncccc\n", "a window that starts at a line");
    assert_eq!(tail(7), "cccc\n", "cut to the next line");
    assert_eq!(tail(3), "", "no line starts in the window");
    let one = env.root().join("one.log");
    write_file(&one, b"no newline at all");
    assert_eq!(String::from_utf8(read_tail(&one, 5).unwrap()).unwrap(), "");
}

/// The diagnostics module, its folders' files too (`detectors/`), can't send anything: it names
/// no network API (ARCH-122), and nor does the redaction it uses, its own module since PR #53
/// (`src/redact.rs`).
#[test] // spec: ARCH-122, QA-085, QA-109
fn the_diagnostics_module_names_no_network_api() {
    fn files_under(dir: &Path) -> Vec<std::path::PathBuf> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .flat_map(|p| if p.is_dir() { files_under(&p) } else { vec![p] })
            .collect()
    }
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let dir = src.join("diagnostics");
    let mut read = 0;
    let files = files_under(&dir)
        .into_iter()
        .chain(std::iter::once(src.join("redact.rs")));
    for path in files {
        let text = std::fs::read_to_string(&path).unwrap();
        read += 1;
        for api in [
            "reqwest",
            "TcpStream",
            "TcpListener",
            "UdpSocket",
            "std::net",
            "tokio::net",
            "hyper",
            "tungstenite",
            "WinHttp",
            "WSAStartup",
        ] {
            assert!(!text.contains(api), "{} names {api}", path.display());
        }
    }
    assert!(read >= 4, "{read} files in {}", dir.display());
}
