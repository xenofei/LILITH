//! Withdrawing a paused lane's pending prompt (CORE-120, CORE-160; Appendix G "Jobs").

use lil_core::jobs::WithdrawOutcome;

use super::*;

/// Review Focus 4 (CORE-160, CORE-120; plan 4a ruling, 2026-10-24): a suite prompt pending
/// behind an outside one is withdrawn by a pause with one `POST /queue {"delete"}` (never a
/// cancel or `/interrupt`, the outside prompt runs
/// on); on resume the core asks `/api/jobs/{old}` and `/history/{old}` first, then posts once
/// with a new id. A prompt that already runs is left to run (`AlreadyStarted`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160, CORE-120
async fn withdraw_only_while_pending_and_repost_with_a_new_id_once() {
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
    let old = rig.row(&id).await.external_id.unwrap();

    rig.jobs.pause(Lane::GpuHeavy, PauseReason::Manual).await;
    until_withdrawn(&rig, 1).await;
    let held = rig
        .until(&id, "held", |j| {
            j.substatus.as_deref() == Some("queue_paused")
        })
        .await;
    assert_eq!(held.pause_reasons, ["manual"]);
    assert_eq!(held.status, JobStatus::Queued);
    let row = rig.row(&id).await;
    assert_eq!(row.external_id, None, "the engine id is cleared");
    assert_eq!(
        row.withdrawn_id.as_deref(),
        Some(old.as_str()),
        "the old id is kept until it is known gone"
    );
    assert_eq!(queue_deletes(&fake), [json!([old])]);
    assert_eq!(count(&fake, "POST", &format!("/jobs/{old}/cancel")), 0);
    assert_eq!(
        count(&fake, "POST", "/interrupt"),
        0,
        "the outside prompt runs on"
    );
    let state = rig.jobs.queue_state(Lane::GpuHeavy);
    assert_eq!((state.held, state.withdrawn), (1, 1));

    let before_resume = fake.requests().len();
    rig.jobs.resume(Lane::GpuHeavy, PauseReason::Manual).await;
    rig.until(&id, "queued in ComfyUI again", |j| {
        j.substatus.as_deref() == Some("queued_in_engine")
    })
    .await;
    let requests = fake.requests();
    let jobs_look = first_after(&requests, before_resume, |r| {
        r.method == "GET" && bare(&r.path) == format!("/jobs/{old}")
    });
    let history_look = first_after(&requests, before_resume, |r| {
        r.method == "GET" && bare(&r.path) == format!("/history/{old}")
    });
    let repost = first_after(&requests, before_resume, |r| {
        r.method == "POST" && bare(&r.path) == "/prompt"
    });
    assert!(
        jobs_look < history_look && history_look < repost,
        "/api/jobs/{{old}}, then /history/{{old}}, then the POST: {jobs_look} {history_look} {repost}"
    );
    assert_eq!(rig.row(&id).await.withdrawn_id, None, "known gone");
    fake.release(&outside);
    assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);
    let bodies = posted(&fake);
    assert_eq!(bodies.len(), 2, "exactly one new POST /prompt: {bodies:?}");
    let new = bodies[1]["prompt_id"].as_str().unwrap();
    assert!(is_uuid_v4(new), "{new}");
    assert_ne!(new, old);
    assert_eq!(
        rig.jobs.queue_state(Lane::GpuHeavy).withdrawn,
        0,
        "the pause ended"
    );

    // A prompt that runs already is left running.
    fake.hold_prompts(true);
    let running = rig.submit(tiny_args(1), Priority::Agent).await;
    rig.executing(&running).await;
    let prompt = rig.row(&running).await.external_id.unwrap();
    let withdraw =
        lil_core::engines::comfyui::handler::ComfyWithdraw::new(Arc::downgrade(&rig.engines));
    use lil_core::jobs::Withdraw as _;
    assert_eq!(
        withdraw.withdraw(&JobId(running.clone()), &prompt).await,
        WithdrawOutcome::AlreadyStarted
    );
    assert_eq!(
        withdraw
            .withdraw(&JobId(running.clone()), "not-its-prompt")
            .await,
        WithdrawOutcome::NotPending
    );
    assert_eq!(count(&fake, "POST", &format!("/jobs/{prompt}/cancel")), 0);
    assert_eq!(
        queue_deletes(&fake).len(),
        1,
        "no delete for a running prompt"
    );
    fake.hold_prompts(false);
    assert_eq!(rig.done(&running).await.status, JobStatus::Succeeded);
}

/// The window the ruling closes (plan 4a ruling, 2026-10-24): the prompt is pending when the
/// withdrawal reads `/queue`, and ComfyUI starts it before the withdrawal acts. The delete
/// can't touch a running prompt, `/api/jobs/{id}` says it started, so it is left to run
/// (`AlreadyStarted`): the job stays the engine's and succeeds, posted once, never cancelled.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160, CORE-120
async fn a_prompt_that_starts_between_the_queue_read_and_the_withdrawal_runs_on() {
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
    let prompt = rig.row(&id).await.external_id.unwrap();
    // It stays running once it starts, until released.
    fake.hold_prompts(true);
    fake.start_after_queue_read(&prompt);
    rig.jobs.pause(Lane::GpuHeavy, PauseReason::Manual).await;
    // The withdrawal read /queue, then deleted (a no-op on a running prompt), then looked.
    let looked = |r: &FakeRequest| r.method == "GET" && bare(&r.path) == format!("/jobs/{prompt}");
    rig.until(&id, "the withdrawal looked after its delete", |_| {
        let requests = fake.requests();
        requests
            .iter()
            .position(|r| r.method == "POST" && bare(&r.path) == "/queue")
            .is_some_and(|d| requests[d..].iter().any(looked))
    })
    .await;
    let requests = fake.requests();
    let read = first_after(&requests, 0, |r| r.method == "GET" && r.path == "/queue");
    let delete = first_after(&requests, read, |r| {
        r.method == "POST" && bare(&r.path) == "/queue"
    });
    first_after(&requests, delete, |r| {
        r.method == "GET" && bare(&r.path) == format!("/jobs/{prompt}")
    });
    assert_eq!(queue_deletes(&fake), [json!([prompt])]);
    assert_eq!(count(&fake, "POST", &format!("/jobs/{prompt}/cancel")), 0);
    assert_eq!(count(&fake, "POST", "/interrupt"), 0);
    let running = rig.executing(&id).await;
    assert_eq!(running.status, JobStatus::Running, "{running:?}");
    assert_eq!(rig.jobs.queue_state(Lane::GpuHeavy).withdrawn, 0);
    fake.hold_prompts(false);
    let done = rig.done(&id).await;
    assert_eq!(done.status, JobStatus::Succeeded, "it ran on: {done:?}");
    assert_eq!(done.attempt, 1);
    assert_eq!(posted(&fake).len(), 1, "posted once");
    assert_eq!(
        rig.row(&id).await.external_id.as_deref(),
        Some(prompt.as_str())
    );
    rig.jobs.resume(Lane::GpuHeavy, PauseReason::Manual).await;
    fake.release(&outside);
}

/// CORE-160: a job of the lane that is still `submitting` when the lane pauses (here: its input
/// upload is held) posts nothing. At its POST it is held instead, back in `queue_paused` with its
/// unposted prompt id cleared, and it posts once after the resume.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160
async fn a_pause_while_submitting_holds_the_job_before_it_posts() {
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
    assert_eq!(
        rig.summary(&id).await.substatus.as_deref(),
        Some("submitting")
    );
    let state = rig.jobs.pause(Lane::GpuHeavy, PauseReason::Manual).await;
    assert_eq!(state.withdrawn, 0, "nothing was in ComfyUI: {state:?}");
    fake.hold_uploads(false);
    let held = rig
        .until(&id, "held at its POST", |j| {
            j.substatus.as_deref() == Some("queue_paused")
        })
        .await;
    assert_eq!(held.status, JobStatus::Queued);
    assert_eq!(held.pause_reasons, ["manual"]);
    let row = rig.row(&id).await;
    assert_eq!((row.external_id, row.withdrawn_id), (None, None));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(posted(&fake).is_empty(), "nothing is posted while paused");

    rig.jobs.resume(Lane::GpuHeavy, PauseReason::Manual).await;
    let done = rig.done(&id).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    assert_eq!(posted(&fake).len(), 1, "posted once, after the resume");
}

/// CORE-160: a pause that comes while a job waits out a retry's backoff holds its next attempt:
/// it returns to `queue_paused` and posts nothing until the resume, then runs as that next
/// attempt.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160, CORE-123
async fn a_pause_during_a_retry_backoff_holds_the_next_attempt() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    // Refused twice: the first attempt fails and the job waits out its backoff (1 s).
    fake.fail_next(FakeFailure::Refuse503);
    fake.fail_next(FakeFailure::Refuse503);
    let rig = Rig::new(&env);
    let id = rig.submit(tiny_args(1), Priority::Agent).await;
    rig.until(&id, "in its backoff", |j| {
        j.substatus
            .as_deref()
            .is_some_and(|s| s.starts_with("retrying_"))
    })
    .await;
    rig.jobs.pause(Lane::GpuHeavy, PauseReason::Manual).await;
    let held = rig
        .until(&id, "held after its backoff", |j| {
            j.substatus.as_deref() == Some("queue_paused")
        })
        .await;
    assert_eq!(held.status, JobStatus::Queued);
    assert_eq!(held.pause_reasons, ["manual"]);
    assert_eq!(
        rig.row(&id).await.attempt,
        2,
        "it waits as its next attempt"
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(posted(&fake).len(), 2, "only the refused attempt's POSTs");

    rig.jobs.resume(Lane::GpuHeavy, PauseReason::Manual).await;
    let done = rig.done(&id).await;
    assert_eq!(
        (done.status, done.attempt),
        (JobStatus::Succeeded, 2),
        "{done:?}"
    );
    assert_eq!(posted(&fake).len(), 3, "one POST of the next attempt");
}

/// CORE-160, CORE-120: the withdrawn prompt's id is in the row (`withdrawn_id`), so after a drain
/// (`clean`) or a crash once the withdrawal's row is written, the next start holds the job, and
/// once it is released the core asks `/api/jobs/{old}` and `/history/{old}` before its one new
/// `POST /prompt`.
async fn withdrawn_then_restarted(clean: bool) {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let outside = fake.add_outside_prompt(true, None);
    let ids = Arc::new(SeqIds::new());
    let rig = Rig::with_ids(&env, ids.clone());
    // A tool's job: a restart holds it (a job the core submits itself it never holds).
    let id = submit_as_tool(&rig, false).await;
    rig.until(&id, "queued in ComfyUI", |j| {
        j.substatus.as_deref() == Some("queued_in_engine")
    })
    .await;
    let old = rig.row(&id).await.external_id.unwrap();
    rig.jobs.pause(Lane::GpuHeavy, PauseReason::Manual).await;
    until_withdrawn(&rig, 1).await;
    rig.until(&id, "held", |j| {
        j.substatus.as_deref() == Some("queue_paused")
    })
    .await;
    if clean {
        // The drain's shutdown steps.
        rig.engines.cancel_prompts_step().run().await;
        rig.jobs.persist_interrupted_step().run().await;
    }
    let row = rig.row(&id).await;
    assert_eq!(
        (row.status, row.substatus, row.external_id.as_deref()),
        (JobStatus::Queued, Some(Substatus::QueuePaused), None)
    );
    assert_eq!(row.withdrawn_id.as_deref(), Some(old.as_str()));
    rig.close().await;

    let rig = Rig::with_ids(&env, ids);
    let marked = rig.jobs.recover_suite().await.unwrap();
    assert!(marked.is_empty(), "nothing is interrupted: {marked:?}");
    let held = rig.summary(&id).await;
    assert_eq!(
        (held.status, held.substatus.as_deref()),
        (JobStatus::Queued, Some("queue_paused"))
    );
    assert_eq!(held.pause_reasons, ["restart"]);
    let before = fake.requests().len();
    rig.jobs.release_restart_held(Lane::GpuHeavy).await;
    rig.until(&id, "queued in ComfyUI again", |j| {
        j.substatus.as_deref() == Some("queued_in_engine")
    })
    .await;
    let requests = fake.requests();
    let jobs_look = first_after(&requests, before, |r| {
        r.method == "GET" && bare(&r.path) == format!("/jobs/{old}")
    });
    let history_look = first_after(&requests, before, |r| {
        r.method == "GET" && bare(&r.path) == format!("/history/{old}")
    });
    let repost = first_after(&requests, before, |r| {
        r.method == "POST" && bare(&r.path) == "/prompt"
    });
    assert!(
        jobs_look < history_look && history_look < repost,
        "/api/jobs/{{old}}, then /history/{{old}}, then the POST: {jobs_look} {history_look} {repost}"
    );
    assert_eq!(rig.row(&id).await.withdrawn_id, None, "known gone");
    fake.release(&outside);
    assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);
    let bodies = posted(&fake);
    assert_eq!(bodies.len(), 2, "exactly one new POST /prompt: {bodies:?}");
    assert_ne!(bodies[1]["prompt_id"], old.as_str());
    rig.shutdown(env).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160, CORE-120, ARCH-021
async fn a_withdrawn_job_asks_about_its_old_prompt_after_a_drain_and_restart() {
    withdrawn_then_restarted(true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160, CORE-120, ARCH-022
async fn a_withdrawn_job_asks_about_its_old_prompt_after_a_crash() {
    withdrawn_then_restarted(false).await;
}

/// CORE-160, CORE-120: a crash after the withdrawal's row write, when the old prompt ran after
/// all (ComfyUI kept it). The row still names it in `withdrawn_id`, so the next start holds the
/// job; once released, the job finds the old prompt done and takes its outputs. Nothing is posted
/// again: the work never runs twice.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160, CORE-120
async fn a_withdrawn_prompt_that_ran_after_all_is_taken_up_never_posted_again() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let mut row = earlier_row(
        "j_00000000000000b1",
        "00000000-0000-4000-8000-0000000000b1",
        Substatus::QueuePaused,
        false,
    );
    post_as_earlier_core(&fake, &row).await;
    let old = row.external_id.take().unwrap();
    row.withdrawn_id = Some(old.clone());
    row.started_utc = None;
    let client = ComfyClient::new(&fake.url()).unwrap();
    let deadline = Instant::now() + DEADLINE;
    while client.history(&old).await.unwrap().is_none() {
        assert!(Instant::now() < deadline, "the old prompt did not finish");
        tokio::time::sleep(POLL).await;
    }
    let posts_before = posted(&fake).len();

    let rig = Rig::new(&env);
    record::insert(rig.states.suite(), row.clone())
        .await
        .unwrap();
    let marked = rig.jobs.recover_suite().await.unwrap();
    assert!(marked.is_empty(), "{marked:?}");
    assert_eq!(rig.summary(&row.job_id).await.pause_reasons, ["restart"]);
    let before = fake.requests().len();
    rig.jobs.release_restart_held(Lane::GpuHeavy).await;
    let done = rig.done(&row.job_id).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    assert_eq!(
        done.result.unwrap().artifacts.len(),
        1,
        "the old run's output"
    );
    assert_eq!(
        posted(&fake).len(),
        posts_before,
        "nothing was posted again: {:?}",
        &fake.requests()[before..]
    );
    let requests = fake.requests();
    first_after(&requests, before, |r| {
        r.method == "GET" && bare(&r.path) == format!("/jobs/{old}")
    });
    let after = rig.row(&row.job_id).await;
    assert_eq!(
        (after.external_id.as_deref(), after.withdrawn_id),
        (Some(old.as_str()), None)
    );
    rig.shutdown(env).await;
}

/// A job held after its retry backoff (a pause came meanwhile) and then cancelled ends
/// `cancelled` at once, without waiting for a resume.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160, CORE-123
async fn a_cancel_of_a_job_held_after_its_backoff_ends_it_at_once() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    fake.fail_next(FakeFailure::Refuse503);
    fake.fail_next(FakeFailure::Refuse503);
    let rig = Rig::new(&env);
    let id = rig.submit(tiny_args(1), Priority::Agent).await;
    rig.until(&id, "in its backoff", |j| {
        j.substatus
            .as_deref()
            .is_some_and(|s| s.starts_with("retrying_"))
    })
    .await;
    rig.jobs.pause(Lane::GpuHeavy, PauseReason::Manual).await;
    rig.until(&id, "held after its backoff", |j| {
        j.substatus.as_deref() == Some("queue_paused")
    })
    .await;
    rig.jobs
        .cancel(&rig.caller(), &JobId(id.clone()))
        .await
        .unwrap();
    let done = rig.done(&id).await;
    assert_eq!(done.status, JobStatus::Cancelled, "{done:?}");
    assert_eq!(posted(&fake).len(), 2, "nothing more was posted");
    assert_eq!(rig.jobs.queue_state(Lane::GpuHeavy).held, 0);
}

/// ComfyUI takes the withdrawal's delete and then answers nothing. The pause answers at once, and
/// the looks run without the POST's lock: a cancel (or the shutdown step's `cancel_all`) reaches
/// ComfyUI while they still wait.
async fn hung_after_the_delete(shutdown: bool) {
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
    let prompt = rig.row(&id).await.external_id.unwrap();
    fake.stall_after_delete(Stall::Hang);
    let began = Instant::now();
    rig.jobs.pause(Lane::GpuHeavy, PauseReason::Manual).await;
    assert!(
        began.elapsed() < Duration::from_secs(1),
        "the pause waited: {:?}",
        began.elapsed()
    );
    rig.until(&id, "the delete was sent", |_| {
        queue_deletes(&fake) == [json!([prompt])]
    })
    .await;
    let began = Instant::now();
    let cancel = if shutdown {
        let step = rig.engines.cancel_prompts_step();
        tokio::spawn(async move { step.run().await })
    } else {
        let (jobs, caller, job) = (rig.jobs.clone(), rig.caller(), JobId(id.clone()));
        tokio::spawn(async move {
            let _ = jobs.cancel(&caller, &job).await;
        })
    };
    rig.until(&id, "the cancel reached ComfyUI", |_| {
        count(&fake, "POST", &format!("/jobs/{prompt}/cancel")) == 1
    })
    .await;
    assert!(
        began.elapsed() < Duration::from_secs(2),
        "the cancel waited for the looks: {:?}",
        began.elapsed()
    );
    fake.hang_http(false);
    cancel.await.unwrap();
    let done = rig.done(&id).await;
    let want = if shutdown {
        JobStatus::Failed
    } else {
        JobStatus::Cancelled
    };
    assert_eq!(done.status, want, "{done:?}");
    fake.release(&outside);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160, ARCH-021
async fn a_hung_comfyui_never_holds_up_the_pause_or_a_cancel() {
    hung_after_the_delete(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160, ARCH-021
async fn a_hung_comfyui_never_holds_up_the_shutdown_steps_cancel() {
    hung_after_the_delete(true).await;
}

/// Plan 4a ruling, 2026-10-24: ComfyUI takes the delete and then answers none of the withdrawal's
/// looks, so the attempt follows the prompt on. When it later finds it gone, that is the
/// withdrawal: the job returns to `queue_paused` with the id in `withdrawn_id` (never "cancelled
/// from outside the suite"), and the resume asks about the old id before its one new POST.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160, CORE-120
async fn a_gone_prompt_after_an_unseen_withdrawal_is_withdrawn() {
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
    let old = rig.row(&id).await.external_id.unwrap();
    fake.stall_after_delete(Stall::Refuse);
    let withdraw =
        lil_core::engines::comfyui::handler::ComfyWithdraw::new(Arc::downgrade(&rig.engines));
    use lil_core::jobs::Withdraw as _;
    assert_eq!(
        withdraw.withdraw(&JobId(id.clone()), &old).await,
        WithdrawOutcome::NotPending,
        "no look answered"
    );
    assert_eq!(queue_deletes(&fake), [json!([old])]);
    assert_eq!(
        rig.summary(&id).await.substatus.as_deref(),
        Some("queued_in_engine"),
        "it is followed on"
    );
    // The lane pauses while ComfyUI still refuses: this pause's own withdrawal can't read
    // `/queue`, and nothing is withdrawn yet.
    let before = fake.requests().len();
    rig.jobs.pause(Lane::GpuHeavy, PauseReason::Manual).await;
    rig.until(&id, "the pause's withdrawal read /queue", |_| {
        fake.requests()[before..]
            .iter()
            .any(|r| r.method == "GET" && r.path == "/queue")
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    fake.refuse_http(false);
    let held = rig
        .until(&id, "withdrawn once it was found gone", |j| {
            j.substatus.as_deref() == Some("queue_paused")
        })
        .await;
    assert_eq!(held.status, JobStatus::Queued, "{held:?}");
    assert_eq!(held.error, None, "never cancelled from outside: {held:?}");
    assert_eq!(held.pause_reasons, ["manual"]);
    let row = rig.row(&id).await;
    assert_eq!(
        (row.external_id.as_deref(), row.withdrawn_id.as_deref()),
        (None, Some(old.as_str()))
    );
    assert_eq!(count(&fake, "POST", &format!("/jobs/{old}/cancel")), 0);

    let before = fake.requests().len();
    rig.jobs.resume(Lane::GpuHeavy, PauseReason::Manual).await;
    rig.until(&id, "queued in ComfyUI again", |j| {
        j.substatus.as_deref() == Some("queued_in_engine")
    })
    .await;
    let requests = fake.requests();
    let jobs_look = first_after(&requests, before, |r| {
        r.method == "GET" && bare(&r.path) == format!("/jobs/{old}")
    });
    let history_look = first_after(&requests, before, |r| {
        r.method == "GET" && bare(&r.path) == format!("/history/{old}")
    });
    let repost = first_after(&requests, before, |r| {
        r.method == "POST" && bare(&r.path) == "/prompt"
    });
    assert!(
        jobs_look < history_look && history_look < repost,
        "{jobs_look} {history_look} {repost}"
    );
    fake.release(&outside);
    assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);
    assert_eq!(posted(&fake).len(), 2, "exactly one new POST /prompt");
}

/// Plan 4a ruling, 2026-10-24: a retry of a job whose row still names a withdrawn prompt copies
/// the id. While that prompt still runs in ComfyUI the retry posts nothing (it never takes over
/// the other job's prompt); once it ended, the retry posts its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160, CORE-120
async fn a_retry_waits_for_the_withdrawn_prompt_of_the_job_it_retries() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let mut original = earlier_row(
        "j_00000000000000c1",
        "00000000-0000-4000-8000-0000000000c1",
        Substatus::Interrupted,
        false,
    );
    fake.hold_prompts(true);
    post_as_earlier_core(&fake, &original).await;
    let old = original.external_id.take().unwrap();
    original.withdrawn_id = Some(old.clone());
    original.finished_utc = Some(0);
    let rig = Rig::new(&env);
    record::insert(rig.states.suite(), original.clone())
        .await
        .unwrap();
    let mut caller = rig.caller();
    caller.retry_of = Some(JobId(original.job_id.clone()));
    let spec = prompt_spec(
        tiny_args(1),
        Priority::Agent,
        "test",
        None,
        DEFAULT_EXPECTED_SECS,
    );
    let retry = rig.jobs.submit(&caller, spec).await.unwrap().job_id;
    assert_eq!(
        rig.row(&retry).await.withdrawn_id.as_deref(),
        Some(old.as_str()),
        "the id is copied"
    );
    // It waits (no retry used up) while the old prompt runs, over several of its looks, posting
    // nothing.
    let deadline = Instant::now() + DEADLINE;
    while count(&fake, "GET", &format!("/jobs/{old}")) < 3 {
        assert!(
            Instant::now() < deadline,
            "the retry doesn't look at the old prompt"
        );
        tokio::time::sleep(POLL).await;
    }
    let waiting = rig.summary(&retry).await;
    assert_eq!(
        (
            waiting.status,
            waiting.substatus.as_deref(),
            waiting.attempt
        ),
        (JobStatus::Queued, Some("submitting"), 1),
        "{waiting:?}"
    );
    assert!(
        waiting.waiting_for_earlier_prompt,
        "its summary says what it waits for"
    );
    assert_eq!(posted(&fake).len(), 1, "only the old prompt");
    let (tx, mut rx) = mpsc::channel(256);
    rig.events.attach(7, tx);
    rig.events
        .subscribe(7, &[format!("job:{retry}")], &BTreeMap::new())
        .await;
    fake.hold_prompts(false);
    fake.release(&old);
    let done = rig.done(&retry).await;
    // The flag cleared when the old prompt went, while the retry was still submitting: its
    // summary was published then, not first at its next state change.
    let mut cleared_while_submitting = false;
    while let Ok(line) = rx.try_recv() {
        let v: Value = serde_json::from_str(&line).unwrap();
        let job = &v["params"]["data"]["job"];
        if v["params"]["data"]["kind"] == "status"
            && job["substatus"] == "submitting"
            && job.get("waiting_for_earlier_prompt").is_none()
        {
            cleared_while_submitting = true;
        }
    }
    assert!(
        cleared_while_submitting,
        "a submitting summary without the flag was published"
    );
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    assert_eq!(done.attempt, 1, "the wait used no retry");
    assert!(!done.waiting_for_earlier_prompt);
    let bodies = posted(&fake);
    assert_eq!(bodies.len(), 2, "one POST of its own: {bodies:?}");
    assert_ne!(bodies[1]["prompt_id"], old.as_str());
    assert_eq!(rig.row(&retry).await.withdrawn_id, None);
}

/// CORE-117 (Appendix G, plan 4a ruling, 2026-10-24): an output node that has no
/// `filename_prefix` (a sampler marked `output_node`, with a `save_prefix` of its own, as
/// Easy-Use's are) is judged like any other node: when it runs again on a new seed, the run is
/// not all cached. Only the Save node, whose prefix the suite sets, may run again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-117
async fn an_output_node_without_a_filename_prefix_is_judged_too() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    fake.set_object_info(json!({
        "EmptyImage": {
            "input": {"required": {"width": ["INT", {}], "height": ["INT", {}],
                                   "batch_size": ["INT", {}], "color": ["INT", {}]}},
            "output": ["IMAGE"], "output_name": ["IMAGE"], "name": "EmptyImage",
            "display_name": "EmptyImage", "category": "image", "output_node": false,
            "api_node": false,
        },
        "FakeOutputSampler": {
            "input": {"required": {"image": ["IMAGE"], "seed": ["INT", {}],
                                   "save_prefix": ["STRING", {}]}},
            "output": ["IMAGE"], "output_name": ["IMAGE"], "name": "FakeOutputSampler",
            "display_name": "Fake output sampler", "category": "sampling",
            "output_node": true, "api_node": false,
        },
        "SaveImage": {
            "input": {"required": {"images": ["IMAGE"], "filename_prefix": ["STRING", {}]}},
            "output": [], "output_name": [], "name": "SaveImage", "display_name": "Save Image",
            "category": "image", "output_node": true, "api_node": false,
        },
    }));
    let rig = Rig::new(&env);
    let graph = json!({
        "1": {"class_type": "EmptyImage",
              "inputs": {"width": 64, "height": 64, "batch_size": 1, "color": 0}},
        "3": {"class_type": "FakeOutputSampler",
              "inputs": {"image": ["1", 0], "seed": 2, "save_prefix": "easy"}},
        "2": {"class_type": "SaveImage",
              "inputs": {"images": ["3", 0], "filename_prefix": "ComfyUI"}},
    });
    // A new seed: the sampler runs again while the image is cached. Something changed.
    fake.cached_nodes(&["1"]);
    let id = rig.submit(json!({"graph": graph}), Priority::Agent).await;
    let done = rig.done(&id).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    assert!(!done.all_cached, "the sampler ran: {done:?}");
    // Nothing but the Save ran again: every judged node was cached.
    fake.cached_nodes(&["1", "3"]);
    let id = rig.submit(json!({"graph": graph}), Priority::Agent).await;
    let done = rig.done(&id).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    assert!(done.all_cached, "{done:?}");
}

/// ComfyUI hangs before the withdrawal's `/queue` read answers. The part under the POST's lock is
/// bounded (5 s), so a cancel reaches ComfyUI within that, not after the client's 10 s request
/// timeout.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160, ARCH-021
async fn a_hung_queue_read_holds_a_cancel_only_briefly() {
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
    let prompt = rig.row(&id).await.external_id.unwrap();
    fake.hang_http(true);
    let before = fake.requests().len();
    rig.jobs.pause(Lane::GpuHeavy, PauseReason::Manual).await;
    rig.until(&id, "the withdrawal reads /queue", |_| {
        fake.requests()[before..]
            .iter()
            .any(|r| r.method == "GET" && r.path == "/queue")
    })
    .await;
    let began = Instant::now();
    let (jobs, caller, job) = (rig.jobs.clone(), rig.caller(), JobId(id.clone()));
    let cancel = tokio::spawn(async move {
        let _ = jobs.cancel(&caller, &job).await;
    });
    rig.until(&id, "the cancel reached ComfyUI", |_| {
        count(&fake, "POST", &format!("/jobs/{prompt}/cancel")) == 1
    })
    .await;
    assert!(
        began.elapsed() < Duration::from_secs(8),
        "the cancel waited past the bound: {:?}",
        began.elapsed()
    );
    assert!(queue_deletes(&fake).is_empty(), "nothing was deleted");
    fake.hang_http(false);
    cancel.await.unwrap();
    assert_eq!(rig.done(&id).await.status, JobStatus::Cancelled);
    fake.release(&outside);
}

/// A job with external side effects is never withdrawn (it is never posted again by itself).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160, CORE-128
async fn external_side_effects_jobs_are_never_withdrawn() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let outside = fake.add_outside_prompt(true, None);
    let rig = Rig::new(&env);
    let id = rig.submit_external(tiny_args(1), Priority::Agent).await;
    rig.until(&id, "queued in ComfyUI", |j| {
        j.substatus.as_deref() == Some("queued_in_engine")
    })
    .await;
    let prompt = rig.row(&id).await.external_id.unwrap();
    let state = rig.jobs.pause(Lane::GpuHeavy, PauseReason::Manual).await;
    assert_eq!(state.withdrawn, 0, "{state:?}");
    assert_eq!(count(&fake, "POST", &format!("/jobs/{prompt}/cancel")), 0);
    let job = rig.summary(&id).await;
    assert_eq!(
        job.substatus.as_deref(),
        Some("queued_in_engine"),
        "it stays: {job:?}"
    );
    // It runs once the outside prompt is done, paused lane or not: it is in ComfyUI already.
    fake.release(&outside);
    assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);
    assert_eq!(posted(&fake).len(), 1);
    rig.jobs.resume(Lane::GpuHeavy, PauseReason::Manual).await;
}
