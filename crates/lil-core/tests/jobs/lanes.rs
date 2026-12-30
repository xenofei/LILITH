//! Lanes and the queue (CORE-121, CORE-123–125, ARCH-071), and what a preemption, a drain and a
//! shutdown do to the jobs in them.

use std::sync::atomic::AtomicBool;

use lil_core::jobs::{Admission, Admit, COMPLETION_GRACE};
use lil_core::lifecycle::{ShutdownPhase, ShutdownStep};

use super::*;

#[tokio::test(start_paused = true)] // spec: CORE-121, ARCH-071, CORE-123
async fn one_job_per_lane_in_flight_and_lanes_independent() {
    let fx = Fx::suite().await;
    let a = fx.submit(gated(Lane::GpuHeavy, Priority::Agent, "a")).await;
    let b = fx.submit(gated(Lane::GpuHeavy, Priority::Agent, "b")).await;
    let c = fx.submit(gated(Lane::Cpu, Priority::Agent, "c")).await;
    fx.handler.until_started(&a.job_id).await;
    fx.handler.until_started(&c.job_id).await;
    assert!(fx.jobs.busy());
    assert_eq!(fx.handler.started().len(), 2, "b waits for a");
    let waiting = fx.row(&b.job_id).await;
    assert_eq!(
        (waiting.status, waiting.substatus),
        (JobStatus::Queued, Some(Substatus::Waiting))
    );
    fx.handler.open("a");
    fx.finished(&a.job_id).await;
    fx.handler.until_started(&b.job_id).await;
    fx.handler.open("b");
    fx.handler.open("c");
    fx.finished(&b.job_id).await;
    fx.finished(&c.job_id).await;
    fx.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-124
async fn class_rank_then_fifo() {
    let fx = Fx::suite().await;
    let a1 = self_gated(&fx, Priority::Agent, None).await;
    fx.handler.until_started(&a1).await;
    let a2 = self_gated(&fx, Priority::Agent, None).await;
    let u1 = self_gated(&fx, Priority::User, None).await;
    let i1 = self_gated(&fx, Priority::Interactive, None).await;
    let a3 = self_gated(&fx, Priority::Agent, None).await;
    let u2 = self_gated(&fx, Priority::User, None).await;
    // Interactive goes after the running job, before everything else.
    assert_eq!(start_order(&fx, 6).await, [a1, i1, u1, u2, a2, a3]);
    fx.shutdown().await;
}

/// CORE-124, CORE-160 (Appendix G "Queue order"): the order key is one core-wide submission
/// sequence, not each `state.db`'s `seq`, so jobs of the suite scope and of a workspace, submitted
/// alternately into one lane and class, start in submission order even when the suite `state.db`'s
/// own sequence runs ahead.
#[tokio::test(start_paused = true)] // spec: CORE-124, CORE-160
async fn fifo_within_a_class_holds_across_the_suite_and_workspace_scopes() {
    let fx = Fx::workspace().await;
    let suite = || {
        let mut c = fx.ctx();
        c.workspace = None;
        c.idem_scope = "cli|none".into();
        c
    };
    // The suite state.db's own sequence runs ahead of the workspace's.
    for _ in 0..5 {
        let job = fx
            .jobs
            .submit(&suite(), spec(Lane::Cpu, Priority::Agent, json!({})))
            .await
            .unwrap();
        fx.finished(&job.job_id).await;
    }
    let first = self_gated(&fx, Priority::Agent, None).await;
    fx.handler.until_started(&first).await;
    let mut want = vec![first];
    for i in 0..4 {
        let caller = if i % 2 == 0 { suite() } else { fx.ctx() };
        let job = fx
            .jobs
            .submit(
                &caller,
                spec(Lane::GpuHeavy, Priority::Agent, json!({"gate_self": true})),
            )
            .await
            .unwrap();
        want.push(job.job_id);
    }
    let skip = fx.handler.started().len() - 1;
    for n in 0..want.len() {
        fx.handler.until(|s| s.runs.len() > skip + n).await;
        let job = fx.handler.runs()[skip + n].job.clone();
        fx.handler.open(&job);
        fx.finished(&job).await;
    }
    assert_eq!(fx.handler.started()[skip..], want[..]);
    fx.shutdown().await;
}

/// Appendix G "Queue order": the order counter's high-water mark is kept in the suite `state.db`,
/// so after a restart with the clock set back an hour, a new job still sorts after a job queued
/// before the restart (here one of a workspace not recovered yet).
#[tokio::test(start_paused = true)] // spec: CORE-124, CORE-160
async fn the_order_counter_survives_a_restart_with_the_clock_set_back() {
    let fx = Fx::workspace().await;
    let _running = running_gate(&fx, Lane::Cpu, "run").await;
    let older = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    let older_key = fx.row(&older.job_id).await.order_key;
    fx.clock.shift_utc(-3600);
    let (restarted, _fresh, _) = restart(&fx).await;
    let mut suite = fx.ctx();
    suite.workspace = None;
    suite.idem_scope = "cli|none".into();
    let newer = restarted
        .submit(
            &suite,
            spec(Lane::Cpu, Priority::Agent, json!({"gate": "never"})),
        )
        .await
        .unwrap();
    let newer_key = record::get(&fx.states.suite_db(), &newer.job_id)
        .await
        .unwrap()
        .unwrap()
        .order_key;
    assert!(
        newer_key > older_key,
        "a newer job sorts after an older one: {newer_key} <= {older_key}"
    );
    fx.handler.open("run");
    restarted
        .cancel(&suite, &JobId(newer.job_id.clone()))
        .await
        .unwrap();
    fx.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-124
async fn grouping_never_overtakes_a_job_more_than_8_times() {
    let fx = Fx::suite().await;
    let g0 = self_gated(&fx, Priority::Agent, Some("a")).await;
    fx.handler.until_started(&g0).await;
    let x = self_gated(&fx, Priority::Agent, Some("b")).await;
    let mut grouped = Vec::new();
    for _ in 0..12 {
        grouped.push(self_gated(&fx, Priority::Agent, Some("a")).await);
    }
    let order = start_order(&fx, 14).await;
    let mut want = vec![g0];
    want.extend(grouped[..8].iter().cloned());
    want.push(x);
    want.extend(grouped[8..].iter().cloned());
    assert_eq!(order, want);
    fx.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-125
async fn preemption_cancels_only_agent_prompts_when_enabled() {
    let fx = Fx::suite().await;
    let engine_job = |priority: Priority, gate: &str| {
        let mut s = gated(Lane::GpuHeavy, priority, gate);
        s.engine = Some(EngineKind::ComfyUi);
        s
    };
    // Off (the default): an interactive job waits for the running agent job.
    let agent = fx.submit(engine_job(Priority::Agent, "agent")).await;
    fx.handler.until_started(&agent.job_id).await;
    let first = fx
        .submit(gated(Lane::GpuHeavy, Priority::Interactive, "first"))
        .await;
    tokio::task::yield_now().await;
    assert!(fx.handler.engine_cancels().is_empty());
    fx.handler.open("agent");
    fx.finished(&agent.job_id).await;
    fx.handler.until_started(&first.job_id).await;
    fx.handler.open("first");
    fx.finished(&first.job_id).await;

    // On: the running agent engine job is cancelled in its engine and requeued at the head.
    fx.jobs.set_preempt_agent_batches(true);
    let batch = fx.submit(engine_job(Priority::Agent, "batch")).await;
    fx.handler.until_started(&batch.job_id).await;
    let later = fx.submit(engine_job(Priority::Agent, "later")).await;
    let urgent = fx
        .submit(gated(Lane::GpuHeavy, Priority::Interactive, "urgent"))
        .await;
    fx.handler.until_started(&urgent.job_id).await;
    assert_eq!(
        fx.handler.engine_cancels(),
        std::slice::from_ref(&batch.job_id)
    );
    let requeued = fx.row(&batch.job_id).await;
    assert_eq!(requeued.status, JobStatus::Queued);
    assert_eq!(requeued.attempt, 1, "a preemption is not a failed attempt");
    fx.handler.open("urgent");
    fx.finished(&urgent.job_id).await;
    // The preempted batch goes before the agent job queued after it.
    fx.handler
        .until(|s| s.runs.iter().filter(|r| r.job == batch.job_id).count() == 2)
        .await;
    fx.handler.open("batch");
    assert_eq!(
        fx.finished(&batch.job_id).await.status,
        JobStatus::Succeeded
    );
    fx.handler.until_started(&later.job_id).await;
    fx.handler.open("later");
    fx.finished(&later.job_id).await;

    // Never a `user` job.
    let mine = fx.submit(engine_job(Priority::User, "mine")).await;
    fx.handler.until_started(&mine.job_id).await;
    let again = fx
        .submit(gated(Lane::GpuHeavy, Priority::Interactive, "again"))
        .await;
    tokio::task::yield_now().await;
    assert_eq!(fx.handler.engine_cancels().len(), 1);
    fx.handler.open("mine");
    assert_eq!(fx.finished(&mine.job_id).await.status, JobStatus::Succeeded);
    fx.handler.open("again");
    fx.finished(&again.job_id).await;
    fx.shutdown().await;
}

// ---------------------------------------------------------------------------------------------
// The lifecycle (ARCH-020, ARCH-021).
// ---------------------------------------------------------------------------------------------

#[tokio::test(start_paused = true)] // spec: ARCH-020, ARCH-021
async fn jobs_blocker_holds_idle_and_drain() {
    let fx = Fx::suite().await;
    let lifecycle = Lifecycle::new(fx.clock.clone(), Duration::from_secs(10));
    lifecycle.add_blocker(fx.jobs.clone());
    let job = fx.submit(gated(Lane::Cpu, Priority::Agent, "idle")).await;
    fx.handler.until_started(&job.job_id).await;
    for _ in 0..3 {
        fx.clock.advance(Duration::from_secs(60));
        assert!(
            !lifecycle.drain_if_idle(),
            "a running job holds the idle exit"
        );
    }
    fx.handler.open("idle");
    fx.finished(&job.job_id).await;
    while fx.jobs.busy() {
        tokio::task::yield_now().await;
    }
    assert!(!lifecycle.drain_if_idle(), "the idle period starts now");
    fx.clock.advance(Duration::from_secs(11));
    assert!(lifecycle.drain_if_idle());

    // A requested drain waits for a running job.
    let lifecycle = Lifecycle::new(fx.clock.clone(), Duration::from_secs(600));
    lifecycle.add_blocker(fx.jobs.clone());
    let job = fx.submit(gated(Lane::Cpu, Priority::Agent, "drain")).await;
    fx.handler.until_started(&job.job_id).await;
    lifecycle.begin_drain(DrainReason::Requested);
    let shutdown = {
        let lifecycle = lifecycle.clone();
        tokio::spawn(async move { lifecycle.run_shutdown().await })
    };
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(!shutdown.is_finished(), "the drain waits for the job");
    }
    fx.handler.open("drain");
    fx.finished(&job.job_id).await;
    let report = shutdown.await.unwrap();
    assert_eq!(report.abandoned_calls, 0);
    fx.shutdown().await;
}

/// The engine-cancel step of a shutdown, recording the job's state when it runs.
struct CancelEnginePrompts {
    seen: Arc<Mutex<Vec<String>>>,
    db: Arc<lil_core::state::StateDb>,
    job: String,
}

impl ShutdownStep for CancelEnginePrompts {
    fn phase(&self) -> ShutdownPhase {
        ShutdownPhase::CancelEnginePrompts
    }

    fn name(&self) -> &'static str {
        "test.cancel_engine_prompts"
    }

    fn run(&self) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            let row = record::get(&self.db, &self.job).await.unwrap().unwrap();
            self.seen
                .lock()
                .unwrap()
                .push(format!("cancel_engine {}", row.status.wire()));
        })
    }
}

/// The running job is marked after the engine step; the queued one never reached an engine, so
/// it is left queued for the next start's restart hold (P4a-R41).
#[tokio::test(start_paused = true)] // spec: ARCH-021, CORE-160
async fn shutdown_persists_interrupted_after_engine_cancel() {
    let fx = Fx::suite().await;
    let lifecycle = Lifecycle::new(fx.clock.clone(), Duration::from_secs(600));
    lifecycle.add_blocker(fx.jobs.clone());
    // Registered before the engine step: the phases decide the order.
    lifecycle.add_shutdown_step(fx.jobs.persist_interrupted_step());
    let running = fx.submit(gated(Lane::Cpu, Priority::Agent, "stuck")).await;
    let queued = fx.submit(gated(Lane::Cpu, Priority::Agent, "behind")).await;
    fx.handler.until_started(&running.job_id).await;
    let seen = Arc::new(Mutex::new(Vec::new()));
    lifecycle.add_shutdown_step(Arc::new(CancelEnginePrompts {
        seen: seen.clone(),
        db: fx.states.suite_db(),
        job: running.job_id.clone(),
    }));
    // A fatal drain waits 5 s for the job, then goes on.
    lifecycle.begin_drain(DrainReason::Fatal("test".into()));
    let report = lifecycle.run_shutdown().await;
    assert_eq!(
        report.steps,
        ["test.cancel_engine_prompts", "jobs.persist_interrupted"]
    );
    assert_eq!(*seen.lock().unwrap(), ["cancel_engine running"]);
    let row = fx.row(&running.job_id).await;
    assert_eq!(
        (row.status, row.substatus),
        (JobStatus::Failed, Some(Substatus::Interrupted))
    );
    // The queued job never reached an engine: it is left queued for the next start's restart
    // hold (P4a-R41).
    let row = fx.row(&queued.job_id).await;
    assert_eq!(
        (row.status, row.substatus),
        (JobStatus::Queued, Some(Substatus::Waiting))
    );
    assert!(!fx.jobs.busy());
    // Nothing starts after the step.
    let late = fx
        .jobs
        .submit(&fx.ctx(), spec(Lane::Cpu, Priority::Agent, json!({})))
        .await;
    assert_eq!(late.unwrap_err().code, "core.draining");
    assert_eq!(fx.handler.started(), std::slice::from_ref(&running.job_id));
    fx.shutdown().await;
}

// ---------------------------------------------------------------------------------------------
// Re-runs, reservations, interruptions, the drain and the crash windows.
// ---------------------------------------------------------------------------------------------

/// Preemption never cancels a job with external side effects (a paid prompt would be submitted
/// twice); the interactive job waits for it.
#[tokio::test(start_paused = true)] // spec: CORE-125, CORE-128, ARCH-022
async fn preemption_never_touches_a_job_with_external_side_effects() {
    let fx = Fx::suite().await;
    fx.jobs.set_preempt_agent_batches(true);
    let mut paid = gated(Lane::GpuHeavy, Priority::Agent, "paid");
    paid.engine = Some(EngineKind::ComfyUi);
    paid.external_side_effects = true;
    let paid = fx.submit(paid).await;
    fx.handler.until_started(&paid.job_id).await;
    let urgent = fx
        .submit(gated(Lane::GpuHeavy, Priority::Interactive, "urgent"))
        .await;
    tokio::task::yield_now().await;
    assert!(fx.handler.engine_cancels().is_empty());
    assert_eq!(fx.handler.started(), std::slice::from_ref(&paid.job_id));
    fx.handler.open("paid");
    assert_eq!(fx.finished(&paid.job_id).await.status, JobStatus::Succeeded);
    fx.handler.until_started(&urgent.job_id).await;
    fx.handler.open("urgent");
    fx.finished(&urgent.job_id).await;
    let paid_runs = fx
        .handler
        .runs()
        .iter()
        .filter(|r| r.job == paid.job_id)
        .count();
    assert_eq!(paid_runs, 1, "the paid job ran once");
    fx.shutdown().await;
}

/// An interrupted local `agent` job is re-run once, and the re-run takes its reservation over (its
/// own completions get none, the re-run's settle it); one with external side effects is never
/// re-run and keeps its reservation for its own completions.
#[tokio::test(start_paused = true)] // spec: CORE-128, CORE-088, ARCH-022, QA-009
async fn an_interrupted_rerun_takes_the_reservation_and_external_jobs_never_rerun() {
    let fx = Fx::suite().await;
    let rv = Arc::new(HandOvers::default());
    fx.jobs.set_reservations(rv.clone());
    let log = reserving(&fx);
    let mut caller = fx.ctx();
    caller.reservation = Some("rv_local".into());
    let local = fx
        .jobs
        .submit(
            &caller,
            spec(Lane::Cpu, Priority::Agent, json!({"fail": "interrupted"})),
        )
        .await
        .unwrap();
    let end = fx.finished(&local.job_id).await;
    assert_eq!(
        (end.status, end.substatus.as_deref()),
        (JobStatus::Failed, Some("interrupted"))
    );
    let rerun = fx
        .event_until(|d| d["kind"] == "job" && d["job"]["retry_of"] == local.job_id.as_str())
        .await
        .unwrap();
    let rerun = rerun["job"]["job_id"].as_str().unwrap().to_string();
    // The re-run is interrupted too, and is not re-run again.
    fx.finished(&rerun).await;
    while fx.jobs.busy() {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        fx.row(&rerun).await.reservation.as_deref(),
        Some("rv_local")
    );
    assert_eq!(
        rv.lines(),
        [
            format!("hand_over rv_local c_0000000000000001 {}", local.job_id),
            format!("hand_over rv_local {} {rerun}", local.job_id),
        ]
    );
    let lost = "comfyui.unreachable".to_string();
    assert_eq!(
        seen(&log),
        [
            (local.job_id.clone(), None, lost.clone(), false),
            (rerun.clone(), Some("rv_local".into()), lost.clone(), false),
        ]
    );

    // Hosted or paid work: never re-run automatically (CORE-128, ARCH-022).
    let mut caller = fx.ctx();
    caller.call_id = "c_0000000000000002".into();
    caller.reservation = Some("rv_paid".into());
    let mut paid = spec(Lane::Cpu, Priority::Agent, json!({"fail": "interrupted"}));
    paid.external_side_effects = true;
    let paid = fx.jobs.submit(&caller, paid).await.unwrap();
    fx.finished(&paid.job_id).await;
    while fx.jobs.busy() {
        tokio::task::yield_now().await;
    }
    let (all, _) = fx.jobs.list(&fx.ctx(), JobFilter::default()).await.unwrap();
    assert_eq!(all.len(), 3, "no re-run of the paid job: {all:?}");
    assert_eq!(
        seen(&log).last().unwrap(),
        &(paid.job_id.clone(), Some("rv_paid".into()), lost, false)
    );
    fx.shutdown().await;
}

/// A cancel never hides an unknown outcome (the provider may have taken a paid request), and a
/// preemption never requeues a job its engine lost.
#[tokio::test(start_paused = true)] // spec: CORE-117, CORE-128, QA-007, CORE-125
async fn a_cancel_or_preemption_keeps_unknown_and_interrupted_outcomes() {
    let fx = Fx::suite().await;
    let log = reserving(&fx);
    let unknown = fx
        .submit(spec(
            Lane::Cpu,
            Priority::Agent,
            json!({"gate": "u", "on_cancel": "unknown"}),
        ))
        .await;
    fx.handler.until_started(&unknown.job_id).await;
    fx.jobs
        .cancel(&fx.ctx(), &JobId(unknown.job_id.clone()))
        .await
        .unwrap();
    fx.event_until(|d| {
        d["job"]["job_id"] == unknown.job_id.as_str()
            && d["job"]["substatus"] == "interrupted_unknown"
    })
    .await;
    let row = fx.row(&unknown.job_id).await;
    assert_eq!(
        (row.status, row.substatus),
        (JobStatus::Running, Some(Substatus::InterruptedUnknown))
    );

    fx.jobs.set_preempt_agent_batches(true);
    let mut batch = spec(
        Lane::GpuHeavy,
        Priority::Agent,
        json!({"gate": "b", "on_cancel": "interrupted"}),
    );
    batch.engine = Some(EngineKind::ComfyUi);
    let batch = fx.submit(batch).await;
    fx.handler.until_started(&batch.job_id).await;
    let urgent = fx
        .submit(spec(Lane::GpuHeavy, Priority::Interactive, json!({})))
        .await;
    let end = fx.finished(&batch.job_id).await;
    assert_eq!(
        (end.status, end.substatus.as_deref()),
        (JobStatus::Failed, Some("interrupted"))
    );
    fx.finished(&urgent.job_id).await;
    // Its local re-run (a new job) may go on.
    fx.handler.open("b");
    while fx.jobs.busy() {
        tokio::task::yield_now().await;
    }
    let batch_runs = fx
        .handler
        .runs()
        .iter()
        .filter(|r| r.job == batch.job_id)
        .count();
    assert_eq!(batch_runs, 1, "never requeued");
    let ended: Vec<(String, String)> = seen(&log)
        .into_iter()
        .map(|(id, _, code, _)| (id, code))
        .collect();
    assert!(
        !ended.iter().any(|(id, _)| *id == unknown.job_id),
        "an unknown job keeps its reservation: no completion runs: {ended:?}"
    );
    assert!(
        ended.contains(&(batch.job_id.clone(), "comfyui.unreachable".to_string())),
        "{ended:?}"
    );
    fx.shutdown().await;
}

/// A call whose key gives back the job it made before submitted nothing: its own reservation is
/// released, and the job keeps the one it took over.
#[tokio::test(start_paused = true)] // spec: CORE-016, CORE-088
async fn a_replayed_key_releases_the_new_calls_reservation() {
    let fx = Fx::suite().await;
    let rv = Arc::new(HandOvers::default());
    fx.jobs.set_reservations(rv.clone());
    let mut first = fx.ctx_as(CallerKind::Cli, Some("k"), "t_1");
    first.call_id = "c_0000000000000001".into();
    first.reservation = Some("rv_1".into());
    let job = fx
        .jobs
        .submit(&first, gated(Lane::Cpu, Priority::Agent, "g"))
        .await
        .unwrap();
    // The core lost the call's outcome; the client retries the key, and the reserve stage
    // reserved again for the new call.
    let mut again = fx.ctx_as(CallerKind::Cli, Some("k"), "t_2");
    again.call_id = "c_0000000000000002".into();
    again.reservation = Some("rv_2".into());
    let same = fx
        .jobs
        .submit(&again, gated(Lane::Cpu, Priority::Agent, "g"))
        .await
        .unwrap();
    assert_eq!(same.job_id, job.job_id);
    assert_eq!(again.submitted.get(), Some(JobId(job.job_id.clone())));
    assert_eq!(
        rv.lines(),
        [
            format!("hand_over rv_1 c_0000000000000001 {}", job.job_id),
            "release rv_2 c_0000000000000002".to_string(),
        ]
    );
    assert_eq!(
        fx.row(&job.job_id).await.reservation.as_deref(),
        Some("rv_1")
    );
    fx.handler.open("g");
    fx.finished(&job.job_id).await;
    fx.shutdown().await;
}

/// A shutdown that comes while a job's completions run waits for them, so its usage and its row
/// agree; its result is written before them; a cancel meanwhile returns it as it is.
#[tokio::test(start_paused = true)] // spec: ARCH-021, CORE-015, CORE-146
async fn shutdown_waits_for_a_jobs_completions() {
    let fx = Fx::suite().await;
    let blocking = Blocking::new();
    fx.jobs.add_completion(blocking.clone());
    let job = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    let id = JobId(job.job_id.clone());
    blocking.entered.subscribe().wait_for(|e| *e).await.unwrap();
    let row = fx.row(&job.job_id).await;
    assert_eq!(row.substatus, Some(Substatus::Ingesting));
    assert_eq!(row.result.unwrap().structured["ran"], 1);
    let now = fx.jobs.cancel(&fx.ctx(), &id).await.unwrap();
    assert_eq!(now.substatus.as_deref(), Some("ingesting"), "{now:?}");
    let step = fx.jobs.persist_interrupted_step();
    let persist = tokio::spawn(async move { step.run().await });
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert!(!persist.is_finished(), "the step waits for the completions");
    blocking.go.send_replace(true);
    persist.await.unwrap();
    let row = fx.row(&job.job_id).await;
    assert_eq!((row.status, row.substatus), (JobStatus::Succeeded, None));
    assert!(!fx.jobs.busy());
    fx.shutdown().await;
}

/// A job whose completions outlast the shutdown's grace is marked `interrupted`, with its result
/// kept (a retry is an informed choice), and nothing is written for it after that.
#[tokio::test(start_paused = true)] // spec: ARCH-021, ARCH-022
async fn shutdown_marks_a_job_stuck_in_its_completions_interrupted_with_its_result() {
    let fx = Fx::suite().await;
    let blocking = Blocking::new();
    fx.jobs.add_completion(blocking.clone());
    let job = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    blocking.entered.subscribe().wait_for(|e| *e).await.unwrap();
    let started = tokio::time::Instant::now();
    fx.jobs.persist_interrupted_step().run().await;
    assert_eq!(started.elapsed(), COMPLETION_GRACE);
    let row = fx.row(&job.job_id).await;
    assert_eq!(
        (row.status, row.substatus),
        (JobStatus::Failed, Some(Substatus::Interrupted))
    );
    assert_eq!(row.result.as_ref().unwrap().structured["ran"], 1);
    blocking.go.send_replace(true);
    while !blocking.finished.lock().unwrap().contains(&job.job_id) {
        tokio::task::yield_now().await;
    }
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    let after = fx.row(&job.job_id).await;
    assert_eq!(after, row, "nothing more is written after the step");
    assert!(!fx.jobs.busy());
    fx.shutdown().await;
}

/// Once the core drains, no queued job starts: the drain waits for the running job only. From plan
/// 4a the shutdown step leaves the queued ones queued, keeping their reservations, so the next
/// start holds them (P4a-R41: a restart never fails a job that never started).
#[tokio::test(start_paused = true)] // spec: ARCH-021, ARCH-023
async fn a_drain_starts_no_queued_job_and_waits_only_for_the_running_one() {
    let fx = Fx::suite().await;
    let lifecycle = Lifecycle::new(fx.clock.clone(), Duration::from_secs(600));
    lifecycle.add_blocker(fx.jobs.clone());
    lifecycle.add_shutdown_step(fx.jobs.persist_interrupted_step());
    fx.jobs.stop_on_drain(lifecycle.drain_token());
    let log = reserving(&fx);
    let running = fx.submit(gated(Lane::Cpu, Priority::Agent, "run")).await;
    let a = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    let b = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    fx.handler.until_started(&running.job_id).await;
    lifecycle.begin_drain(DrainReason::Requested);
    assert!(fx.jobs.busy(), "the running job holds the drain");
    let shutdown = {
        let lifecycle = lifecycle.clone();
        tokio::spawn(async move { lifecycle.run_shutdown().await })
    };
    fx.handler.open("run");
    let report = shutdown.await.unwrap();
    assert_eq!(report.steps, ["jobs.persist_interrupted"]);
    assert_eq!(fx.handler.started(), std::slice::from_ref(&running.job_id));
    assert_eq!(fx.row(&running.job_id).await.status, JobStatus::Succeeded);
    // The queued ones never reached an engine: they stay queued, keeping their reservations,
    // for the next start's restart hold (P4a-R41).
    for id in [&a.job_id, &b.job_id] {
        let row = fx.row(id).await;
        assert_eq!(
            (row.status, row.substatus),
            (JobStatus::Queued, Some(Substatus::Waiting)),
            "{id}"
        );
    }
    let codes: Vec<(String, String)> = seen(&log)
        .into_iter()
        .map(|(id, _, code, _)| (id, code))
        .collect();
    assert_eq!(codes, [(running.job_id.clone(), "ok".to_string())]);
    fx.shutdown().await;
}

/// CORE-120: when the state of an attempt can't be persisted, the handler never runs; the job
/// fails with `state.unavailable`, and its completions see that it never started.
#[tokio::test(start_paused = true)] // spec: CORE-120, ARCH-022
async fn an_attempt_that_cant_be_persisted_never_runs() {
    let fx = Fx::suite().await;
    let log = reserving(&fx);
    let db = rusqlite::Connection::open(fx.env.env.suite_state_db()).unwrap();
    db.execute_batch(
        "CREATE TRIGGER refuse_attempts BEFORE UPDATE OF substatus ON jobs
         WHEN NEW.substatus IN ('submitting', 'executing')
         BEGIN SELECT RAISE(ABORT, 'refused by the test'); END;",
    )
    .unwrap();
    drop(db);
    let job = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    let end = fx.finished(&job.job_id).await;
    assert_eq!(end.status, JobStatus::Failed);
    assert_eq!(end.error.unwrap().code, "state.unavailable");
    assert!(fx.handler.runs().is_empty(), "the handler never ran");
    assert_eq!(
        seen(&log),
        [(job.job_id.clone(), None, "job.not_started".into(), false)]
    );
    fx.shutdown().await;
}

/// Says "wait for VRAM" once, then admits.
struct WaitOnce(AtomicBool);

impl Admission for WaitOnce {
    fn admit(&self, _spec: &JobSpec) -> Admit {
        if self.0.swap(false, Ordering::SeqCst) {
            Admit::WaitForVram {
                need_mib: 10,
                free_mib: 0,
            }
        } else {
            Admit::Go
        }
    }
}

/// A job admitted before its `waiting_for_vram` write ran never gets that write.
#[tokio::test(start_paused = true)] // spec: CORE-117, ARCH-071
async fn a_late_waiting_for_vram_write_never_lands_on_a_started_job() {
    let fx = Fx::suite().await;
    fx.jobs
        .set_admission(Arc::new(WaitOnce(AtomicBool::new(true))));
    let job = fx
        .submit(spec(Lane::GpuHeavy, Priority::Agent, json!({})))
        .await;
    // The memory is free at the next sample, before the spawned write has run.
    fx.jobs.kick();
    let states: Vec<Value> = fx
        .events_until("jobs", |d| {
            d["job"]["job_id"] == job.job_id.as_str() && d["job"]["status"] == "succeeded"
        })
        .await
        .iter()
        .filter(|d| d["job"]["job_id"] == job.job_id.as_str())
        .map(|d| d["job"]["substatus"].clone())
        .collect();
    assert_eq!(
        states,
        [
            json!("waiting"),
            json!("executing"),
            json!("ingesting"),
            Value::Null
        ]
    );
    fx.shutdown().await;
}
