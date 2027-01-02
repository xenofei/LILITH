//! A call that is sent again with its key after the core died before it could store the answer
//! (CORE-016). A caller that lost the core sends it by itself, so it has to find its job.

use lil_testkit::{CoreFixture, RawPipe};
use serde_json::{Value, json};

use super::after::*;
use super::pictures::*;

/// A call and what it answered.
struct Call {
    key: String,
    args: Value,
    answer: Value,
}

impl Call {
    fn new(pipe: &mut RawPipe, args: Value) -> Call {
        let key = key();
        let answer = pipe.tool_ok("image.generate", args.clone(), Some(&key));
        Call { key, args, answer }
    }

    /// The same call once more; its answer.
    fn again(&self, pipe: &mut RawPipe) -> Value {
        pipe.tool_ok("image.generate", self.args.clone(), Some(&self.key))
    }

    /// The code that another call with this one's key is refused with.
    fn refused(&self, pipe: &mut RawPipe, changes: &Value) -> Value {
        let args = with(self.args.clone(), changes.clone());
        let answer = pipe.tool("image.generate", args, Some(&self.key));
        assert_eq!(answer["status"], "error", "{changes}: {answer}");
        answer["error"]["code"].clone()
    }
}

/// The usual request, with seeds that are drawn.
fn random(count: u32) -> Value {
    without(request(count), &["seed", "seed_mode"])
}

/// The asset of a run that is over.
fn an_asset(pipe: &mut RawPipe) -> Value {
    let args = with(request(1), json!({"project": "demo"}));
    let called = pipe.tool_ok("image.generate", args, Some(&key()));
    wait_done(pipe, &called);
    called["asset_id"].clone()
}

/// The core dies with `calls` answered to nobody, and another one starts: it, with a session.
fn dies(at: &Setup, core: CoreFixture, pipe: RawPipe, calls: &[&str]) -> (CoreFixture, RawPipe) {
    core.kill();
    drop(pipe);
    for key in calls {
        forget_answer(at, key);
    }
    let core = CoreFixture::start(&at.env);
    let pipe = session(&at.env, &at.ws);
    (core, pipe)
}

/// The job that was being drawn and those that waited: each call gets the answer that it had, with
/// the seeds and the asset of its job, and there is no job besides.
#[test] // spec: CORE-016, PFP-R4, PFP-R6
fn the_same_call_after_a_core_death_is_the_same_job() {
    let at = Setup::new();
    let core = CoreFixture::start(&at.env);
    let mut pipe = session(&at.env, &at.ws);
    let asset = an_asset(&mut pipe);
    at.fake.hold_prompts(true);
    let round = json!({"project": "demo", "asset_id": asset});
    let calls = [
        random(1),
        random(3),
        request(1),
        request(3),
        with(random(1), json!({"project": "demo"})),
        with(random(2), round.clone()),
        with(request(2), round),
    ]
    .map(|args| Call::new(&mut pipe, args));
    until("the first is sent", || at.prompts().len() == 2);
    let keys = calls.each_ref().map(|call| call.key.as_str());
    let (_core, mut pipe) = dies(&at, core, pipe, &keys);
    for call in &calls {
        assert_eq!(call.again(&mut pipe), call.answer, "{}", call.args);
    }
    assert_eq!(jobs(&mut pipe).len(), 1 + calls.len());
    assert_eq!(at.prompts().len(), 2, "nothing is sent again");
}

/// The key belongs to its job: what differs in any argument is another call.
#[test] // spec: CORE-016
fn another_call_with_the_key_of_a_job_is_refused_after_a_core_death() {
    let at = Setup::new();
    let core = CoreFixture::start(&at.env);
    let mut pipe = session(&at.env, &at.ws);
    let (one, other) = (an_asset(&mut pipe), an_asset(&mut pipe));
    at.fake.hold_prompts(true);
    let drawn = with(random(1), json!({"project": "demo"}));
    let drawn = Call::new(&mut pipe, drawn);
    let fixed = Call::new(&mut pipe, request(1));
    let round = json!({"project": "demo", "asset_id": one});
    let round = Call::new(&mut pipe, with(request(1), round));
    let calls = [&drawn, &fixed, &round];
    let (_core, mut pipe) = dies(&at, core, pipe, &calls.map(|call| call.key.as_str()));
    let seed = &drawn.answer["seeds"][0];
    for (call, changes) in [
        (&drawn, json!({"prompt": "a blue cube on a table"})),
        (&drawn, json!({"batch_count": 2})),
        (&drawn, json!({"seed_mode": "fixed", "seed": seed})),
        (&drawn, json!({"project": "gallery"})),
        (&fixed, json!({"prompt": "a blue cube on a table"})),
        (&fixed, json!({"seed": 8})),
        (&fixed, json!({"seed_mode": "random", "seed": null})),
        (&fixed, json!({"project": "demo", "asset_id": one})),
        (&round, json!({"asset_id": other})),
        (&round, json!({"asset_id": null})),
    ] {
        let code = call.refused(&mut pipe, &changes);
        assert_eq!(code, "idempotency.conflict", "{changes}");
    }
    for call in calls {
        assert_eq!(call.again(&mut pipe), call.answer);
    }
    assert_eq!(jobs(&mut pipe).len(), 2 + calls.len());
}

/// Retry draws new seeds, and is a call with a key of its own.
#[test] // spec: CORE-016, CORE-146
fn the_same_retry_after_a_core_death_is_the_same_job() {
    let at = Setup::new();
    let core = CoreFixture::start(&at.env);
    let mut pipe = session(&at.env, &at.ws);
    at.fake.hold_prompts(true);
    let called = pipe.tool_ok("image.generate", random(2), Some(&key()));
    pipe.tool_ok(
        "job.cancel",
        json!({"job_id": called["job_id"]}),
        Some(&key()),
    );
    wait_done(&mut pipe, &called);
    let (args, key) = (json!({"job_id": called["job_id"]}), key());
    let retried = pipe.tool_ok("job.retry", args.clone(), Some(&key));
    let (_core, mut pipe) = dies(&at, core, pipe, &[&key]);
    let again = pipe.tool_ok("job.retry", args, Some(&key));
    for field in ["job_id", "project", "asset_id"] {
        assert_eq!(again["job"][field], retried["job"][field], "{again}");
    }
    assert_eq!(jobs(&mut pipe).len(), 2);
}
