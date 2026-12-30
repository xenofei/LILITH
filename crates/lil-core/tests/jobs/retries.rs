//! Retries and the preflight (CORE-128, QA-004).

use lil_core::jobs::{MAX_BACKOFF, backoff};

use super::*;

#[tokio::test(start_paused = true)] // spec: CORE-128, QA-004
async fn transient_backoff_1_2_4_capped_30_five_attempts_with_events() {
    let fx = Fx::suite().await;
    let job = fx
        .submit(spec(
            Lane::Cpu,
            Priority::Agent,
            json!({"fail": "retryable_always"}),
        ))
        .await;
    let topic = format!("job:{}", job.job_id);
    fx.subscribe(&topic).await;
    let end = fx.finished(&job.job_id).await;
    assert_eq!(end.status, JobStatus::Failed);
    assert_eq!(end.attempt, 5);
    assert_eq!(end.error.as_ref().unwrap().code, "store.io");
    let runs = fx.handler.runs();
    assert_eq!(
        runs.iter().map(|r| r.attempt).collect::<Vec<_>>(),
        [1, 2, 3, 4, 5]
    );
    let gaps: Vec<u64> = runs
        .windows(2)
        .map(|w| (w[1].at - w[0].at).as_secs())
        .collect();
    assert_eq!(gaps, [1, 2, 4, 8]);
    assert_eq!(backoff(6), MAX_BACKOFF);
    assert_eq!(MAX_BACKOFF, Duration::from_secs(30));

    // A retry that works: `retrying` 1/5 and 2/5 on the job's topic, then success on attempt 3.
    let flaky = fx
        .submit(spec(
            Lane::Cpu,
            Priority::Agent,
            json!({"fail": "retryable"}),
        ))
        .await;
    let topic = format!("job:{}", flaky.job_id);
    fx.subscribe(&topic).await;
    let events = fx
        .events_until(&topic, |d| {
            d["kind"] == "status" && d["job"]["status"] == "succeeded"
        })
        .await;
    let retrying: Vec<(u64, u64)> = events
        .iter()
        .filter(|d| d["kind"] == "retrying")
        .map(|d| (d["attempt"].as_u64().unwrap(), d["of"].as_u64().unwrap()))
        .collect();
    assert_eq!(retrying, [(1, 5), (2, 5)]);
    let last = events.last().unwrap();
    assert_eq!(last["job"]["attempt"], 3);
    assert!(last["job"].get("error").is_none(), "{last}");
    fx.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-128, QA-004
async fn disk_full_is_final() {
    let fx = Fx::suite().await;
    let job = fx
        .submit(spec(
            Lane::Cpu,
            Priority::Agent,
            json!({"fail": "disk_full"}),
        ))
        .await;
    let end = fx.finished(&job.job_id).await;
    assert_eq!(end.status, JobStatus::Failed);
    assert_eq!(end.attempt, 1);
    assert_eq!(end.error.unwrap().code, "store.disk_full");
    assert_eq!(fx.handler.runs().len(), 1);
    fx.shutdown().await;
}

#[tokio::test(start_paused = true)] // spec: CORE-128
async fn disk_preflight_refuses_before_submitting() {
    let fx = Fx::suite().await;
    let mut big = spec(Lane::GpuHeavy, Priority::Agent, json!({}));
    big.engine = Some(EngineKind::ComfyUi);
    // Twice this plus 64 MiB is more than any volume has.
    big.expected_output_bytes = u64::MAX / 4;
    let job = fx.submit(big).await;
    let end = fx.finished(&job.job_id).await;
    assert_eq!(end.status, JobStatus::Failed);
    let error = end.error.unwrap();
    assert_eq!(error.code, "store.disk_full");
    assert!(error.data.unwrap()["need_bytes"].as_u64().unwrap() > 0);
    assert!(fx.handler.runs().is_empty(), "the handler never ran");
    // It never reached `submitting`.
    assert_eq!(fx.row(&job.job_id).await.started_utc, None);
    fx.shutdown().await;
}
