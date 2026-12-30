//! External side effects (P3-R21), outside cancels, the shutdown gate and silence.

use lil_core::engines::comfyui::RemoteState;

use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-128, ARCH-072
async fn external_side_effects_oom_is_never_retried() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    fake.fail_next(FakeFailure::Oom);
    let rig = Rig::new(&env);
    let id = rig.submit_external(tiny_args(1), Priority::Agent).await;
    let failed = rig.done(&id).await;
    assert_eq!(
        (failed.status, failed.attempt),
        (JobStatus::Failed, 1),
        "{failed:?}"
    );
    assert_eq!(failed.error.unwrap().code, "comfyui.out_of_memory");
    assert_eq!(posted(&fake).len(), 1, "paid work is never re-posted");
    assert_eq!(count(&fake, "POST", "/free"), 1, "still freed");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-128, CORE-120
async fn an_external_post_that_may_have_landed_is_unknown_and_never_reposted() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    // ComfyUI drops the connection, then queues the prompt a moment after the core looked.
    fake.fail_next(FakeFailure::AcceptLate);
    let rig = Rig::new(&env);
    let id = rig.submit_external(tiny_args(1), Priority::Agent).await;
    let unknown = rig
        .until(&id, "interrupted_unknown", |j| {
            j.substatus.as_deref() == Some("interrupted_unknown")
        })
        .await;
    assert_eq!(unknown.attempt, 1, "{unknown:?}");
    let prompt_id = rig.row(&id).await.external_id.unwrap();
    assert_eq!(
        posted(&fake).len(),
        1,
        "never re-posted, whatever the look says"
    );
    assert_eq!(
        count(&fake, "POST", &format!("/jobs/{prompt_id}/cancel")),
        1,
        "the abandoned prompt is cancelled"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-128, ARCH-022
async fn recovery_takes_up_external_jobs_still_in_comfyui() {
    // Ruling P3-R21: a job with external side effects an earlier core left in ComfyUI is
    // followed (still running), ingested (finished) or interrupted_unknown (gone); never
    // posted again. A local job is interrupted as before.
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let running = earlier_row(
        "j_00000000000000a1",
        "00000000-0000-4000-8000-0000000000a1",
        Substatus::Executing,
        true,
    );
    let finished = earlier_row(
        "j_00000000000000a2",
        "00000000-0000-4000-8000-0000000000a2",
        Substatus::Ingesting,
        true,
    );
    let gone = earlier_row(
        "j_00000000000000a3",
        "00000000-0000-4000-8000-0000000000a3",
        Substatus::QueuedInEngine,
        true,
    );
    let local = earlier_row(
        "j_00000000000000a4",
        "00000000-0000-4000-8000-0000000000a4",
        Substatus::Executing,
        false,
    );
    // The finished one ran to its end while no core was there; the running one is held.
    post_as_earlier_core(&fake, &finished).await;
    let client = ComfyClient::new(&fake.url()).unwrap();
    let deadline = Instant::now() + DEADLINE;
    while client
        .history(finished.external_id.as_deref().unwrap())
        .await
        .unwrap()
        .is_none()
    {
        assert!(
            Instant::now() < deadline,
            "the earlier prompt did not finish"
        );
        tokio::time::sleep(POLL).await;
    }
    fake.hold_prompts(true);
    post_as_earlier_core(&fake, &running).await;
    let posts_before = posted(&fake).len();

    let rig = Rig::new(&env);
    for row in [&running, &finished, &gone, &local] {
        record::insert(rig.states.suite(), row.clone())
            .await
            .unwrap();
    }
    rig.jobs.recover_suite().await.unwrap();

    let local_done = rig.row(&local.job_id).await;
    assert_eq!(
        (local_done.status, local_done.substatus),
        (JobStatus::Failed, Some(Substatus::Interrupted))
    );
    // One lane: the running one is taken up first, then the others.
    rig.executing(&running.job_id).await;
    fake.release(running.external_id.as_deref().unwrap());
    let followed = rig.done(&running.job_id).await;
    assert_eq!(followed.status, JobStatus::Succeeded, "{followed:?}");
    let ingested = rig.done(&finished.job_id).await;
    assert_eq!(ingested.status, JobStatus::Succeeded, "{ingested:?}");
    assert_eq!(ingested.result.unwrap().artifacts.len(), 1);
    let gone_done = rig
        .until(&gone.job_id, "interrupted_unknown", |j| {
            j.substatus.as_deref() == Some("interrupted_unknown")
        })
        .await;
    assert_eq!(gone_done.status, JobStatus::Running);
    assert_eq!(
        posted(&fake).len(),
        posts_before,
        "nothing was posted again"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-128, ARCH-052
async fn agents_never_retry_interrupted_external_jobs() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let rig = Rig::new(&env);
    let mut paid = earlier_row(
        "j_00000000000000b1",
        "00000000-0000-4000-8000-0000000000b1",
        Substatus::Interrupted,
        true,
    );
    paid.finished_utc = Some(0);
    let mut local = paid.clone();
    local.job_id = "j_00000000000000b2".into();
    local.external_side_effects = false;
    let mut unknown = paid.clone();
    unknown.job_id = "j_00000000000000b3".into();
    unknown.status = JobStatus::Running;
    unknown.substatus = Some(Substatus::InterruptedUnknown);
    for row in [&paid, &local, &unknown] {
        record::insert(rig.states.suite(), row.clone())
            .await
            .unwrap();
    }
    // Retried by no one until it is resolved.
    let refused = rig
        .jobs
        .retry_origin(&rig.caller(), &JobId(unknown.job_id.clone()))
        .await
        .unwrap_err();
    assert_eq!(refused.code, "job.not_retryable", "{refused:?}");
    // An agent's retry of paid work that may have run is flagged, so the dispatcher makes it
    // `pending_confirmation` (Task 14); a local job's is not.
    let flagged = rig
        .jobs
        .retry_origin(&rig.caller(), &JobId(paid.job_id.clone()))
        .await
        .unwrap();
    assert!(flagged.interrupted_with_side_effects);
    let plain = rig
        .jobs
        .retry_origin(&rig.caller(), &JobId(local.job_id.clone()))
        .await
        .unwrap();
    assert!(!plain.interrupted_with_side_effects);
    // You may retry it from the app.
    let app = rig.caller_as(CallerKind::Ui("image".into()));
    assert!(
        rig.jobs
            .retry_origin(&app, &JobId(paid.job_id.clone()))
            .await
            .is_ok()
    );
    rig.shutdown(env).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-069, CORE-120
async fn outside_cancel_of_a_queued_suite_prompt_fails_the_job_without_a_rerun() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let outside = fake.add_outside_prompt(true, None);
    let rig = Rig::new(&env);
    let id = rig.submit(tiny_args(1), Priority::Agent).await;
    rig.until(&id, "queued in ComfyUI", |j| {
        j.substatus.as_deref() == Some("queued_in_engine")
    })
    .await;
    let prompt_id = rig.row(&id).await.external_id.unwrap();
    assert_eq!(
        post_raw(fake.port(), &format!("/api/jobs/{prompt_id}/cancel")),
        200
    );
    let failed = rig.done(&id).await;
    assert_eq!(
        (failed.status, failed.attempt),
        (JobStatus::Failed, 1),
        "{failed:?}"
    );
    assert_eq!(
        failed.substatus, None,
        "failed, not interrupted: {failed:?}"
    );
    let error = failed.error.unwrap();
    assert_eq!(error.code, "comfyui.execution_failed");
    assert!(
        error.message.contains("cancelled from outside the suite"),
        "{error:?}"
    );
    assert!(
        rig.all_jobs().await.iter().all(|j| j.retry_of.is_none()),
        "no re-run"
    );
    assert_eq!(posted(&fake).len(), 1);
    fake.release(&outside);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-021
async fn no_prompt_is_posted_once_the_shutdown_step_ran() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let rig = Rig::new(&env);
    // The job is `submitting` (its handler not yet in ComfyUI's prompts) when the step runs.
    let (entered_tx, entered_rx) = std::sync::mpsc::channel::<()>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let (entered_tx, go_rx) = (Mutex::new(entered_tx), Mutex::new(go_rx));
    rig.failpoints.on(
        "jobs.after_submitting",
        Box::new(move || {
            let _ = entered_tx.lock().unwrap().send(());
            let _ = go_rx.lock().unwrap().recv();
            Ok(())
        }),
    );
    let id = rig.submit(tiny_args(1), Priority::User).await;
    tokio::task::spawn_blocking(move || entered_rx.recv().unwrap())
        .await
        .unwrap();
    rig.engines.cancel_prompts_step().run().await;
    go_tx.send(()).unwrap();
    let done = rig.done(&id).await;
    assert_eq!(
        (done.status, done.substatus.as_deref()),
        (JobStatus::Failed, Some("interrupted")),
        "{done:?}"
    );
    assert!(
        posted(&fake).is_empty(),
        "nothing was posted after the step"
    );
    rig.shutdown(env).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-128, CORE-123
async fn silence_is_not_a_lost_prompt() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    fake.hold_prompts(true);
    let rig = Rig::new(&env);
    let id = rig.submit(tiny_args(1), Priority::Agent).await;
    rig.executing(&id).await;
    let prompt_id = rig.row(&id).await.external_id.unwrap();
    // ComfyUI stops answering HTTP for three of the job's looks; its websocket stays.
    fake.refuse_http(true);
    let looks = |fake: &FakeComfy| count(fake, "GET", &format!("/jobs/{prompt_id}"));
    let before = looks(&fake);
    rig.until(&id, "three refused looks", |_| looks(&fake) >= before + 3)
        .await;
    assert_eq!(
        rig.summary(&id).await.status,
        JobStatus::Running,
        "still followed"
    );
    fake.refuse_http(false);
    fake.release(&prompt_id);
    let done = rig.done(&id).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    assert_eq!(posted(&fake).len(), 1);
    assert!(rig.all_jobs().await.iter().all(|j| j.retry_of.is_none()));
}

// ---------------------------------------------------------------------------------------------
// A prompt that lands late, the shutdown step at the POST, and a long silence.
// ---------------------------------------------------------------------------------------------

/// A "may have landed" prompt that ComfyUI queues only after the precautionary cancel is
/// cancelled when it shows up, so it never runs on behind the suite's back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-128, CORE-123
async fn an_abandoned_prompt_that_lands_late_is_cancelled_when_it_shows_up() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    fake.hold_prompts(true);
    fake.fail_next(FakeFailure::AcceptLate);
    let rig = Rig::new(&env);
    let id = rig.submit_external(tiny_args(1), Priority::Agent).await;
    rig.until(&id, "interrupted_unknown", |j| {
        j.substatus.as_deref() == Some("interrupted_unknown")
    })
    .await;
    let prompt_id = rig.row(&id).await.external_id.unwrap();
    let cancels = |fake: &FakeComfy| count(fake, "POST", &format!("/jobs/{prompt_id}/cancel"));
    rig.until(&id, "the late cancel", |_| cancels(&fake) >= 2)
        .await;
    let look = ComfyClient::new(&fake.url()).unwrap();
    let deadline = Instant::now() + DEADLINE;
    loop {
        match look.state(&prompt_id).await.unwrap() {
            RemoteState::Cancelled | RemoteState::Gone => break,
            // A running prompt that is cancelled ends in the history, interrupted, with no
            // outputs, as in ComfyUI.
            RemoteState::Done(history) => {
                assert_eq!(history["outputs"], json!({}), "{history}");
                assert!(
                    history.to_string().contains("execution_interrupted"),
                    "{history}"
                );
                break;
            }
            other => assert!(Instant::now() < deadline, "still {other:?}"),
        }
        tokio::time::sleep(POLL).await;
    }
    assert_eq!(posted(&fake).len(), 1, "never re-posted");
}

/// The shutdown step that runs after an attempt began, while it is still uploading its inputs,
/// stops it at the `POST /prompt` itself: nothing is posted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-021, CORE-120
async fn the_post_itself_checks_the_shutdown_step() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let rig = Rig::in_workspace(&env).await;
    let input = rig.open.as_ref().unwrap().store.root().join("held.png");
    lil_testkit::files::write_file(&input, b"an input whose upload is held");
    let mut graph = tiny(1);
    graph["9"] = json!({"class_type": "LoadImage", "inputs": {"image": "placeholder"}});
    let args = json!({"graph": graph, "inputs": [{"node": "9", "input": "image", "path": input}]});
    fake.hold_uploads(true);
    let id = rig.submit(args, Priority::User).await;
    rig.until(&id, "the upload is held", |_| {
        count(&fake, "POST", "/upload/image") == 1
    })
    .await;
    rig.engines.cancel_prompts_step().run().await;
    fake.hold_uploads(false);
    let done = rig.done(&id).await;
    assert_eq!(
        (done.status, done.substatus.as_deref()),
        (JobStatus::Failed, Some("interrupted")),
        "{done:?}"
    );
    assert!(
        posted(&fake).is_empty(),
        "nothing was posted after the step"
    );
}

/// More than 30 s without an HTTP answer (the paused clock jumps while the job waits) is still
/// not a lost prompt: the job follows it through to its end, and nothing is posted again.
#[tokio::test(flavor = "current_thread")] // spec: CORE-128, CORE-123
async fn a_silence_past_30_seconds_is_not_a_lost_prompt() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    fake.hold_prompts(true);
    let rig = Rig::new(&env);
    let id = rig.submit(tiny_args(1), Priority::Agent).await;
    rig.executing(&id).await;
    let prompt_id = rig.row(&id).await.external_id.unwrap();
    let looks = |fake: &FakeComfy| count(fake, "GET", &format!("/jobs/{prompt_id}"));
    let before = looks(&fake);
    fake.refuse_http(true);
    tokio::time::pause();
    let silent_from = tokio::time::Instant::now();
    let deadline = Instant::now() + DEADLINE;
    while silent_from.elapsed() < Duration::from_secs(40) || looks(&fake) < before + 3 {
        assert!(
            Instant::now() < deadline,
            "the paused clock did not move on"
        );
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    tokio::time::resume();
    let still = rig.summary(&id).await;
    assert_eq!(
        (still.status, still.substatus.as_deref()),
        (JobStatus::Running, Some("executing")),
        "still followed after 40 s of silence"
    );
    fake.refuse_http(false);
    fake.release(&prompt_id);
    let done = rig.done(&id).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    assert_eq!(posted(&fake).len(), 1);
    assert!(rig.all_jobs().await.iter().all(|j| j.retry_of.is_none()));
}
