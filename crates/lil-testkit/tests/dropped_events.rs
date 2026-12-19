//! Build check 5, dropped events (QA-122, QA-117; plan DF Task 6): a test whose core dropped an
//! event, or published one of a kind the registry doesn't declare, fails at its end through its
//! `CoreFixture`, which reads `diagnostics.health` before it drains the core; a reason the test
//! declared with `CoreFixture::expect_drops` passes; and the check never fires while the test
//! is already failing.

use std::any::Any;
use std::panic::{AssertUnwindSafe, catch_unwind};

use lil_platform::process;
use lil_testkit::{CoreFixture, RawPipe, TestEnv};
use serde_json::json;

/// The bytes of each flood event: the pipe's buffer and the connection's outbound queue fill
/// fast, and the client queue's 1,024 events stay far under its 32 MiB.
const FLOOD_BYTES: usize = 16 * 1024;
/// Events emitted between two reads of the health.
const BATCH: usize = 64;
/// More events than the client queue, the outbound queue and the pipe's buffer hold together.
const MAX_EVENTS: usize = 20_000;

fn connect(env: &TestEnv) -> RawPipe {
    let mut pipe = RawPipe::connect(env);
    let hello = pipe.hello(json!({}));
    assert_eq!(hello["result"]["status"], "ok", "{hello}");
    pipe
}

/// Overflows the event queue of a subscriber of `test:flood` that never reads, emitting until
/// the core's `diagnostics.health` counts a `client_queue_full` drop. Returns that subscriber.
fn overflow(env: &TestEnv) -> RawPipe {
    let mut stuck = connect(env);
    let subscribed = stuck.call("lil/subscribe", json!({"topics": ["test:flood"]}));
    assert_eq!(subscribed["result"]["status"], "ok", "{subscribed}");
    let mut pipe = connect(env);
    let data = "x".repeat(FLOOD_BYTES);
    for _ in 0..MAX_EVENTS / BATCH {
        for _ in 0..BATCH {
            pipe.tool_ok("test.emit", json!({"topic": "flood", "data": data}), None);
        }
        let health = pipe.tool_ok("diagnostics.health", json!({}), None);
        if health["dropped"]["client_queue_full"].as_u64() > Some(0) {
            return stuck;
        }
    }
    panic!("{MAX_EVENTS} events never overflowed a subscriber that doesn't read");
}

fn panic_text(payload: Box<dyn Any + Send>) -> String {
    match payload.downcast::<String>() {
        Ok(text) => *text,
        Err(payload) => payload
            .downcast_ref::<&str>()
            .map_or_else(|| "<not a string>".to_string(), ToString::to_string),
    }
}

/// Whether the process `probe` watches has ended: the fixture never leaves its core running,
/// failing or not.
fn ended(probe: &process::ProcessHandle) -> bool {
    matches!(probe.exit_code(), Ok(Some(_)))
}

#[test] // spec: QA-122, QA-117
fn fixture_fails_a_test_that_dropped_an_event() {
    let env = TestEnv::new();
    let core = CoreFixture::start(&env);
    let probe = process::open(core.pid()).expect("open the core");
    drop(overflow(&env));

    let failed = catch_unwind(AssertUnwindSafe(move || drop(core)));
    let text = panic_text(failed.expect_err("the fixture's end-of-test check failed the test"));
    assert!(text.contains("client_queue_full"), "{text}");
    assert!(
        ended(&probe),
        "the core still runs after its fixture failed the test"
    );
}

#[test] // spec: QA-122, QA-117
fn overflow_test_with_expect_drops_passes() {
    let env = TestEnv::new();
    let mut core = CoreFixture::start(&env);
    core.expect_drops("client_queue_full");
    let probe = process::open(core.pid()).expect("open the core");
    drop(overflow(&env));

    drop(core);
    assert!(
        ended(&probe),
        "the core still runs after its fixture was dropped"
    );
}

/// A test that is already failing keeps its own failure: a second panic in the fixture's drop
/// would abort the whole test process instead.
#[test] // spec: QA-122, QA-117
fn the_check_does_not_fire_while_a_test_is_already_failing() {
    let env = TestEnv::new();
    let core = CoreFixture::start(&env);
    let probe = process::open(core.pid()).expect("open the core");
    let stuck = overflow(&env);

    let failed = catch_unwind(AssertUnwindSafe(move || {
        let _core = core;
        let _stuck = stuck;
        panic!("the test's own failure");
    }));
    assert_eq!(
        panic_text(failed.expect_err("the test failed")),
        "the test's own failure"
    );
    assert!(ended(&probe), "the core still runs after its failing test");
}
