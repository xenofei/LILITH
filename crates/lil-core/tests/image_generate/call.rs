//! What a call refuses before there is a job, and what it answers at once.

use std::sync::Barrier;

use lil_testkit::TestApp;
use lil_testkit::files::{remove_file, write_file};
use serde_json::{Value, json};

use super::pictures::*;

/// Nothing at all came of a call: no job, no asset folder, no staging folder, no prompt.
fn nothing_came_of_it(rig: &mut Rig) {
    let jobs = rig.pipe.tool_ok("jobs.list", json!({}), None);
    let kinds: Vec<&Value> = jobs["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|j| &j["kind"])
        .collect();
    assert!(!kinds.contains(&&json!("image.generate")), "{jobs}");
    for project in ["gallery", "demo"] {
        let assets = rig.ws.join("projects").join(project).join("assets");
        assert_eq!(names(&assets), [""; 0]);
    }
    assert_eq!(names(&rig.ws.join(".lilith/staging")), [""; 0]);
    assert_eq!(rig.graphs().len(), 0);
}

/// What is wrong in the call itself is refused with a sentence, and leaves nothing.
#[test] // spec: IMG-142, PFP-R14
fn wrong_arguments_are_refused_before_there_is_a_job() {
    let mut rig = Rig::new();
    let largest = (1_u64 << 53) - 1;
    for (changes, code, says) in [
        (
            json!({"prompt": " \n\t"}),
            "params.invalid",
            "what the picture should show",
        ),
        (
            json!({"width": 1000, "height": 700}),
            "params.invalid",
            "The nearest size that works is 1008 x 704.",
        ),
        (
            json!({"width": 0, "height": 99999}),
            "params.invalid",
            "from 512 to 1536. The nearest size that works is 512 x 1536.",
        ),
        (json!({"seed": null}), "params.invalid", "needs a seed"),
        (
            json!({"seed_mode": "random"}),
            "params.invalid",
            "A seed counts only with seed_mode `fixed`",
        ),
        (
            json!({"seed_mode": null}),
            "params.invalid",
            "A seed counts only",
        ),
        (
            json!({"seed": largest, "batch_count": 2}),
            "params.invalid",
            "it is at most 9007199254740990.",
        ),
        (json!({"seed": largest + 1}), "params.invalid", "too large"),
        (
            json!({"batch_count": 0}),
            "params.invalid",
            "makes 1 to 8 pictures",
        ),
        (
            json!({"batch_count": 9}),
            "params.invalid",
            "makes 1 to 8 pictures",
        ),
        (json!({"destination": "folder"}), "params.invalid", ""),
        (json!({"strength": 1}), "params.invalid", ""),
        (json!({"project": "none"}), "project.unknown", ""),
        (json!({"asset_id": "none"}), "asset.unknown", ""),
        (json!({"asset_id": "../up"}), "params.invalid", ""),
        (json!({"profile": "none"}), "resource.unknown", ""),
    ] {
        let error = rig.refused(with(request(1), changes.clone()));
        assert_eq!(error["code"], code, "{changes}: {error}");
        let message = error["message"].as_str().unwrap();
        assert!(message.contains(says), "{changes}: {message}");
        assert!(
            !error.to_string().contains("red cube"),
            "{changes}: {error}"
        );
    }
    nothing_came_of_it(&mut rig);
}

/// The last seed that still counts up is taken.
#[test] // spec: PFP-R2
fn the_largest_seed_is_taken() {
    let mut rig = Rig::new();
    let first = (1_u64 << 53) - 2;
    let (called, job) = rig.ran(with(request(2), json!({"seed": first})));
    assert_eq!(called["seeds"], json!([first, first + 1]));
    assert_eq!(job["status"], "succeeded", "{job}");
}

/// An asset that takes no pictures is refused with a sentence of its own.
#[test] // spec: CORE-023, CORE-048
fn an_asset_that_takes_no_pictures_is_refused() {
    let mut rig = Rig::new();
    let (called, _) = rig.ran(with(request(1), json!({"project": "demo"})));
    let id = called["asset_id"].as_str().unwrap();
    let file = rig.asset_dir(&called).join(format!("{id}.manifest.json"));
    let as_it_was = rig.manifest(&called).unwrap();
    let again = with(request(1), json!({"project": "demo", "asset_id": id}));
    for (changes, code, says) in [
        (
            json!({"type": "sound"}),
            "params.invalid",
            "is of the type `sound`",
        ),
        (
            json!({"status": "blocked"}),
            "status.invalid_transition",
            "is blocked, so it takes no new pictures",
        ),
        (
            json!({"status": "deprecated"}),
            "status.invalid_transition",
            "is deprecated, so it takes no new pictures",
        ),
    ] {
        write_file(
            &file,
            with(as_it_was.clone(), changes.clone())
                .to_string()
                .as_bytes(),
        );
        let error = rig.refused(again.clone());
        assert_eq!(error["code"], code, "{changes}: {error}");
        let message = error["message"].as_str().unwrap();
        assert!(message.contains(says), "{changes}: {message}");
    }
    write_file(&file, b"{ not a manifest");
    assert_eq!(rig.refused(again)["code"], "manifest.needs_repair");
    let jobs = rig.pipe.tool_ok("jobs.list", json!({}), None);
    let of_ours = jobs["jobs"].as_array().unwrap().iter();
    assert_eq!(of_ours.filter(|j| j["kind"] == "image.generate").count(), 1);
}

/// A model file that is known not to be there refuses the call, and names it.
#[test] // spec: PFP-R7
fn a_missing_model_file_is_refused_before_there_is_a_job() {
    let mut rig = Rig::new();
    remove_file(&rig.fake.root().join("models/vae/pixels.safetensors"));
    let error = rig.refused(request(1));
    assert_eq!(error["code"], "model.missing", "{error}");
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("pixels.safetensors")
    );
    nothing_came_of_it(&mut rig);
}

/// The answer doesn't wait for the engine: a ComfyUI that is silent holds only the job.
#[test] // spec: CORE-144
fn the_answer_comes_before_the_engine_is_asked() {
    let mut rig = Rig::new();
    rig.fake.hang_http(true);
    let called = rig.generate(request(1));
    assert_eq!(called["seeds"], json!([7]));
    rig.fake.hang_http(false);
    let job = rig.done(&called);
    assert_eq!(job["status"], "succeeded", "{job}");
}

/// The same call sent again names the same job, with the seeds that were drawn the first time.
#[test] // spec: CORE-016, PFP-R2
fn a_repeated_call_is_one_job() {
    let mut rig = Rig::new();
    let args = without(request(2), &["seed", "seed_mode"]);
    let first = rig
        .pipe
        .tool_ok("image.generate", args.clone(), Some("one"));
    let again = rig
        .pipe
        .tool_ok("image.generate", args.clone(), Some("one"));
    assert_eq!(first, again);
    rig.done(&first);
    let later = rig.pipe.tool_ok("image.generate", args, Some("one"));
    assert_eq!(first, later);
    assert_eq!(rig.graphs().len(), 1);
}

/// The same call sent by four callers at once is one job too: one that comes while the first is
/// still running is told so, and gets the job when it asks again.
#[test] // spec: CORE-016, PFP-R2
fn one_call_from_several_callers_at_once_is_one_job() {
    let mut rig = Rig::new();
    let args = without(request(2), &["seed", "seed_mode"]);
    let at_once = Barrier::new(4);
    let answers: Vec<Value> = std::thread::scope(|threads| {
        let callers: Vec<_> = (0..4)
            .map(|_| {
                let (at_once, args) = (&at_once, &args);
                let mut pipe = session(&rig.env, &rig.ws);
                threads.spawn(move || {
                    at_once.wait();
                    let mut answer = Value::Null;
                    until("the call is answered", || {
                        answer = pipe.tool("image.generate", args.clone(), Some("one"));
                        answer["error"]["code"] != "idempotency.in_progress"
                    });
                    assert_eq!(answer["status"], "ok", "{answer}");
                    answer["structured"].clone()
                })
            })
            .collect();
        callers.into_iter().map(|c| c.join().unwrap()).collect()
    });
    for answer in &answers {
        assert_eq!(answer, &answers[0]);
    }
    rig.done(&answers[0]);
    assert_eq!(rig.runs(&answers[0]).len(), 1);
    assert_eq!(rig.graphs().len(), 1);
}

/// An agent's request waits behind the owner's, though it came first.
#[test] // spec: CORE-123, CORE-124
fn an_agents_request_waits_behind_the_owners() {
    let mut rig = Rig::new();
    let mut app = TestApp::start(&rig.at.env, Some(&rig.at.ws), &[]);
    rig.fake.hold_prompts(true);
    let running = rig.generate(request(1));
    rig.until(&running, "executing");
    let agents = rig.generate(with(request(1), json!({"seed": 20})));
    let own = app.tool(
        "image.generate",
        with(request(1), json!({"seed": 30})),
        Some(&key()),
    );
    assert_eq!(own["status"], "ok", "{own}");
    let own = &own["structured"];
    assert_eq!(rig.job(&agents)["priority"], "agent");
    assert_eq!(rig.job(own)["priority"], "user", "{}", rig.job(own));
    rig.fake.hold_prompts(false);
    rig.done(&agents);
    rig.done(own);
    let seeds: Vec<bool> = rig
        .graphs()
        .iter()
        .map(|g| g.to_string().contains("\"seed\":30"))
        .collect();
    assert_eq!(seeds, [false, true, false], "the owner's came second");
}

/// The call and its job have one estimate key: profile, size and count, and neither the texts nor
/// the seeds. A call without a profile has none.
#[test] // spec: CORE-161
fn an_estimate_is_of_the_profile_the_size_and_the_count() {
    let mut rig = Rig::new();
    // The fewest runs an estimate is made of.
    for _ in 0..3 {
        rig.ran(request(2));
    }
    let mut estimate = |changes: Value| {
        let args = with(request(2), changes);
        let call = json!({"tool": "image.generate", "args": args});
        rig.pipe.tool_ok("job.estimate", call, None)
    };
    let known = estimate(json!({}));
    let same = estimate(json!({"prompt": "a blue cube", "negative": "blurry", "seed": 99}));
    assert_eq!(known, same);
    for other in [json!({"batch_count": 3}), json!({"width": 1024})] {
        assert_ne!(estimate(other.clone()), known, "{other}");
    }
    let args = without(request(2), &["profile"]);
    let call = json!({"tool": "image.generate", "args": args});
    let unnamed = rig.pipe.tool_ok("job.estimate", call, None);
    assert_ne!(unnamed, known);
}
