//! The pictures that a core which died or was stopped left in ComfyUI's output folder come into
//! the workspace's staging folder when it opens next, and are listed as orphans (IMG-142;
//! CORE-038, CORE-128): when, which, once each, and what is said of those that can't be copied.
//!
//! The core is the real one, a process of its own that a test kills; ComfyUI is the fake one
//! (QA-038). Durations are failure deadlines and poll pauses only (QA-031).

#[path = "common/pictures.rs"]
mod pictures;

#[allow(dead_code, reason = "these tests use some of these")]
#[path = "image_generate_stops/after.rs"]
mod after;

#[path = "image_rescue/fails.rs"]
mod fails;
#[path = "image_rescue/left_alone.rs"]
mod left_alone;
#[path = "image_rescue/listed.rs"]
mod listed;
#[path = "image_rescue/when.rs"]
mod when;

use lil_testkit::{CoreFixture, RawPipe};
use serde_json::{Value, json};

use pictures::*;

/// A core on `at` that dies once ComfyUI has saved `made` of the pictures of `args` and draws on:
/// what the call answered. ComfyUI holds the prompt until it is let go.
fn died_after(at: &Setup, made: u32, args: Value) -> Value {
    let core = CoreFixture::start(&at.env);
    let mut pipe = session(&at.env, &at.ws);
    let called = drawing(at, &mut pipe, made, args);
    core.kill();
    called
}

/// Asks for the pictures of `args` and waits until ComfyUI has saved `made` of them.
fn drawing(at: &Setup, pipe: &mut RawPipe, made: u32, args: Value) -> Value {
    at.fake.hold_next_after(made);
    let called = pipe.tool_ok("image.generate", args, Some(&key()));
    until("ComfyUI saves its pictures", || {
        at.left_of(&called).len() == made as usize
    });
    called
}

/// A core on `at`, and a session in its workspace.
fn next_core(at: &Setup) -> (CoreFixture, RawPipe) {
    let core = CoreFixture::start(&at.env);
    let pipe = session(&at.env, &at.ws);
    (core, pipe)
}

/// How often ComfyUI was asked for its queue. The look for jobs that others sent asks for
/// `/api/queue`, which doesn't count.
fn looks(at: &Setup) -> usize {
    let requests = at.fake.requests();
    requests.iter().filter(|r| r.path == "/queue").count()
}

/// Waits until ComfyUI was asked for its queue `n` more times.
fn until_looked(at: &Setup, n: usize) {
    let before = looks(at);
    until("it asks ComfyUI", || looks(at) >= before + n);
}

/// The staged files of the job that `called` named, as `<handle>/<file>`.
fn staged_of(at: &Setup, called: &Value) -> Vec<String> {
    let prefix = at.prefix(called);
    let mut staged = at.staged();
    staged.retain(|file| {
        file.split_once('/')
            .is_some_and(|(_, name)| name.starts_with(&prefix))
    });
    staged
}

/// Waits until the job's `n` pictures are staged and none is left in ComfyUI's folder; the staged
/// files.
fn until_brought_in(at: &Setup, called: &Value, n: usize) -> Vec<String> {
    until("the pictures come in", || {
        staged_of(at, called).len() == n && at.left_of(called).is_empty()
    });
    staged_of(at, called)
}

/// `files` are the pictures of `seeds` that the job `called` had drawn, each once.
fn are_pictures(at: &Setup, called: &Value, files: &[String], seeds: &[u64]) {
    let graph = at.graph_of(called);
    let root = at.ws.join(".lilith/staging");
    let read = |file: &String| std::fs::read(root.join(file)).expect("a staged picture");
    let mut found: Vec<Vec<u8>> = files.iter().map(read).collect();
    let mut made: Vec<Vec<u8>> = seeds.iter().map(|s| at.picture(&graph, *s)).collect();
    found.sort();
    made.sort();
    assert!(found == made, "{files:?} aren't the pictures of {seeds:?}");
}

/// The newest finding `code`, when there is one, and its newest occurrence.
fn finding(pipe: &mut RawPipe, code: &str) -> Option<(Value, Value)> {
    let listed = pipe.tool_ok("diagnostics.findings", json!({}), None);
    let findings = listed["findings"].as_array().expect("a list");
    let found = findings.iter().find(|f| f["code"] == code)?.clone();
    let detail = pipe.tool_ok("diagnostics.finding", json!({"id": found["id"]}), None);
    let occurrences = detail["occurrences"].as_array().expect("a list");
    let newest = occurrences.iter().max_by_key(|o| o["seq"].as_u64())?;
    Some((detail["finding"].clone(), newest.clone()))
}

/// Waits until the `store.orphan` finding lists as many orphans as there are folders with staged
/// files, `files` among them, with nobody asking the doctor. Which they are, only the doctor says:
/// a finding keeps no path.
fn until_listed(at: &Setup, pipe: &mut RawPipe, files: &[String]) {
    let mut folders: Vec<String> = at.staged();
    assert!(!files.is_empty() && files.iter().all(|file| folders.contains(file)));
    for file in &mut folders {
        file.truncate(file.find('/').expect("a handle"));
    }
    folders.dedup();
    until("the finding lists the folders", || {
        finding(pipe, "store.orphan").is_some_and(|(_, newest)| {
            let listed = newest["data"]["orphans"].as_array();
            listed.is_some_and(|listed| listed.len() == folders.len())
        })
    });
}

/// How often the orphans were told of. An open that finds some tells of them once itself.
fn told(pipe: &mut RawPipe) -> u64 {
    let found = finding(pipe, "store.orphan");
    found.map_or(0, |(f, _)| f["occurrences"].as_u64().expect("a count"))
}

/// The job was interrupted by its core's end, and Retry is offered; the job Retry makes.
fn retried(pipe: &mut RawPipe, called: &Value) -> Value {
    let job = wait_done(pipe, called);
    assert_eq!(job["substatus"], "interrupted", "{job}");
    assert_eq!(job["error"]["code"], "core.draining", "{job}");
    let args = json!({"job_id": called["job_id"]});
    pipe.tool_ok("job.retry", args, Some(&key()))["job"].clone()
}
