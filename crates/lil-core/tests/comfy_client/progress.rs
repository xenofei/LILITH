//! Previews, windows and the watchdog (ARCH-033, CORE-065, CORE-126); phases, subtasks and the
//! cache (CORE-117; Appendix G "Jobs").

use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-033
async fn previews_up_to_1_mb_ride_the_preview_topic() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    fake.hold_prompts(true);
    let rig = Rig::new(&env);
    let id = rig.submit(tiny_args(1), Priority::Agent).await;
    rig.executing(&id).await;
    let (tx, mut rx) = mpsc::channel(64);
    rig.events.attach(1, tx);
    rig.events
        .subscribe(1, &[format!("preview:{id}")], &BTreeMap::new())
        .await;
    // Event-type-1 frames reach the core: it never announced supports_preview_metadata.
    fake.send_preview(2, 1_048_576);
    fake.send_preview(2, 1_048_577);
    fake.send_preview(1, 16);
    let mut got = Vec::new();
    while got.len() < 2 {
        let line = tokio::time::timeout(DEADLINE, rx.recv())
            .await
            .expect("a preview event")
            .unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        if v["params"]["kind"] == "event" {
            got.push(v["params"]["data"].clone());
        }
    }
    use base64::Engine as _;
    let decoded: Vec<(String, usize)> = got
        .iter()
        .map(|d| {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(d["data_b64"].as_str().unwrap())
                .unwrap();
            (d["format"].as_str().unwrap().to_string(), bytes.len())
        })
        .collect();
    assert_eq!(
        decoded,
        [("png".to_string(), 1_048_576), ("jpeg".to_string(), 16)],
        "the 1,048,577-byte frame is dropped"
    );
    fake.hold_prompts(false);
    rig.done(&id).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-065, CORE-126
async fn execution_windows_feed_telemetry_and_the_watchdog_starts_at_execution_start() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    fake.hold_prompts(true);
    // Something else runs in ComfyUI first: the suite's prompt waits behind it.
    let outside = fake.add_outside_prompt(true, None);
    let rig = Rig::new(&env);
    let id = rig.submit_with(tiny_args(1), Priority::Agent, 1).await;
    rig.until(&id, "posted", |_| !posted(&fake).is_empty())
        .await;
    // Ten fake seconds before its execution_start: no watchdog (3 x 1 s).
    rig.clock.advance(Duration::from_secs(10));
    rig.jobs.kick();
    let waiting = rig.summary(&id).await;
    assert_ne!(
        waiting.substatus.as_deref(),
        Some("executing"),
        "{waiting:?}"
    );
    fake.release(&outside);
    rig.executing(&id).await;
    rig.clock.advance(Duration::from_secs(2));
    rig.jobs.kick();
    assert_eq!(rig.row(&id).await.watchdog, None, "2 s is under 3 x 1 s");
    rig.clock.advance(Duration::from_secs(2));
    rig.jobs.kick();
    rig.until(&id, "flagged slow", |j| {
        j.watchdog.as_deref() == Some("slow")
    })
    .await;
    let prompt_id = rig.row(&id).await.external_id.unwrap();
    fake.release(&prompt_id);
    assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);

    let windows: Vec<ExecWindow> = rig
        .windows
        .0
        .lock()
        .unwrap()
        .iter()
        .find(|(job, _)| *job == id)
        .map(|(_, w)| w.clone())
        .unwrap();
    assert_eq!(windows.len(), 1, "{windows:?}");
    let w = &windows[0];
    assert!(w.ok);
    assert_eq!(
        w.end - w.start,
        Duration::from_secs(4),
        "from execution_start to success"
    );
    // Every engine process, never a lone pid 0.
    let pids = rig.engines.engine_pids(EngineKind::ComfyUi);
    let pid = rig.engines.status().await[0].pid;
    let want = if pids.is_empty() {
        pid.into_iter().collect()
    } else {
        pids
    };
    assert!(!want.is_empty() && !want.contains(&0), "{want:?}");
    assert_eq!(w.engine_pids, want, "the engine's processes");
}

/// ComfyUI misses one of the core's looks while the prompt runs, so its processes are unknown when
/// the prompt ends: the time it took is still reported, for the process that was asked to run it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-065
async fn a_missed_look_at_comfyui_loses_no_execution_window() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    fake.hold_prompts(true);
    let rig = Rig::new(&env);
    let id = rig.submit(tiny_args(1), Priority::Agent).await;
    rig.executing(&id).await;
    fake.refuse_http(true);
    rig.engines.tick().await;
    fake.refuse_http(false);
    let pids = rig.engines.engine_pids(EngineKind::ComfyUi);
    assert!(pids.is_empty(), "{pids:?}");
    fake.hold_prompts(false);
    assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);
    let windows = job_windows(&rig, &id);
    assert_eq!(windows.len(), 1, "{windows:?}");
    // The fake listens in this process.
    assert_eq!(windows[0].engine_pids, [std::process::id()]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-033
async fn previews_before_the_jobs_own_execution_are_dropped() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    fake.hold_prompts(true);
    let outside = fake.add_outside_prompt(true, None);
    let rig = Rig::new(&env);
    let id = rig.submit(tiny_args(1), Priority::Agent).await;
    rig.until(&id, "queued in ComfyUI", |j| {
        j.substatus.as_deref() == Some("queued_in_engine")
    })
    .await;
    let (tx, mut rx) = mpsc::channel(64);
    rig.events.attach(1, tx);
    rig.events
        .subscribe(1, &[format!("preview:{id}")], &BTreeMap::new())
        .await;
    // The outside prompt's preview, while the job's prompt waits.
    fake.send_preview(2, 10);
    fake.release(&outside);
    rig.executing(&id).await;
    fake.send_preview(1, 20);
    let first = loop {
        let line = tokio::time::timeout(DEADLINE, rx.recv())
            .await
            .expect("a preview event")
            .unwrap();
        let v: Value = serde_json::from_str(&line).unwrap();
        if v["params"]["kind"] == "event" {
            break v["params"]["data"].clone();
        }
    };
    assert_eq!(
        first["format"], "jpeg",
        "the earlier preview was dropped: {first}"
    );
    fake.hold_prompts(false);
    rig.done(&id).await;
}

/// Job progress (CORE-117) from a node that reports steps: from ComfyUI's `progress` events,
/// and, for a ComfyUI that sends only its newer `progress_state` aggregate, from the
/// `running` node there. Either way the summary ends at the sampler's last step and the
/// `job:<id>` topic carries each step once, never the same progress twice in a row.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-117, CORE-130
async fn job_progress_comes_from_progress_or_progress_state() {
    for only_state in [false, true] {
        let env = TestEnv::new();
        let fake = FakeComfy::start();
        attach(&env, &fake);
        fake.only_progress_state(only_state);
        fake.hold_prompts(true);
        let rig = Rig::new(&env);
        let mut graph = tiny(1);
        graph["3"] = json!({"class_type": "KSampler", "inputs": {"steps": 3, "seed": 1}});
        let id = rig.submit(json!({"graph": graph}), Priority::Agent).await;
        let held = rig
            .until(&id, "the sampler's last step", |j| {
                j.progress
                    .as_ref()
                    .is_some_and(|p| p.node.as_deref() == Some("3") && p.value == 3)
            })
            .await;
        let progress = held.progress.unwrap();
        assert_eq!(
            (progress.value, progress.max),
            (3, 3),
            "{only_state}: {progress:?}"
        );

        let (tx, mut rx) = mpsc::channel(256);
        rig.events.attach(1, tx);
        let since = BTreeMap::from([(format!("job:{id}"), 0)]);
        rig.events
            .subscribe(1, &[format!("job:{id}")], &since)
            .await;
        let mut steps: Vec<(u64, u64, String)> = Vec::new();
        while steps.last().is_none_or(|s| *s != (3, 3, "3".to_string())) {
            let line = tokio::time::timeout(DEADLINE, rx.recv())
                .await
                .expect("the progress events")
                .unwrap();
            let v: Value = serde_json::from_str(&line).unwrap();
            let d = &v["params"]["data"];
            if v["params"]["kind"] == "event" && d["kind"] == "progress" {
                steps.push((
                    d["value"].as_u64().unwrap(),
                    d["max"].as_u64().unwrap(),
                    d["node"].as_str().unwrap_or_default().to_string(),
                ));
            }
        }
        let sampler: Vec<u64> = steps.iter().filter(|s| s.2 == "3").map(|s| s.0).collect();
        assert_eq!(sampler, [0, 1, 2, 3], "{only_state}: {steps:?}");
        assert!(
            steps.windows(2).all(|w| w[0] != w[1]),
            "{only_state}: a step reported twice: {steps:?}"
        );
        fake.hold_prompts(false);
        assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);
    }
}

/// A graph with one node of each class the phase table names, in that order.
fn phased() -> Value {
    json!({
        "1": {"class_type": "CheckpointLoaderSimple", "inputs": {}},
        "2": {"class_type": "CLIPTextEncode", "inputs": {"text": "x"}},
        "3": {"class_type": "KSampler", "inputs": {"steps": 2, "seed": 1}},
        "4": {"class_type": "VAEDecode", "inputs": {}},
        "5": {"class_type": "SaveImage", "inputs": {"filename_prefix": "ComfyUI"}},
    })
}

fn names(job: &JobSummary) -> Vec<&str> {
    job.subtasks.iter().map(|s| s.name.as_str()).collect()
}

/// The phase follows the class type of the node ComfyUI reports `executing` (Appendix G's
/// table), and is `ingesting` from `execution_success` until the outputs are staged; each
/// phase reached is a subtask, in order; `progress.node` stays the raw node id.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-117
async fn phase_follows_the_executing_node_class() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let rig = Rig::new(&env);
    let id = rig
        .submit(json!({ "graph": phased() }), Priority::Agent)
        .await;
    let done = rig.done(&id).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    assert_eq!(
        names(&done),
        [
            "loading_models",
            "encoding",
            "sampling",
            "decoding",
            "saving",
            "ingesting"
        ]
    );
    assert_eq!(done.phase.as_deref(), Some("ingesting"));
    assert!(!done.indeterminate);
    assert!(done.last_progress_at.is_some());
    // Only the current phase carries its progress; the earlier ones keep their names.
    assert!(
        done.subtasks
            .iter()
            .all(|s| s.value.is_none() && s.max.is_none()),
        "{done:?}"
    );
    let row = rig.row(&id).await;
    assert_eq!(
        row.report.phase.as_deref(),
        Some("ingesting"),
        "written with the end"
    );
}

/// A loader node that sends no `progress` is `indeterminate`; a sampler with `progress` is
/// not, and the current subtask carries its value and max.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-117
async fn subtasks_and_indeterminate() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    fake.hold_prompts(true);
    let rig = Rig::new(&env);
    let loader = json!({
        "1": {"class_type": "CheckpointLoaderSimple", "inputs": {}},
        "2": {"class_type": "SaveImage", "inputs": {"filename_prefix": "ComfyUI"}},
    });
    let id = rig
        .submit(json!({ "graph": loader }), Priority::Agent)
        .await;
    rig.until(&id, "loading", |j| {
        j.phase.as_deref() == Some("loading_models")
    })
    .await;
    let held = rig.until(&id, "indeterminate", |j| j.indeterminate).await;
    assert_eq!(names(&held), ["loading_models"]);
    let prompt = rig.row(&id).await.external_id.unwrap();
    fake.release(&prompt);
    let done = rig.done(&id).await;
    assert!(!done.indeterminate, "{done:?}");

    let sampler = json!({
        "1": {"class_type": "CheckpointLoaderSimple", "inputs": {}},
        "2": {"class_type": "KSampler", "inputs": {"steps": 3, "seed": 1}},
        "3": {"class_type": "SaveImage", "inputs": {"filename_prefix": "ComfyUI"}},
    });
    let id = rig
        .submit(json!({ "graph": sampler }), Priority::Agent)
        .await;
    let held = rig
        .until(&id, "the sampler's last step", |j| {
            j.subtasks.last().is_some_and(|s| s.value == Some(3))
        })
        .await;
    assert_eq!(names(&held), ["loading_models", "sampling"]);
    let last = held.subtasks.last().unwrap();
    assert_eq!((last.value, last.max), (Some(3), Some(3)));
    assert!(held.subtasks[0].value.is_none());
    assert!(!held.indeterminate, "{held:?}");
    assert_eq!(
        held.progress.as_ref().and_then(|p| p.node.as_deref()),
        Some("2")
    );
    fake.hold_prompts(false);
    assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);
}

/// `execution_cached`'s nodes are the job's `cache_hit_nodes`; when every node of the prompt but
/// its output nodes was cached the job succeeds with `all_cached` (CORE-117; plan 4a ruling,
/// 2026-10-24: the Save node, whose `filename_prefix` is the suite's own, always runs again).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-117
async fn all_cached_run_says_nothing_changed() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let rig = Rig::new(&env);
    // The image node is served from the cache; the Save node runs again, as in ComfyUI.
    fake.cached_nodes(&["1"]);
    let id = rig.submit(tiny_args(1), Priority::Agent).await;
    let done = rig.done(&id).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    assert!(done.all_cached, "{done:?}");
    assert_eq!(
        done.cache_hit_nodes.as_deref(),
        Some(&["1".to_string()][..])
    );
    assert_eq!(
        done.result.as_ref().unwrap().artifacts.len(),
        1,
        "the Save node ran again: {done:?}"
    );
    // The image node executes: something changed. None cached: no list.
    fake.cached_nodes(&[]);
    let id = rig.submit(tiny_args(1), Priority::Agent).await;
    let done = rig.done(&id).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    assert!(!done.all_cached, "{done:?}");
    assert_eq!(done.cache_hit_nodes, None, "{done:?}");

    // Plan 4a ruling, 2026-10-24: image `1` -> invert `3` -> Save `2`, and an image `4` nothing
    // uses, which ComfyUI never runs.
    let graph = json!({
        "1": {"class_type": "EmptyImage",
              "inputs": {"width": 64, "height": 64, "batch_size": 1, "color": 0}},
        "3": {"class_type": "ImageInvert", "inputs": {"image": ["1", 0]}},
        "2": {"class_type": "SaveImage",
              "inputs": {"images": ["3", 0], "filename_prefix": "ComfyUI"}},
        "4": {"class_type": "EmptyImage",
              "inputs": {"width": 8, "height": 8, "batch_size": 1, "color": 0}},
    });
    // Some of the nodes it executes cached, the invert ran: something changed.
    fake.cached_nodes(&["1"]);
    let id = rig.submit(json!({"graph": graph}), Priority::Agent).await;
    let done = rig.done(&id).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    assert!(!done.all_cached, "only some were cached: {done:?}");
    // Every node it executes but the Save cached; the unused node doesn't count.
    fake.cached_nodes(&["1", "3"]);
    let id = rig.submit(json!({"graph": graph}), Priority::Agent).await;
    let done = rig.done(&id).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    assert!(done.all_cached, "{done:?}");
}
