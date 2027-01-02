//! What a job that keeps its pictures does while ComfyUI stops: how long it waits, what it does
//! with no websocket, and which files it removes. Long waits are passed by moving the paused
//! clock, so these tests take no longer than the others.

use super::*;

/// How often the job's prompt was looked at.
fn looks(fake: &FakeComfy, prompt: &str) -> usize {
    count(fake, "GET", &format!("/jobs/{prompt}"))
}

/// Waits until `pred` holds.
async fn until(what: &str, pred: impl Fn() -> bool) {
    let deadline = Instant::now() + DEADLINE;
    while !pred() {
        assert!(Instant::now() < deadline, "{what}: not within {DEADLINE:?}");
        tokio::time::sleep(POLL).await;
    }
}

/// Moves the clock of the test's runtime on by `by` at once.
async fn pass(by: Duration) {
    tokio::time::pause();
    tokio::time::advance(by).await;
    tokio::time::resume();
}

/// A job that has made its first picture of three, in a ComfyUI that doesn't stop yet when it is
/// told to: its id and its prompt's.
async fn after_one_picture(rig: &Rig, fake: &FakeComfy) -> (String, String) {
    fake.hold_next_after(1);
    fake.hold_cancels(true);
    let id = rig.submit_kept(json!({"graph": saves(3)})).await;
    until_output(fake, "one output", |names| names.len() == 1).await;
    (id, prompts(fake).remove(0))
}

/// Submits a job that the running one gives way to.
async fn submit_interactive(rig: &Rig) -> String {
    rig.submit(prompt_spec(
        json!({"graph": saves(1)}),
        Priority::Interactive,
        "test",
        None,
        60,
    ))
    .await
}

/// With no websocket nobody tells the job that its prompt runs. Cancelled after the first picture,
/// it still waits for the history, which comes a moment after the prompt left the queue, and keeps
/// the picture: whether a look at the prompt saw it run or not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancel_without_a_websocket_keeps_the_first_output() {
    for seen_running in [true, false] {
        let env = TestEnv::new();
        let fake = FakeComfy::start();
        let outside = fake.add_outside_prompt(true, None);
        let rig = Rig::new(&env, &fake);
        fake.hold_next_after(1);
        let id = rig.submit_kept(json!({"graph": saves(3)})).await;
        rig.until(&id, "queued_in_engine").await;
        let prompt = prompts(&fake).remove(0);
        // The job looks once when the websocket closes, and then every 2 s.
        let before = looks(&fake, &prompt);
        fake.refuse_ws(true);
        until("a look", || looks(&fake, &prompt) > before).await;
        fake.release(&outside);
        until_output(&fake, "one output", |names| names.len() == 1).await;
        if seen_running {
            let before = looks(&fake, &prompt);
            until("a look", || looks(&fake, &prompt) > before + 1).await;
        }
        fake.hold_history(true);
        rig.cancel(&id).await;
        // The look that finds the prompt gone, and the first one for its history alone.
        let asked = || count(&fake, "GET", &format!("/history/{prompt}"));
        until("it asks for the history", || asked() >= 2).await;
        fake.hold_history(false);
        let job = rig.done(&id).await;
        assert_eq!(
            job.status,
            JobStatus::Succeeded,
            "{seen_running}: {job:?}, left in ComfyUI: {:?}",
            output(&fake)
        );
        let Ran { files, stopped, .. } = rig.kept();
        assert_eq!(nodes(&fake, &files), ["21"]);
        assert_eq!(stopped.unwrap().code, "job.cancelled");
    }
}

/// ComfyUI may take long to stop (it looks for a cancel between two steps only): the job goes on
/// waiting for it past the 10 s a `comfy.prompt` job waits, and keeps the picture. After a minute it
/// ends as cancelled, and the picture stays where it is.
#[tokio::test(flavor = "current_thread")]
async fn a_slow_stop_is_waited_for_a_minute() {
    for stops in [true, false] {
        let env = TestEnv::new();
        let fake = FakeComfy::start();
        let rig = Rig::new(&env, &fake);
        let (id, prompt) = after_one_picture(&rig, &fake).await;
        rig.cancel(&id).await;
        for _ in 0..2 {
            let before = looks(&fake, &prompt);
            until("the job goes on looking", || {
                looks(&fake, &prompt) > before + 1
            })
            .await;
            pass(Duration::from_secs(25)).await;
        }
        let before = looks(&fake, &prompt);
        until("the job goes on looking", || {
            looks(&fake, &prompt) > before + 1
        })
        .await;
        if stops {
            fake.hold_cancels(false);
            assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);
            assert_eq!(nodes(&fake, &rig.kept().files), ["21"]);
        } else {
            pass(Duration::from_secs(12)).await;
            assert_eq!(rig.done(&id).await.status, JobStatus::Cancelled);
            assert_eq!(output(&fake).len(), 1, "nothing is removed");
        }
    }
}

/// A job that gives way keeps nothing, so it waits 10 s only. Cancelled while it gives way, it is
/// a cancelled job like any other: it waits longer and keeps the picture.
#[tokio::test(flavor = "current_thread")]
async fn a_cancel_while_it_gives_way_keeps_the_first_output() {
    for cancelled in [true, false] {
        let env = TestEnv::new();
        let fake = FakeComfy::start();
        let rig = Rig::new(&env, &fake);
        rig.jobs.set_preempt_agent_batches(true);
        let (id, prompt) = after_one_picture(&rig, &fake).await;
        submit_interactive(&rig).await;
        let before = looks(&fake, &prompt);
        until("it waits", || looks(&fake, &prompt) > before + 1).await;
        if cancelled {
            rig.cancel(&id).await;
        }
        pass(Duration::from_secs(12)).await;
        if cancelled {
            let before = looks(&fake, &prompt);
            until("it goes on looking", || looks(&fake, &prompt) > before + 1).await;
            fake.hold_cancels(false);
            assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);
            assert_eq!(nodes(&fake, &rig.kept().files), ["21"]);
        } else {
            until("the attempt ends", || !rig.attempts().is_empty()).await;
            assert_eq!(rig.attempts(), [false]);
        }
    }
}

/// ComfyUI restarts while a job gives way: nobody cancelled the job and it runs again anyway, so it
/// isn't interrupted; it goes on as the same job and is drawn whole.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_while_it_gives_way_interrupts_nothing() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    let rig = Rig::new(&env, &fake);
    rig.jobs.set_preempt_agent_batches(true);
    let (id, prompt) = after_one_picture(&rig, &fake).await;
    let interactive = submit_interactive(&rig).await;
    let cancel = format!("/jobs/{prompt}/cancel");
    until("it is told to stop", || count(&fake, "POST", &cancel) == 1).await;
    fake.restart(0);
    assert_eq!(rig.done(&interactive).await.status, JobStatus::Succeeded);
    let job = rig.done(&id).await;
    assert_eq!(job.status, JobStatus::Succeeded, "{job:?}");
    assert_eq!(rig.attempts(), [false, true]);
    assert_eq!(nodes(&fake, &rig.kept().files), ["21", "22", "23"]);
    assert_eq!(output(&fake), [""; 0]);
}

/// A core that stops isn't kept waiting by a cancelled job whose prompt ComfyUI still runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-021
async fn a_core_that_stops_ends_the_wait() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    let rig = Rig::new(&env, &fake);
    let (id, prompt) = after_one_picture(&rig, &fake).await;
    rig.cancel(&id).await;
    let before = looks(&fake, &prompt);
    until("it waits", || looks(&fake, &prompt) > before + 1).await;
    assert_eq!(rig.attempts(), [false; 0]);
    let from = Instant::now();
    rig.engines.cancel_prompts_step().run().await;
    until("the attempt ends", || !rig.attempts().is_empty()).await;
    assert!(
        from.elapsed() < Duration::from_secs(5),
        "{:?}",
        from.elapsed()
    );
    assert_eq!(rig.attempts(), [false]);
    assert_eq!(output(&fake).len(), 1, "nothing is removed");
}

/// A prompt that ComfyUI doesn't stop is still running once the job has waited its minute: the job
/// ends as cancelled and removes nothing, for what the prompt makes isn't known.
#[tokio::test(flavor = "current_thread")]
async fn a_prompt_that_never_left_removes_no_files() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    fake.hold_prompts(true);
    fake.hold_cancels(true);
    let rig = Rig::new(&env, &fake);
    let id = rig.submit_kept(json!({"graph": saves(1)})).await;
    rig.until(&id, "executing").await;
    let old = format!("lil_{}__00007_.png", id.strip_prefix("j_").unwrap());
    lil_testkit::files::write_file(&fake.output_dir().join(&old), b"a picture of the job's");
    let prompt = prompts(&fake).remove(0);
    rig.cancel(&id).await;
    let before = looks(&fake, &prompt);
    until("it waits", || looks(&fake, &prompt) > before + 1).await;
    pass(Duration::from_secs(61)).await;
    assert_eq!(rig.done(&id).await.status, JobStatus::Cancelled);
    assert_eq!(output(&fake), [old]);
}

/// A job that gives way before its prompt is sent runs again, so what an earlier attempt left in
/// ComfyUI's folder stays for it (ComfyUI's cache may name it), until the job is done.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn giving_way_before_the_prompt_is_sent_leaves_older_files() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    let rig = Rig::new(&env, &fake);
    rig.jobs.set_preempt_agent_batches(true);
    fake.hold_uploads(true);
    let mut graph = saves(1);
    graph["9"] = json!({"class_type": "LoadImage", "inputs": {"image": "placeholder"}});
    let id = rig.submit_kept(json!({"graph": graph, "input": "9"})).await;
    until("its upload is held", || {
        count(&fake, "POST", "/upload/image") == 1
    })
    .await;
    let old = format!("lil_{}__00007_.png", id.strip_prefix("j_").unwrap());
    lil_testkit::files::write_file(&fake.output_dir().join(&old), b"an earlier attempt's");
    fake.hold_prompts(true);
    submit_interactive(&rig).await;
    fake.hold_uploads(false);
    until("the attempt ends", || !rig.attempts().is_empty()).await;
    assert_eq!(rig.attempts(), [false]);
    assert!(output(&fake).contains(&old), "{:?}", output(&fake));
    fake.hold_prompts(false);
    assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);
    assert_eq!(rig.attempts(), [false, true]);
    assert_eq!(prompts(&fake).len(), 2, "the first attempt sent none");
    assert!(!output(&fake).contains(&old), "{:?}", output(&fake));
}

/// The second attempt fails for good, before it makes a picture or even before ComfyUI takes its
/// prompt: the job ends with that error, and the first attempt's picture doesn't stay behind in
/// ComfyUI's folder.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_final_error_removes_what_an_earlier_attempt_left() {
    let message = "a sample failure".to_string();
    let refused = FakeFailure::Reject400 {
        node_errors: json!({}),
    };
    for failure in [FakeFailure::Execution { message }, refused] {
        let env = TestEnv::new();
        let fake = FakeComfy::start();
        let rig = Rig::new(&env, &fake);
        fake.fail_next_after(1, FakeFailure::Oom);
        fake.fail_next(failure);
        let there = Arc::new(Mutex::new(Vec::new()));
        let (seen, folder) = (there.clone(), fake.output_dir());
        fake.on_prompt(move |_| {
            let files = std::fs::read_dir(&folder).unwrap().count();
            seen.lock().unwrap().push(files);
        });
        let id = rig.submit_kept(json!({"graph": saves(2)})).await;
        let job = rig.done(&id).await;
        assert_eq!(job.status, JobStatus::Failed, "{job:?}");
        // It stays for the next attempt.
        assert_eq!(*there.lock().unwrap(), [0, 1]);
        assert_eq!(job.error.unwrap().code, "comfyui.execution_failed");
        assert_eq!(rig.attempts(), [false, false]);
        assert_eq!(output(&fake), [""; 0]);
    }
}

/// Cancelled while nobody can tell whether its prompt arrived, a job removes nothing: ComfyUI may
/// be drawing, or have drawn, what the job's prefix names.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_prompt_that_may_have_arrived_removes_no_files() {
    let env = TestEnv::new();
    let fake = Arc::new(FakeComfy::start());
    let rig = Rig::new(&env, &fake);
    let (arrived, on_arrival) = std::sync::mpsc::channel();
    let (go, on_go) = std::sync::mpsc::channel::<()>();
    let on_go = Mutex::new(on_go);
    let of_fake = Arc::downgrade(&fake);
    fake.on_prompt(move |body| {
        let fake = of_fake.upgrade().unwrap();
        let prefix = &body["prompt"]["21"]["inputs"]["filename_prefix"];
        let old = format!("{}_00007_.png", prefix.as_str().unwrap());
        lil_testkit::files::write_file(&fake.output_dir().join(&old), b"a picture of the job's");
        arrived.send(old).unwrap();
        // The job is cancelled now; then the answer is lost, and no look gets one either.
        on_go.lock().unwrap().recv().unwrap();
        fake.drop_after_accept(true);
        fake.refuse_http(true);
    });
    let id = rig.submit_kept(json!({"graph": saves(1)})).await;
    let old = tokio::task::spawn_blocking(move || on_arrival.recv().unwrap())
        .await
        .unwrap();
    let cancel = rig.cancel(&id);
    let answers = async {
        rig.until(&id, "cancelling").await;
        go.send(()).unwrap();
    };
    tokio::join!(cancel, answers);
    assert_eq!(rig.done(&id).await.status, JobStatus::Cancelled);
    assert!(output(&fake).contains(&old), "{:?}", output(&fake));
}
