//! Cancel, restarts, OOM (ARCH-021, QA-009, ARCH-072).

use lil_core::lifecycle::ShutdownPhase;

use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-021
async fn cancel_never_posts_interrupt() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    fake.hold_prompts(true);
    let rig = Rig::new(&env);
    let id = rig.submit(tiny_args(1), Priority::Agent).await;
    rig.executing(&id).await;
    let prompt_id = rig.row(&id).await.external_id.unwrap();
    rig.jobs
        .cancel(&rig.caller(), &JobId(id.clone()))
        .await
        .unwrap();
    let done = rig.done(&id).await;
    assert_eq!(done.status, JobStatus::Cancelled, "{done:?}");
    assert_eq!(
        count(&fake, "POST", &format!("/jobs/{prompt_id}/cancel")),
        1,
        "{:?}",
        fake.requests()
    );
    assert!(
        !fake
            .requests()
            .iter()
            .any(|r| r.path.ends_with("/interrupt"))
    );
    assert_eq!(
        count(&fake, "POST", "/jobs/cancel"),
        0,
        "never the bulk cancel"
    );
    assert_eq!(posted(&fake).len(), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-021, ARCH-069
async fn the_shutdown_step_cancels_only_the_suites_prompts() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    fake.hold_prompts(true);
    let rig = Rig::new(&env);
    let id = rig.submit(tiny_args(1), Priority::User).await;
    rig.executing(&id).await;
    let outside = fake.add_outside_prompt(false, None);
    let step = rig.engines.cancel_prompts_step();
    assert_eq!(step.phase(), ShutdownPhase::CancelEnginePrompts);
    step.run().await;
    let done = rig.done(&id).await;
    assert_eq!(
        (done.status, done.substatus.as_deref()),
        (JobStatus::Failed, Some("interrupted")),
        "{done:?}"
    );
    let prompt_id = rig.row(&id).await.external_id.unwrap();
    assert_eq!(
        count(&fake, "POST", &format!("/jobs/{prompt_id}/cancel")),
        1
    );
    assert!(
        !fake
            .requests()
            .iter()
            .any(|r| r.path.contains(&outside) || r.path.ends_with("/interrupt")),
        "{:?}",
        fake.requests()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-009, CORE-128
async fn comfyui_killed_mid_job_interrupts_salvages_and_never_resubmits() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let rig = Rig::new(&env);
    // One of two outputs is written, then ComfyUI restarts and forgets the prompt.
    fake.restart(1);
    let id = rig.submit(tiny_args(2), Priority::User).await;
    let done = rig.done(&id).await;
    assert_eq!(
        (done.status, done.substatus.as_deref()),
        (JobStatus::Failed, Some("interrupted")),
        "{done:?}"
    );
    let salvaged = done.result.unwrap().artifacts;
    assert_eq!(salvaged.len(), 1, "{salvaged:?}");
    let prefix = format!("lil_{}_", &id[2..]);
    let staged = Path::new(&salvaged[0].path);
    assert!(staged.is_file());
    assert!(
        staged
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with(&prefix)
    );
    assert!(
        files_with_prefix(&fake.output_dir(), &prefix).is_empty(),
        "moved, not copied"
    );
    assert_eq!(posted(&fake).len(), 1, "never resubmitted");
    assert!(
        rig.all_jobs().await.iter().all(|j| j.retry_of.is_none()),
        "a user job is not re-run"
    );
}

/// ComfyUI restarts while a `comfy.prompt` job is being cancelled: you cancelled it, so it is
/// cancelled and not interrupted, and what it had made stays in ComfyUI's folder.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-021, QA-009
async fn a_restart_during_a_cancel_leaves_a_cancelled_job() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    fake.hold_next_after(1);
    fake.hold_cancels(true);
    let rig = Rig::new(&env);
    let id = rig.submit(tiny_args(2), Priority::Agent).await;
    let outputs = || files_with_prefix(&fake.output_dir(), "lil_").len();
    rig.until(&id, "one output", |_| outputs() == 1).await;
    rig.jobs
        .cancel(&rig.caller(), &JobId(id.clone()))
        .await
        .unwrap();
    fake.restart(0);
    let done = rig.done(&id).await;
    assert_eq!(done.status, JobStatus::Cancelled, "{done:?}");
    assert_eq!(outputs(), 1, "nothing was salvaged");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-009, CORE-128
async fn agent_jobs_rerun_once_while_the_core_runs() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let rig = Rig::new(&env);
    fake.restart(1);
    let id = rig.submit(tiny_args(2), Priority::Agent).await;
    let done = rig.done(&id).await;
    assert_eq!(done.substatus.as_deref(), Some("interrupted"), "{done:?}");
    let deadline = Instant::now() + DEADLINE;
    let rerun = loop {
        let reruns: Vec<JobSummary> = rig
            .all_jobs()
            .await
            .into_iter()
            .filter(|j| j.retry_of.as_deref() == Some(id.as_str()))
            .collect();
        if !reruns.is_empty() {
            assert_eq!(reruns.len(), 1, "{reruns:?}");
            break reruns[0].clone();
        }
        assert!(Instant::now() < deadline, "no re-run");
        tokio::time::sleep(POLL).await;
    };
    assert_eq!(rig.done(&rerun.job_id).await.status, JobStatus::Succeeded);
    let ids: Vec<Value> = posted(&fake)
        .iter()
        .map(|b| b["prompt_id"].clone())
        .collect();
    assert_eq!(ids.len(), 2, "the original and its one re-run: {ids:?}");
    assert_ne!(ids[0], ids[1]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-072
async fn oom_frees_then_retries_at_most_twice() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    for _ in 0..3 {
        fake.fail_next(FakeFailure::Oom);
    }
    let rig = Rig::new(&env);
    let id = rig.submit(tiny_args(1), Priority::Agent).await;
    let failed = rig.done(&id).await;
    assert_eq!(
        (failed.status, failed.attempt),
        (JobStatus::Failed, 3),
        "{failed:?}"
    );
    assert_eq!(failed.error.unwrap().code, "comfyui.out_of_memory");
    assert_eq!(posted(&fake).len(), 3);
    assert_eq!(
        count(&fake, "POST", "/free"),
        2,
        "a /free before each retry only"
    );
    // Each failed run reports its execution window (CORE-065).
    let windows = job_windows(&rig, &id);
    assert_eq!(windows.len(), 3, "{windows:?}");
    assert!(windows.iter().all(|w| !w.ok), "{windows:?}");

    for _ in 0..2 {
        fake.fail_next(FakeFailure::Oom);
    }
    let id = rig.submit(tiny_args(1), Priority::Agent).await;
    let done = rig.done(&id).await;
    assert_eq!(
        (done.status, done.attempt),
        (JobStatus::Succeeded, 3),
        "{done:?}"
    );
    // Each retry follows its /free.
    let calls: Vec<String> = job_requests(&fake)
        .into_iter()
        .filter(|r| r.method == "POST")
        .map(|r| bare(&r.path).to_string())
        .filter(|p| p == "/prompt" || p == "/free")
        .skip(5)
        .collect();
    assert_eq!(calls, ["/prompt", "/free", "/prompt", "/free", "/prompt"]);
}

/// The websocket is gone when ComfyUI runs out of memory, so only the prompt's history tells: it is
/// known for what it is there too, and the job is tried again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-072, CORE-120
async fn an_out_of_memory_that_only_the_history_tells_is_retried() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    fake.hold_prompts(true);
    fake.oom_next(1);
    let rig = Rig::new(&env);
    let id = rig.submit(tiny_args(1), Priority::Agent).await;
    rig.executing(&id).await;
    let prompt_id = rig.row(&id).await.external_id.unwrap();
    fake.refuse_ws(true);
    fake.hold_prompts(false);
    let client = ComfyClient::new(&fake.url()).unwrap();
    let deadline = Instant::now() + DEADLINE;
    while client.history(&prompt_id).await.unwrap().is_none() {
        assert!(Instant::now() < deadline, "the prompt never ended");
        tokio::time::sleep(POLL).await;
    }
    // The next attempt needs one.
    fake.refuse_ws(false);
    let done = rig.done(&id).await;
    assert_eq!(
        (done.status, done.attempt),
        (JobStatus::Succeeded, 2),
        "{done:?}"
    );
    assert_eq!(posted(&fake).len(), 2);
    assert_eq!(count(&fake, "POST", "/free"), 1);
}

/// The last out of memory after the two retries fails with Appendix G's advice (CORE-163).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-163
async fn out_of_memory_fails_with_advice_after_two_retries() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    fake.oom_next(3);
    let rig = Rig::new(&env);
    let id = submit_as_tool(&rig, false).await;
    let failed = rig.done(&id).await;
    assert_eq!(failed.status, JobStatus::Failed, "{failed:?}");
    assert_eq!(posted(&fake).len(), 3, "the first try and two retries");
    let error = failed.error.expect("the job's error");
    assert_eq!(error.code, "comfyui.out_of_memory");
    assert_eq!(
        error.message,
        "ComfyUI ran out of GPU memory, also on 2 retries."
    );
    let fix = error.fix.expect("a fix");
    assert_eq!(
        fix.user_hint.as_deref(),
        Some(
            "Close other programs that use the GPU, or choose the model profile's lighter \
             variant, then retry."
        )
    );
    assert_eq!(
        (fix.ui_action.id.as_str(), fix.ui_action.label.as_str()),
        ("retry_job", "Retry the job")
    );
    let hint = fix.agent_hint.expect("the job.retry hint");
    assert_eq!(
        (hint.tool.as_str(), &hint.arguments),
        ("job.retry", &json!({"job_id": id}))
    );
    assert_eq!(error.retry, lil_protocol::RetryPolicy::AfterResolve);
    assert!(
        error.detail.is_some_and(|d| d.untrusted),
        "ComfyUI's own text stays untrusted"
    );
}

/// Paid work's out of memory is final at once and says that a retry is charged again; it has
/// no one-click retry (plan 4a ruling, 2026-10-24).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-163, CORE-128
async fn external_out_of_memory_says_a_retry_is_charged_again() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    fake.oom_next(1);
    let rig = Rig::new(&env);
    let id = submit_as_tool(&rig, true).await;
    let failed = rig.done(&id).await;
    assert_eq!(
        (failed.status, failed.attempt),
        (JobStatus::Failed, 1),
        "{failed:?}"
    );
    assert_eq!(posted(&fake).len(), 1, "paid work is never re-posted");
    let error = failed.error.expect("the job's error");
    assert_eq!(error.code, "comfyui.out_of_memory");
    assert_eq!(
        error.message,
        "ComfyUI ran out of GPU memory. The job has external side effects, so it was not retried."
    );
    let fix = error.fix.expect("a fix");
    assert_eq!(
        fix.user_hint.as_deref(),
        Some(
            "Close other programs that use the GPU, or choose the model profile's lighter \
             variant. Retrying runs the paid call again, and it is charged again."
        )
    );
    assert_eq!(fix.ui_action.id, "show_job", "no one-click retry");
    assert_eq!(fix.agent_hint, None, "no job.retry hint");
    assert_eq!(error.retry, lil_protocol::RetryPolicy::AfterResolve);
}
