//! Re-runs, retries and interruptions: which ended jobs can run again, by whom, and in which
//! project.

use super::*;

/// Earlier behaviour: an agent never retries a job that was already re-run automatically (the
/// re-run is the retry); it is told which job that is. From plan 4a nobody does (Appendix G: only
/// the newest attempt is retried), you neither.
#[tokio::test(start_paused = true)] // spec: CORE-128, CORE-146, QA-009
async fn nobody_retries_a_job_that_was_re_run_automatically() {
    let fx = Fx::suite().await;
    let lost = fx
        .submit(spec(
            Lane::Cpu,
            Priority::Agent,
            json!({"fail": "interrupted"}),
        ))
        .await;
    fx.finished(&lost.job_id).await;
    let rerun = fx
        .event_until(|d| d["kind"] == "job" && d["job"]["retry_of"] == lost.job_id.as_str())
        .await
        .unwrap();
    let rerun = rerun["job"]["job_id"].as_str().unwrap().to_string();
    fx.finished(&rerun).await;
    let id = JobId(lost.job_id.clone());
    for agent in [CallerKind::Cli, CallerKind::Mcp, CallerKind::Assistant] {
        let e = fx
            .jobs
            .retry_origin(&fx.ctx_as(agent.clone(), None, "t_agent"), &id)
            .await
            .unwrap_err();
        assert_eq!(e.code, "job.not_retryable", "{agent}");
        assert_eq!(e.data.as_ref().unwrap()["rerun"], rerun.as_str(), "{agent}");
        assert!(e.message.contains(&rerun), "{}", e.message);
    }
    let you = fx.ctx_as(CallerKind::Ui("app".into()), None, "t_ui");
    let e = fx.jobs.retry_origin(&you, &id).await.unwrap_err();
    assert_eq!(e.code, "job.not_retryable");
    assert!(e.message.contains("already retried as"), "{}", e.message);
    // The re-run itself was never re-run, so it can be retried.
    fx.jobs
        .retry_origin(&fx.ctx(), &JobId(rerun.clone()))
        .await
        .unwrap();
    fx.shutdown().await;
}

/// A job whose Record step is still running when the shutdown's grace ends is left to write its
/// own final state, so the row agrees with the run it recorded.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-021, ARCH-075
async fn a_record_step_that_outlasts_the_grace_still_ends_the_row_as_recorded() {
    let fx = Fx::workspace().await;
    let (entered_tx, entered_rx) = std::sync::mpsc::channel::<()>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let (entered_tx, go_rx) = (Mutex::new(entered_tx), Mutex::new(go_rx));
    // The hook runs on a blocking thread, in the Record step, after its manifest edit.
    fx.failpoints.on(
        "store.after_manifest",
        Box::new(move || {
            let _ = entered_tx.lock().unwrap().send(());
            let _ = go_rx.lock().unwrap().recv_timeout(Duration::from_secs(60));
            Ok(())
        }),
    );
    let job = fx
        .submit(spec(Lane::Cpu, Priority::Agent, json!({"record": true})))
        .await;
    tokio::task::spawn_blocking(move || entered_rx.recv_timeout(Duration::from_secs(30)))
        .await
        .unwrap()
        .expect("the Record step began");
    fx.jobs.persist_interrupted_step().run().await;
    let row = fx.row(&job.job_id).await;
    assert_eq!(
        (row.status, row.substatus),
        (JobStatus::Running, Some(Substatus::Ingesting)),
        "the shutdown step never marks a job in its Record step"
    );
    go_tx.send(()).unwrap();
    let end = fx.finished(&job.job_id).await;
    assert_eq!(end.status, JobStatus::Succeeded, "{end:?}");
    assert!(end.result.unwrap().structured["handoff"].is_object());
    fx.shutdown().await;
}

/// A retry runs in the retried job's project, not in the one the retrying session would resolve
/// (its active project).
#[test] // spec: ARCH-088, ARCH-098, CORE-146
fn a_retry_runs_in_the_retried_jobs_project() {
    let env = TestEnv::new();
    let ws = env.copy_fixture_workspace("jobs");
    env.register_workspace(&ws, true);
    let _core = lil_core::start_in_thread(lil_core::CoreConfig {
        clock: FakeClock::new(),
        ids: Arc::new(SeqIds::new()),
        test_parent_pid: None,
        ..lil_core::CoreConfig::for_env(env.env.clone()).unwrap()
    });
    let session = |project: &str| {
        let mut pipe = lil_testkit::RawPipe::connect(&env);
        let hello = pipe.hello(json!({"workspace": env.workspace_id(&ws)}));
        assert_eq!(hello["result"]["status"], "ok", "{hello}");
        // A call that names a project makes it the session's active project (ARCH-088).
        pipe.tool_ok("test.settings", json!({"project": project}), None);
        pipe
    };
    let mut first = session("castle");
    let job = first.tool_ok(
        "test.job",
        json!({"lane": "cpu", "fail": "final"}),
        Some("make"),
    )["job"]
        .clone();
    assert_eq!(job["project"], "castle", "{job}");
    let id = job["job_id"].as_str().unwrap().to_string();
    let waited = first.tool_ok("job.wait", json!({"job_id": id, "timeout_s": 30}), None);
    assert_eq!(waited["job"]["status"], "failed", "{waited}");

    let mut other = session("sketchbook");
    let retried = other.tool_ok("job.retry", json!({"job_id": id}), Some("again"));
    assert_eq!(retried["job"]["project"], "castle", "{retried}");
}

/// QA-004, QA-007: a finished job's `error.retry` is about the job, never about sending its call
/// again (the call's idempotency key gives back the same job): `after_resolve` with a `job.retry`
/// hint for a failed job, `auto` only for the one automatic re-run, and `after_resolve` without a
/// hint for `interrupted_unknown`. A recovered row's stale transient error is replaced by the
/// core's own.
#[tokio::test(start_paused = true)] // spec: QA-004, QA-007, CORE-128
async fn a_finished_jobs_error_says_how_to_retry_the_job() {
    use lil_protocol::RetryPolicy;
    let fx = Fx::suite().await;
    let hint = |e: &ErrorBody| {
        e.fix
            .as_ref()
            .and_then(|f| f.agent_hint.as_ref())
            .map(|h| (h.tool.clone(), h.arguments.clone()))
    };
    // `store.io` says `same_idempotency_key` for a call; the job that failed with it says
    // `job.retry`.
    let failed = fx
        .submit(spec(
            Lane::Cpu,
            Priority::Agent,
            json!({"fail": "retryable_always"}),
        ))
        .await;
    let end = fx.finished(&failed.job_id).await;
    let error = end.error.unwrap();
    assert_eq!(error.code, "store.io");
    assert_eq!(error.retry, RetryPolicy::AfterResolve);
    assert_eq!(
        hint(&error),
        Some(("job.retry".to_string(), json!({"job_id": failed.job_id})))
    );

    // An interrupted agent job is re-run once by the core: `auto` there, and only there.
    let rerun = fx
        .submit(spec(
            Lane::Cpu,
            Priority::Agent,
            json!({"fail": "interrupted"}),
        ))
        .await;
    let end = fx.finished(&rerun.job_id).await;
    assert_eq!(end.error.unwrap().retry, RetryPolicy::Auto);
    let mut external = spec(Lane::Cpu, Priority::Agent, json!({"fail": "interrupted"}));
    external.external_side_effects = true;
    let external = fx.submit(external).await;
    let error = fx.finished(&external.job_id).await.error.unwrap();
    assert_eq!(
        error.retry,
        RetryPolicy::AfterResolve,
        "not re-run (P3-R21)"
    );
    assert_eq!(hint(&error), None, "only you can retry it");

    let unknown = fx
        .submit(spec(Lane::Cpu, Priority::Agent, json!({"fail": "unknown"})))
        .await;
    fx.event_until(|d| {
        d["job"]["job_id"] == unknown.job_id.as_str()
            && d["job"]["substatus"] == "interrupted_unknown"
    })
    .await;
    let error = fx.row(&unknown.job_id).await.error.unwrap();
    assert_eq!(error.retry, RetryPolicy::AfterResolve);
    assert_eq!(hint(&error), None);

    // An earlier core: a job that kept an earlier attempt's transient error, and an engine job
    // with external side effects stuck in `submitting`.
    let retrying = fx.submit(gated(Lane::Cpu, Priority::Agent, "never")).await;
    fx.handler.until_started(&retrying.job_id).await;
    let stale = record::Change {
        error: Some(Some(ErrorBody::new(
            &codes::STORE_IO,
            "an earlier attempt",
            "t",
        ))),
        ..record::Change::default()
    };
    record::update(&fx.states.suite_db(), &retrying.job_id, stale, 0)
        .await
        .unwrap()
        .unwrap();
    let mut stuck = gated(Lane::GpuHeavy, Priority::Agent, "never");
    stuck.engine = Some(EngineKind::ComfyUi);
    stuck.external_side_effects = true;
    let stuck = fx.submit(stuck).await;
    fx.handler.until_started(&stuck.job_id).await;
    let restarted = Jobs::new(
        fx.states.clone(),
        fx.hub.clone(),
        fx.events.clone(),
        fx.clock.clone(),
        Arc::new(SeqIds::new()),
        fx.failpoints.clone(),
    );
    restarted.register(Arc::new(TestHandler::default()));
    restarted.recover_suite().await.unwrap();
    let row = fx.row(&retrying.job_id).await;
    assert_eq!(row.substatus, Some(Substatus::Interrupted));
    let error = row.error.unwrap();
    assert_eq!(
        (error.code.as_str(), error.retry),
        ("core.draining", RetryPolicy::AfterResolve)
    );
    assert_eq!(
        hint(&error),
        Some(("job.retry".to_string(), json!({"job_id": retrying.job_id})))
    );
    let row = fx.row(&stuck.job_id).await;
    assert_eq!(row.substatus, Some(Substatus::InterruptedUnknown));
    let error = row.error.unwrap();
    assert_eq!(
        (error.code.as_str(), error.retry),
        ("core.draining", RetryPolicy::AfterResolve)
    );
    assert_eq!(hint(&error), None);
    fx.shutdown().await;
}

/// `job.wait` on an `interrupted_unknown` job returns at once with `done`: only you can resolve
/// it, so a wait loop on it would never end.
#[tokio::test(start_paused = true)] // spec: AI-113, QA-007
async fn job_wait_is_done_for_an_interrupted_unknown_job() {
    let fx = Fx::suite().await;
    let job = fx
        .submit(spec(Lane::Cpu, Priority::Agent, json!({"fail": "unknown"})))
        .await;
    fx.event_until(|d| {
        d["job"]["job_id"] == job.job_id.as_str() && d["job"]["substatus"] == "interrupted_unknown"
    })
    .await;
    let started = tokio::time::Instant::now();
    let (summary, done) = fx
        .jobs
        .wait(
            &fx.ctx(),
            &JobId(job.job_id.clone()),
            Duration::from_secs(90),
        )
        .await
        .unwrap();
    assert!(done, "{summary:?}");
    assert_eq!(summary.substatus.as_deref(), Some("interrupted_unknown"));
    assert_eq!(tokio::time::Instant::now(), started, "it did not wait");
    fx.shutdown().await;
}

/// An engine that loses a job while you cancel it ends the job `interrupted`, with the outputs it
/// salvaged, and it is not run again.
#[tokio::test(start_paused = true)] // spec: CORE-128, QA-009
async fn an_engine_loss_during_a_cancel_is_an_interruption_that_is_not_rerun() {
    let fx = Fx::suite().await;
    let job = fx
        .submit(spec(
            Lane::Cpu,
            Priority::Agent,
            json!({"gate": "c", "on_cancel": "interrupted"}),
        ))
        .await;
    fx.handler.until_started(&job.job_id).await;
    fx.jobs
        .cancel(&fx.ctx(), &JobId(job.job_id.clone()))
        .await
        .unwrap();
    let end = fx.finished(&job.job_id).await;
    assert_eq!(
        (end.status, end.substatus.as_deref()),
        (JobStatus::Failed, Some("interrupted"))
    );
    while fx.jobs.busy() {
        tokio::task::yield_now().await;
    }
    let (all, _) = fx.jobs.list(&fx.ctx(), JobFilter::default()).await.unwrap();
    assert_eq!(all.len(), 1, "no re-run: {all:?}");
    fx.shutdown().await;
}

/// Ruling P3-R21: a job with external side effects whose row holds an engine id is never plain
/// `interrupted`, even when the recovery can't take it up (here: the core is draining) or it was
/// waiting for its turn after an earlier take-up.
#[tokio::test(start_paused = true)] // spec: CORE-128, QA-007, ARCH-022
async fn an_external_job_with_an_engine_id_is_never_plain_interrupted() {
    let fx = Fx::suite().await;
    let mut paid = gated(Lane::GpuHeavy, Priority::Agent, "never");
    paid.engine = Some(EngineKind::ComfyUi);
    paid.external_side_effects = true;
    let in_engine = fx.submit(paid.clone()).await;
    let waiting = fx.submit(paid).await;
    fx.handler.until_started(&in_engine.job_id).await;
    let db = fx.states.suite_db();
    for (id, substatus) in [
        (&in_engine.job_id, Substatus::Executing),
        (&waiting.job_id, Substatus::Waiting),
    ] {
        let c = record::Change {
            external_id: Some(Some(format!("prompt-of-{id}"))),
            ..record::Change::to(substatus)
        };
        record::update(&db, id, c, 0).await.unwrap().unwrap();
    }
    let restarted = Jobs::new(
        fx.states.clone(),
        fx.hub.clone(),
        fx.events.clone(),
        fx.clock.clone(),
        Arc::new(SeqIds::new()),
        fx.failpoints.clone(),
    );
    restarted.register(Arc::new(TestHandler::default()));
    let drain = tokio_util::sync::CancellationToken::new();
    drain.cancel();
    restarted.stop_on_drain(drain);
    restarted.recover_suite().await.unwrap();
    for id in [&in_engine.job_id, &waiting.job_id] {
        let row = fx.row(id).await;
        assert_eq!(
            (row.status, row.substatus),
            (JobStatus::Running, Some(Substatus::InterruptedUnknown)),
            "{id}"
        );
    }
    fx.shutdown().await;
}
