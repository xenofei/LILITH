//! Records, keys and statuses, and what a start makes of the jobs of the core before it.

use super::*;

use lil_core::diagnostics::Diagnostics;
use lil_core::diagnostics::store::Store;

#[tokio::test(start_paused = true)] // spec: ARCH-034, CORE-117
async fn submit_returns_queued_and_persists_before_running() {
    let fx = Fx::suite().await;
    let job = fx.submit(gated(Lane::Cpu, Priority::Agent, "g")).await;
    assert!(is_job_id(&job.job_id), "{}", job.job_id);
    assert_eq!(job.status, JobStatus::Queued);
    assert_eq!(job.substatus.as_deref(), Some("waiting"));
    assert_eq!(job.attempt, 1);
    // The row was there before the handler ran, and the handler saw it running.
    let row = fx.row(&job.job_id).await;
    assert_eq!(row.job_id, job.job_id);
    fx.handler.until_started(&job.job_id).await;
    assert_eq!(fx.handler.runs()[0].status_at_start, JobStatus::Running);
    // The topic said queued, then running, then (its result written before its completions,
    // module docs "Crash windows") ingesting, then succeeded.
    fx.handler.open("g");
    let states: Vec<(String, Value)> = fx
        .events_until("jobs", |d| d["job"]["status"] == "succeeded")
        .await
        .iter()
        .map(|d| {
            (
                d["job"]["status"].as_str().unwrap().to_string(),
                d["job"]["substatus"].clone(),
            )
        })
        .collect();
    assert_eq!(
        states,
        [
            ("queued".to_string(), json!("waiting")),
            ("running".to_string(), json!("executing")),
            ("running".to_string(), json!("ingesting")),
            ("succeeded".to_string(), Value::Null),
        ]
    );
    fx.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-016, ARCH-035
async fn same_key_same_job_and_handler_runs_once() {
    let fx = Fx::suite().await;
    let ctx = fx.ctx_as(CallerKind::Cli, Some("k1"), "t_1");
    let first = fx
        .jobs
        .submit(&ctx, spec(Lane::Cpu, Priority::Agent, json!({})))
        .await
        .unwrap();
    assert_eq!(ctx.submitted.get(), Some(JobId(first.job_id.clone())));
    fx.finished(&first.job_id).await;
    let again = fx.ctx_as(CallerKind::Cli, Some("k1"), "t_2");
    let second = fx
        .jobs
        .submit(&again, spec(Lane::Cpu, Priority::Agent, json!({})))
        .await
        .unwrap();
    assert_eq!(second.job_id, first.job_id);
    assert_eq!(
        second.status,
        JobStatus::Succeeded,
        "the same job, as it is now"
    );
    assert_eq!(fx.handler.runs().len(), 1, "the handler ran once");
    // Other arguments under the same key are refused (a new call: one call submits one job).
    let other = fx
        .jobs
        .submit(
            &fx.ctx_as(CallerKind::Cli, Some("k1"), "t_2b"),
            spec(Lane::Cpu, Priority::Agent, json!({"x": 1})),
        )
        .await
        .unwrap_err();
    assert_eq!(other.code, "idempotency.conflict");
    // One call submits at most one job (it hands its one reservation to it).
    let second = fx
        .jobs
        .submit(&ctx, spec(Lane::Cpu, Priority::Agent, json!({"y": 1})))
        .await
        .unwrap_err();
    assert_eq!(second.code, "core.bug");
    // Another caller kind's key is a different scope.
    let ui = fx.ctx_as(CallerKind::Ui("image".into()), Some("k1"), "t_3");
    let theirs = fx
        .jobs
        .submit(&ui, spec(Lane::Cpu, Priority::User, json!({})))
        .await
        .unwrap();
    assert_ne!(theirs.job_id, first.job_id);
    fx.finished(&theirs.job_id).await;
    fx.shutdown().await;
}

#[test] // spec: CORE-117
fn substatus_maps_to_status() {
    use Substatus as S;
    for (s, status) in [
        (S::Waiting, JobStatus::Queued),
        (S::WaitingForVram, JobStatus::Queued),
        (S::Submitting, JobStatus::Queued),
        (S::QueuedInEngine, JobStatus::Queued),
        (S::Executing, JobStatus::Running),
        (S::Ingesting, JobStatus::Running),
        (S::Retrying { attempt: 1, of: 5 }, JobStatus::Running),
        (S::Cancelling, JobStatus::Running),
        (S::InterruptedUnknown, JobStatus::Running),
        (S::Interrupted, JobStatus::Failed),
    ] {
        assert_eq!(s.status(), status, "{}", s.wire());
    }
}

#[tokio::test] // spec: CORE-009, CORE-117, ARCH-118
async fn log_line_per_state_change_with_contract_fields() {
    let fx = Fx::workspace().await;
    let ctx = fx.ctx_as(CallerKind::Cli, Some("key-log"), "t_log");
    let job = fx
        .jobs
        .submit(&ctx, spec(Lane::Cpu, Priority::Agent, json!({})))
        .await
        .unwrap();
    fx.finished(&job.job_id).await;
    let lines: Vec<Value> = fx
        .log_lines()
        .into_iter()
        .filter(|l| l["job_id"] == job.job_id.as_str())
        .collect();
    let states: Vec<(String, Value)> = lines
        .iter()
        .map(|l| {
            (
                l["status"].as_str().unwrap().to_string(),
                l["substatus"].clone(),
            )
        })
        .collect();
    assert_eq!(
        states,
        [
            ("queued".to_string(), json!("waiting")),
            ("running".to_string(), json!("executing")),
            ("running".to_string(), json!("ingesting")),
            ("succeeded".to_string(), Value::Null),
        ]
    );
    let seqs: Vec<u64> = lines.iter().map(|l| l["seq"].as_u64().unwrap()).collect();
    assert!(seqs.windows(2).all(|w| w[0] < w[1]), "{seqs:?}");
    for line in &lines {
        let keys: Vec<&str> = line
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "machine",
                "seq",
                "job_id",
                "kind",
                "lane",
                "priority",
                "origin",
                "project",
                "asset_id",
                "module",
                "run_id",
                "doc_id",
                "status",
                "substatus",
                "attempt",
                "submitted",
                "updated",
                "outputs",
                "error",
                "idempotency_key",
                "trace_id",
                "usage",
                "hardware"
            ]
        );
        assert_eq!(line["kind"], "t.job");
        assert_eq!(line["idempotency_key"], "key-log");
        assert_eq!(line["trace_id"], "t_log");
        assert_eq!(line["lane"], "cpu");
        assert_eq!(line["priority"], "agent");
        assert_eq!(line["origin"], json!({"surface": "cli"}));
    }
    fx.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: ARCH-118
async fn trace_id_reaches_the_job_record() {
    let fx = Fx::suite().await;
    let ctx = fx.ctx_as(CallerKind::Cli, None, "trace-from-the-app_1");
    let job = fx
        .jobs
        .submit(&ctx, spec(Lane::Cpu, Priority::Agent, json!({})))
        .await
        .unwrap();
    assert_eq!(job.trace_id, "trace-from-the-app_1");
    let done = fx.finished(&job.job_id).await;
    assert_eq!(done.trace_id, "trace-from-the-app_1");
    assert_eq!(fx.row(&job.job_id).await.trace_id, "trace-from-the-app_1");
    assert_eq!(fx.handler.runs()[0].trace_id, "trace-from-the-app_1");
    fx.shutdown().await;
}

/// A job that worked and whose Record step then fails ended as `failed`: its error is a recent
/// error like any failed job's, its run is one that didn't work, and `job.retry` is offered.
#[tokio::test] // spec: ARCH-121, QA-083, QA-110
async fn a_failed_record_step_is_a_recent_error_and_no_good_run() {
    let fx = Fx::workspace().await;
    let clock: Arc<dyn Clock> = fx.clock.clone();
    let d = Diagnostics::new(
        fx.env.env.clone(),
        clock.clone(),
        fx.events.clone(),
        Default::default(),
        Store::open(&fx.env.env.local_dir().join("diagnostics.db"), clock),
    );
    fx.jobs.add_completion(d.clone());
    let args = json!({"record": true});
    let good = fx
        .submit(spec(Lane::Cpu, Priority::Agent, args.clone()))
        .await;
    assert_eq!(fx.finished(&good.job_id).await.status, JobStatus::Succeeded);
    // The same run again: the manifest has it.
    let bad = fx.submit(spec(Lane::Cpu, Priority::Agent, args)).await;
    let ended = fx.finished(&bad.job_id).await;
    assert_eq!(ended.status, JobStatus::Failed);
    let error = ended.error.unwrap();
    assert_eq!(error.code, "store.hash_conflict");
    let hint = error.fix.and_then(|fix| fix.agent_hint).unwrap();
    assert_eq!(hint.tool, "job.retry");
    assert_eq!(hint.arguments, json!({"job_id": bad.job_id}));
    fx.shutdown().await;

    d.store().flush();
    let recent = d.recent(10);
    assert_eq!(recent.len(), 1, "{recent:?}");
    assert_eq!(recent[0].code, "store.hash_conflict");
    assert_eq!(recent[0].last_job_id.as_deref(), Some(bad.job_id.as_str()));
    let runs: Vec<(String, Option<bool>)> = (d.store().runs().into_iter())
        .map(|r| (r.key, r.ok))
        .collect();
    assert_eq!(runs.len(), 2, "{runs:?}");
    assert!(runs.contains(&(good.job_id, Some(true))), "{runs:?}");
    assert!(runs.contains(&(bad.job_id, Some(false))), "{runs:?}");
}

// ---------------------------------------------------------------------------------------------
// Recovery (ARCH-022, QA-007, Review Focus 1).
// ---------------------------------------------------------------------------------------------

/// Plan 4a (P4a-R41, Appendix G "Restart hold"): the job queued behind the running one never
/// reached an engine, so it is held (`queue_paused`, `pause_reasons: ["restart"]`) instead of
/// interrupted; the running job and the engine job are interrupted as before.
#[tokio::test(start_paused = true)] // spec: ARCH-022, QA-007, CORE-128, CORE-160
async fn startup_marks_unfinished_jobs_interrupted_and_runs_nothing() {
    let fx = Fx::suite().await;
    // An earlier core: a finished job, a running one, one queued behind it, and an engine job
    // with external side effects stuck in `submitting` (its handler never moves on).
    let done = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    fx.finished(&done.job_id).await;
    let running = fx.submit(gated(Lane::Cpu, Priority::Agent, "never")).await;
    let queued = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    let mut external = gated(Lane::GpuHeavy, Priority::Agent, "never");
    external.engine = Some(EngineKind::ComfyUi);
    external.external_side_effects = true;
    let external = fx.submit(external).await;
    fx.handler.until_started(&running.job_id).await;
    fx.handler.until_started(&external.job_id).await;
    assert_eq!(
        fx.row(&external.job_id).await.substatus,
        Some(Substatus::Submitting)
    );
    let runs_before = fx.handler.runs().len();

    // The core dies; a new one starts on the same state.db with a handler of its own.
    let restarted = Jobs::new(
        fx.states.clone(),
        fx.hub.clone(),
        fx.events.clone(),
        fx.clock.clone(),
        Arc::new(SeqIds::new()),
        fx.failpoints.clone(),
    );
    let fresh = Arc::new(TestHandler::default());
    restarted.register(fresh.clone());
    let mut marked: Vec<String> = restarted
        .recover_suite()
        .await
        .unwrap()
        .into_iter()
        .map(|id| id.0)
        .collect();
    marked.sort();
    let mut want = vec![running.job_id.clone(), external.job_id.clone()];
    want.sort();
    assert_eq!(marked, want);
    let row = fx.row(&running.job_id).await;
    assert_eq!(
        (row.status, row.substatus),
        (JobStatus::Failed, Some(Substatus::Interrupted))
    );
    assert!(row.finished_utc.is_some());
    // The queued job is held by the restart, not interrupted.
    let held = restarted
        .get(&fx.ctx(), &JobId(queued.job_id.clone()))
        .await
        .unwrap();
    assert_eq!(
        (held.status, held.substatus.as_deref()),
        (JobStatus::Queued, Some("queue_paused"))
    );
    assert_eq!(held.pause_reasons, ["restart"]);
    assert!(held.finished.is_none());
    let row = fx.row(&external.job_id).await;
    assert_eq!(
        (row.status, row.substatus),
        (JobStatus::Running, Some(Substatus::InterruptedUnknown))
    );
    // A job that finished stays as it was; nothing runs again, now or on a second recovery.
    assert_eq!(fx.row(&done.job_id).await.status, JobStatus::Succeeded);
    assert!(restarted.recover_suite().await.unwrap().is_empty());
    tokio::task::yield_now().await;
    assert!(fresh.runs().is_empty(), "{:?}", fresh.runs());
    assert!(!restarted.busy(), "a held job doesn't keep the core up");
    assert_eq!(fx.handler.runs().len(), runs_before);
    // `interrupted_unknown` is never retried.
    let e = restarted
        .retry_origin(&fx.ctx(), &JobId(external.job_id.clone()))
        .await
        .unwrap_err();
    assert_eq!(e.code, "job.not_retryable");
    fx.shutdown().await;
}

/// At recovery, a job that never started gets its completions with a "not started" outcome and its
/// reservation (nothing was used: it is released); one that had started keeps its reservation
/// (Appendix F's pending usage rule).
#[tokio::test(start_paused = true)] // spec: ARCH-022, CORE-088
async fn recovery_runs_the_completions_of_jobs_that_never_started() {
    let fx = Fx::suite().await;
    // From plan 4a a queued `t.job` is held by the restart (P4a-R41): a director task, which
    // never is, stands for a job that never started.
    fx.jobs.register(Arc::new(Director(fx.handler.clone())));
    let mut caller = fx.ctx();
    caller.reservation = Some("rv_run".into());
    let running = fx
        .jobs
        .submit(&caller, gated(Lane::Cpu, Priority::Agent, "never"))
        .await
        .unwrap();
    let mut caller = fx.ctx();
    caller.reservation = Some("rv_q".into());
    let mut director = spec(Lane::Cpu, Priority::Agent, json!({}));
    director.kind = "assistant_task";
    let queued = fx.jobs.submit(&caller, director).await.unwrap();
    fx.handler.until_started(&running.job_id).await;

    let restarted = Jobs::new(
        fx.states.clone(),
        fx.hub.clone(),
        fx.events.clone(),
        fx.clock.clone(),
        Arc::new(SeqIds::new()),
        fx.failpoints.clone(),
    );
    let fresh = Arc::new(TestHandler::default());
    restarted.register(fresh.clone());
    restarted.register(Arc::new(Director(fresh)));
    let log: Arc<Mutex<Ends>> = Arc::default();
    restarted.add_completion(Arc::new(Reserving { log: log.clone() }));
    let marked = restarted.recover_suite().await.unwrap();
    assert_eq!(marked.len(), 2);
    assert_eq!(
        seen(&log),
        [(
            queued.job_id.clone(),
            Some("rv_q".into()),
            "job.not_started".into(),
            false
        )]
    );
    fx.shutdown().await;
}

/// An `interrupted_unknown` job is yours to resolve: an agent's cancel is refused; yours makes it
/// `cancelled` and runs its completions once, with its reservation.
#[tokio::test(start_paused = true)] // spec: CORE-117, CORE-088, AI-029
async fn an_interrupted_unknown_job_is_resolved_only_by_you() {
    let fx = Fx::suite().await;
    let log = reserving(&fx);
    let mut caller = fx.ctx();
    caller.reservation = Some("rv_u".into());
    let job = fx
        .jobs
        .submit(
            &caller,
            spec(Lane::Cpu, Priority::Agent, json!({"fail": "unknown"})),
        )
        .await
        .unwrap();
    fx.event_until(|d| {
        d["job"]["job_id"] == job.job_id.as_str() && d["job"]["substatus"] == "interrupted_unknown"
    })
    .await;
    while fx.jobs.busy() {
        tokio::task::yield_now().await;
    }
    let id = JobId(job.job_id.clone());
    let agent = fx.ctx_as(CallerKind::Mcp, None, "t_mcp");
    let refused = fx.jobs.cancel(&agent, &id).await.unwrap_err();
    assert_eq!(refused.code, "confirm.unavailable");
    assert!(seen(&log).is_empty());
    let you = fx.ctx_as(CallerKind::Ui("app".into()), None, "t_ui");
    let resolved = fx.jobs.cancel(&you, &id).await.unwrap();
    assert_eq!(resolved.status, JobStatus::Cancelled);
    assert!(resolved.error.is_none());
    // A distinct outcome, so Caps settles the reservation at its reserved amount (P3-R15) instead
    // of releasing it as for an ordinary cancel.
    let want = [(
        job.job_id.clone(),
        Some("rv_u".into()),
        "job.resolved_unknown".to_string(),
        false,
    )];
    assert_eq!(seen(&log), want);
    let again = fx.jobs.cancel(&you, &id).await.unwrap();
    assert_eq!(again.status, JobStatus::Cancelled);
    assert_eq!(seen(&log), want, "the completions ran once");
    fx.shutdown().await;
}
