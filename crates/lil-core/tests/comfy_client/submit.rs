//! Exactly-once submit (CORE-120, CORE-123).

use std::sync::atomic::{AtomicU32, Ordering};

use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-120
async fn prompt_ids_are_minted_persisted_then_posted() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    // When the POST arrives, before the fake answers, the row already holds the id.
    let db = env.env.local_dir().join("state.db");
    // (substatus, external_id) of the job's row at each POST.
    type AtPost = Vec<(String, Option<String>)>;
    let seen: Arc<Mutex<AtPost>> = Arc::default();
    let at_post = seen.clone();
    fake.on_prompt(move |body| {
        let id = body["prompt_id"].as_str().unwrap_or_default().to_string();
        let conn =
            rusqlite::Connection::open_with_flags(&db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .unwrap();
        let row: (Option<String>, Option<String>) = conn
            .query_row(
                "SELECT substatus, external_id FROM jobs WHERE kind = 'comfy.prompt'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            row.1.as_deref(),
            Some(id.as_str()),
            "persisted before the POST"
        );
        at_post
            .lock()
            .unwrap()
            .push((row.0.unwrap_or_default(), row.1));
    });
    let rig = Rig::new(&env);
    let id = rig.submit(tiny_args(1), Priority::Agent).await;
    let done = rig.done(&id).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");

    let bodies = posted(&fake);
    assert_eq!(bodies.len(), 1, "{bodies:?}");
    let prompt_id = bodies[0]["prompt_id"].as_str().unwrap().to_string();
    assert!(is_uuid_v4(&prompt_id), "{prompt_id:?}");
    assert_eq!(
        *seen.lock().unwrap(),
        [("submitting".to_string(), Some(prompt_id.clone()))]
    );
    assert_eq!(rig.row(&id).await.external_id, Some(prompt_id));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-120
async fn post_failure_checks_status_before_resubmitting() {
    // The asset catalogue's `/api/features` probe runs on its own and may land anywhere: the
    // request-order checks below skip it too.
    let job_requests = |fake: &FakeComfy| -> Vec<FakeRequest> {
        job_requests(fake)
            .into_iter()
            .filter(|r| !(r.method == "GET" && r.path == "/api/features"))
            .collect()
    };
    // Accepted, then the connection dropped before the answer: the job's prompt is found and
    // never posted again.
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    fake.drop_after_accept(true);
    let rig = Rig::new(&env);
    let id = rig.submit(tiny_args(1), Priority::Agent).await;
    assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);
    let prompt_id = rig.row(&id).await.external_id.unwrap();
    let requests = job_requests(&fake);
    let post = requests
        .iter()
        .position(|r| bare(&r.path) == "/prompt")
        .unwrap();
    assert_eq!(
        (
            requests[post + 1].method.as_str(),
            requests[post + 1].path.as_str()
        ),
        ("GET", format!("/api/jobs/{prompt_id}").as_str()),
        "the status check comes first: {requests:?}"
    );
    assert_eq!(posted(&fake).len(), 1, "no second POST");
    rig.close().await;
    drop(fake);

    // Not accepted (503): one resubmission of the same prompt, after the check.
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    fake.fail_next(FakeFailure::Refuse503);
    let rig = Rig::new(&env);
    let id = rig.submit(tiny_args(1), Priority::Agent).await;
    let done = rig.done(&id).await;
    assert_eq!((done.status, done.attempt), (JobStatus::Succeeded, 1));
    let ids: Vec<String> = posted(&fake)
        .iter()
        .map(|b| b["prompt_id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids.len(), 2, "exactly one resubmission: {ids:?}");
    assert_eq!(ids[0], ids[1]);
    let requests = job_requests(&fake);
    let first = requests
        .iter()
        .position(|r| bare(&r.path) == "/prompt")
        .unwrap();
    assert_eq!(requests[first + 1].path, format!("/api/jobs/{}", ids[0]));
    rig.close().await;
    drop(fake);

    // Refused twice: the attempt fails; the next one reads the row's id back and asks about it
    // before it posts a new prompt.
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    fake.fail_next(FakeFailure::Refuse503);
    fake.fail_next(FakeFailure::Refuse503);
    let rig = Rig::new(&env);
    let id = rig.submit(tiny_args(1), Priority::Agent).await;
    let done = rig.done(&id).await;
    assert_eq!((done.status, done.attempt), (JobStatus::Succeeded, 2));
    let ids: Vec<String> = posted(&fake)
        .iter()
        .map(|b| b["prompt_id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(ids.len(), 3, "{ids:?}");
    assert_eq!(ids[0], ids[1]);
    assert_ne!(ids[1], ids[2], "a gone prompt is replaced by a new one");
    // The second attempt's requests before its POST: /api/jobs, /history and /queue about the
    // row's id.
    let requests = job_requests(&fake);
    let third = requests
        .iter()
        .rposition(|r| bare(&r.path) == "/prompt")
        .unwrap();
    let asked: Vec<&str> = requests[third - 3..third]
        .iter()
        .map(|r| r.path.as_str())
        .collect();
    assert_eq!(
        asked,
        [
            format!("/api/jobs/{}", ids[0]),
            format!("/history/{}", ids[0]),
            "/queue".to_string()
        ],
        "the second attempt asks about the row's id first: {requests:?}"
    );
    assert_eq!(
        rig.row(&id).await.external_id.as_deref(),
        Some(ids[2].as_str())
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-123, QA-051
async fn one_suite_prompt_pending_per_lane() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    fake.hold_prompts(true);
    // At each POST: the prompts posted so far, less the ones released, is at most 1.
    let (posts, released, worst) = (
        Arc::new(AtomicU32::new(0)),
        Arc::new(AtomicU32::new(0)),
        Arc::new(AtomicU32::new(0)),
    );
    let (p, r, w) = (posts.clone(), released.clone(), worst.clone());
    fake.on_prompt(move |_| {
        let n = p.fetch_add(1, Ordering::SeqCst) + 1;
        w.fetch_max(n - r.load(Ordering::SeqCst), Ordering::SeqCst);
    });
    let rig = Rig::new(&env);
    let mut ids = Vec::new();
    for _ in 0..3 {
        ids.push(rig.submit(tiny_args(1), Priority::Agent).await);
    }
    for (i, id) in ids.iter().enumerate() {
        rig.executing(id).await;
        for later in &ids[i + 1..] {
            assert_eq!(rig.summary(later).await.status, JobStatus::Queued);
        }
        let prompt_id = rig.row(id).await.external_id.unwrap();
        released.fetch_add(1, Ordering::SeqCst);
        fake.release(&prompt_id);
        assert_eq!(rig.done(id).await.status, JobStatus::Succeeded);
    }
    assert_eq!(posts.load(Ordering::SeqCst), 3);
    assert_eq!(
        worst.load(Ordering::SeqCst),
        1,
        "never two suite prompts at once"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130
async fn every_prompt_sets_preview_method_and_the_stable_client_id() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let ids = Arc::new(SeqIds::new());
    let rig = Rig::with_ids(&env, ids.clone());
    let a = rig.submit(tiny_args(1), Priority::Agent).await;
    rig.done(&a).await;
    let b = rig
        .submit(
            json!({"graph": tiny(1), "preview_method": "latent2rgb"}),
            Priority::Agent,
        )
        .await;
    rig.done(&b).await;
    rig.close().await;
    // A core restart: the same id from the suite state.db.
    let rig = Rig::with_ids(&env, ids);
    let c = rig.submit(tiny_args(1), Priority::Agent).await;
    assert_eq!(rig.done(&c).await.status, JobStatus::Succeeded);

    let bodies = posted(&fake);
    assert_eq!(bodies.len(), 3, "{bodies:?}");
    let methods: Vec<&Value> = bodies
        .iter()
        .map(|b| &b["extra_data"]["preview_method"])
        .collect();
    assert_eq!(
        methods,
        [&json!("taesd"), &json!("latent2rgb"), &json!("taesd")]
    );
    let client = bodies[0]["client_id"].as_str().unwrap();
    assert!(!client.is_empty());
    for body in &bodies {
        assert_eq!(body["client_id"], client, "{body}");
    }
    // The websocket uses it too.
    let sockets: Vec<String> = fake
        .requests()
        .into_iter()
        .filter(|r| r.path == "/ws")
        .map(|r| r.query)
        .collect();
    assert!(!sockets.is_empty());
    assert!(
        sockets.iter().all(|q| q == &format!("clientId={client}")),
        "{sockets:?}"
    );
}
