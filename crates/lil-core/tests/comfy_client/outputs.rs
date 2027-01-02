//! Outputs and inputs (CORE-130, ARCH-080).

use lil_core::engines::comfyui::{Uploads, upload_name};

use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130, ARCH-080
async fn outputs_are_fetched_into_staging_with_the_prefix_and_engine_copies_removed() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let rig = Rig::new(&env);
    // The fake's copies, as they are when the staged ones have been streamed.
    let output = fake.output_dir();
    let engine_side: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let (seen, dir) = (engine_side.clone(), output.clone());
    rig.failpoints.on(
        "jobs.after_outputs",
        Box::new(move || {
            for name in files_with_prefix(&dir, "lil_") {
                let bytes = std::fs::read(dir.join(&name)).unwrap();
                seen.lock().unwrap().push((name, sha256(&bytes)));
            }
            Ok(())
        }),
    );
    let id = rig.submit(tiny_args(2), Priority::Agent).await;
    let done = rig.done(&id).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    let prefix = format!("lil_{}_", &id[2..]);
    let artifacts = done.result.unwrap().artifacts;
    assert_eq!(artifacts.len(), 2, "{artifacts:?}");
    let cache = env.env.local_dir().join("cache").join("jobs").join(&id);
    let fake_hashes: BTreeMap<String, String> =
        engine_side.lock().unwrap().iter().cloned().collect();
    for artifact in &artifacts {
        let path = Path::new(&artifact.path);
        let name = path.file_name().unwrap().to_str().unwrap();
        assert!(name.starts_with(&prefix), "{name}");
        assert_eq!(path.parent(), Some(cache.as_path()));
        let staged = sha256(&std::fs::read(path).unwrap());
        assert_eq!(artifact.sha256.as_deref(), Some(staged.as_str()));
        assert_eq!(
            fake_hashes.get(name),
            Some(&staged),
            "the fake's copy hashed the same"
        );
    }
    assert!(
        files_with_prefix(&output, "lil_").is_empty(),
        "the ComfyUI-side copies are removed once verified"
    );
    // Every SaveImage node got the prefix.
    let body = &posted(&fake)[0];
    for node in ["2", "3"] {
        assert_eq!(
            body["prompt"][node]["inputs"]["filename_prefix"],
            prefix.as_str()
        );
    }

    // A staged copy that doesn't verify leaves the engine copy where it is.
    rig.failpoints.on(
        "jobs.after_outputs",
        Box::new(|| Err(std::io::Error::other("the stream was corrupted"))),
    );
    let id = rig.submit(tiny_args(1), Priority::Agent).await;
    let failed = rig.done(&id).await;
    assert_eq!(failed.status, JobStatus::Failed, "{failed:?}");
    let error = failed.error.unwrap();
    assert_eq!(error.code, "store.io");
    let prefix = format!("lil_{}_", &id[2..]);
    // ComfyUI's file name is untrusted detail, never in the message.
    assert!(!error.message.contains(&prefix), "{error:?}");
    let detail = error.detail.unwrap();
    assert!(
        detail.untrusted && detail.text.contains(&prefix),
        "{detail:?}"
    );
    assert_eq!(
        files_with_prefix(&output, &prefix).len(),
        1,
        "the engine copy stays"
    );
    // The GPU time of a prompt that ran is attributed even though its outputs weren't taken
    // (CORE-065).
    let windows = job_windows(&rig, &id);
    assert_eq!(windows.len(), 1, "{windows:?}");
    assert!(!windows[0].ok, "{windows:?}");
    let cache = env.env.local_dir().join("cache").join("jobs").join(&id);
    assert!(
        files_with_prefix(&cache, &prefix).is_empty(),
        "no unverified staged file"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130, QA-051
async fn uploads_are_hash_named_once_and_reference_counted() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let rig = Rig::in_workspace(&env).await;
    let ws_root = rig.open.as_ref().unwrap().store.root().to_path_buf();
    let input = ws_root.join("source.PNG");
    let bytes = b"not really a png, but the fake doesn't look";
    lil_testkit::files::write_file(&input, bytes);
    let name = format!("lil_{}.png", &sha256(bytes)[..16]);
    assert_eq!(upload_name(&sha256(bytes), &input), name);
    let mut graph = tiny(1);
    graph["9"] = json!({"class_type": "LoadImage", "inputs": {"image": "placeholder"}});
    let args = json!({"graph": graph, "inputs": [{"node": "9", "input": "image", "path": input}]});
    for _ in 0..2 {
        let id = rig.submit(args.clone(), Priority::Agent).await;
        assert_eq!(rig.done(&id).await.status, JobStatus::Succeeded);
    }
    assert_eq!(count(&fake, "POST", "/upload/image"), 1, "uploaded once");
    for body in posted(&fake) {
        assert_eq!(body["prompt"]["9"]["inputs"]["image"], name.as_str());
    }
    let in_comfy = fake.root().join("input").join(&name);
    assert_eq!(std::fs::read(&in_comfy).unwrap(), bytes);

    // Inputs outside the job's workspace and cache folder are refused before any upload.
    let outside = env.root().join("outside.png");
    lil_testkit::files::write_file(&outside, b"elsewhere");
    lil_testkit::files::write_file(&ws_root.join(".lilith").join("private.png"), b"data");
    for path in [
        json!("Cargo.toml"),
        json!(outside),
        json!(ws_root.join("sub").join("..").join("source.PNG")),
        json!(ws_root.join(".lilith").join("private.png")),
    ] {
        let mut graph = tiny(1);
        graph["9"] = json!({"class_type": "LoadImage", "inputs": {"image": "placeholder"}});
        let args =
            json!({"graph": graph, "inputs": [{"node": "9", "input": "image", "path": path}]});
        let id = rig.submit(args, Priority::Agent).await;
        let failed = rig.done(&id).await;
        assert_eq!(
            failed.error.as_ref().map(|e| e.code.as_str()),
            Some("params.invalid"),
            "{path}: {failed:?}"
        );
    }
    // An input naming a node the graph doesn't have is refused before the upload too.
    let args =
        json!({"graph": tiny(1), "inputs": [{"node": "9", "input": "image", "path": input}]});
    let id = rig.submit(args, Priority::Agent).await;
    assert_eq!(rig.done(&id).await.error.unwrap().code, "params.invalid");
    assert_eq!(
        count(&fake, "POST", "/upload/image"),
        1,
        "no refused input was uploaded"
    );
    assert_eq!(posted(&fake).len(), 2);

    let uploads = Uploads::new(rig.jobs.suite_state(), rig.clock.clone());
    assert_eq!(
        uploads.refs(&name).await,
        Some(0),
        "both jobs gave theirs back"
    );
    let client = lil_core::engines::comfyui::ComfyClient::new(&fake.url()).unwrap();
    for _ in 0..2 {
        assert_eq!(
            uploads
                .acquire(&client, &input, None, Some(&fake.root()))
                .await
                .unwrap(),
            name
        );
    }
    assert_eq!(uploads.refs(&name).await, Some(2));
    assert_eq!(count(&fake, "POST", "/upload/image"), 1, "still once");
    uploads.release(&name).await;
    uploads.release(&name).await;
    assert_eq!(uploads.refs(&name).await, Some(0));
    // A reference a dead core never gave back is dropped at the next start.
    uploads
        .acquire(&client, &input, None, Some(&fake.root()))
        .await
        .unwrap();
    assert_eq!(uploads.refs(&name).await, Some(1));
    rig.engines.startup().await;
    assert_eq!(uploads.refs(&name).await, Some(0));

    // Removed 24 h after the count reached 0, not before.
    rig.clock.advance(Duration::from_secs(23 * 3600));
    rig.engines.tick().await;
    assert!(in_comfy.is_file(), "kept at 23 h");
    rig.clock.advance(Duration::from_secs(3600));
    rig.engines.tick().await;
    assert!(!in_comfy.exists(), "removed at 24 h");
    assert_eq!(uploads.refs(&name).await, None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-130, ARCH-060
async fn only_prefixed_engine_copies_are_removed_and_unsafe_names_are_never_staged() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    // A custom save node reports a file of its own, and one whose name would leave staging.
    fake.report_extra_output("custom_00001_.png", true);
    fake.report_extra_output("C:evil.png", false);
    let rig = Rig::new(&env);
    let mut graph = tiny(1);
    graph["2"]["inputs"]["filename_prefix"] = json!(["3", 0]);
    graph["3"] = json!({"class_type": "PrimitiveString", "inputs": {"value": "mine"}});
    let id = rig.submit(json!({"graph": graph}), Priority::Agent).await;
    let done = rig.done(&id).await;
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    let prefix = format!("lil_{}_", &id[2..]);
    assert_eq!(
        posted(&fake)[0]["prompt"]["2"]["inputs"]["filename_prefix"],
        prefix.as_str(),
        "a linked prefix is replaced too"
    );
    let names: Vec<String> = done
        .result
        .unwrap()
        .artifacts
        .iter()
        .map(|a| {
            Path::new(&a.path)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(
        names[0].starts_with(&prefix) && names[1] == "custom_00001_.png",
        "{names:?}"
    );
    let output = fake.output_dir();
    assert!(
        files_with_prefix(&output, &prefix).is_empty(),
        "the job's copy is removed"
    );
    assert!(
        output.join("custom_00001_.png").is_file(),
        "a copy without the prefix stays"
    );
    let cache = env.env.local_dir().join("cache").join("jobs").join(&id);
    assert_eq!(
        std::fs::read_dir(&cache).unwrap().count(),
        2,
        "nothing else was staged"
    );
}

/// One bad part is enough: an output whose subfolder leads out of ComfyUI's output folder, or whose
/// name is more than a plain file name, isn't even asked for, and the others arrive. An output in a
/// subfolder is taken like any other, and ComfyUI's copy of it is removed there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-060, CORE-130
async fn a_bad_subfolder_or_a_bad_name_alone_keeps_an_output_out() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    fake.hold_prompts(true);
    let rig = Rig::new(&env);
    let id = rig.submit(tiny_args(1), Priority::Agent).await;
    rig.executing(&id).await;
    let prefix = format!("lil_{}_", &id[2..]);
    let deep = format!("{prefix}deep.png");
    fake.report_extra_output_in("..", "outside.png", true);
    fake.report_extra_output("plain.png:stream", false);
    fake.report_extra_output_in("a/b", &deep, true);
    fake.hold_prompts(false);
    let done = rig.done(&id).await;
    let asked: Vec<String> = fake
        .requests()
        .into_iter()
        .filter(|r| bare(&r.path) == "/view")
        .map(|r| r.query)
        .collect();
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    let names: Vec<String> = done
        .result
        .unwrap()
        .artifacts
        .iter()
        .map(|a| a.path.rsplit('\\').next().unwrap().to_string())
        .collect();
    assert_eq!(names, [format!("{prefix}_00001_.png"), deep.clone()]);
    let cache = env.env.local_dir().join("cache").join("jobs").join(&id);
    assert_eq!(files_with_prefix(&cache, "").len(), 2, "nothing else");

    let output = fake.output_dir();
    assert!(files_with_prefix(&output, &prefix).is_empty());
    assert!(
        !output.join("a").join("b").join(&deep).exists(),
        "the copy in the subfolder is removed"
    );
    assert!(
        fake.root().join("outside.png").is_file(),
        "a file outside the output folder is left alone"
    );
}

// ---------------------------------------------------------------------------------------------
// Instruction-file names (CORE-040; P4b-R29).
// ---------------------------------------------------------------------------------------------

/// An output named like Claude Code's instructions isn't staged for an agent's job: it is
/// left in ComfyUI, a warning names it, and the job still succeeds. Your own job (from the
/// app) stages it as before.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-040, ARCH-060
async fn an_agents_job_leaves_an_instruction_named_output_in_comfyui() {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let rig = Rig::new(&env);
    for (caller, staged) in [
        (CallerKind::Mcp, false),
        (CallerKind::Cli, false),
        (CallerKind::Ui("image".into()), true),
    ] {
        // The next prompt's history reports it (a custom node that saves text).
        fake.report_extra_output("CLAUDE.md", true);
        let who = rig.caller_as(caller.clone());
        let spec = prompt_spec(
            tiny_args(1),
            Priority::Agent,
            "test",
            None,
            DEFAULT_EXPECTED_SECS,
        );
        let id = rig.jobs.submit(&who, spec).await.unwrap().job_id;
        let (done, ended) = rig
            .jobs
            .wait(&who, &JobId(id.clone()), DEADLINE)
            .await
            .unwrap();
        assert!(ended, "{caller:?}: the job did not end: {done:?}");
        assert_eq!(done.status, JobStatus::Succeeded, "{caller:?}: {done:?}");
        let result = done.result.unwrap();
        let names: Vec<String> = result
            .artifacts
            .iter()
            .map(|a| {
                Path::new(&a.path)
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(
            names.iter().any(|n| n == "CLAUDE.md"),
            staged,
            "{caller:?}: {names:?}"
        );
        assert_eq!(
            names.len(),
            if staged { 2 } else { 1 },
            "{caller:?}: {names:?}"
        );
        let warnings: Vec<&str> = result.structured["warnings"]
            .as_array()
            .map(|w| w.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        let named: Vec<&&str> = warnings
            .iter()
            .filter(|w| w.contains("CLAUDE.md") && w.contains("instruction_surface"))
            .collect();
        assert_eq!(
            named.len(),
            usize::from(!staged),
            "{caller:?}: {warnings:?}"
        );
        let cache = env.env.local_dir().join("cache").join("jobs").join(&id);
        assert_eq!(
            cache.join("CLAUDE.md").is_file(),
            staged,
            "{caller:?}: staged or not"
        );
    }
    assert!(
        fake.output_dir().join("CLAUDE.md").is_file(),
        "ComfyUI's copy stays"
    );
}

/// `retrier`'s retry (as `job.retry` submits it) of a job `original` submitted, whose output
/// is `CLAUDE.md`: it succeeds and leaves that output in ComfyUI with the warning, staging
/// nothing of it.
async fn a_retry_leaves_the_instruction_output(original: CallerKind, retrier: CallerKind) {
    let env = TestEnv::new();
    let fake = FakeComfy::start();
    attach(&env, &fake);
    let rig = Rig::new(&env);
    let spec = || {
        prompt_spec(
            tiny_args(1),
            Priority::Agent,
            "test",
            None,
            DEFAULT_EXPECTED_SECS,
        )
    };
    fake.report_extra_output("CLAUDE.md", true);
    let first = rig.caller_as(original);
    let original = rig.jobs.submit(&first, spec()).await.unwrap().job_id;
    let (done, ended) = rig
        .jobs
        .wait(&first, &JobId(original.clone()), DEADLINE)
        .await
        .unwrap();
    assert!(ended, "the first job did not end: {done:?}");

    fake.report_extra_output("CLAUDE.md", true);
    let mut again = rig.caller_as(retrier);
    again.retry_of = Some(JobId(original.clone()));
    let retry = rig.jobs.submit(&again, spec()).await.unwrap().job_id;
    let (done, ended) = rig
        .jobs
        .wait(&again, &JobId(retry.clone()), DEADLINE)
        .await
        .unwrap();
    assert!(ended, "the retry did not end: {done:?}");
    assert_eq!(done.status, JobStatus::Succeeded, "{done:?}");
    let result = done.result.unwrap();
    let names: Vec<String> = result
        .artifacts
        .iter()
        .map(|a| {
            Path::new(&a.path)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    assert!(!names.iter().any(|n| n == "CLAUDE.md"), "{names:?}");
    let warnings: Vec<&str> = result.structured["warnings"]
        .as_array()
        .map(|w| w.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    assert_eq!(
        warnings
            .iter()
            .filter(|w| w.contains("CLAUDE.md") && w.contains("instruction_surface"))
            .count(),
        1,
        "{warnings:?}"
    );
    let cache = env.env.local_dir().join("cache").join("jobs").join(&retry);
    assert!(!cache.join("CLAUDE.md").is_file(), "the retry staged it");
}

/// A retry runs as the stricter of its job's writer and its own caller's: your retry of an
/// agent's job re-runs the agent's arguments, so an instruction-named output is still left in
/// ComfyUI with the warning, as in the agent's own job.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-040, ARCH-060
async fn your_retry_of_an_agents_job_keeps_the_agents_writer() {
    a_retry_leaves_the_instruction_output(CallerKind::Mcp, CallerKind::Ui("image".into())).await;
}

/// An agent's retry of your job is an agent's: the instruction-named output is left in
/// ComfyUI with the warning.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: CORE-040, ARCH-060
async fn an_agents_retry_of_your_job_runs_as_the_agent() {
    a_retry_leaves_the_instruction_output(CallerKind::Ui("image".into()), CallerKind::Mcp).await;
}
