//! Plan 4a: job fields, queue order and `job.move`, batch cancels, Pause GPU work, the restart
//! hold and `job.retry {batch_id}` (CORE-117, CORE-120, CORE-160, ARCH-022, ARCH-072;
//! Appendix G "Jobs"; P4a-R5, P4a-R12, P4a-R13, P4a-R41).

use lil_core::jobs::CancelSelector;

use super::*;

/// A summary of `id` from `jobs`, until `f` holds for it (yielding meanwhile, no timer).
async fn until_summary(
    jobs: &Jobs,
    fx: &Fx,
    id: &str,
    f: impl Fn(&JobSummary) -> bool,
) -> JobSummary {
    loop {
        let job = jobs.get(&fx.ctx(), &JobId(id.to_string())).await.unwrap();
        if f(&job) {
            return job;
        }
        tokio::task::yield_now().await;
    }
}

#[tokio::test(start_paused = true)] // spec: CORE-160
async fn move_next_and_last_stay_within_the_class() {
    let fx = Fx::suite().await;
    let a0 = self_gated(&fx, Priority::Agent, None).await;
    fx.handler.until_started(&a0).await;
    let a1 = self_gated(&fx, Priority::Agent, None).await;
    let a2 = self_gated(&fx, Priority::Agent, None).await;
    let a3 = self_gated(&fx, Priority::Agent, None).await;
    let u1 = self_gated(&fx, Priority::User, None).await;
    let moved = fx
        .jobs
        .move_job(&fx.ctx(), &JobId(a3.clone()), MoveTo::Next)
        .await
        .unwrap();
    assert_eq!(
        moved.priority,
        Priority::Agent,
        "a move never changes the class"
    );
    fx.jobs
        .move_job(&fx.ctx(), &JobId(a1.clone()), MoveTo::Last)
        .await
        .unwrap();
    // The user job still goes first (a higher class); then the agent class in its new order.
    assert_eq!(start_order(&fx, 5).await, [a0, u1, a3, a2, a1]);
    fx.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-160
async fn move_refuses_engine_running_and_finished_jobs() {
    let fx = Fx::suite().await;
    let mut in_engine = spec(
        Lane::GpuHeavy,
        Priority::Agent,
        json!({"gate": "engine", "in_engine": true}),
    );
    in_engine.engine = Some(EngineKind::ComfyUi);
    let in_engine = fx.submit(in_engine).await;
    until_substatus(&fx, &in_engine.job_id, "queued_in_engine").await;
    let running = running_gate(&fx, Lane::Cpu, "run").await;
    let done = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    fx.handler.open("run");
    fx.finished(&running.job_id).await;
    assert_eq!(fx.finished(&done.job_id).await.status, JobStatus::Succeeded);
    let still = running_gate(&fx, Lane::Cpu, "still").await;
    for id in [&in_engine.job_id, &still.job_id, &done.job_id] {
        for to in [MoveTo::Next, MoveTo::Last] {
            let e = fx
                .jobs
                .move_job(&fx.ctx(), &JobId(id.clone()), to)
                .await
                .unwrap_err();
            assert_eq!(e.code, "job.not_queued", "{id}");
            assert_eq!(e.message, codes::JOB_NOT_QUEUED_MESSAGE);
        }
    }
    let e = fx
        .jobs
        .move_job(&fx.ctx(), &JobId("j_00000000000000ff".into()), MoveTo::Next)
        .await
        .unwrap_err();
    assert_eq!(e.code, "job.unknown");
    // Nothing in the engine was touched.
    assert!(fx.handler.engine_cancels().is_empty());
    fx.handler.open("engine");
    fx.handler.open("still");
    fx.finished(&in_engine.job_id).await;
    fx.finished(&still.job_id).await;
    fx.shutdown().await;
}

/// A job moved to the front goes first without overtaking anyone (CORE-124's limit counts
/// only group moves): the older job of another group is still overtaken by the lane's group
/// 8 times, then runs.
#[tokio::test(start_paused = true)] // spec: CORE-160, CORE-124
async fn moved_jobs_never_count_as_overtaken_by_groups() {
    let fx = Fx::suite().await;
    let g0 = self_gated(&fx, Priority::Agent, Some("a")).await;
    fx.handler.until_started(&g0).await;
    let x = self_gated(&fx, Priority::Agent, Some("b")).await;
    let mut moved = Vec::new();
    for _ in 0..10 {
        let m = self_gated(&fx, Priority::Agent, Some("a")).await;
        fx.jobs
            .move_job(&fx.ctx(), &JobId(m.clone()), MoveTo::Next)
            .await
            .unwrap();
        moved.push(m);
    }
    let mut grouped = Vec::new();
    for _ in 0..9 {
        grouped.push(self_gated(&fx, Priority::Agent, Some("a")).await);
    }
    let order = start_order(&fx, 21).await;
    let mut want = vec![g0];
    want.extend(moved.iter().rev().cloned());
    want.extend(grouped[..8].iter().cloned());
    want.push(x);
    want.push(grouped[8].clone());
    assert_eq!(order, want);
    fx.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-160
async fn all_mine_is_scoped_by_caller_kind_and_app() {
    let fx = Fx::suite().await;
    // Everything waits behind a `cli` job that runs until it is cancelled.
    let blocker = running_gate(&fx, Lane::Cpu, "never").await;
    let app = fx.ctx_as(CallerKind::Ui("test".into()), None, "t_app");
    let other_app = fx.ctx_as(CallerKind::Ui("other".into()), None, "t_other");
    let theirs = fx
        .jobs
        .submit(&app, spec(Lane::Cpu, Priority::User, json!({})))
        .await
        .unwrap();
    let other = fx
        .jobs
        .submit(&other_app, spec(Lane::Cpu, Priority::User, json!({})))
        .await
        .unwrap();
    let mine = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    // The ui:test app's all_mine is its own jobs: not another app's, not the cli's.
    let cancelled = fx
        .jobs
        .cancel_selected(&app, CancelSelector::AllMine)
        .await
        .unwrap();
    let ids: Vec<&str> = cancelled.iter().map(|j| j.job_id.as_str()).collect();
    assert_eq!(ids, [theirs.job_id.as_str()]);
    assert_eq!(
        fx.finished(&theirs.job_id).await.status,
        JobStatus::Cancelled
    );
    // The cli's all_mine is the cli jobs: a ui:test job survives it.
    let cancelled = fx
        .jobs
        .cancel_selected(&fx.ctx(), CancelSelector::AllMine)
        .await
        .unwrap();
    let mut ids: Vec<String> = cancelled.iter().map(|j| j.job_id.clone()).collect();
    ids.sort();
    let mut want = vec![blocker.job_id.clone(), mine.job_id.clone()];
    want.sort();
    assert_eq!(ids, want, "a cli caller's all_mine is the cli jobs");
    assert_eq!(fx.finished(&mine.job_id).await.status, JobStatus::Cancelled);
    assert_eq!(
        fx.finished(&blocker.job_id).await.status,
        JobStatus::Cancelled
    );
    let kept = fx.finished(&other.job_id).await;
    assert_eq!(
        kept.status,
        JobStatus::Succeeded,
        "another app's job is not mine"
    );
    fx.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-160, CORE-117
async fn cancel_by_batch_and_by_ids() {
    let fx = Fx::suite().await;
    let blocker = running_gate(&fx, Lane::Cpu, "never").await;
    let batch = fx
        .jobs
        .submit_batch(
            &fx.ctx(),
            (0..3)
                .map(|_| spec(Lane::Cpu, Priority::Agent, json!({})))
                .collect(),
        )
        .await
        .unwrap();
    let batch_id = batch[0].batch_id.clone();
    let loose: Vec<JobSummary> = {
        let mut v = Vec::new();
        for _ in 0..3 {
            v.push(fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await);
        }
        v
    };
    // {ids}: exactly those; an unknown id refuses the whole call first.
    let unknown = fx
        .jobs
        .cancel_selected(
            &fx.ctx(),
            CancelSelector::Ids(vec![
                JobId(loose[0].job_id.clone()),
                JobId("j_00000000000000ff".into()),
            ]),
        )
        .await
        .unwrap_err();
    assert_eq!(unknown.code, "job.unknown");
    assert_eq!(fx.row(&loose[0].job_id).await.status, JobStatus::Queued);
    for bad in [Vec::new(), vec![JobId(loose[0].job_id.clone()); 501]] {
        let e = fx
            .jobs
            .cancel_selected(&fx.ctx(), CancelSelector::Ids(bad))
            .await
            .unwrap_err();
        assert_eq!(e.code, "params.invalid");
    }
    let by_ids = fx
        .jobs
        .cancel_selected(
            &fx.ctx(),
            CancelSelector::Ids(vec![
                JobId(loose[0].job_id.clone()),
                JobId(loose[1].job_id.clone()),
            ]),
        )
        .await
        .unwrap();
    assert_eq!(
        by_ids.iter().map(|j| j.job_id.as_str()).collect::<Vec<_>>(),
        [loose[0].job_id.as_str(), loose[1].job_id.as_str()]
    );
    assert!(by_ids.iter().all(|j| j.status == JobStatus::Cancelled));
    assert_eq!(fx.row(&loose[2].job_id).await.status, JobStatus::Queued);
    // {batch_id}: the batch's jobs, by index.
    let by_batch = fx
        .jobs
        .cancel_selected(&fx.ctx(), CancelSelector::Batch(batch_id.clone()))
        .await
        .unwrap();
    assert_eq!(
        by_batch.iter().map(|j| j.index).collect::<Vec<_>>(),
        [0, 1, 2]
    );
    assert!(by_batch.iter().all(|j| j.status == JobStatus::Cancelled));
    let e = fx
        .jobs
        .cancel_selected(
            &fx.ctx(),
            CancelSelector::Batch("b_00000000000000ff".into()),
        )
        .await
        .unwrap_err();
    assert_eq!(e.code, "job.unknown");
    fx.jobs
        .cancel(&fx.ctx(), &JobId(blocker.job_id.clone()))
        .await
        .unwrap();
    fx.finished(&blocker.job_id).await;
    fx.finished(&loose[2].job_id).await;
    fx.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-160, CORE-117
async fn pause_holds_every_class_and_caller_as_queue_paused() {
    let fx = Fx::suite().await;
    let gate = running_gate(&fx, Lane::Cpu, "gate").await;
    let mut queued = Vec::new();
    for (caller, class) in [
        (CallerKind::Cli, Priority::Agent),
        (CallerKind::Mcp, Priority::Agent),
        (CallerKind::Ui("image".into()), Priority::User),
        (CallerKind::Ui("image".into()), Priority::Interactive),
    ] {
        let ctx = fx.ctx_as(caller, None, "t_q");
        let job = fx
            .jobs
            .submit(&ctx, spec(Lane::Cpu, class, json!({})))
            .await
            .unwrap();
        queued.push(job.job_id);
    }
    let state = fx.jobs.pause(Lane::Cpu, PauseReason::Manual).await;
    assert_eq!(
        (state.paused, state.reasons.clone()),
        (true, vec!["manual".to_string()])
    );
    for id in &queued {
        let held = until_substatus(&fx, id, "queue_paused").await;
        assert_eq!(held.status, JobStatus::Queued);
        assert_eq!(held.pause_reasons, ["manual"]);
    }
    let state = fx.jobs.queue_state(Lane::Cpu);
    assert_eq!((state.held, state.restart_held), (4, 0));
    // The other lane isn't paused.
    assert!(!fx.jobs.queue_state(Lane::GpuHeavy).paused);
    // A job submitted while paused is held at once.
    let late = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    until_substatus(&fx, &late.job_id, "queue_paused").await;
    // The paused lane dispatches nothing, even once its running job ended.
    fx.handler.open("gate");
    fx.finished(&gate.job_id).await;
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    assert_eq!(fx.handler.started(), std::slice::from_ref(&gate.job_id));
    let state = fx.jobs.resume(Lane::Cpu, PauseReason::Manual).await;
    assert!(!state.paused && state.reasons.is_empty(), "{state:?}");
    for id in queued.iter().chain(std::iter::once(&late.job_id)) {
        assert_eq!(fx.finished(id).await.status, JobStatus::Succeeded);
    }
    // In class order: interactive, user, then the agent jobs.
    assert_eq!(
        fx.handler.started()[1..3],
        [queued[3].clone(), queued[2].clone()]
    );
    fx.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-160
async fn pause_never_interrupts_the_executing_prompt() {
    let fx = Fx::suite().await;
    let mut engine = gated(Lane::GpuHeavy, Priority::Agent, "exec");
    engine.engine = Some(EngineKind::ComfyUi);
    let running = fx.submit(engine).await;
    fx.handler.until_started(&running.job_id).await;
    let before = fx.row(&running.job_id).await;
    fx.jobs.pause(Lane::GpuHeavy, PauseReason::Manual).await;
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    let row = fx.row(&running.job_id).await;
    assert_eq!(
        (row.status, row.substatus, row.updated_utc),
        (before.status, before.substatus, before.updated_utc),
        "the running job is left alone: {row:?}"
    );
    assert!(fx.handler.engine_cancels().is_empty());
    assert_eq!(fx.jobs.queue_state(Lane::GpuHeavy).withdrawn, 0);
    fx.handler.open("exec");
    assert_eq!(
        fx.finished(&running.job_id).await.status,
        JobStatus::Succeeded
    );
    fx.jobs.resume(Lane::GpuHeavy, PauseReason::Manual).await;
    fx.shutdown().await;
}

/// Two reasons: `resume(manual)` removes only `manual`, so the lane stays paused by
/// `fullscreen` and its jobs list it (P4a-R5; Appendix G `pause_reasons`).
#[tokio::test(start_paused = true)] // spec: CORE-160
async fn resume_removes_only_its_reason() {
    let fx = Fx::suite().await;
    let gate = running_gate(&fx, Lane::Cpu, "gate").await;
    let job = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    fx.jobs.pause(Lane::Cpu, PauseReason::Manual).await;
    let state = fx.jobs.pause(Lane::Cpu, PauseReason::Fullscreen).await;
    assert_eq!(state.reasons, ["manual", "fullscreen"]);
    let state = fx.jobs.resume(Lane::Cpu, PauseReason::Manual).await;
    assert!(state.paused, "{state:?}");
    assert_eq!(state.reasons, ["fullscreen"]);
    fx.handler.open("gate");
    fx.finished(&gate.job_id).await;
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    assert_eq!(fx.row(&job.job_id).await.status, JobStatus::Queued);
    let state = fx.jobs.resume(Lane::Cpu, PauseReason::Fullscreen).await;
    assert!(!state.paused);
    assert_eq!(fx.finished(&job.job_id).await.status, JobStatus::Succeeded);
    fx.shutdown().await;
}

/// A job submitted into a paused lane is `queue_paused`, with its reasons, in the submit result
/// itself, as `jobs.list` then shows it; a batch's jobs too.
#[tokio::test(start_paused = true)] // spec: CORE-160, CORE-117
async fn a_job_submitted_into_a_paused_lane_is_queue_paused_in_its_result() {
    let fx = Fx::suite().await;
    fx.jobs.pause(Lane::Cpu, PauseReason::Manual).await;
    let one = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    let batch = fx
        .jobs
        .submit_batch(
            &fx.ctx(),
            (0..2)
                .map(|_| spec(Lane::Cpu, Priority::Agent, json!({})))
                .collect(),
        )
        .await
        .unwrap();
    for job in std::iter::once(&one).chain(&batch) {
        assert_eq!(job.substatus.as_deref(), Some("queue_paused"), "{job:?}");
        assert_eq!(job.pause_reasons, ["manual"], "{job:?}");
        let listed = until_substatus(&fx, &job.job_id, "queue_paused").await;
        assert_eq!(listed.pause_reasons, job.pause_reasons);
        // Its status_seq says so too, step for step as jobs.list then shows it.
        let steps = |j: &JobSummary| -> Vec<(JobStatus, Option<String>)> {
            j.status_seq
                .iter()
                .map(|s| (s.status, s.substatus.clone()))
                .collect()
        };
        assert_eq!(
            steps(job),
            [
                (JobStatus::Queued, Some("waiting".to_string())),
                (JobStatus::Queued, Some("queue_paused".to_string())),
            ],
            "{job:?}"
        );
        assert_eq!(steps(&listed), steps(job), "{listed:?}");
    }
    fx.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-160, CORE-117
async fn queue_paused_jobs_list_their_reasons() {
    let fx = Fx::suite().await;
    running_gate(&fx, Lane::Cpu, "never").await;
    let job = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    assert!(job.pause_reasons.is_empty());
    fx.jobs.pause(Lane::Cpu, PauseReason::Manual).await;
    fx.jobs.pause(Lane::Cpu, PauseReason::Fullscreen).await;
    until_substatus(&fx, &job.job_id, "queue_paused").await;
    let both = until_summary(&fx.jobs, &fx, &job.job_id, |j| j.pause_reasons.len() == 2).await;
    assert_eq!(both.pause_reasons, ["manual", "fullscreen"]);
    fx.jobs.resume(Lane::Cpu, PauseReason::Manual).await;
    let one = until_summary(&fx.jobs, &fx, &job.job_id, |j| j.pause_reasons.len() == 1).await;
    assert_eq!(one.pause_reasons, ["fullscreen"]);
    assert_eq!(one.substatus.as_deref(), Some("queue_paused"));
    // The change of reasons is published.
    let announced = fx
        .event_until(|d| {
            d["kind"] == "job"
                && d["job"]["job_id"] == job.job_id.as_str()
                && d["job"]["pause_reasons"] == json!(["fullscreen"])
        })
        .await;
    assert!(announced.is_some());
    fx.shutdown().await;
}

/// P4a-R5: a pause lives in memory, so a restart ends it; the jobs it held are then held by
/// the restart (P4a-R41).
#[tokio::test(start_paused = true)] // spec: CORE-160
async fn a_restart_ends_a_pause() {
    let fx = Fx::suite().await;
    running_gate(&fx, Lane::Cpu, "never").await;
    let job = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    fx.jobs.pause(Lane::Cpu, PauseReason::Manual).await;
    until_substatus(&fx, &job.job_id, "queue_paused").await;
    let (restarted, _, _) = restart(&fx).await;
    let state = restarted.queue_state(Lane::Cpu);
    assert!(!state.paused && state.reasons.is_empty(), "{state:?}");
    let held = restarted
        .get(&fx.ctx(), &JobId(job.job_id.clone()))
        .await
        .unwrap();
    assert_eq!(held.pause_reasons, ["restart"]);
    fx.shutdown().await;
}

/// P4a-R41, ARCH-022's exception: a batch of 3 waiting jobs is held by the restart; a job that
/// reached its engine (`queued_in_engine`, with an engine id) is interrupted as before; a job
/// submitted after the restart runs, the lane isn't paused.
#[tokio::test(start_paused = true)] // spec: ARCH-022, CORE-160
async fn a_restart_holds_never_started_jobs() {
    let fx = Fx::suite().await;
    running_gate(&fx, Lane::Cpu, "never").await;
    let batch = fx
        .jobs
        .submit_batch(
            &fx.ctx(),
            (0..3)
                .map(|_| spec(Lane::Cpu, Priority::Agent, json!({})))
                .collect(),
        )
        .await
        .unwrap();
    let in_engine = running_gate(&fx, Lane::GpuHeavy, "never").await;
    let c = record::Change {
        external_id: Some(Some("prompt-of-the-dead-core".into())),
        ..record::Change::to(Substatus::QueuedInEngine)
    };
    record::update(&fx.states.suite_db(), &in_engine.job_id, c, 0)
        .await
        .unwrap()
        .unwrap();

    let (restarted, fresh, marked) = restart(&fx).await;
    assert!(marked.contains(&in_engine.job_id), "{marked:?}");
    for job in &batch {
        assert!(!marked.contains(&job.job_id), "{marked:?}");
        let held = restarted
            .get(&fx.ctx(), &JobId(job.job_id.clone()))
            .await
            .unwrap();
        assert_eq!(
            (held.status, held.substatus.as_deref()),
            (JobStatus::Queued, Some("queue_paused"))
        );
        assert_eq!(held.pause_reasons, ["restart"]);
        assert_eq!(held.batch_id, batch[0].batch_id);
    }
    let lost = fx.row(&in_engine.job_id).await;
    assert_eq!(lost.substatus, Some(Substatus::Interrupted));
    let state = restarted.queue_state(Lane::Cpu);
    assert!(!state.paused, "a restart never pauses the lane: {state:?}");
    assert_eq!((state.held, state.restart_held), (3, 3));
    // New jobs run.
    let new = restarted
        .submit(&fx.ctx(), spec(Lane::Cpu, Priority::Agent, json!({})))
        .await
        .unwrap();
    fresh.until_started(&new.job_id).await;
    assert_eq!(fresh.started(), std::slice::from_ref(&new.job_id));
    fx.shutdown().await;
}

/// `resume(manual)` releases the restart's jobs too (P4a-R41); a released job still waits
/// while another reason (`fullscreen`) covers it.
#[tokio::test(start_paused = true)] // spec: CORE-160, ARCH-022
async fn resume_releases_restart_held_jobs() {
    let fx = Fx::suite().await;
    running_gate(&fx, Lane::Cpu, "never").await;
    let job = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    let (restarted, fresh, _) = restart(&fx).await;
    restarted.pause(Lane::Cpu, PauseReason::Fullscreen).await;
    let state = restarted.resume(Lane::Cpu, PauseReason::Manual).await;
    assert_eq!(state.restart_held, 0, "{state:?}");
    let waiting = until_summary(&restarted, &fx, &job.job_id, |j| {
        j.pause_reasons == ["fullscreen"]
    })
    .await;
    assert_eq!(waiting.substatus.as_deref(), Some("queue_paused"));
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    assert!(fresh.started().is_empty());
    restarted.resume(Lane::Cpu, PauseReason::Fullscreen).await;
    fresh.until_started(&job.job_id).await;
    assert_eq!(fx.finished(&job.job_id).await.status, JobStatus::Succeeded);
    fx.shutdown().await;
}

/// The hold lives in memory: another restart holds the same jobs again.
#[tokio::test(start_paused = true)] // spec: CORE-160, ARCH-022
async fn a_second_restart_holds_them_again() {
    let fx = Fx::suite().await;
    running_gate(&fx, Lane::Cpu, "never").await;
    let job = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    let (first, _, _) = restart(&fx).await;
    assert_eq!(first.queue_state(Lane::Cpu).restart_held, 1);
    let (second, fresh, marked) = restart(&fx).await;
    assert!(marked.is_empty(), "{marked:?}");
    let held = second
        .get(&fx.ctx(), &JobId(job.job_id.clone()))
        .await
        .unwrap();
    assert_eq!(held.pause_reasons, ["restart"]);
    assert_eq!(second.queue_state(Lane::Cpu).restart_held, 1);
    second.release_restart_held(Lane::Cpu).await;
    fresh.until_started(&job.job_id).await;
    fx.shutdown().await;
}

/// ARCH-022 for director tasks until the director plan: never held, interrupted.
#[tokio::test(start_paused = true)] // spec: ARCH-022, CORE-118
async fn a_director_task_is_never_held() {
    let fx = Fx::suite().await;
    fx.jobs.register(Arc::new(Director(fx.handler.clone())));
    running_gate(&fx, Lane::Cpu, "never").await;
    let mut task = spec(Lane::Cpu, Priority::Agent, json!({}));
    task.kind = "assistant_task";
    let task = fx.submit(task).await;
    let (restarted, _, marked) = restart(&fx).await;
    assert!(marked.contains(&task.job_id), "{marked:?}");
    let row = fx.row(&task.job_id).await;
    assert_eq!(
        (row.status, row.substatus),
        (JobStatus::Failed, Some(Substatus::Interrupted))
    );
    assert_eq!(restarted.queue_state(Lane::Cpu).restart_held, 0);
    fx.shutdown().await;
}

/// A held job keeps its cap reservation (no completion runs at the restart); it settles when
/// the job runs after a resume.
#[tokio::test(start_paused = true)] // spec: CORE-160, CORE-088
async fn a_held_job_keeps_its_reservation() {
    let fx = Fx::suite().await;
    running_gate(&fx, Lane::Cpu, "never").await;
    let mut caller = fx.ctx();
    caller.reservation = Some("rv_held".into());
    let job = fx
        .jobs
        .submit(&caller, spec(Lane::Cpu, Priority::Agent, json!({})))
        .await
        .unwrap();
    let restarted = Jobs::new(
        fx.states.clone(),
        fx.hub.clone(),
        fx.events.clone(),
        fx.clock.clone(),
        later_ids(),
        fx.failpoints.clone(),
    );
    let fresh = Arc::new(TestHandler::default());
    restarted.register(fresh.clone());
    let log: Arc<Mutex<Ends>> = Arc::default();
    restarted.add_completion(Arc::new(Reserving { log: log.clone() }));
    restarted.recover_suite().await.unwrap();
    assert!(
        seen(&log).is_empty(),
        "no completion at the restart: {:?}",
        seen(&log)
    );
    assert_eq!(
        fx.row(&job.job_id).await.reservation.as_deref(),
        Some("rv_held")
    );
    restarted.release_restart_held(Lane::Cpu).await;
    fx.finished(&job.job_id).await;
    while seen(&log).is_empty() {
        tokio::task::yield_now().await;
    }
    assert_eq!(
        seen(&log),
        [(
            job.job_id.clone(),
            Some("rv_held".into()),
            "ok".into(),
            false
        )]
    );
    fx.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-160
async fn queue_state_counts_restart_held() {
    let fx = Fx::suite().await;
    running_gate(&fx, Lane::Cpu, "never").await;
    for _ in 0..2 {
        fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    }
    let (restarted, _, _) = restart(&fx).await;
    let state = restarted.queue_state(Lane::Cpu);
    assert_eq!(
        (
            state.paused,
            state.held,
            state.restart_held,
            state.withdrawn
        ),
        (false, 2, 2, 0)
    );
    // A job submitted to the restarted core and held by your pause counts in `held` only.
    let state = restarted.pause(Lane::Cpu, PauseReason::Manual).await;
    assert_eq!((state.held, state.restart_held), (2, 2));
    let late = restarted
        .submit(&fx.ctx(), spec(Lane::Cpu, Priority::Agent, json!({})))
        .await
        .unwrap();
    until_substatus(&fx, &late.job_id, "queue_paused").await;
    let state = restarted.queue_state(Lane::Cpu);
    assert_eq!((state.held, state.restart_held), (3, 2));
    assert_eq!(
        serde_json::to_value(&state).unwrap(),
        json!({"lane": "cpu", "paused": true, "reasons": ["manual"], "held": 3,
               "restart_held": 2, "withdrawn": 0})
    );
    fx.shutdown().await;
}

/// The first `{kind: "queue"}` event of the cpu lane with `held` and `restart_held`; the
/// deadline (on the paused clock, it passes once every task waits) is a failure bound only.
async fn queue_event(fx: &Fx, held: u32, restart_held: u32) -> Value {
    let found = tokio::time::timeout(
        Duration::from_secs(30),
        fx.event_until(|d| {
            d["kind"] == "queue"
                && d["state"]["lane"] == "cpu"
                && d["state"]["held"] == held
                && d["state"]["restart_held"] == restart_held
        }),
    )
    .await;
    found
        .ok()
        .flatten()
        .unwrap_or_else(|| panic!("no queue event with held {held}, restart_held {restart_held}"))
}

/// The lane's `QueueState` goes out on `jobs` whenever its counts change: a recovery's restart
/// hold, a held job's cancel, a submission into a paused lane.
#[tokio::test(start_paused = true)] // spec: CORE-160, ARCH-022
async fn the_queue_state_is_published_on_every_count_change() {
    let fx = Fx::suite().await;
    running_gate(&fx, Lane::Cpu, "never").await;
    let mut ids = Vec::new();
    for _ in 0..3 {
        ids.push(
            fx.submit(spec(Lane::Cpu, Priority::Agent, json!({})))
                .await
                .job_id,
        );
    }
    let (restarted, _, _) = restart(&fx).await;
    queue_event(&fx, 3, 3).await;
    restarted
        .cancel(&fx.ctx(), &JobId(ids[0].clone()))
        .await
        .unwrap();
    queue_event(&fx, 2, 2).await;
    restarted.pause(Lane::Cpu, PauseReason::Manual).await;
    restarted
        .submit(&fx.ctx(), spec(Lane::Cpu, Priority::Agent, json!({})))
        .await
        .unwrap();
    queue_event(&fx, 3, 2).await;
    fx.shutdown().await;
}

/// A job the core submitted itself (origin `core`, as `comfy.inventory`) is never held by a
/// restart: it is interrupted, as ARCH-022 says.
#[tokio::test(start_paused = true)] // spec: ARCH-022, CORE-160
async fn a_core_job_is_never_held_by_a_restart() {
    let fx = Fx::suite().await;
    running_gate(&fx, Lane::Cpu, "never").await;
    let mut core = fx.ctx();
    core.origin = None;
    let own = fx
        .jobs
        .submit(&core, spec(Lane::Cpu, Priority::Agent, json!({})))
        .await
        .unwrap();
    assert_eq!(
        own.origin.as_ref().map(|o| o.surface.wire().to_string()),
        Some("core".to_string())
    );
    let mine = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    let (restarted, _, marked) = restart(&fx).await;
    assert!(marked.contains(&own.job_id), "{marked:?}");
    assert!(!marked.contains(&mine.job_id), "{marked:?}");
    assert_eq!(
        fx.row(&own.job_id).await.substatus,
        Some(Substatus::Interrupted)
    );
    assert_eq!(restarted.queue_state(Lane::Cpu).restart_held, 1);
    fx.shutdown().await;
}

/// `job.cancel {all_mine: true}` from `cli` leaves the core's own jobs.
#[tokio::test(start_paused = true)] // spec: CORE-146
async fn all_mine_leaves_the_cores_own_jobs() {
    let fx = Fx::suite().await;
    let gate = running_gate(&fx, Lane::Cpu, "never").await;
    let mut core = fx.ctx();
    core.origin = None;
    let own = fx
        .jobs
        .submit(&core, spec(Lane::Cpu, Priority::Agent, json!({})))
        .await
        .unwrap();
    let cancelled: Vec<String> = fx
        .jobs
        .cancel_selected(&fx.ctx(), CancelSelector::AllMine)
        .await
        .unwrap()
        .into_iter()
        .map(|j| j.job_id)
        .collect();
    assert!(cancelled.contains(&gate.job_id), "{cancelled:?}");
    assert!(!cancelled.contains(&own.job_id), "{cancelled:?}");
    assert_eq!(fx.finished(&own.job_id).await.status, JobStatus::Succeeded);
    fx.shutdown().await;
}

/// P4a-R41: "Resume held jobs" (`app/queue.resume {held_only: true}`) releases the restart's
/// jobs and keeps your pause: nothing runs until a plain resume.
#[tokio::test(start_paused = true)] // spec: CORE-160, ARCH-022
async fn held_only_resume_keeps_your_pause() {
    let fx = Fx::suite().await;
    running_gate(&fx, Lane::Cpu, "never").await;
    let mut ids = Vec::new();
    for _ in 0..3 {
        ids.push(
            fx.submit(spec(Lane::Cpu, Priority::Agent, json!({})))
                .await
                .job_id,
        );
    }
    let (restarted, fresh, _) = restart(&fx).await;
    restarted.pause(Lane::Cpu, PauseReason::Manual).await;
    let state = restarted.release_restart_held(Lane::Cpu).await;
    assert!(state.paused, "{state:?}");
    assert_eq!(state.reasons, ["manual"]);
    assert_eq!((state.held, state.restart_held), (3, 0));
    for id in &ids {
        let job = until_summary(&restarted, &fx, id, |j| j.pause_reasons == ["manual"]).await;
        assert_eq!(job.substatus.as_deref(), Some("queue_paused"));
    }
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
    assert!(fresh.started().is_empty(), "nothing runs while you pause");
    restarted.resume(Lane::Cpu, PauseReason::Manual).await;
    for id in &ids {
        assert_eq!(fx.finished(id).await.status, JobStatus::Succeeded);
    }
    fx.shutdown().await;
}

/// The test retry of [`Jobs::retry_batch`]: `job.retry {job_id}`'s rules (the retry origin),
/// then the tool call again, as the dispatcher runs it.
fn retry_with<'a>(
    fx: &'a Fx,
    caller: &'a JobCaller,
) -> impl Fn(JobId) -> JobFuture<'a, Result<JobSummary, ErrorBody>> {
    move |id: JobId| {
        Box::pin(async move {
            fx.jobs.retry_origin(caller, &id).await?;
            let row = fx.row(id.as_str()).await;
            let mut retry = fx.ctx_as(caller.caller.clone(), None, "t_retry");
            retry.retry_of = Some(id.clone());
            fx.jobs
                .submit(
                    &retry,
                    spec(row.lane, row.priority, json!({"gate_self": true})),
                )
                .await
        })
    }
}

/// `job.retry {batch_id}` (Appendix G): only the newest attempt at each index that ended
/// failed or cancelled; the retries keep the batch and the index; an `interrupted_unknown`
/// job and one that succeeded are refused with `job.not_retryable`.
#[tokio::test(start_paused = true)] // spec: CORE-160, CORE-146
async fn retry_by_batch_retries_only_ended_jobs() {
    let fx = Fx::suite().await;
    let batch = fx
        .jobs
        .submit_batch(
            &fx.ctx(),
            [
                json!({"fail": "disk_full"}),
                json!({}),
                json!({"fail": "unknown"}),
                json!({"gate": "never_0"}),
            ]
            .into_iter()
            .map(|args| spec(Lane::Cpu, Priority::Agent, args))
            .collect(),
        )
        .await
        .unwrap();
    let ids: Vec<String> = batch.iter().map(|j| j.job_id.clone()).collect();
    fx.finished(&ids[0]).await;
    fx.finished(&ids[1]).await;
    until_substatus(&fx, &ids[2], "interrupted_unknown").await;
    fx.jobs
        .cancel(&fx.ctx(), &JobId(ids[3].clone()))
        .await
        .unwrap();
    fx.finished(&ids[3]).await;
    let caller = fx.ctx();
    let out = fx
        .jobs
        .retry_batch(&caller, &batch[0].batch_id, retry_with(&fx, &caller))
        .await
        .unwrap();
    let retried: Vec<(&str, u32)> = out
        .retried
        .iter()
        .map(|r| (r.retry_of.as_str(), r.job.index))
        .collect();
    assert_eq!(retried, [(ids[0].as_str(), 0), (ids[3].as_str(), 3)]);
    for r in &out.retried {
        assert_eq!(r.job.batch_id, batch[0].batch_id, "a retry keeps its batch");
        assert_eq!(r.job.retry_of.as_deref(), Some(r.retry_of.as_str()));
    }
    let refused: Vec<(&str, &str)> = out
        .refused
        .iter()
        .map(|r| (r.job_id.as_str(), r.error.code.as_str()))
        .collect();
    assert_eq!(
        refused,
        [
            (ids[1].as_str(), "job.not_retryable"),
            (ids[2].as_str(), "job.not_retryable"),
        ]
    );
    assert!(
        out.refused[0].error.message.contains("succeeded"),
        "{:?}",
        out.refused[0]
    );
    assert!(
        out.refused[1].error.message.contains("interrupted_unknown"),
        "{:?}",
        out.refused[1]
    );
    let e = fx
        .jobs
        .retry_batch(&caller, "b_00000000000000ff", retry_with(&fx, &caller))
        .await
        .unwrap_err();
    assert_eq!(e.code, "job.unknown");
    fx.shutdown().await;
}

/// A second `job.retry {batch_id}` creates nothing new: the first call's originals are refused
/// as already retried, its still-running retries with their status; `job.retry {job_id}` of an
/// already retried job is refused too.
#[tokio::test(start_paused = true)] // spec: CORE-160, CORE-146
async fn retry_by_batch_twice_retries_nothing_new() {
    let fx = Fx::suite().await;
    let batch = fx
        .jobs
        .submit_batch(
            &fx.ctx(),
            (0..2)
                .map(|_| spec(Lane::Cpu, Priority::Agent, json!({"fail": "disk_full"})))
                .collect(),
        )
        .await
        .unwrap();
    for job in &batch {
        fx.finished(&job.job_id).await;
    }
    let caller = fx.ctx();
    let first = fx
        .jobs
        .retry_batch(&caller, &batch[0].batch_id, retry_with(&fx, &caller))
        .await
        .unwrap();
    assert_eq!(first.retried.len(), 2);
    assert!(first.refused.is_empty(), "{:?}", first.refused);
    let retries: Vec<String> = first.retried.iter().map(|r| r.job.job_id.clone()).collect();
    fx.handler.until_started(&retries[0]).await;
    let all_before = fx
        .jobs
        .list(&fx.ctx(), JobFilter::default())
        .await
        .unwrap()
        .0
        .len();
    let second = fx
        .jobs
        .retry_batch(&caller, &batch[0].batch_id, retry_with(&fx, &caller))
        .await
        .unwrap();
    assert!(second.retried.is_empty(), "{:?}", second.retried);
    let all_after = fx
        .jobs
        .list(&fx.ctx(), JobFilter::default())
        .await
        .unwrap()
        .0
        .len();
    assert_eq!(all_before, all_after, "nothing new");
    let refused: Vec<&str> = second.refused.iter().map(|r| r.job_id.as_str()).collect();
    assert_eq!(
        refused,
        [
            batch[0].job_id.as_str(),
            retries[0].as_str(),
            batch[1].job_id.as_str(),
            retries[1].as_str()
        ]
    );
    for r in &second.refused {
        assert_eq!(r.error.code, "job.not_retryable", "{r:?}");
    }
    assert!(
        second.refused[0]
            .error
            .message
            .contains(&format!("already retried as {}", retries[0])),
        "{:?}",
        second.refused[0]
    );
    assert!(
        second.refused[1].error.message.contains("executing"),
        "{:?}",
        second.refused[1]
    );
    assert!(
        second.refused[3].error.message.contains("waiting"),
        "{:?}",
        second.refused[3]
    );
    let e = fx
        .jobs
        .retry_origin(&fx.ctx(), &JobId(batch[1].job_id.clone()))
        .await
        .unwrap_err();
    assert_eq!(e.code, "job.not_retryable");
    for id in &retries {
        fx.handler.open(id);
        fx.finished(id).await;
    }
    fx.shutdown().await;
}

/// P4a-R13: every job has a batch: one submit is a batch of one (`b_<16 hex>`, index 0); a
/// batch's jobs share it, in order.
#[tokio::test(start_paused = true)] // spec: CORE-117, CORE-160
async fn every_job_has_a_batch_and_an_index() {
    let fx = Fx::suite().await;
    let one = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    let hex = one.batch_id.strip_prefix("b_").unwrap();
    assert!(
        hex.len() == 16 && hex.bytes().all(|b| b.is_ascii_hexdigit()),
        "{}",
        one.batch_id
    );
    assert_eq!(one.index, 0);
    let batch = fx
        .jobs
        .submit_batch(
            &fx.ctx(),
            (0..3)
                .map(|_| spec(Lane::Cpu, Priority::Agent, json!({})))
                .collect(),
        )
        .await
        .unwrap();
    assert_eq!(batch.iter().map(|j| j.index).collect::<Vec<_>>(), [0, 1, 2]);
    assert!(batch.iter().all(|j| j.batch_id == batch[0].batch_id));
    assert_ne!(batch[0].batch_id, one.batch_id);
    let listed = fx
        .jobs
        .list(
            &fx.ctx(),
            JobFilter {
                batch_id: Some(batch[0].batch_id.clone()),
                ..JobFilter::default()
            },
        )
        .await
        .unwrap()
        .0;
    assert_eq!(listed.len(), 3);
    for job in batch.iter().chain(std::iter::once(&one)) {
        fx.finished(&job.job_id).await;
    }
    fx.shutdown().await;
}

/// P4a-R12: `origin` is derived from the caller and typed.
#[tokio::test(start_paused = true)] // spec: CORE-117
async fn origin_follows_the_caller() {
    let fx = Fx::suite().await;
    let mut core = fx.ctx_as(CallerKind::Cli, None, "t_core");
    // A job the core submits itself has no tool call (as `comfy.inventory`'s).
    core.origin = None;
    for (caller, want) in [
        (
            fx.ctx_as(CallerKind::Ui("test".into()), None, "t_ui"),
            json!({"surface": "panel", "id": "test"}),
        ),
        (
            fx.ctx_as(CallerKind::Cli, None, "t_cli"),
            json!({"surface": "cli"}),
        ),
        (
            fx.ctx_as(CallerKind::Mcp, None, "t_mcp"),
            json!({"surface": "mcp"}),
        ),
        (
            fx.ctx_as(CallerKind::Assistant, None, "t_as"),
            json!({"surface": "agent_session"}),
        ),
        (core, json!({"surface": "core"})),
    ] {
        let job = fx
            .jobs
            .submit(&caller, spec(Lane::Cpu, Priority::Agent, json!({})))
            .await
            .unwrap();
        assert_eq!(
            serde_json::to_value(&job.origin).unwrap(),
            want,
            "{}",
            caller.caller
        );
        let done = fx.finished(&job.job_id).await;
        assert_eq!(serde_json::to_value(&done.origin).unwrap(), want);
    }
    fx.shutdown().await;
}

#[tokio::test] // spec: CORE-117, CORE-009
async fn jobs_log_lines_carry_origin() {
    let fx = Fx::workspace().await;
    let app = fx.ctx_as(CallerKind::Ui("image".into()), None, "t_log");
    let job = fx
        .jobs
        .submit(&app, spec(Lane::Cpu, Priority::User, json!({})))
        .await
        .unwrap();
    fx.finished(&job.job_id).await;
    let lines: Vec<Value> = fx
        .log_lines()
        .into_iter()
        .filter(|l| l["job_id"] == job.job_id.as_str())
        .collect();
    assert!(!lines.is_empty());
    for line in &lines {
        assert_eq!(
            line["origin"],
            json!({"surface": "panel", "id": "image"}),
            "{line}"
        );
        let keys: Vec<&str> = line
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let at = keys.iter().position(|k| *k == "origin").unwrap();
        assert_eq!(
            keys[at - 1],
            "priority",
            "origin follows priority: {keys:?}"
        );
    }
    fx.shutdown().await;
}

/// A surface this build doesn't know (a later plan's) reads back unchanged.
#[tokio::test(start_paused = true)] // spec: CORE-117
async fn an_unknown_surface_round_trips() {
    let fx = Fx::suite().await;
    let job = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    fx.finished(&job.job_id).await;
    let stored = json!({"surface": "later_thing", "id": "x", "step": "2"});
    let db = rusqlite::Connection::open(fx.env.env.suite_state_db()).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    db.execute(
        "UPDATE jobs SET origin = ?1 WHERE job_id = ?2",
        rusqlite::params![stored.to_string(), job.job_id],
    )
    .unwrap();
    drop(db);
    let read = fx
        .jobs
        .get(&fx.ctx(), &JobId(job.job_id.clone()))
        .await
        .unwrap();
    assert_eq!(
        read.origin.as_ref().map(|o| o.surface.clone()),
        Some(lil_core::jobs::Surface::Other("later_thing".into()))
    );
    assert_eq!(serde_json::to_value(&read.origin).unwrap(), stored);
    fx.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-117
async fn status_seq_keeps_the_first_and_newest_63() {
    let fx = Fx::suite().await;
    running_gate(&fx, Lane::Cpu, "never").await;
    let job = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    let db = fx.states.suite_db();
    for n in 1..=100_i64 {
        let to = if n % 2 == 1 {
            Substatus::QueuePaused
        } else {
            Substatus::Waiting
        };
        record::update(&db, &job.job_id, record::Change::to(to), n)
            .await
            .unwrap()
            .unwrap();
    }
    let row = fx.row(&job.job_id).await;
    assert_eq!(row.status_seq.len(), 64);
    assert_eq!(row.status_seq[0].status, JobStatus::Queued);
    assert_eq!(row.status_seq[0].substatus.as_deref(), Some("waiting"));
    assert_eq!(
        row.status_seq[0].at,
        lil_schema::time::rfc3339(row.created_utc)
    );
    // The newest 63: changes 38 to 100.
    assert_eq!(row.status_seq[1].at, lil_schema::time::rfc3339(38));
    assert_eq!(row.status_seq[63].at, lil_schema::time::rfc3339(100));
    assert_eq!(row.status_seq[63].substatus.as_deref(), Some("waiting"));
    // A change that keeps the status and substatus adds nothing.
    let c = record::Change {
        watchdog: Some("slow".into()),
        ..record::Change::default()
    };
    record::update(&db, &job.job_id, c, 101)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(fx.row(&job.job_id).await.status_seq, row.status_seq);
    fx.shutdown().await;
}

/// The stall rule (ARCH-072): a running job with no sign of life for 30 s is `unresponsive`
/// (published as `{kind: "unresponsive", on}` on `job:<id>`) and keeps running; a progress
/// ends it.
#[tokio::test(start_paused = true)] // spec: ARCH-072, CORE-117
async fn unresponsive_flips_after_30_s_and_back() {
    let fx = Fx::suite().await;
    let job = fx
        .submit(spec(
            Lane::Cpu,
            Priority::Agent,
            json!({"gate": "end", "progress_on": "tick"}),
        ))
        .await;
    let topic = format!("job:{}", job.job_id);
    fx.subscribe(&topic).await;
    fx.handler.until_started(&job.job_id).await;
    fx.clock.advance(Duration::from_secs(29));
    fx.jobs.check_unresponsive();
    let summary = fx
        .jobs
        .get(&fx.ctx(), &JobId(job.job_id.clone()))
        .await
        .unwrap();
    assert!(!summary.unresponsive, "29 s is not yet 30");
    fx.clock.advance(Duration::from_secs(1));
    fx.jobs.check_unresponsive();
    let on = fx
        .event_until(|d| d["kind"] == "unresponsive" && d["on"] == true)
        .await
        .unwrap();
    assert_eq!(on, json!({"kind": "unresponsive", "on": true}));
    let summary = fx
        .jobs
        .get(&fx.ctx(), &JobId(job.job_id.clone()))
        .await
        .unwrap();
    assert!(summary.unresponsive);
    assert_eq!(summary.status, JobStatus::Running, "nothing is cancelled");
    fx.handler.open("tick");
    fx.event_until(|d| d["kind"] == "unresponsive" && d["on"] == false)
        .await
        .unwrap();
    let summary = fx
        .jobs
        .get(&fx.ctx(), &JobId(job.job_id.clone()))
        .await
        .unwrap();
    assert!(!summary.unresponsive);
    assert!(summary.last_progress_at.is_some());
    fx.handler.open("end");
    assert_eq!(fx.finished(&job.job_id).await.status, JobStatus::Succeeded);
    fx.shutdown().await;
}

/// The job tools' plan-4a arguments over the pipe of an in-process core: `job.cancel` takes
/// exactly one selector (`params.invalid` for none or two), `job.retry` one of `job_id` and
/// `batch_id`, and `test.job {batch}` makes one batch that `job.retry {batch_id}` retries.
#[test] // spec: CORE-160, CORE-146
fn job_tools_take_exactly_one_selector() {
    let env = TestEnv::new();
    let _core = lil_core::start_in_thread(lil_core::CoreConfig {
        clock: FakeClock::new(),
        ids: Arc::new(SeqIds::new()),
        test_parent_pid: None,
        ..lil_core::CoreConfig::for_env(env.env.clone()).unwrap()
    });
    let mut pipe = lil_testkit::RawPipe::connect(&env);
    assert_eq!(pipe.hello(json!({}))["result"]["status"], "ok");
    let made = pipe.tool_ok(
        "test.job",
        json!({"lane": "cpu", "gated": true, "batch": 2}),
        Some("b1"),
    );
    let jobs = made["jobs"].as_array().unwrap().clone();
    assert_eq!(jobs.len(), 2, "{made}");
    let batch_id = jobs[0]["batch_id"].as_str().unwrap().to_string();
    let ids: Vec<String> = jobs
        .iter()
        .map(|j| j["job_id"].as_str().unwrap().to_string())
        .collect();
    let again = pipe.tool_ok(
        "test.job",
        json!({"lane": "cpu", "gated": true, "batch": 2}),
        Some("b1"),
    );
    assert_eq!(again["jobs"], made["jobs"], "one key, one batch");
    pipe.tool_ok(
        "job.cancel",
        json!({ "batch_id": batch_id }),
        Some("c-first"),
    );
    for id in &ids {
        let waited = pipe.tool_ok("job.wait", json!({"job_id": id, "timeout_s": 30}), None);
        assert_eq!(waited["job"]["status"], "cancelled", "{waited}");
    }
    for (n, args) in [
        json!({}),
        json!({"job_id": ids[0], "ids": [ids[0]]}),
        json!({"batch_id": batch_id, "all_mine": true}),
        json!({"all_mine": false}),
    ]
    .into_iter()
    .enumerate()
    {
        let refused = pipe.tool("job.cancel", args.clone(), Some(&format!("c{n}")));
        assert_eq!(
            refused["error"]["code"], "params.invalid",
            "{args}: {refused}"
        );
    }
    for (n, args) in [json!({}), json!({"job_id": ids[0], "batch_id": batch_id})]
        .into_iter()
        .enumerate()
    {
        let refused = pipe.tool("job.retry", args.clone(), Some(&format!("r{n}")));
        assert_eq!(
            refused["error"]["code"], "params.invalid",
            "{args}: {refused}"
        );
    }
    let retried = pipe.tool_ok("job.retry", json!({ "batch_id": batch_id }), Some("rb"));
    let retried_of: Vec<&str> = retried["retried"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["retry_of"].as_str().unwrap())
        .collect();
    assert_eq!(retried_of, [ids[0].as_str(), ids[1].as_str()], "{retried}");
    for (n, r) in retried["retried"].as_array().unwrap().iter().enumerate() {
        assert_eq!(r["job"]["batch_id"], batch_id.as_str());
        assert_eq!(r["job"]["index"], n);
    }
    // The same key gives back the same answer; a new one retries nothing new.
    let again = pipe.tool_ok("job.retry", json!({ "batch_id": batch_id }), Some("rb"));
    assert_eq!(again, retried);
    let twice = pipe.tool_ok("job.retry", json!({ "batch_id": batch_id }), Some("rb2"));
    assert_eq!(twice["retried"], json!([]), "{twice}");
    let alone = pipe.tool("job.retry", json!({"job_id": ids[0]}), Some("r1"));
    assert_eq!(alone["error"]["code"], "job.not_retryable", "{alone}");
    let cancelled = pipe.tool_ok("job.cancel", json!({ "batch_id": batch_id }), Some("cb"));
    assert_eq!(
        cancelled["jobs"].as_array().unwrap().len(),
        4,
        "{cancelled}"
    );
    let listed = pipe.tool_ok("jobs.list", json!({}), None);
    let lanes: Vec<&str> = listed["lanes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["lane"].as_str().unwrap())
        .collect();
    assert_eq!(lanes, ["gpu-heavy", "cpu"], "{listed}");
}

/// A drain and a restart (a reboot for an update, P4a-R41's case): the shutdown step leaves a
/// queued job that never reached an engine queued, with its reservation, and the next start
/// holds it instead of failing it; a resume then runs it.
#[tokio::test(start_paused = true)] // spec: ARCH-022, ARCH-021, CORE-160
async fn a_drain_and_restart_holds_a_queued_job() {
    let fx = Fx::suite().await;
    let lifecycle = Lifecycle::new(fx.clock.clone(), Duration::from_secs(600));
    lifecycle.add_blocker(fx.jobs.clone());
    lifecycle.add_shutdown_step(fx.jobs.persist_interrupted_step());
    fx.jobs.stop_on_drain(lifecycle.drain_token());
    let running = running_gate(&fx, Lane::Cpu, "run").await;
    let mut caller = fx.ctx();
    caller.reservation = Some("rv_drain".into());
    let queued = fx
        .jobs
        .submit(&caller, spec(Lane::Cpu, Priority::Agent, json!({})))
        .await
        .unwrap();
    lifecycle.begin_drain(DrainReason::Requested);
    let shutdown = {
        let lifecycle = lifecycle.clone();
        tokio::spawn(async move { lifecycle.run_shutdown().await })
    };
    fx.handler.open("run");
    shutdown.await.unwrap();
    assert_eq!(fx.row(&running.job_id).await.status, JobStatus::Succeeded);
    let left = fx.row(&queued.job_id).await;
    assert_eq!(
        (left.status, left.substatus),
        (JobStatus::Queued, Some(Substatus::Waiting))
    );
    let (restarted, fresh, marked) = restart(&fx).await;
    assert!(marked.is_empty(), "nothing failed: {marked:?}");
    let held = restarted
        .get(&fx.ctx(), &JobId(queued.job_id.clone()))
        .await
        .unwrap();
    assert_eq!(
        (held.status, held.substatus.as_deref()),
        (JobStatus::Queued, Some("queue_paused"))
    );
    assert_eq!(held.pause_reasons, ["restart"]);
    assert_eq!(
        fx.row(&queued.job_id).await.reservation.as_deref(),
        Some("rv_drain")
    );
    restarted.release_restart_held(Lane::Cpu).await;
    fresh.until_started(&queued.job_id).await;
    assert_eq!(
        fx.finished(&queued.job_id).await.status,
        JobStatus::Succeeded
    );
    fx.shutdown().await;
}
