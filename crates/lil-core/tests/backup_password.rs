//! `backup/password` over the real pipe of an in-process core (OPS-050; Appendix D, Appendix L
//! "The password"): a `cli` session that shares `backups.v1` reaches the guard, which refuses
//! any process that isn't a restic the core started for an open operation, before it looks the
//! destination up; a session without `backups.v1` is refused too; params are strict; and a
//! refusal is logged with the destination id and the client's process id. The guard's answers themselves (the open operation, the
//! parent and its creation time) are tested with injected process facts in
//! `backup::secret`.
//!
//! Wall-clock durations here are failure deadlines only, never measurements (QA-031).

use std::sync::{Arc, Mutex, OnceLock};

use lil_core::{CoreConfig, CoreThread, start_in_thread};
use lil_testkit::{FakeClock, RawPipe, SeqIds, TestEnv};
use serde_json::{Value, json};

const DST: &str = "dst_0123abcd";
const NOT_ALLOWED: &str = "Only the backup tool, started by LILITH for a backup in progress, can read the backup password.";

fn core(env: &TestEnv) -> CoreThread {
    start_in_thread(CoreConfig {
        clock: FakeClock::new(),
        ids: Arc::new(SeqIds::new()),
        test_parent_pid: None,
        ..CoreConfig::for_env(env.env.clone()).expect("core config")
    })
}

/// A log event: its message and its other fields.
type LogEvent = (String, Vec<(String, String)>);

/// Every log event of this test binary.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<LogEvent>>>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Captured {
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        #[derive(Default)]
        struct Fields(String, Vec<(String, String)>);
        impl tracing::field::Visit for Fields {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                if field.name() == "message" {
                    self.0 = format!("{value:?}");
                } else {
                    self.1
                        .push((field.name().to_string(), format!("{value:?}")));
                }
            }
        }
        let mut fields = Fields::default();
        event.record(&mut fields);
        self.0.lock().unwrap().push((fields.0, fields.1));
    }
}

/// The binary's one subscriber, installed by the first test that asks.
fn captured() -> &'static Captured {
    static CAPTURED: OnceLock<Captured> = OnceLock::new();
    CAPTURED.get_or_init(|| {
        use tracing_subscriber::layer::SubscriberExt as _;
        let captured = Captured::default();
        tracing::subscriber::set_global_default(
            tracing_subscriber::registry().with(captured.clone()),
        )
        .expect("the only global subscriber of this test binary");
        captured
    })
}

/// Gives `env`'s `suite.toml` a drive destination record with the id [`DST`].
fn with_record(env: &TestEnv) {
    env.suite_toml_set(&format!(
        "[backup.destinations.{DST}]\nkind = 'drive'\nlabel = 'Blue drive'\n\
         created = '2026-12-19T10:00:00Z'\nrepo_id = '5f1e'\n\
         volume_guid = '{{aaaaaaaa-0000-0000-0000-000000000001}}'\nmarker = '{DST}'\n\
         path = 'LILITH-Backups\\5f1e'\n"
    ));
}

fn password(pipe: &mut RawPipe, destination: &str) -> Value {
    pipe.call("backup/password", json!({ "destination": destination }))
}

/// A `cli` session sharing `backups.v1`, from this test process (whose parent is no restic the
/// core started), asks: `caller.not_allowed` with Appendix L's words, and the refusal is
/// logged with the destination id and the client's process id, never a password.
#[test] // spec: OPS-050
fn a_process_that_isnt_the_cores_restic_is_refused_and_logged() {
    let captured = captured();
    let env = TestEnv::new();
    with_record(&env);
    let _core = core(&env);
    let mut pipe = RawPipe::connect(&env);
    let hello = pipe.hello(json!({"capabilities": lil_protocol::CAPABILITIES}));
    assert_eq!(hello["result"]["caller_kind"], "cli", "{hello}");
    assert!(
        hello["result"]["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("backups.v1")),
        "{hello}"
    );
    let response = password(&mut pipe, DST);
    let result = &response["result"];
    assert_eq!(result["status"], "error", "{response}");
    assert_eq!(result["error"]["code"], "caller.not_allowed", "{response}");
    assert_eq!(result["error"]["message"], NOT_ALLOWED, "{response}");
    assert!(result.get("password").is_none(), "{response}");

    let events = captured.0.lock().unwrap().clone();
    let refusal = events
        .iter()
        .find(|(message, fields)| {
            message == "backup/password refused"
                && fields
                    .iter()
                    .any(|(k, v)| k == "destination" && *v == format!("{DST:?}"))
        })
        .unwrap_or_else(|| panic!("no refusal logged: {events:?}"));
    let pid = std::process::id().to_string();
    assert!(
        refusal
            .1
            .iter()
            .any(|(k, v)| k == "client_pid" && *v == pid),
        "{refusal:?}"
    );
}

/// A session whose hello didn't offer `backups.v1` (a 1.4 client) is refused the same way, and
/// the refusal names the destination asked for.
#[test] // spec: OPS-050, ARCH-029
fn a_session_without_backups_v1_is_refused() {
    let captured = captured();
    let env = TestEnv::new();
    let _core = core(&env);
    let mut pipe = RawPipe::connect(&env);
    let of_1_4: Vec<&str> = lil_protocol::CAPABILITIES
        .iter()
        .copied()
        .filter(|c| *c != "backups.v1")
        .collect();
    let hello = pipe.hello(json!({"protocol": "1.4", "capabilities": of_1_4}));
    assert_eq!(hello["result"]["protocol"], "1.4", "{hello}");
    let response = password(&mut pipe, DST);
    assert_eq!(
        response["result"]["error"]["code"], "caller.not_allowed",
        "{response}"
    );
    assert_eq!(
        response["result"]["error"]["message"], NOT_ALLOWED,
        "{response}"
    );
    let events = captured.0.lock().unwrap().clone();
    assert!(
        events.iter().any(|(message, fields)| {
            message == "backup/password refused"
                && fields
                    .iter()
                    .any(|(k, v)| k == "why" && v.contains("backups.v1"))
                && fields
                    .iter()
                    .any(|(k, v)| k == "destination" && *v == format!("{DST:?}"))
        }),
        "the early refusal names the destination: {events:?}"
    );
}

/// The guard comes before any lookup of the destination: a well-formed id that no destination
/// has gets the same refusal as a known one (no operation can be open for it), logged the same
/// way, so a caller the guard refuses can't learn which ids exist. Only an id that isn't of the
/// `dst_` form is `params.invalid` (Appendix D).
#[test] // spec: OPS-050
fn the_guard_comes_before_the_destination_is_looked_up() {
    let captured = captured();
    let env = TestEnv::new();
    with_record(&env);
    let _core = core(&env);
    let mut pipe = RawPipe::connect(&env);
    pipe.hello(json!({"capabilities": lil_protocol::CAPABILITIES}));
    let answer = |response: &Value| {
        let result = &response["result"];
        (
            result["status"].clone(),
            result["error"]["code"].clone(),
            result["error"]["message"].clone(),
        )
    };
    let known = password(&mut pipe, DST);
    let unknown = password(&mut pipe, "dst_ffffffff");
    assert_eq!(
        answer(&known),
        (
            json!("error"),
            json!("caller.not_allowed"),
            json!(NOT_ALLOWED)
        ),
        "{known}"
    );
    assert_eq!(answer(&unknown), answer(&known), "{unknown}");
    let events = captured.0.lock().unwrap().clone();
    assert!(
        events.iter().any(|(message, fields)| {
            message == "backup/password refused"
                && fields
                    .iter()
                    .any(|(k, v)| k == "destination" && v == "\"dst_ffffffff\"")
        }),
        "the unknown id is refused and logged as a known one is: {events:?}"
    );
    let malformed = password(&mut pipe, "dst_FFFFFFFF");
    assert_eq!(
        malformed["result"]["error"]["code"], "params.invalid",
        "{malformed}"
    );
    for refused in [&known, &malformed] {
        let message = refused["result"]["error"]["message"].as_str().unwrap();
        lil_testkit::owner_words::assert_owner_words("backup/password", message);
    }
}

/// Before the hello it needs the handshake; a destination that isn't an id is
/// `params.invalid`; an unknown field is -32602.
#[test] // spec: OPS-050, ARCH-029
fn params_are_checked_and_the_hello_comes_first() {
    let env = TestEnv::new();
    let _core = core(&env);
    let mut pipe = RawPipe::connect(&env);
    let early = password(&mut pipe, DST);
    assert_eq!(early["error"]["code"], -32001, "{early}");
    pipe.hello(json!({"capabilities": lil_protocol::CAPABILITIES}));
    let bad = password(&mut pipe, r"C:\x");
    assert_eq!(bad["result"]["error"]["code"], "params.invalid", "{bad}");
    assert_eq!(
        bad["result"]["error"]["message"], "That isn't a backup drive's id.",
        "{bad}"
    );
    let unknown = pipe.call(
        "backup/password",
        json!({"destination": DST, "password": "x"}),
    );
    assert_eq!(unknown["error"]["code"], -32602, "{unknown}");
}
