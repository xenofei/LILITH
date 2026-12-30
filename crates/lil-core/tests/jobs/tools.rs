//! The job tools' operations (AI-113, CORE-146): wait, cancel, retry and list, the order of a
//! job's completions, and the tools through a running core.

use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: AI-113
async fn job_wait_returns_at_timeout_or_completion() {
    let fx = Fx::suite().await;
    let job = fx.submit(gated(Lane::Cpu, Priority::Agent, "w")).await;
    let id = JobId(job.job_id.clone());
    fx.handler.until_started(&job.job_id).await;
    let (still, done) = fx
        .jobs
        .wait(&fx.ctx(), &id, Duration::from_secs(1))
        .await
        .unwrap();
    assert!(!done);
    assert_eq!(still.status, JobStatus::Running);
    // A wait that is going on when the job ends returns with it.
    let waiting = {
        let (jobs, ctx, id) = (fx.jobs.clone(), fx.ctx(), id.clone());
        tokio::spawn(async move { jobs.wait(&ctx, &id, Duration::from_secs(90)).await })
    };
    fx.handler.open("w");
    let (end, done) = waiting.await.unwrap().unwrap();
    assert!(done, "{end:?}");
    assert_eq!(end.status, JobStatus::Succeeded);
    let unknown = fx
        .jobs
        .wait(
            &fx.ctx(),
            &JobId("j_ffffffffffffffff".into()),
            Duration::from_secs(1),
        )
        .await
        .unwrap_err();
    assert_eq!(unknown.code, "job.unknown");
    fx.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: AI-113
async fn timeout_over_90_is_params_invalid() {
    let fx = Fx::suite().await;
    let job = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    fx.finished(&job.job_id).await;
    let id = JobId(job.job_id.clone());
    for bad in [Duration::from_secs(91), Duration::ZERO] {
        let e = fx.jobs.wait(&fx.ctx(), &id, bad).await.unwrap_err();
        assert_eq!(e.code, "params.invalid", "{bad:?}");
    }
    let (end, done) = fx
        .jobs
        .wait(&fx.ctx(), &id, Duration::from_secs(90))
        .await
        .unwrap();
    assert!(done);
    assert_eq!(end.status, JobStatus::Succeeded);
    fx.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-146, ARCH-021
async fn cancel_queued_is_immediate_running_goes_through_the_handler() {
    let fx = Fx::suite().await;
    let log = Arc::new(Mutex::new(Vec::new()));
    fx.jobs.add_completion(Arc::new(Logging {
        name: "meter",
        log: log.clone(),
    }));
    let flags = reserving(&fx);
    let running = fx.submit(gated(Lane::Cpu, Priority::Agent, "r")).await;
    let queued = fx.submit(gated(Lane::Cpu, Priority::Agent, "q")).await;
    fx.handler.until_started(&running.job_id).await;

    let q = fx
        .jobs
        .cancel(&fx.ctx(), &JobId(queued.job_id.clone()))
        .await
        .unwrap();
    assert_eq!(q.status, JobStatus::Cancelled);
    assert!(q.error.is_none(), "a cancelled job has no error");

    let r = fx
        .jobs
        .cancel(&fx.ctx(), &JobId(running.job_id.clone()))
        .await
        .unwrap();
    assert_eq!(r.status, JobStatus::Running);
    assert_eq!(r.substatus.as_deref(), Some("cancelling"));
    assert_eq!(
        fx.handler.engine_cancels(),
        std::slice::from_ref(&running.job_id)
    );
    // A second cancel changes nothing and doesn't reach the engine again.
    fx.jobs
        .cancel(&fx.ctx(), &JobId(running.job_id.clone()))
        .await
        .unwrap();
    assert_eq!(fx.handler.engine_cancels().len(), 1);
    assert_eq!(
        fx.finished(&running.job_id).await.status,
        JobStatus::Cancelled
    );
    // A finished job is returned as it is.
    let again = fx
        .jobs
        .cancel(&fx.ctx(), &JobId(running.job_id.clone()))
        .await
        .unwrap();
    assert_eq!(again.status, JobStatus::Cancelled);
    assert_eq!(fx.handler.engine_cancels().len(), 1);
    // The queued one never ran; each job's completions ran once.
    assert_eq!(fx.handler.started(), std::slice::from_ref(&running.job_id));
    let mut lines = log.lock().unwrap().clone();
    lines.sort();
    let mut want = vec![
        format!("meter {} job.cancelled done=false", queued.job_id),
        format!("meter {} job.cancelled done=false", running.job_id),
    ];
    want.sort();
    assert_eq!(lines, want);
    // A completion's context is never cancelled itself (completions read the outcome).
    let flags = seen(&flags);
    assert_eq!(flags.len(), 2);
    assert!(flags.iter().all(|(_, _, _, cancel)| !cancel), "{flags:?}");
    let unknown = fx
        .jobs
        .cancel(&fx.ctx(), &JobId("j_ffffffffffffffff".into()))
        .await;
    assert_eq!(unknown.unwrap_err().code, "job.unknown");
    fx.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-146
async fn retry_only_failed_or_cancelled() {
    let fx = Fx::suite().await;
    let failed = fx
        .submit(spec(
            Lane::Cpu,
            Priority::Agent,
            json!({"fail": "disk_full"}),
        ))
        .await;
    fx.finished(&failed.job_id).await;
    let ok = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    fx.finished(&ok.job_id).await;
    let running = fx
        .submit(gated(Lane::GpuHeavy, Priority::Agent, "hold"))
        .await;
    fx.handler.until_started(&running.job_id).await;

    // A failed job gives back the tool call that made it, for `job.retry` to dispatch again.
    let origin = fx
        .jobs
        .retry_origin(&fx.ctx(), &JobId(failed.job_id.clone()))
        .await
        .unwrap();
    assert_eq!(
        origin.origin,
        JobOrigin {
            tool: "t.submit".into(),
            arguments: json!({})
        }
    );
    assert_eq!(origin.project, None, "a suite job has no project");
    for id in [&ok.job_id, &running.job_id] {
        let e = fx
            .jobs
            .retry_origin(&fx.ctx(), &JobId(id.clone()))
            .await
            .unwrap_err();
        assert_eq!(e.code, "job.not_retryable", "{id}");
    }
    let e = fx
        .jobs
        .retry_origin(&fx.ctx(), &JobId("j_ffffffffffffffff".into()))
        .await
        .unwrap_err();
    assert_eq!(e.code, "job.unknown");
    // A cancelled job can be retried; an `interrupted_unknown` one can't, nor one no tool call
    // made.
    fx.jobs
        .cancel(&fx.ctx(), &JobId(running.job_id.clone()))
        .await
        .unwrap();
    fx.finished(&running.job_id).await;
    fx.jobs
        .retry_origin(&fx.ctx(), &JobId(running.job_id.clone()))
        .await
        .unwrap();
    let unknown = fx
        .submit(spec(Lane::Cpu, Priority::Agent, json!({"fail": "unknown"})))
        .await;
    fx.event_until(|d| {
        d["job"]["job_id"] == unknown.job_id.as_str()
            && d["job"]["substatus"] == "interrupted_unknown"
    })
    .await;
    let e = fx
        .jobs
        .retry_origin(&fx.ctx(), &JobId(unknown.job_id.clone()))
        .await
        .unwrap_err();
    assert_eq!(e.code, "job.not_retryable");
    let mut toolless = fx.ctx();
    toolless.origin = None;
    let bare = fx
        .jobs
        .submit(
            &toolless,
            spec(Lane::Cpu, Priority::Agent, json!({"fail": "disk_full"})),
        )
        .await
        .unwrap();
    fx.finished(&bare.job_id).await;
    let e = fx
        .jobs
        .retry_origin(&fx.ctx(), &JobId(bare.job_id.clone()))
        .await
        .unwrap_err();
    assert_eq!(e.code, "job.not_retryable");
    fx.shutdown().await;
}

/// A retry's job is in the retrying caller's class (Appendix F: `assistant`, `mcp` and `cli` jobs
/// are `agent`), whatever class the retried job had, and records `retry_of`.
#[tokio::test(start_paused = true)] // spec: CORE-124, CORE-146
async fn a_retry_runs_in_the_retrying_callers_class() {
    let fx = Fx::suite().await;
    let ui = CallerKind::Ui("image".into());
    for (caller, class, want) in [
        (CallerKind::Mcp, Priority::User, Priority::Agent),
        (CallerKind::Cli, Priority::Interactive, Priority::Agent),
        (ui.clone(), Priority::Interactive, Priority::Interactive),
        (ui.clone(), Priority::Agent, Priority::User),
    ] {
        // A job is retried once (Appendix G): a fresh failed one for each retry.
        let mine = fx
            .jobs
            .submit(
                &fx.ctx_as(ui.clone(), None, "t_ui"),
                spec(Lane::Cpu, Priority::User, json!({"fail": "disk_full"})),
            )
            .await
            .unwrap();
        fx.finished(&mine.job_id).await;
        let mut retry = fx.ctx_as(caller.clone(), None, "t_retry");
        retry.retry_of = Some(JobId(mine.job_id.clone()));
        let job = fx
            .jobs
            .submit(&retry, spec(Lane::Cpu, class, json!({})))
            .await
            .unwrap();
        assert_eq!(job.priority, want, "{caller} retrying a {class:?} job");
        assert_eq!(job.retry_of.as_deref(), Some(mine.job_id.as_str()));
        fx.finished(&job.job_id).await;
    }
    fx.shutdown().await;
}

// ---------------------------------------------------------------------------------------------
// Completion order (CORE-015 step 7, ARCH-075).
// ---------------------------------------------------------------------------------------------

#[tokio::test] // spec: CORE-015, ARCH-075
async fn completion_runs_meter_then_caps_then_record_in_write_order() {
    let fx = Fx::workspace().await;
    let log = Arc::new(Mutex::new(Vec::new()));
    fx.jobs.add_completion(Arc::new(Logging {
        name: "meter",
        log: log.clone(),
    }));
    fx.jobs.add_completion(Arc::new(Logging {
        name: "caps",
        log: log.clone(),
    }));
    let record_log = log.clone();
    fx.failpoints.on(
        "store.after_manifest",
        Box::new(move || {
            record_log.lock().unwrap().push("record".to_string());
            Ok(())
        }),
    );
    let job = fx
        .submit(spec(Lane::Cpu, Priority::Agent, json!({"record": true})))
        .await;
    let end = fx.finished(&job.job_id).await;
    assert_eq!(end.status, JobStatus::Succeeded, "{end:?}");
    assert_eq!(
        *log.lock().unwrap(),
        [
            format!("meter {} ok done=true", job.job_id),
            format!("caps {} ok done=true", job.job_id),
            "record".to_string(),
        ]
    );
    let result = end.result.unwrap();
    assert_eq!(result.structured["ran"], 1);
    assert!(result.structured["handoff"].is_object(), "{result:?}");
    let manifest = fx
        .ws
        .as_ref()
        .unwrap()
        .join(r"projects\sketchbook\assets\prop_jobrec\prop_jobrec.manifest.json");
    assert!(manifest.is_file(), "the Record step wrote the manifest");
    fx.shutdown().await;
}

/// A job's Record step writes as the caller that submitted the job (P4b-R29): one from your
/// app records into an instruction-named path, one from an agent or `lil` is refused there.
#[tokio::test] // spec: CORE-040, CORE-015
async fn a_job_submitted_from_the_app_completes_with_the_owners_writer() {
    let fx = Fx::workspace().await;
    let at = "projects/sketchbook/.claude/jobrec.manifest.json";
    let args = json!({"record": true, "record_at": at});
    let target = fx
        .ws
        .as_ref()
        .unwrap()
        .join(r"projects\sketchbook\.claude\jobrec.manifest.json");
    for caller in [CallerKind::Mcp, CallerKind::Cli] {
        let job = fx
            .jobs
            .submit(
                &fx.ctx_as(caller.clone(), None, "t_agent"),
                spec(Lane::Cpu, Priority::Agent, args.clone()),
            )
            .await
            .unwrap();
        let end = fx.finished(&job.job_id).await;
        assert_eq!(end.status, JobStatus::Failed, "{caller:?}: {end:?}");
        let error = end.error.unwrap_or_else(|| panic!("{caller:?}: no error"));
        assert_eq!(error.code, "store.path_invalid", "{caller:?}: {error:?}");
        assert_eq!(
            error.data.as_ref().map(|d| d["reason"].clone()),
            Some(json!("instruction_surface")),
            "{caller:?}: {error:?}"
        );
        assert!(!target.exists(), "{caller:?}");
    }
    let job = fx
        .jobs
        .submit(
            &fx.ctx_as(CallerKind::Ui("image".into()), None, "t_app"),
            spec(Lane::Cpu, Priority::User, args),
        )
        .await
        .unwrap();
    let end = fx.finished(&job.job_id).await;
    assert_eq!(end.status, JobStatus::Succeeded, "{end:?}");
    assert!(target.is_file(), "your job's Record step wrote it");
    fx.shutdown().await;
}

/// A handler can't write for anyone but the caller that submitted the job: a plan that says
/// `Writer::Owner` in an agent's job is recorded with the agent's writer, and refused.
#[tokio::test] // spec: CORE-040, CORE-015
async fn a_handler_that_claims_the_owners_writer_is_overridden() {
    let fx = Fx::workspace().await;
    let at = "projects/sketchbook/.claude/jobrec.manifest.json";
    let target = fx
        .ws
        .as_ref()
        .unwrap()
        .join(r"projects\sketchbook\.claude\jobrec.manifest.json");
    let job = fx
        .jobs
        .submit(
            &fx.ctx_as(CallerKind::Mcp, None, "t_agent"),
            spec(
                Lane::Cpu,
                Priority::Agent,
                json!({"record": true, "record_at": at, "record_as_owner": true}),
            ),
        )
        .await
        .unwrap();
    let end = fx.finished(&job.job_id).await;
    assert_eq!(end.status, JobStatus::Failed, "{end:?}");
    let error = end.error.expect("an error");
    assert_eq!(error.code, "store.path_invalid", "{error:?}");
    assert_eq!(
        error.data.as_ref().map(|d| d["reason"].clone()),
        Some(json!("instruction_surface")),
        "{error:?}"
    );
    assert!(!target.exists());
    fx.shutdown().await;
}

// ---------------------------------------------------------------------------------------------
// The job tools through a running core.
// ---------------------------------------------------------------------------------------------

/// `test.job` and the job tools over the pipe of an in-process core: the server registers the
/// test handler and the jobs, and one key makes one job (the pipe calls' deadlines are failure
/// deadlines).
#[test] // spec: ARCH-034, AI-113, CORE-016, CORE-146
fn job_tools_run_through_the_core() {
    let env = TestEnv::new();
    let _core = lil_core::start_in_thread(lil_core::CoreConfig {
        clock: FakeClock::new(),
        ids: Arc::new(SeqIds::new()),
        test_parent_pid: None,
        ..lil_core::CoreConfig::for_env(env.env.clone()).unwrap()
    });
    let mut pipe = lil_testkit::RawPipe::connect(&env);
    assert_eq!(pipe.hello(json!({}))["result"]["status"], "ok");
    let args = json!({"lane": "cpu", "gated": true});
    let job = pipe.tool_ok("test.job", args.clone(), Some("k1"))["job"].clone();
    let id = job["job_id"].as_str().unwrap().to_string();
    assert!(is_job_id(&id), "{job}");
    assert_eq!(job["status"], "queued");
    let again = pipe.tool_ok("test.job", args, Some("k1"));
    assert_eq!(again["job"]["job_id"], id.as_str(), "one key, one job");

    let waited = pipe.tool_ok("job.wait", json!({"job_id": id, "timeout_s": 1}), None);
    assert_eq!(waited["done"], false, "{waited}");
    let refused = pipe.tool("job.wait", json!({"job_id": id, "timeout_s": 91}), None);
    assert_eq!(refused["error"]["code"], "params.invalid", "{refused}");
    pipe.tool_ok("test.job_release", json!({"job_id": id}), Some("k2"));
    let waited = pipe.tool_ok("job.wait", json!({"job_id": id, "timeout_s": 30}), None);
    assert_eq!(waited["done"], true, "{waited}");
    assert_eq!(waited["job"]["status"], "succeeded");
    assert_eq!(waited["job"]["result"]["structured"]["attempt"], 1);

    let listed = pipe.tool_ok("jobs.list", json!({}), None);
    assert_eq!(listed["jobs"].as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(listed["next_cursor"], Value::Null);
    let retried = pipe.tool("job.retry", json!({"job_id": id}), Some("k3"));
    assert_eq!(retried["error"]["code"], "job.not_retryable", "{retried}");
    let cancelled = pipe.tool_ok("job.cancel", json!({"job_id": id}), Some("k4"));
    assert_eq!(
        cancelled["job"]["status"], "succeeded",
        "a finished job stays as it is"
    );
}

/// A job's run has its own `consumer` span, linked to the span of the tool call that queued
/// it, not its child (QA-107, PDF-R5): the `jobs` event the call published carries the call's
/// span, and every later one the job's, which ends `ok` when the job succeeds.
#[test] // spec: QA-107
fn job_span_links_to_the_call_that_queued_it() {
    use lil_protocol::{EventParams, SpanKind, SpanStatus};
    const DEADLINE: Duration = Duration::from_secs(30);
    let env = TestEnv::new();
    let _core = lil_core::start_in_thread(lil_core::CoreConfig {
        clock: FakeClock::new(),
        ids: Arc::new(SeqIds::new()),
        test_parent_pid: None,
        ..lil_core::CoreConfig::for_env(env.env.clone()).unwrap()
    });
    let mut pipe = lil_testkit::RawPipe::connect(&env);
    assert_eq!(pipe.hello(json!({}))["result"]["status"], "ok");
    let response = pipe.call("lil/subscribe", json!({"topics": ["jobs"]}));
    assert_eq!(response["result"]["status"], "ok", "{response}");
    let job = pipe.tool_ok("test.job", json!({"lane": "cpu"}), Some("k1"))["job"].clone();
    let id = job["job_id"].as_str().unwrap().to_string();

    // The job's `jobs` events, until it succeeded.
    let mut events: Vec<EventParams> = Vec::new();
    while events
        .last()
        .is_none_or(|e| e.data["job"]["status"] != "succeeded")
    {
        let params = pipe.next_event(DEADLINE).expect("a jobs event");
        let event: EventParams = serde_json::from_value(params).unwrap();
        if event.data["job"]["job_id"] == id.as_str() {
            events.push(event);
        }
    }
    let spans: Vec<_> = events
        .iter()
        .map(|e| e.span.clone().unwrap_or_else(|| panic!("no span: {e:?}")))
        .collect();
    let call = &spans[0];
    assert_eq!(events[0].data["job"]["status"], "queued", "{events:?}");
    assert_eq!(call.kind, SpanKind::Server, "the call queued it: {call:?}");
    assert!(spans.len() > 1, "{events:?}");
    for run in &spans[1..] {
        assert_eq!(run.kind, SpanKind::Consumer, "{run:?}");
        assert_ne!(run.id, call.id, "{run:?}");
        assert_eq!(
            run.links,
            std::slice::from_ref(&call.id),
            "linked to the call: {run:?}"
        );
        assert_eq!(run.parent, None, "the call doesn't contain it: {run:?}");
        assert_eq!(run.id, spans[1].id, "one run, one span");
    }
    assert_eq!(
        spans.last().map(|s| s.status),
        Some(SpanStatus::Ok),
        "{events:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// `jobs.list` and the order of the queue.
// ---------------------------------------------------------------------------------------------

/// `jobs.list` gives a cursor only when another page exists.
#[tokio::test(start_paused = true)] // spec: CORE-146
async fn jobs_list_gives_no_cursor_on_the_last_page() {
    let fx = Fx::suite().await;
    for _ in 0..2 {
        let job = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
        fx.finished(&job.job_id).await;
    }
    let page = |limit: u32, cursor: Option<String>| JobFilter {
        limit: Some(limit),
        cursor,
        ..JobFilter::default()
    };
    let (all, next) = fx.jobs.list(&fx.ctx(), page(2, None)).await.unwrap();
    assert_eq!((all.len(), next), (2, None));
    let (first, next) = fx.jobs.list(&fx.ctx(), page(1, None)).await.unwrap();
    assert_eq!(first.len(), 1);
    let (last, next) = fx.jobs.list(&fx.ctx(), page(1, next)).await.unwrap();
    assert_eq!((last.len(), next), (1, None));
    assert_ne!(first[0].job_id, last[0].job_id);
    fx.shutdown().await;
}

/// A queued job's `queue_position` is its place in its lane's queue order (class, then
/// `order_key`), and `jobs.list {order: "queue"}` lists the queued jobs in that order, in pages; a
/// moved job reads back in its new place.
#[tokio::test(start_paused = true)] // spec: CORE-160, CORE-124
async fn queue_position_and_queue_order_follow_a_move() {
    let fx = Fx::suite().await;
    let running = running_gate(&fx, Lane::Cpu, "never").await;
    let mut agents = Vec::new();
    for _ in 0..3 {
        agents.push(
            fx.submit(spec(Lane::Cpu, Priority::Agent, json!({})))
                .await
                .job_id,
        );
    }
    let user = fx
        .submit(spec(Lane::Cpu, Priority::User, json!({})))
        .await
        .job_id;
    let rig = &fx;
    let position = |id: String| async move {
        rig.jobs
            .get(&rig.ctx(), &JobId(id))
            .await
            .unwrap()
            .queue_position
    };
    assert_eq!(position(running.job_id.clone()).await, None, "it runs");
    assert_eq!(
        position(user.clone()).await,
        Some(0),
        "a better class first"
    );
    for (n, id) in agents.iter().enumerate() {
        assert_eq!(position(id.clone()).await, Some(n as u32 + 1));
    }
    let moved = fx
        .jobs
        .move_job(&fx.ctx(), &JobId(agents[2].clone()), MoveTo::Next)
        .await
        .unwrap();
    assert_eq!(moved.queue_position, Some(1));
    assert_eq!(position(agents[0].clone()).await, Some(2));
    let queue = |limit: u32, cursor: Option<String>| JobFilter {
        order: Some(ListOrder::Queue),
        limit: Some(limit),
        cursor,
        ..JobFilter::default()
    };
    let ids = |jobs: Vec<JobSummary>| jobs.into_iter().map(|j| j.job_id).collect::<Vec<_>>();
    let want = vec![
        user.clone(),
        agents[2].clone(),
        agents[0].clone(),
        agents[1].clone(),
    ];
    let (all, next) = fx.jobs.list(&fx.ctx(), queue(100, None)).await.unwrap();
    assert_eq!((ids(all), next), (want.clone(), None));
    let (first, next) = fx.jobs.list(&fx.ctx(), queue(3, None)).await.unwrap();
    assert_eq!(ids(first), want[..3]);
    let (rest, next) = fx.jobs.list(&fx.ctx(), queue(3, next)).await.unwrap();
    assert_eq!((ids(rest), next), (want[3..].to_vec(), None));
    fx.shutdown().await;
}

/// What the Jobs panel relies on: a job the core has dispatched (`submitting`, `queued_in_engine`)
/// keeps status `queued`, has no `queue_position`, is left out of the queue order, and `{status:
/// "queued"}` finds it among the others, whose places don't count it.
#[tokio::test(start_paused = true)] // spec: CORE-160, APP-114
async fn a_dispatched_job_is_in_the_status_read_and_not_the_queue_order() {
    let fx = Fx::suite().await;
    let mut in_engine = spec(
        Lane::GpuHeavy,
        Priority::User,
        json!({"gate": "engine", "in_engine": true}),
    );
    in_engine.engine = Some(EngineKind::ComfyUi);
    let in_engine = fx.submit(in_engine).await;
    until_substatus(&fx, &in_engine.job_id, "queued_in_engine").await;
    let mut submitting = gated(Lane::Cpu, Priority::User, "submit");
    submitting.engine = Some(EngineKind::ComfyUi);
    let submitting = fx.submit(submitting).await;
    until_substatus(&fx, &submitting.job_id, "submitting").await;
    let first = fx
        .submit(spec(Lane::GpuHeavy, Priority::User, json!({})))
        .await;
    let second = fx
        .submit(spec(Lane::GpuHeavy, Priority::User, json!({})))
        .await;

    let f = JobFilter {
        order: Some(ListOrder::Queue),
        ..JobFilter::default()
    };
    let places: Vec<(String, Option<u32>)> = fx
        .jobs
        .list(&fx.ctx(), f)
        .await
        .unwrap()
        .0
        .into_iter()
        .map(|j| (j.job_id, j.queue_position))
        .collect();
    assert_eq!(
        places,
        [
            (first.job_id.clone(), Some(0)),
            (second.job_id.clone(), Some(1))
        ],
        "the dispatched jobs aren't listed, and no place counts them"
    );

    let f = JobFilter {
        status: Some(StatusSel::One("queued".into())),
        ..JobFilter::default()
    };
    let (listed, next) = fx.jobs.list(&fx.ctx(), f).await.unwrap();
    assert_eq!(next, None);
    let listed: Vec<(String, Option<u32>, JobStatus)> = listed
        .into_iter()
        .map(|j| (j.job_id, j.queue_position, j.status))
        .collect();
    assert_eq!(
        listed,
        [
            (second.job_id.clone(), Some(1), JobStatus::Queued),
            (first.job_id.clone(), Some(0), JobStatus::Queued),
            (submitting.job_id.clone(), None, JobStatus::Queued),
            (in_engine.job_id.clone(), None, JobStatus::Queued),
        ],
        "newest first, the same places, the dispatched jobs with none"
    );

    fx.handler.open("engine");
    fx.handler.open("submit");
    for id in [
        &in_engine.job_id,
        &submitting.job_id,
        &first.job_id,
        &second.job_id,
    ] {
        fx.finished(id).await;
    }
    fx.shutdown().await;
}

/// A job a restart holds is never picked until it is released, so it has no `queue_position`,
/// isn't counted ahead of a job submitted after it, and the queue order lists it after the
/// runnable jobs of its lane.
#[tokio::test(start_paused = true)] // spec: CORE-160, ARCH-022
async fn a_restart_held_job_has_no_place_and_is_listed_last() {
    let fx = Fx::suite().await;
    running_gate(&fx, Lane::Cpu, "never").await;
    let held = fx
        .submit(spec(Lane::Cpu, Priority::User, json!({})))
        .await
        .job_id;
    let (restarted, fresh, _) = restart(&fx).await;
    let gate = restarted
        .submit(&fx.ctx(), gated(Lane::Cpu, Priority::Agent, "never"))
        .await
        .unwrap();
    fresh.until_started(&gate.job_id).await;
    let later = restarted
        .submit(&fx.ctx(), spec(Lane::Cpu, Priority::User, json!({})))
        .await
        .unwrap()
        .job_id;
    let place = |id: &str| {
        let restarted = restarted.clone();
        let (ctx, id) = (fx.ctx(), JobId(id.to_string()));
        async move { restarted.get(&ctx, &id).await.unwrap().queue_position }
    };
    assert_eq!(place(&held).await, None, "held after a restart");
    assert_eq!(place(&later).await, Some(0), "next to run");
    let f = JobFilter {
        order: Some(ListOrder::Queue),
        ..JobFilter::default()
    };
    let listed: Vec<(String, Option<u32>)> = restarted
        .list(&fx.ctx(), f)
        .await
        .unwrap()
        .0
        .into_iter()
        .map(|j| (j.job_id, j.queue_position))
        .collect();
    assert_eq!(listed, [(later, Some(0)), (held, None)]);
    fx.shutdown().await;
}

/// The queue order's cursor names the last job's place, so a job that starts, ends or is cancelled
/// between pages is neither repeated nor skipped; one submitted ahead of the cursor meanwhile is
/// left to a re-read from the start (Appendix G).
#[tokio::test(start_paused = true)] // spec: CORE-160
async fn the_queue_orders_cursor_survives_a_change_between_pages() {
    let fx = Fx::suite().await;
    running_gate(&fx, Lane::Cpu, "never").await;
    let mut ids = Vec::new();
    for _ in 0..4 {
        ids.push(
            fx.submit(spec(Lane::Cpu, Priority::Agent, json!({})))
                .await
                .job_id,
        );
    }
    let page = |cursor: Option<String>| JobFilter {
        order: Some(ListOrder::Queue),
        limit: Some(2),
        cursor,
        ..JobFilter::default()
    };
    let names = |jobs: Vec<JobSummary>| jobs.into_iter().map(|j| j.job_id).collect::<Vec<_>>();
    let (first, next) = fx.jobs.list(&fx.ctx(), page(None)).await.unwrap();
    assert_eq!(names(first), ids[..2]);
    // The first job leaves the queue: every place behind it moves up one.
    fx.jobs
        .cancel(&fx.ctx(), &JobId(ids[0].clone()))
        .await
        .unwrap();
    let (second, next) = fx.jobs.list(&fx.ctx(), page(next.clone())).await.unwrap();
    assert_eq!((names(second), next), (ids[2..].to_vec(), None));
    // A job submitted ahead of the cursor between pages is not listed in this pass (a reader
    // re-reads from the start on its event, Appendix G); the rest are listed once.
    let (first, after_first) = fx.jobs.list(&fx.ctx(), page(None)).await.unwrap();
    assert_eq!(names(first), ids[1..3]);
    let ahead = fx
        .submit(spec(
            Lane::Cpu,
            Priority::Interactive,
            json!({"gate": "never"}),
        ))
        .await
        .job_id;
    let (rest, next) = fx.jobs.list(&fx.ctx(), page(after_first)).await.unwrap();
    assert_eq!((names(rest), next), (ids[3..].to_vec(), None));
    let (again, _) = fx.jobs.list(&fx.ctx(), page(None)).await.unwrap();
    assert_eq!(
        names(again),
        [ahead, ids[1].clone()],
        "a re-read from the start has it"
    );
    fx.shutdown().await;
}

/// A jobs.list page reads its rows without their arguments (a `comfy.prompt`'s whole graph), which
/// no summary shows.
#[tokio::test(start_paused = true)] // spec: CORE-146
async fn a_list_reads_rows_without_their_arguments() {
    let fx = Fx::suite().await;
    let job = fx
        .submit(spec(Lane::Cpu, Priority::Agent, json!({"big": "x"})))
        .await;
    fx.finished(&job.job_id).await;
    let db = fx.states.suite_db();
    let full = record::list(&db, &JobFilter::default(), None, 10, None)
        .await
        .unwrap();
    assert_eq!(full[0].args["big"], "x");
    assert!(full[0].origin.is_some());
    let brief = record::list_brief(&db, &JobFilter::default(), None, 10, None)
        .await
        .unwrap();
    assert_eq!(brief[0].args, Value::Null);
    assert_eq!(brief[0].origin.as_ref().unwrap().arguments, Value::Null);
    assert_eq!(
        brief[0].summary(None),
        full[0].summary(None),
        "the summary is the same"
    );
    fx.shutdown().await;
}

/// A summary leaves out `result.structured.executed_graph`; the row and the diagnostics bundle's
/// job (`get_with_origin`) keep it.
#[tokio::test(start_paused = true)] // spec: CORE-130, ARCH-025
async fn a_summary_leaves_out_the_executed_graph() {
    let fx = Fx::suite().await;
    let graph = json!({"1": {"class_type": "SaveImage", "inputs": {}}});
    let job = fx
        .submit(spec(
            Lane::Cpu,
            Priority::Agent,
            json!({"structured": {"executed_graph": graph}}),
        ))
        .await;
    let done = fx.finished(&job.job_id).await;
    let shown = done.result.unwrap().structured;
    assert_eq!(shown["ran"], 1, "{shown}");
    assert!(shown.get("executed_graph").is_none(), "{shown}");
    let listed = fx
        .jobs
        .list(&fx.ctx(), JobFilter::default())
        .await
        .unwrap()
        .0;
    let listed = &listed[0].result.as_ref().unwrap().structured;
    assert!(listed.get("executed_graph").is_none(), "{listed}");
    let row = fx.row(&job.job_id).await;
    assert_eq!(row.result.unwrap().structured["executed_graph"], graph);
    let (full, _) = fx
        .jobs
        .get_with_origin(&fx.ctx(), &JobId(job.job_id.clone()))
        .await
        .unwrap();
    assert_eq!(full.result.unwrap().structured["executed_graph"], graph);
    // `get` serves the summary as every other path does.
    let got = fx
        .jobs
        .get(&fx.ctx(), &JobId(job.job_id.clone()))
        .await
        .unwrap();
    let got = got.result.unwrap().structured;
    assert!(got.get("executed_graph").is_none(), "{got}");
    fx.shutdown().await;
}

/// A `jobs.list` page ends before 3 MiB of summaries, with a cursor, so it stays under the line
/// cap; the pages together list every job once. Each listed row is cut (ARCH-025, "no one row
/// breaks the budget": `structured` to 4 KiB, `artifacts` to 100), each row so cut still under the
/// `ROW_LISTED_BYTES` backstop, and the job as it finished is whole.
#[tokio::test(start_paused = true)] // spec: ARCH-025, CORE-146
async fn a_jobs_list_page_stays_under_the_line_cap() {
    let fx = Fx::suite().await;
    let blob = "x".repeat(64 * 1024);
    let artifacts: Vec<Value> = (0..150)
        .map(|i| json!({"path": format!("out/{}{i:03}.png", "a".repeat(450))}))
        .collect();
    let mut made = HashSet::new();
    for _ in 0..100 {
        let job = fx
            .submit(spec(
                Lane::Cpu,
                Priority::Agent,
                json!({"structured": {"blob": blob}, "artifacts": artifacts}),
            ))
            .await;
        let whole = fx.finished(&job.job_id).await;
        let result = whole.result.expect("a result");
        assert_eq!(result.artifacts.len(), 150);
        assert_eq!(result.structured["blob"], blob.as_str());
        made.insert(job.job_id);
    }
    let (mut seen, mut cursor, mut pages) = (HashSet::new(), None, 0);
    loop {
        let f = JobFilter {
            limit: Some(100),
            cursor: cursor.take(),
            ..JobFilter::default()
        };
        let (jobs, next) = fx.jobs.list(&fx.ctx(), f).await.unwrap();
        let bytes = serde_json::to_string(&jobs).unwrap().len();
        assert!(bytes <= 3 * 1024 * 1024, "a page of {bytes} bytes");
        assert!(!jobs.is_empty());
        pages += 1;
        for job in jobs {
            let row = serde_json::to_string(&job).unwrap().len();
            assert!(
                row <= lil_protocol::ROW_LISTED_BYTES,
                "a row of {row} bytes"
            );
            let result = job.result.as_ref().expect("a result");
            assert!(result.structured_truncated && result.artifacts_truncated);
            assert_eq!(result.artifacts.len(), 100);
            assert!(seen.insert(job.job_id), "listed twice");
        }
        match next {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    assert!(pages >= 2, "{pages} pages");
    assert_eq!(seen, made);
    fx.shutdown().await;
}

/// `updated` is kept in whole seconds, so a `since` with a fractional part also lists the jobs
/// updated in its own second; a whole-second `since` lists the later ones.
#[tokio::test(start_paused = true)] // spec: CORE-146
async fn jobs_list_since_keeps_the_jobs_of_its_own_second() {
    let fx = Fx::suite().await;
    let job = fx.submit(spec(Lane::Cpu, Priority::Agent, json!({}))).await;
    let done = fx.finished(&job.job_id).await;
    let second = done.updated.strip_suffix('Z').unwrap().to_string();
    let since = |t: String| JobFilter {
        since: Some(t),
        ..JobFilter::default()
    };
    let rig = &fx;
    let listed = |f| async move {
        rig.jobs
            .list(&rig.ctx(), f)
            .await
            .unwrap()
            .0
            .into_iter()
            .map(|j| j.job_id)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        listed(since(format!("{second}.700Z"))).await,
        std::slice::from_ref(&job.job_id),
        "updated later in the same second"
    );
    assert!(listed(since(format!("{second}.000Z"))).await.is_empty());
    assert!(listed(since(format!("{second}Z"))).await.is_empty());
    fx.shutdown().await;
}
