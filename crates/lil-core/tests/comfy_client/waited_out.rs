//! The earlier attempt's prompt a retry waits out, while the lane is paused (CORE-160, CORE-120;
//! Appendix H "Jobs").

use super::*;

/// A retry waiting out the prompt of the job it retries: an earlier core's job `j_…d<n>`
/// (interrupted, its row naming its prompt in `withdrawn_id`) whose prompt the fake holds, and
/// the retry, which copied the id and is in `wait_out` once it has looked at the old prompt.
/// `(original, retry)`: which of the two jobs have external side effects. Returns
/// `(retry, old prompt)`.
async fn a_retry_waiting_out(
    rig: &Rig,
    fake: &FakeComfy,
    n: u8,
    (original_external, retry_external): (bool, bool),
) -> (String, String) {
    let mut original = earlier_row(
        &format!("j_00000000000000d{n}"),
        &format!("00000000-0000-4000-8000-0000000000d{n}"),
        Substatus::Interrupted,
        original_external,
    );
    post_as_earlier_core(fake, &original).await;
    let old = original.external_id.take().unwrap();
    original.withdrawn_id = Some(old.clone());
    original.finished_utc = Some(0);
    record::insert(rig.states.suite(), original.clone())
        .await
        .unwrap();
    // A retry as `job.retry` makes it: a tool call's job, which a restart holds.
    let mut caller = rig.caller();
    caller.retry_of = Some(JobId(original.job_id.clone()));
    caller.origin = original.origin.clone();
    let mut spec = prompt_spec(
        tiny_args(1),
        Priority::Agent,
        "test",
        None,
        DEFAULT_EXPECTED_SECS,
    );
    spec.external_side_effects = retry_external;
    let retry = rig.jobs.submit(&caller, spec).await.unwrap().job_id;
    let deadline = Instant::now() + DEADLINE;
    while count(fake, "GET", &format!("/jobs/{old}")) < 1 {
        assert!(
            Instant::now() < deadline,
            "the retry doesn't look at the old prompt"
        );
        tokio::time::sleep(POLL).await;
    }
    let waiting = rig.summary(&retry).await;
    assert!(waiting.waiting_for_earlier_prompt, "{waiting:?}");
    assert_eq!(posted(fake).len(), 1, "only the old prompt");
    (retry, old)
}

/// Waits until the fake has seen `n` more looks at `old` (`/api/jobs/{old}`) than `from`: the
/// retry's `wait_out` polled that often.
async fn until_looks(fake: &FakeComfy, old: &str, from: usize, n: usize) {
    let deadline = Instant::now() + DEADLINE;
    while count(fake, "GET", &format!("/jobs/{old}")) < from + n {
        assert!(
            Instant::now() < deadline,
            "the retry stopped looking at {old}"
        );
        tokio::time::sleep(POLL).await;
    }
}

/// CORE-160, CORE-120: a pause while a retry waits out the earlier attempt's prompt, which
/// ComfyUI lists pending, deletes it with one `POST /queue {"delete": [old]}` through the pause's
/// withdrawal (never a cancel or `/interrupt`): the retry is held (`queue_paused`, the pause
/// counts it), its row still naming the old prompt. On resume it asks about the old id, finds it
/// gone and makes its own first post: exactly one, and the old prompt never ran.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160, CORE-120
async fn a_waited_out_prompt_is_deleted_while_paused_and_the_retry_posts_once() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    // The old prompt stays pending behind it.
    let outside = fake.add_outside_prompt(true, None);
    let rig = Rig::new(&env);
    let (retry, old) = a_retry_waiting_out(&rig, &fake, 1, (false, false)).await;

    rig.jobs.pause(Lane::GpuHeavy, PauseReason::Manual).await;
    until_withdrawn(&rig, 1).await;
    let held = rig
        .until(&retry, "held", |j| {
            j.substatus.as_deref() == Some("queue_paused")
        })
        .await;
    assert_eq!(held.status, JobStatus::Queued);
    assert_eq!(held.pause_reasons, ["manual"]);
    assert!(!held.waiting_for_earlier_prompt, "{held:?}");
    assert_eq!(queue_deletes(&fake), [json!([old])]);
    assert_eq!(count(&fake, "POST", &format!("/jobs/{old}/cancel")), 0);
    assert_eq!(
        count(&fake, "POST", "/interrupt"),
        0,
        "the outside prompt runs on"
    );
    let row = rig.row(&retry).await;
    assert_eq!(
        (row.external_id, row.withdrawn_id.as_deref()),
        (None, Some(old.as_str())),
        "the old id is kept until it is known gone"
    );
    let state = rig.jobs.queue_state(Lane::GpuHeavy);
    assert_eq!((state.held, state.withdrawn), (1, 1));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(posted(&fake).len(), 1, "nothing is posted while paused");

    let before = fake.requests().len();
    rig.jobs.resume(Lane::GpuHeavy, PauseReason::Manual).await;
    rig.until(&retry, "its own prompt is in ComfyUI", |j| {
        j.substatus.as_deref() == Some("queued_in_engine")
    })
    .await;
    let requests = fake.requests();
    let jobs_look = first_after(&requests, before, |r| {
        r.method == "GET" && bare(&r.path) == format!("/jobs/{old}")
    });
    let post = first_after(&requests, before, |r| {
        r.method == "POST" && bare(&r.path) == "/prompt"
    });
    assert!(
        jobs_look < post,
        "the old id is asked about first: {jobs_look} {post}"
    );
    fake.release(&outside);
    let done = rig.done(&retry).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    let bodies = posted(&fake);
    assert_eq!(
        bodies.len(),
        2,
        "exactly one POST of the retry's own: {bodies:?}"
    );
    assert_ne!(bodies[1]["prompt_id"], old.as_str());
    assert_eq!(queue_deletes(&fake), [json!([old])], "deleted once");
    assert_eq!(rig.row(&retry).await.withdrawn_id, None, "known gone");
    let client = ComfyClient::new(&fake.url()).unwrap();
    assert!(
        client.history(&old).await.unwrap().is_none(),
        "the old prompt never ran"
    );
}

/// The old prompt has started when the lane pauses. The withdrawal's `/queue` read finds it
/// running, so nothing is deleted and it runs on; the retry waits it out, is held at its POST
/// while the lane stays paused, and posts once after the resume.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160, CORE-120
async fn a_waited_out_prompt_that_started_runs_on() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    // The old prompt runs at once and stays running.
    fake.hold_prompts(true);
    let rig = Rig::new(&env);
    let (retry, old) = a_retry_waiting_out(&rig, &fake, 2, (false, false)).await;

    let before = fake.requests().len();
    rig.jobs.pause(Lane::GpuHeavy, PauseReason::Manual).await;
    rig.until(&retry, "the withdrawal read /queue", |_| {
        fake.requests()[before..]
            .iter()
            .any(|r| r.method == "GET" && r.path == "/queue")
    })
    .await;
    let looks = count(&fake, "GET", &format!("/jobs/{old}"));
    until_looks(&fake, &old, looks, 2).await;
    assert!(
        queue_deletes(&fake).is_empty(),
        "a running prompt is never deleted"
    );
    assert_eq!(count(&fake, "POST", &format!("/jobs/{old}/cancel")), 0);
    assert_eq!(count(&fake, "POST", "/interrupt"), 0);
    let waiting = rig.summary(&retry).await;
    assert_eq!(
        waiting.substatus.as_deref(),
        Some("submitting"),
        "{waiting:?}"
    );
    assert!(waiting.waiting_for_earlier_prompt, "it still waits it out");
    assert_eq!(rig.jobs.queue_state(Lane::GpuHeavy).withdrawn, 0);

    // The old prompt ends: the paused lane holds the retry before it posts.
    fake.hold_prompts(false);
    let held = rig
        .until(&retry, "held at its POST", |j| {
            j.substatus.as_deref() == Some("queue_paused")
        })
        .await;
    assert_eq!(held.pause_reasons, ["manual"]);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(posted(&fake).len(), 1, "nothing is posted while paused");
    rig.jobs.resume(Lane::GpuHeavy, PauseReason::Manual).await;
    let done = rig.done(&retry).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    let bodies = posted(&fake);
    assert_eq!(bodies.len(), 2, "one POST of the retry's own: {bodies:?}");
    assert_ne!(bodies[1]["prompt_id"], old.as_str());
    assert!(queue_deletes(&fake).is_empty());
}

/// ComfyUI carries out the delete and then answers nothing, so the core never learns where the
/// old prompt went; it doesn't delete again (it doesn't post either, since the row still names
/// the old prompt), and the core stops with the retry held. The next core holds it, and once
/// released it finds the old prompt gone and posts exactly once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160, CORE-120, ARCH-022
async fn crash_after_the_delete_never_posts_twice() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let outside = fake.add_outside_prompt(true, None);
    let ids = Arc::new(SeqIds::new());
    let rig = Rig::with_ids(&env, ids.clone());
    let (retry, old) = a_retry_waiting_out(&rig, &fake, 3, (false, false)).await;

    fake.stall_after_delete(Stall::Refuse);
    rig.jobs.pause(Lane::GpuHeavy, PauseReason::Manual).await;
    rig.until(&retry, "the delete was sent", |_| {
        queue_deletes(&fake) == [json!([old])]
    })
    .await;
    // No answer: the attempt can't look at the old prompt, and the retry after its backoff is
    // held by the pause.
    rig.until(&retry, "held", |j| {
        j.substatus.as_deref() == Some("queue_paused")
    })
    .await;
    assert_eq!(queue_deletes(&fake), [json!([old])], "deleted once");
    assert_eq!(posted(&fake).len(), 1, "nothing posted");
    let row = rig.row(&retry).await;
    assert_eq!(
        (row.status, row.external_id, row.withdrawn_id.as_deref()),
        (JobStatus::Queued, None, Some(old.as_str()))
    );
    // The crash: no drain step runs.
    rig.close().await;

    fake.refuse_http(false);
    let rig = Rig::with_ids(&env, ids);
    let marked = rig.jobs.recover_suite().await.unwrap();
    assert!(marked.is_empty(), "nothing is interrupted: {marked:?}");
    assert_eq!(rig.summary(&retry).await.pause_reasons, ["restart"]);
    rig.jobs.release_restart_held(Lane::GpuHeavy).await;
    rig.until(&retry, "its own prompt is in ComfyUI", |j| {
        j.substatus.as_deref() == Some("queued_in_engine")
    })
    .await;
    fake.release(&outside);
    let done = rig.done(&retry).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    let bodies = posted(&fake);
    assert_eq!(
        bodies.len(),
        2,
        "exactly one POST of the retry's own: {bodies:?}"
    );
    assert_ne!(bodies[1]["prompt_id"], old.as_str());
    assert_eq!(queue_deletes(&fake), [json!([old])], "never deleted twice");
    let client = ComfyClient::new(&fake.url()).unwrap();
    assert!(
        client.history(&old).await.unwrap().is_none(),
        "the old prompt never ran"
    );
}

/// A prompt of a job with external side effects is never deleted, paused lane or not: the retry
/// goes on waiting it out, nothing is withdrawn, and the old prompt runs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160, CORE-128
async fn external_side_effects_prompts_are_never_deleted() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let outside = fake.add_outside_prompt(true, None);
    let rig = Rig::new(&env);
    let (retry, old) = a_retry_waiting_out(&rig, &fake, 4, (true, true)).await;

    let state = rig.jobs.pause(Lane::GpuHeavy, PauseReason::Manual).await;
    assert_eq!(state.withdrawn, 0);
    let looks = count(&fake, "GET", &format!("/jobs/{old}"));
    until_looks(&fake, &old, looks, 2).await;
    assert!(queue_deletes(&fake).is_empty(), "never deleted");
    assert_eq!(count(&fake, "POST", &format!("/jobs/{old}/cancel")), 0);
    let waiting = rig.summary(&retry).await;
    assert_eq!(
        waiting.substatus.as_deref(),
        Some("submitting"),
        "{waiting:?}"
    );
    assert!(waiting.waiting_for_earlier_prompt);
    assert_eq!(rig.jobs.queue_state(Lane::GpuHeavy).withdrawn, 0);

    rig.jobs.resume(Lane::GpuHeavy, PauseReason::Manual).await;
    fake.release(&outside);
    let done = rig.done(&retry).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    let client = ComfyClient::new(&fake.url()).unwrap();
    assert!(
        client.history(&old).await.unwrap().is_some(),
        "the old prompt ran"
    );
    assert_eq!(posted(&fake).len(), 2, "one POST of the retry's own");
    assert!(queue_deletes(&fake).is_empty());
}

/// The `{kind: "queue"}` events read from `rx` so far, drained.
fn queue_events(rx: &mut mpsc::Receiver<String>) -> usize {
    let mut n = 0;
    while let Ok(line) = rx.try_recv() {
        let v: Value = serde_json::from_str(&line).unwrap();
        if v["params"]["data"]["kind"] == "queue" {
            n += 1;
        }
    }
    n
}

/// How many withdrawal `/queue` reads (the bare path) the fake saw from request `from` on.
fn queue_reads(fake: &FakeComfy, from: usize) -> usize {
    fake.requests()[from..]
        .iter()
        .filter(|r| r.method == "GET" && r.path == "/queue")
        .count()
}

/// ComfyUI answers nothing during the waiting retry's paused polls (the withdrawal's `/queue`
/// read and the look at the old prompt both fail). The attempt doesn't end on a failed look while
/// the withdrawal can still be tried: it is tried again at the next poll, deletes the old prompt
/// once ComfyUI answers, and the retry posts exactly once after the resume. The lane's state is
/// published only when it changes, never once per failed poll.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160, CORE-120
async fn a_failed_look_while_paused_retries_the_withdrawal_at_the_next_poll() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let outside = fake.add_outside_prompt(true, None);
    let rig = Rig::new(&env);
    let (retry, old) = a_retry_waiting_out(&rig, &fake, 5, (false, false)).await;
    let (tx, mut rx) = mpsc::channel(1024);
    rig.events.attach(7, tx);
    rig.events
        .subscribe(7, &["jobs".to_string()], &BTreeMap::new())
        .await;

    fake.refuse_http(true);
    let before = fake.requests().len();
    rig.jobs.pause(Lane::GpuHeavy, PauseReason::Manual).await;
    rig.until(&retry, "a paused poll was refused", |_| {
        let requests = fake.requests();
        requests[before..]
            .iter()
            .position(|r| r.method == "GET" && r.path == "/queue")
            .is_some_and(|q| {
                requests[before + q..]
                    .iter()
                    .any(|r| r.method == "GET" && bare(&r.path) == format!("/jobs/{old}"))
            })
    })
    .await;
    queue_events(&mut rx);
    rig.until(&retry, "two more refused polls", |_| {
        queue_reads(&fake, before) >= 3
    })
    .await;
    assert_eq!(
        queue_events(&mut rx),
        0,
        "no lane state is published per failed poll"
    );
    let waiting = rig.summary(&retry).await;
    assert_eq!(
        (waiting.substatus.as_deref(), waiting.attempt),
        (Some("submitting"), 1),
        "the attempt goes on waiting: {waiting:?}"
    );
    assert!(queue_deletes(&fake).is_empty());

    fake.refuse_http(false);
    until_withdrawn(&rig, 1).await;
    rig.until(&retry, "held", |j| {
        j.substatus.as_deref() == Some("queue_paused")
    })
    .await;
    assert_eq!(queue_deletes(&fake), [json!([old])]);
    assert_eq!(posted(&fake).len(), 1, "nothing is posted while paused");
    rig.jobs.resume(Lane::GpuHeavy, PauseReason::Manual).await;
    rig.until(&retry, "its own prompt is in ComfyUI", |j| {
        j.substatus.as_deref() == Some("queued_in_engine")
    })
    .await;
    fake.release(&outside);
    let done = rig.done(&retry).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    let bodies = posted(&fake);
    assert_eq!(
        bodies.len(),
        2,
        "exactly one POST of the retry's own: {bodies:?}"
    );
    assert_ne!(bodies[1]["prompt_id"], old.as_str());
    assert_eq!(queue_deletes(&fake), [json!([old])], "deleted once");
    let client = ComfyClient::new(&fake.url()).unwrap();
    assert!(
        client.history(&old).await.unwrap().is_none(),
        "the old prompt never ran"
    );
}

/// Only the job the retry re-runs has external side effects, the retry none. Its prompt is never
/// deleted either: the retry waits it out over paused polls, nothing is withdrawn, and the retry
/// posts once after the old prompt ran.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160, CORE-128
async fn an_external_originals_prompt_is_never_deleted() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let outside = fake.add_outside_prompt(true, None);
    let rig = Rig::new(&env);
    let (retry, old) = a_retry_waiting_out(&rig, &fake, 6, (true, false)).await;

    let before = fake.requests().len();
    let state = rig.jobs.pause(Lane::GpuHeavy, PauseReason::Manual).await;
    assert_eq!(state.withdrawn, 0);
    let looks = count(&fake, "GET", &format!("/jobs/{old}"));
    until_looks(&fake, &old, looks, 2).await;
    assert!(queue_deletes(&fake).is_empty(), "never deleted");
    assert_eq!(queue_reads(&fake, before), 0, "no withdrawal was tried");
    assert_eq!(count(&fake, "POST", &format!("/jobs/{old}/cancel")), 0);
    let waiting = rig.summary(&retry).await;
    assert_eq!(
        waiting.substatus.as_deref(),
        Some("submitting"),
        "{waiting:?}"
    );
    assert!(waiting.waiting_for_earlier_prompt);
    assert_eq!(rig.jobs.queue_state(Lane::GpuHeavy).withdrawn, 0);

    rig.jobs.resume(Lane::GpuHeavy, PauseReason::Manual).await;
    fake.release(&outside);
    let done = rig.done(&retry).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    let client = ComfyClient::new(&fake.url()).unwrap();
    assert!(
        client.history(&old).await.unwrap().is_some(),
        "the old prompt ran"
    );
    assert_eq!(posted(&fake).len(), 2, "one POST of the retry's own");
    assert!(queue_deletes(&fake).is_empty());
}

/// What this test process logs, all of it.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Captured {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Captured {
    type Writer = Captured;

    fn make_writer(&'a self) -> Captured {
        self.clone()
    }
}

impl Captured {
    /// The `level` lines (`INFO`, `DEBUG`, …) that contain `text`.
    fn count(&self, level: &str, text: &str) -> usize {
        String::from_utf8_lossy(&self.0.lock().unwrap())
            .lines()
            .filter(|l| l.contains(&format!(" {level} ")) && l.contains(text))
            .count()
    }
}

/// Set, to the test's name, in the process [`capture_logs`] starts for one test.
const OWN_PROCESS: &str = "LIL_COMFY_LOG_TEST";

/// Every log line of this process from now on, for the test `name`, which runs in a process
/// of its own (as `tests/notify.rs` does: the log subscriber is process-wide, so only the one
/// test of its process may own it). `None` here once it passed there; the capture in there.
fn capture_logs(name: &str) -> Option<Captured> {
    if std::env::var_os(OWN_PROCESS).is_none() {
        let out = std::process::Command::new(std::env::current_exe().expect("the test binary"))
            .args(["--exact", name, "--nocapture", "--test-threads=1"])
            .env(OWN_PROCESS, name)
            .output()
            .expect("the test binary starts");
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.status.success() && text.contains("test result: ok. 1 passed"),
            "{name} in a process of its own:\n{text}"
        );
        return None;
    }
    let logs = Captured::default();
    tracing::subscriber::set_global_default(
        tracing_subscriber::fmt()
            .with_writer(logs.clone())
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .finish(),
    )
    .expect("the only test of its process owns the log subscriber");
    Some(logs)
}

/// A ComfyUI that answers nothing over several of a waiting retry's paused polls is logged once
/// when the outage starts and once when it answers again, at info; nothing is written at info per
/// poll in between (the withdrawal's own `/queue` failure goes to debug for a waited-out prompt).
/// Exactly once is unchanged: one delete, one POST of the retry's own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160, ARCH-117
async fn an_outage_while_paused_is_logged_once() {
    let Some(logs) = capture_logs("waited_out::an_outage_while_paused_is_logged_once") else {
        return;
    };
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let outside = fake.add_outside_prompt(true, None);
    let rig = Rig::new(&env);
    let (retry, old) = a_retry_waiting_out(&rig, &fake, 7, (false, false)).await;

    fake.refuse_http(true);
    let before = fake.requests().len();
    rig.jobs.pause(Lane::GpuHeavy, PauseReason::Manual).await;
    rig.until(&retry, "four refused polls", |_| {
        queue_reads(&fake, before) >= 4
    })
    .await;
    let outage = "ComfyUI doesn't answer while the lane is paused";
    assert_eq!(logs.count("INFO", outage), 1, "logged once as it starts");
    assert_eq!(
        logs.count("INFO", "/queue can't be read"),
        0,
        "nothing at info per poll"
    );
    assert_eq!(
        logs.count("INFO", "the withdrawal is tried again at the next poll"),
        0
    );

    fake.refuse_http(false);
    until_withdrawn(&rig, 1).await;
    assert_eq!(logs.count("INFO", outage), 1);
    assert_eq!(
        logs.count("INFO", "ComfyUI answers again"),
        1,
        "logged once as it ends"
    );
    rig.jobs.resume(Lane::GpuHeavy, PauseReason::Manual).await;
    rig.until(&retry, "its own prompt is in ComfyUI", |j| {
        j.substatus.as_deref() == Some("queued_in_engine")
    })
    .await;
    fake.release(&outside);
    assert_eq!(rig.done(&retry).await.status, JobStatus::Succeeded);
    assert_eq!(
        posted(&fake).len(),
        2,
        "exactly one POST of the retry's own"
    );
    assert_eq!(queue_deletes(&fake), [json!([old])], "deleted once");
}

/// As [`an_outage_while_paused_is_logged_once`], with a ComfyUI that takes connections and
/// answers nothing (`hang_http`): each paused poll's withdrawal runs into its bound on the
/// `/queue` read, and that goes to debug for a waited-out prompt. The outage is logged once as it
/// starts and once as it ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160, ARCH-117
async fn a_hang_while_paused_is_logged_once() {
    let Some(logs) = capture_logs("waited_out::a_hang_while_paused_is_logged_once") else {
        return;
    };
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let outside = fake.add_outside_prompt(true, None);
    let rig = Rig::new(&env);
    let (retry, old) = a_retry_waiting_out(&rig, &fake, 8, (false, false)).await;

    fake.hang_http(true);
    let before = fake.requests().len();
    rig.jobs.pause(Lane::GpuHeavy, PauseReason::Manual).await;
    // Two hung polls: the second's withdrawal has run into its bound once the look after it
    // was sent.
    rig.until(&retry, "two hung polls", |_| {
        let requests = fake.requests();
        let reads: Vec<usize> = requests[before..]
            .iter()
            .enumerate()
            .filter(|(_, r)| r.method == "GET" && r.path == "/queue")
            .map(|(i, _)| before + i)
            .collect();
        reads.get(1).is_some_and(|&second| {
            requests[second..]
                .iter()
                .any(|r| r.method == "GET" && bare(&r.path) == format!("/jobs/{old}"))
        })
    })
    .await;
    let outage = "ComfyUI doesn't answer while the lane is paused";
    assert_eq!(logs.count("INFO", outage), 1, "logged once as it starts");
    assert_eq!(
        logs.count("INFO", "/queue didn't answer in time"),
        0,
        "nothing at info per poll"
    );
    assert!(logs.count("DEBUG", "/queue didn't answer in time") >= 2);

    fake.hang_http(false);
    until_withdrawn(&rig, 1).await;
    assert_eq!(logs.count("INFO", outage), 1);
    assert_eq!(
        logs.count("INFO", "ComfyUI answers again"),
        1,
        "logged once as it ends"
    );
    rig.jobs.resume(Lane::GpuHeavy, PauseReason::Manual).await;
    rig.until(&retry, "its own prompt is in ComfyUI", |j| {
        j.substatus.as_deref() == Some("queued_in_engine")
    })
    .await;
    fake.release(&outside);
    assert_eq!(rig.done(&retry).await.status, JobStatus::Succeeded);
    assert_eq!(
        posted(&fake).len(),
        2,
        "exactly one POST of the retry's own"
    );
    assert_eq!(queue_deletes(&fake), [json!([old])], "deleted once");
}

/// P4a-R41: a retry waits out the old prompt while the lane is paused and ComfyUI refuses every
/// connection, so it stays `submitting`. When the core stops then (`clean`: the drain's shutdown
/// steps; else a crash), the next start holds it (`restart`) instead of failing it: it never
/// posted a prompt of its own. Released with ComfyUI up, it asks about the old prompt first and
/// posts exactly once.
async fn waiting_out_then_restarted(n: u8, clean: bool) {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let outside = fake.add_outside_prompt(true, None);
    let ids = Arc::new(SeqIds::new());
    let rig = Rig::with_ids(&env, ids.clone());
    let (retry, old) = a_retry_waiting_out(&rig, &fake, n, (false, false)).await;

    fake.refuse_http(true);
    let before = fake.requests().len();
    rig.jobs.pause(Lane::GpuHeavy, PauseReason::Manual).await;
    rig.until(&retry, "two refused polls", |_| {
        queue_reads(&fake, before) >= 2
    })
    .await;
    let row = rig.row(&retry).await;
    assert_eq!(
        (row.status, row.substatus, row.external_id.as_deref()),
        (JobStatus::Queued, Some(Substatus::Submitting), None),
        "still waiting it out"
    );
    assert_eq!(row.withdrawn_id.as_deref(), Some(old.as_str()));
    if clean {
        rig.engines.cancel_prompts_step().run().await;
        rig.jobs.persist_interrupted_step().run().await;
        let row = rig.row(&retry).await;
        assert_eq!(row.status, JobStatus::Queued, "left queued: {row:?}");
    }
    rig.close().await;

    fake.refuse_http(false);
    let rig = Rig::with_ids(&env, ids);
    let marked = rig.jobs.recover_suite().await.unwrap();
    assert!(marked.is_empty(), "nothing is interrupted: {marked:?}");
    let held = rig.summary(&retry).await;
    assert_eq!(
        (held.status, held.substatus.as_deref()),
        (JobStatus::Queued, Some("queue_paused"))
    );
    assert_eq!(held.pause_reasons, ["restart"]);
    let posts_before = posted(&fake).len();
    let from = fake.requests().len();
    rig.jobs.release_restart_held(Lane::GpuHeavy).await;
    rig.until(&retry, "the old prompt is asked about", |_| {
        fake.requests()[from..]
            .iter()
            .any(|r| r.method == "GET" && bare(&r.path) == format!("/jobs/{old}"))
    })
    .await;
    assert_eq!(
        posted(&fake).len(),
        posts_before,
        "nothing posted before the look"
    );
    // The lane isn't paused in this core: the retry waits the old prompt out, then posts.
    fake.release(&outside);
    let done = rig.done(&retry).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    let bodies = posted(&fake);
    assert_eq!(
        bodies.len(),
        2,
        "exactly one POST of the retry's own: {bodies:?}"
    );
    assert_ne!(bodies[1]["prompt_id"], old.as_str());
    assert!(queue_deletes(&fake).len() <= 1, "never deleted twice");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160, CORE-120, ARCH-022
async fn a_crash_while_waiting_out_during_an_outage_holds_the_retry() {
    waiting_out_then_restarted(9, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-160, CORE-120, ARCH-021
async fn a_drain_while_waiting_out_during_an_outage_holds_the_retry() {
    waiting_out_then_restarted(9, true).await;
}

/// A crash while a retry waits out the old prompt (no pause; ComfyUI up, the old prompt pending)
/// leaves the retry `submitting`. The next start holds it only when neither it nor the job it
/// re-runs has external side effects; else it keeps the old behaviour (interrupted:
/// `interrupted_unknown` for an external retry), and you decide.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-022, CORE-128, CORE-160
async fn a_restart_holds_a_waiting_retry_only_without_external_side_effects() {
    for (n, (original, retry_external)) in
        [(1, (false, false)), (2, (true, false)), (3, (true, true))]
    {
        let env = TestEnv::new();
        let fake = FakeComfy::start();
        attach(&env, &fake);
        let outside = fake.add_outside_prompt(true, None);
        let ids = Arc::new(SeqIds::new());
        let rig = Rig::with_ids(&env, ids.clone());
        let (retry, _old) = a_retry_waiting_out(&rig, &fake, n, (original, retry_external)).await;
        let row = rig.row(&retry).await;
        assert_eq!(
            (row.status, row.substatus),
            (JobStatus::Queued, Some(Substatus::Submitting))
        );
        // The crash: no drain step runs.
        rig.close().await;

        let rig = Rig::with_ids(&env, ids);
        let marked = rig.jobs.recover_suite().await.unwrap();
        let after = rig.summary(&retry).await;
        let case = format!("original external {original}, retry external {retry_external}");
        match (original, retry_external) {
            (false, false) => {
                assert!(marked.is_empty(), "{case}: {marked:?}");
                assert_eq!(after.pause_reasons, ["restart"], "{case}: {after:?}");
            }
            (true, false) => {
                assert_eq!(marked, [JobId(retry.clone())], "{case}");
                assert_eq!(
                    (after.status, after.substatus.as_deref()),
                    (JobStatus::Failed, Some("interrupted")),
                    "{case}"
                );
            }
            _ => {
                assert_eq!(marked, [JobId(retry.clone())], "{case}");
                assert_eq!(
                    after.substatus.as_deref(),
                    Some("interrupted_unknown"),
                    "{case}"
                );
            }
        }
        assert_eq!(
            posted(&fake).len(),
            1,
            "{case}: nothing of the retry's was posted"
        );
        fake.release(&outside);
        rig.shutdown(env).await;
    }
}
