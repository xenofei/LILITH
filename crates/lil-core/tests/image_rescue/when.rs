//! When the pictures come in: at the first use of their workspace, once ComfyUI is done with their
//! prompt, and with nobody waiting for it.

use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::Duration;

use lil_core::lifecycle::DrainReason;
use lil_testkit::ports::free_loopback_port;
use lil_testkit::{CoreFixture, SeqIds};
use serde_json::json;

use super::after::{jobs, orphans};
use super::pictures::*;
use super::*;

/// The core dies after the first of three pictures while ComfyUI draws on. The next one answers at
/// once and takes nothing; once ComfyUI is done, all three are orphans, and the finding says so.
#[test] // spec: IMG-142, CORE-038, QA-055
fn a_dead_cores_pictures_come_in_once_comfyui_is_done() {
    let at = Setup::new();
    let called = died_after(&at, 1, request(3));
    let prompt = at.prompts().remove(0);
    let (_core, mut pipe) = next_core(&at);
    assert_eq!(jobs(&mut pipe).len(), 1);
    until_looked(&at, &prompt, 2);
    assert_eq!(at.left_of(&called).len(), 1, "ComfyUI still draws");
    assert_eq!(at.staged(), [""; 0]);
    assert!(finding(&mut pipe, "store.orphan").is_none());

    at.fake.release(&prompt);
    let staged = until_brought_in(&at, &called, 3);
    are_pictures(&at, &called, &staged, &[7, 8, 9]);
    until_listed(&at, &mut pipe, &staged);
    assert!(finding(&mut pipe, "core.upkeep_failed").is_none());
    let (folder, _) = staged[0].split_once('/').unwrap();
    assert!(orphans(&mut pipe).contains(folder));
    assert_eq!(at.runs(&called).len(), 0);
    assert_eq!(at.prompts().len(), 1, "nothing is drawn by itself");
    retried(&mut pipe, &called);
}

/// ComfyUI is gone: nobody will write to its folder any more, so the pictures come in at once.
#[test] // spec: IMG-142
fn a_comfyui_that_is_gone_is_not_waited_for() {
    let at = Setup::new();
    let called = died_after(&at, 2, request(3));
    let port = free_loopback_port();
    at.env
        .suite_toml_set(&format!("[engines.comfyui]\nport = {port}\n"));
    let (_core, mut pipe) = next_core(&at);
    let staged = until_brought_in(&at, &called, 2);
    are_pictures(&at, &called, &staged, &[7, 8]);
    until_listed(&at, &mut pipe, &staged);
}

/// ComfyUI takes connections and says nothing, or that it can't: it may still draw, so nothing is
/// touched until it answers.
#[test] // spec: IMG-142
fn a_silent_comfyui_is_waited_for() {
    for silent in [true, false] {
        let at = Setup::new();
        let called = died_after(&at, 1, request(3));
        let prompt = at.prompts().remove(0);
        let quiet = |on| {
            if silent {
                at.fake.hang_http(on);
            } else {
                at.fake.refuse_http(on);
            }
        };
        quiet(true);
        at.fake.release(&prompt);
        until("ComfyUI draws them all", || at.left_of(&called).len() == 3);
        let (_core, mut pipe) = next_core(&at);
        until_looked(&at, &prompt, 2);
        assert_eq!(at.left_of(&called).len(), 3, "silent: {silent}");
        assert_eq!(at.staged(), [""; 0], "silent: {silent}");
        quiet(false);
        let staged = until_brought_in(&at, &called, 3);
        are_pictures(&at, &called, &staged, &[7, 8, 9]);
        until_listed(&at, &mut pipe, &staged);
    }
}

/// A core on a thread of its own, on whose runtime the time can be moved.
struct Clocked {
    pass: tokio::sync::mpsc::UnboundedSender<Duration>,
    thread: JoinHandle<()>,
}

impl Clocked {
    fn start(at: &Setup) -> Clocked {
        let env = at.env.env.clone();
        let (pass, mut passes) = tokio::sync::mpsc::unbounded_channel();
        let (ready, is_ready) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .expect("a runtime");
            runtime.block_on(async {
                let base = lil_core::CoreConfig::for_env(env).expect("a test channel");
                let core = lil_core::start(lil_core::CoreConfig {
                    ids: std::sync::Arc::new(SeqIds::new()),
                    test_parent_pid: None,
                    ..base
                })
                .await
                .expect("the core starts");
                ready.send(()).expect("the test waits for it");
                while let Some(by) = passes.recv().await {
                    tokio::time::pause();
                    tokio::time::advance(by).await;
                    tokio::time::resume();
                }
                core.lifecycle().begin_drain(DrainReason::TestParentGone);
                core.wait().await;
            });
        });
        is_ready.recv_timeout(DEADLINE).expect("the core starts");
        Clocked { pass, thread }
    }

    fn pass(&self, by: Duration) {
        self.pass.send(by).expect("the core runs");
    }

    fn stop(self) {
        drop(self.pass);
        self.thread.join().expect("the core stops");
    }
}

/// Cancelled, and ComfyUI didn't stop within the minute the job gives it: the job is over and its
/// picture stays where it is. The next core brings it in, once ComfyUI has stopped.
#[test] // spec: IMG-142, CORE-128
fn a_cancel_that_took_too_long_leaves_its_pictures_to_the_next_start() {
    let at = Setup::new();
    let core = Clocked::start(&at);
    let mut pipe = session(&at.env, &at.ws);
    at.fake.hold_cancels(true);
    let called = drawing(&at, &mut pipe, 1, request(3));
    let prompt = at.prompts().remove(0);
    let args = json!({"job_id": called["job_id"]});
    pipe.tool_ok("job.cancel", args, Some(&key()));
    for _ in 0..3 {
        until_looked(&at, &prompt, 2);
        core.pass(Duration::from_secs(25));
    }
    let job = wait_done(&mut pipe, &called);
    assert_eq!(job["status"], "cancelled", "{job}");
    drop(pipe);
    core.stop();
    assert_eq!(at.left_of(&called).len(), 1);
    assert_eq!(at.staged(), [""; 0]);

    let (_core, mut pipe) = next_core(&at);
    until_looked(&at, &prompt, 1);
    assert_eq!(at.left_of(&called).len(), 1, "ComfyUI still draws");
    at.fake.hold_cancels(false);
    let staged = until_brought_in(&at, &called, 1);
    are_pictures(&at, &called, &staged, &[7]);
    until_listed(&at, &mut pipe, &staged);
    assert_eq!(wait_done(&mut pipe, &called)["status"], "cancelled");
}

/// A workspace that isn't the default one is looked after at its own first call, and only then.
#[test] // spec: IMG-142
fn another_workspace_takes_its_pictures_when_it_is_first_used() {
    let at = Setup::new();
    let called = died_after(&at, 2, request(3));
    at.fake.restart(0);
    let other = at.env.make_workspace("other");
    at.env.register_workspace(&other, true);
    let _core = CoreFixture::start(&at.env);
    let mut pipe = session(&at.env, &other);
    assert_eq!(jobs(&mut pipe).len(), 0);
    let path = json!({"path": at.ws.display().to_string()});
    pipe.tool_ok("workspace.set_default", path, Some(&key()));
    let mut pipe = session(&at.env, &at.ws);
    assert_eq!(at.left_of(&called).len(), 2, "not used yet");
    assert_eq!(at.staged(), [""; 0]);

    assert_eq!(jobs(&mut pipe).len(), 1);
    let staged = until_brought_in(&at, &called, 2);
    are_pictures(&at, &called, &staged, &[7, 8]);
    until_listed(&at, &mut pipe, &staged);
}

/// Retry while ComfyUI still holds the old prompt: the new job draws its own pictures into a run of
/// its own, and the old ones are orphans.
#[test] // spec: IMG-142, CORE-128
fn a_retry_does_not_mix_with_the_old_pictures() {
    let at = Setup::new();
    let called = died_after(&at, 1, request(3));
    let prompt = at.prompts().remove(0);
    let (_core, mut pipe) = next_core(&at);
    until_looked(&at, &prompt, 1);
    let again = retried(&mut pipe, &called);
    at.fake.release(&prompt);
    let job = wait_done(&mut pipe, &again);
    let again = with(again, json!({"seeds": [7, 8, 9]}));
    after::drawn(&at, &again, &job, &[7, 8, 9]);
    let staged = until_brought_in(&at, &called, 3);
    are_pictures(&at, &called, &staged, &[7, 8, 9]);
    assert_eq!(at.staged(), staged, "nothing of the new job");
    until_listed(&at, &mut pipe, &staged);
}
