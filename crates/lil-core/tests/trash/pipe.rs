//! The whole-asset trash over the pipe of a core: the server's in-use check, holds that name a
//! folder another way, an app's question ending with the app, a crash after the move, and a
//! resource restored under a new id; and app questions around a core's start.

use super::*;

/// An in-process core on `env` that trusts the test app (`lil-test-app.exe`), with `failpoints`.
fn app_core(env: &TestEnv, failpoints: Arc<FailPoints>) -> lil_core::CoreThread {
    let base = CoreConfig::for_env(env.env.clone()).expect("core config");
    start_in_thread(CoreConfig {
        clock: FakeClock::new(),
        ids: Arc::new(SeqIds::new()),
        test_parent_pid: None,
        failpoints,
        trusted: TrustedDirs {
            app_dirs: vec![ensure_built().dir.clone()],
            test_app: true,
            ..base.trusted.clone()
        },
        ..base
    })
}

/// A copy of the fixture workspace registered as `env`'s default.
fn served_workspace(env: &TestEnv, name: &str) -> PathBuf {
    let ws = env.copy_fixture_workspace(name);
    env.register_workspace(&ws, true);
    ws
}

/// A `cli` connection whose hello names `ws`.
fn cli_pipe(env: &TestEnv, ws: &Path) -> RawPipe {
    let mut pipe = RawPipe::connect(env);
    let hello = pipe.hello(json!({"workspace": env.workspace_id(ws)}));
    assert_eq!(hello["result"]["status"], "ok", "{hello}");
    pipe
}

/// The app's `asset.trash` of the crane, approved by the app when it asks: the last outcome.
fn app_trash(app: &mut TestApp) -> Value {
    let k = tkey();
    let first = app.tool("asset.trash", trash_args(CRANE), Some(&k));
    if first["status"] != "pending_confirmation" {
        return first;
    }
    let id = first["confirmation_id"].as_str().unwrap().to_string();
    let answered = app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
    app.tool("asset.trash", trash_args(CRANE), Some(&k))
}

fn asset_trash_entries(pipe: &mut RawPipe) -> Vec<Value> {
    let list = pipe.tool_ok("trash.list", json!({"scope": "workspace"}), None);
    list["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["reason"] == "asset.trash")
        .cloned()
        .collect()
}

/// Waits (failure deadline only) until `doc.list_open` shows no hold.
fn wait_no_holds(pipe: &mut RawPipe) {
    let until = std::time::Instant::now() + DEADLINE;
    loop {
        let open = pipe.tool_ok("doc.list_open", json!({}), None);
        if open["documents"].as_array().is_some_and(Vec::is_empty) {
            return;
        }
        assert!(std::time::Instant::now() < until, "holds stayed: {open}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A fail point hook that, the first time it runs, says so and then waits until released.
#[derive(Default)]
struct Gate {
    state: Mutex<(bool, bool)>,
    changed: Condvar,
}

impl Gate {
    fn enter_and_wait(&self) {
        let mut s = self.state.lock().unwrap();
        if s.0 {
            return;
        }
        s.0 = true;
        self.changed.notify_all();
        let until = std::time::Instant::now() + DEADLINE;
        while !s.1 && std::time::Instant::now() < until {
            s = self
                .changed
                .wait_timeout(s, Duration::from_millis(50))
                .unwrap()
                .0;
        }
    }

    fn wait_entered(&self) {
        let mut s = self.state.lock().unwrap();
        let until = std::time::Instant::now() + DEADLINE;
        while !s.0 {
            assert!(
                std::time::Instant::now() < until,
                "the gate was never entered"
            );
            s = self
                .changed
                .wait_timeout(s, Duration::from_millis(50))
                .unwrap()
                .0;
        }
    }

    fn release(&self) {
        self.state.lock().unwrap().1 = true;
        self.changed.notify_all();
    }
}

/// P4b-R24, P4b-R32: the server's in-use check refuses `asset.trash` with `asset.in_use`, nothing
/// moved, while an unfinished job names the asset, while a sign-off holds its version lock, and
/// while a document hold lies inside its folder, by a relative and by an absolute path; once all
/// of that is done, the trash goes through.
#[test] // spec: CORE-157
fn trash_is_refused_while_a_job_or_hold_uses_the_asset() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = served_workspace(&env, "in-use");
    let fp = FailPoints::none();
    let gate = Arc::new(Gate::default());
    let hook = gate.clone();
    fp.on(
        "store.after_seal",
        Box::new(move || {
            hook.enter_and_wait();
            Ok(())
        }),
    );
    let _core = app_core(&env, fp);
    let mut pipe = cli_pipe(&env, &ws);
    let mut app = TestApp::start(&env, Some(&ws), &[]);
    let crane = asset_path(&ws, CRANE);
    let refused = |app: &mut TestApp, pipe: &mut RawPipe, what: &str| {
        let out = app_trash(app);
        assert_eq!(out["error"]["code"], "asset.in_use", "{what}: {out}");
        assert_eq!(out["error"]["data"]["by"], what, "{out}");
        assert!(crane.is_dir(), "{what}: nothing moved");
        assert!(asset_trash_entries(pipe).is_empty(), "{what}: no entry");
    };

    // An unfinished job of the asset.
    let job = pipe.tool_ok(
        "test.job",
        json!({"lane": "cpu", "gated": true, "asset": {"project": P4, "asset_id": CRANE}}),
        Some(&tkey()),
    )["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    refused(&mut app, &mut pipe, "job");
    pipe.tool_ok("test.job_release", json!({ "job_id": job }), Some(&tkey()));
    let done = pipe.tool_ok("job.wait", json!({"job_id": job, "timeout_s": 30}), None);
    assert_eq!(done["done"], true, "{done}");

    // A sign-off, held between its seal and its manifest edit (the version lock is held).
    let signer = {
        let mut signer_pipe = cli_pipe(&env, &ws);
        std::thread::spawn(move || {
            signer_pipe.tool(
                "asset.signoff",
                json!({"project": P4, "asset_id": CRANE, "run_id": "r_20261003_1400",
                       "files": ["crane_c.png"]}),
                Some(&tkey()),
            )
        })
    };
    gate.wait_entered();
    refused(&mut app, &mut pipe, "signoff");
    gate.release();
    let signed = signer.join().unwrap();
    assert_eq!(signed["status"], "ok", "{signed}");

    // A document hold inside the folder: as given, relative, then absolute.
    let canonical = std::fs::canonicalize(&ws).unwrap();
    let text = canonical.to_string_lossy().into_owned();
    let absolute = PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
        .join("projects")
        .join(P4)
        .join("assets")
        .join(CRANE.to_uppercase())
        .join("work")
        .join("sketch.lil");
    for path in [
        format!("projects/{P4}/assets/{CRANE}/work/sketch.lil"),
        absolute.to_string_lossy().into_owned(),
    ] {
        let mut holder = TestApp::start(&env, Some(&ws), &[]);
        let held = holder.tool(
            "test.hold",
            json!({"doc_id": "doc_crane", "path": path}),
            Some(&tkey()),
        );
        assert_eq!(held["status"], "ok", "{held}");
        refused(&mut app, &mut pipe, "hold");
        drop(holder);
        wait_no_holds(&mut pipe);
    }
    // A hold outside the folder is not a use.
    let mut holder = TestApp::start(&env, Some(&ws), &[]);
    let held = holder.tool(
        "test.hold",
        json!({"doc_id": "doc_lamp", "path": format!("projects/{P4}/assets/{CRANE}_2/x.lil")}),
        Some(&tkey()),
    );
    assert_eq!(held["status"], "ok", "{held}");

    let ran = app_trash(&mut app);
    assert_eq!(ran["status"], "ok", "{ran}");
    assert!(!crane.exists());
    assert_eq!(asset_trash_entries(&mut pipe).len(), 1);
}

/// An app's `asset.trash` question ends with the app: once its process is gone the confirmation
/// is cancelled, and can't be approved. A retry with its key then answers `confirm.expired`
/// (Appendix F: a cancelled confirmation releases the key), and the next call with that key gets
/// a fresh question. An agent's question outlives its connection, as before.
#[test] // spec: CORE-157, APP-044, ARCH-055
fn an_app_trash_question_ends_with_its_app() {
    let env = TestEnv::new();
    let ws = served_workspace(&env, "app-ends");
    let _core = app_core(&env, FailPoints::none());
    let mut pipe = cli_pipe(&env, &ws);
    let mut other = TestApp::start(&env, Some(&ws), &[]);
    let k = tkey();
    let id = {
        let mut app = TestApp::start(&env, Some(&ws), &[]);
        let first = app.tool("asset.trash", trash_args(CRANE), Some(&k));
        assert_eq!(first["status"], "pending_confirmation", "{first}");
        first["confirmation_id"].as_str().unwrap().to_string()
    };
    let until = std::time::Instant::now() + DEADLINE;
    loop {
        let listed = pipe.call("app/confirmations.list", json!({"state": "pending"}));
        let pending = listed["result"]["confirmations"]
            .as_array()
            .unwrap()
            .clone();
        if pending.iter().all(|c| c["id"] != id.as_str()) {
            break;
        }
        assert!(std::time::Instant::now() < until, "still pending: {listed}");
        std::thread::sleep(Duration::from_millis(20));
    }
    let history = pipe.call("app/confirmations.list", json!({"state": "history"}));
    let row = history["result"]["confirmations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id.as_str())
        .cloned()
        .unwrap_or_else(|| panic!("{history}"));
    assert_eq!(row["state"], "cancelled", "{row}");
    let late = other.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    assert_ne!(late["result"]["status"], "ok", "not approvable: {late}");
    assert!(asset_path(&ws, CRANE).is_dir());

    // A new session's retry with the key: the cancelled question's end, then a fresh one.
    let retry = other.tool("asset.trash", trash_args(CRANE), Some(&k));
    assert_eq!(retry["error"]["code"], "confirm.expired", "{retry}");
    assert!(
        retry["error"]["message"]
            .as_str()
            .unwrap()
            .contains("cancelled"),
        "{retry}"
    );
    let fresh = other.tool("asset.trash", trash_args(CRANE), Some(&k));
    assert_eq!(fresh["status"], "pending_confirmation", "{fresh}");
    assert_ne!(fresh["confirmation_id"], id.as_str());

    // An agent's question stays when its connection closes.
    let agent_id = {
        let mut agent = cli_pipe(&env, &ws);
        let asked = agent.tool("asset.trash", trash_args(LAMP), Some(&tkey()));
        assert_eq!(asked["status"], "pending_confirmation", "{asked}");
        asked["confirmation_id"].as_str().unwrap().to_string()
    };
    std::thread::sleep(Duration::from_millis(200));
    let listed = pipe.call("app/confirmations.list", json!({"state": "pending"}));
    assert!(
        listed["result"]["confirmations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == agent_id.as_str()),
        "{listed}"
    );
}

/// CORE-037 (and P4b-R32's hook): a resource restored under a new id takes that id inside the
/// file, a targeted edit (every other byte as it was), in the workspace and the personal scope;
/// a taken id conflicts and a bad one is `params.invalid`, each leaving the entry in the trash.
/// Driven from the app (your own `resource.delete` doesn't ask).
#[test] // spec: CORE-037, APP-078
fn a_restored_resource_takes_its_new_id_inside_the_file() {
    let env = TestEnv::new();
    let ws = served_workspace(&env, "resource");
    let _core = app_core(&env, FailPoints::none());
    let mut app = TestApp::start(&env, Some(&ws), &[]);
    let app_ok = |app: &mut TestApp, name: &str, args: Value, write: bool| -> Value {
        let k = tkey();
        let out = app.tool(name, args.clone(), write.then_some(k.as_str()));
        assert_eq!(out["status"], "ok", "{name} {args}: {out}");
        out["structured"].clone()
    };
    for (kind, scope, root) in [
        ("swatch", "workspace", ws.join("library").join("resources")),
        (
            "model_profile",
            "personal",
            env.env.data_dir().join("resources"),
        ),
    ] {
        for id in ["res_dawn", "res_taken"] {
            app_ok(
                &mut app,
                "resource.save",
                json!({"kind": kind, "id": id, "name": "Dawn ünïcödé", "scope": scope,
                       "data": {"id": "not the resource's", "nested": {"id": "x"}}}),
                true,
            );
        }
        let file = root.join(kind).join("res_dawn.json");
        let original = std::fs::read_to_string(&file).unwrap();
        let deleted = app_ok(
            &mut app,
            "resource.delete",
            json!({"kind": kind, "id": "res_dawn", "scope": scope}),
            true,
        );
        let entry_id = deleted["entry_id"].as_str().unwrap().to_string();

        for (to, code) in [
            ("res_taken", "trash.restore_conflict"),
            ("Res Bad", "params.invalid"),
        ] {
            let out = app.tool(
                "trash.restore",
                json!({"entry_id": entry_id, "scope": scope, "to": to}),
                Some(&tkey()),
            );
            assert_eq!(out["error"]["code"], code, "{kind} {to}: {out}");
        }
        let restored = app_ok(
            &mut app,
            "trash.restore",
            json!({"entry_id": entry_id, "scope": scope, "to": "res_dusk"}),
            true,
        );
        let want_path = if scope == "workspace" {
            format!("library/resources/{kind}/res_dusk.json")
        } else {
            format!("{kind}/res_dusk.json")
        };
        assert_eq!(restored["path"], want_path.as_str(), "{restored}");
        let text = std::fs::read_to_string(root.join(kind).join("res_dusk.json")).unwrap();
        assert_eq!(
            text,
            original.replacen("\"id\": \"res_dawn\"", "\"id\": \"res_dusk\"", 1),
            "only the id changed"
        );
        assert!(!file.exists());
        let got = app_ok(
            &mut app,
            "resource.get",
            json!({"kind": kind, "id": "res_dusk", "scope": scope}),
            false,
        );
        assert_eq!(got["resource"]["id"], "res_dusk", "{got}");
        assert_eq!(got["resource"]["data"]["id"], "not the resource's");
        let list = app_ok(&mut app, "trash.list", json!({ "scope": scope }), false);
        assert!(
            list["entries"]
                .as_array()
                .unwrap()
                .iter()
                .all(|e| e["entry_id"] != entry_id.as_str()),
            "the entry is gone: {list}"
        );
    }
}

/// CORE-157, QA-055: a core killed right after the whole asset folder moved (fail point
/// `store.after_asset_trash`, before the index heard of it): after a restart the entry is
/// listed, the asset leaves the index (the maintenance pass at the open settles it, instead of
/// the index keeping it as `missing`), and the entry restores cleanly, sealed files read-only
/// again.
#[test] // spec: CORE-157, QA-055, ARCH-058
fn crash_after_the_move_restores_cleanly() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = served_workspace(&env, "crash");
    let crane = asset_path(&ws, CRANE);
    let before = tree(&crane);
    {
        let spec = lil_testkit::failpoints::spec(&[("store.after_asset_trash", "abort")]);
        let mut core = CoreFixture::start_with_env(&env, &[(lil_testkit::failpoints::ENV, &spec)]);
        let mut app = TestApp::start(&env, Some(&ws), &[]);
        let k = tkey();
        let first = app.tool("asset.trash", trash_args(CRANE), Some(&k));
        let id = first["confirmation_id"]
            .as_str()
            .unwrap_or_else(|| panic!("{first}"))
            .to_string();
        let answered = app.call(
            "app/confirmation.answer",
            json!({"confirmation_id": id, "answer": "approve"}),
        );
        assert_eq!(answered["result"]["status"], "ok", "{answered}");
        // The approved retry: the core dies at the fail point, so no answer comes.
        let retry = std::thread::spawn(move || {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                app.tool("asset.trash", trash_args(CRANE), Some(&k))
            }));
        });
        assert_eq!(
            core.wait_exit(DEADLINE),
            Some(0xDEAD),
            "the core died at the fail point"
        );
        let _ = retry.join();
    }
    assert!(!crane.exists(), "the folder moved before the crash");

    let _core = CoreFixture::start(&env);
    let mut pipe = cli_pipe(&env, &ws);
    let entries = asset_trash_entries(&mut pipe);
    assert_eq!(entries.len(), 1, "{entries:?}");
    let entry_id = entries[0]["entry_id"].as_str().unwrap().to_string();
    // The maintenance pass that starts with the open settles it in the index.
    let until = std::time::Instant::now() + DEADLINE;
    loop {
        let listed = pipe.tool_ok("assets.query", json!({ "project": P4 }), None);
        let assets = listed["assets"].as_array().unwrap();
        if assets.iter().all(|a| a["asset_id"] != CRANE) {
            break;
        }
        assert!(
            std::time::Instant::now() < until,
            "still in the index: {listed}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let resolved = pipe.tool(
        "ref.resolve",
        json!({"ref": format!("lil://{}/{P4}/{CRANE}@1.0.0", env.workspace_id(&ws))}),
        None,
    );
    assert_eq!(resolved["error"]["code"], "asset.trashed", "{resolved}");
    let restored = pipe.tool_ok(
        "trash.restore",
        json!({ "entry_id": entry_id }),
        Some(&tkey()),
    );
    assert_eq!(restored["path"], format!("projects/{P4}/assets/{CRANE}"));
    assert_eq!(tree(&crane), before);
    assert!(read_only(&crane.join("v1.0.0").join("crane_b.png")));
    let detail = pipe.tool_ok("asset.get", trash_args(CRANE), None);
    assert_eq!(detail["approved_version"], "1.0.0", "{detail}");
}

/// A document hold that names the asset folder through an alias counts as a use too: a trailing
/// dot (Win32 strips it), the 8.3 form of the workspace's path, and a junction to the workspace.
/// Each is resolved to the folder's final path before it is compared.
#[test] // spec: CORE-157
fn holds_through_aliases_of_the_folder_count_as_in_use() {
    let env = TestEnv::new();
    let ws = served_workspace(&env, "hold-aliases");
    let _core = app_core(&env, FailPoints::none());
    let mut pipe = cli_pipe(&env, &ws);
    let mut app = TestApp::start(&env, Some(&ws), &[]);
    let crane = asset_path(&ws, CRANE);
    let short = lil_platform::fs::short_name(&ws).expect("the 8.3 form of the workspace");
    let link = env.root().join("ws_link");
    junction(&link, &ws);
    let under = |root: &Path| {
        root.join("projects")
            .join(P4)
            .join("assets")
            .join(CRANE)
            .join("work")
            .join("a.lil")
            .to_string_lossy()
            .into_owned()
    };
    for path in [
        format!("projects/{P4}/assets/{CRANE}./work/a.lil"),
        format!("projects/{P4}/assets/{CRANE} /work/a.lil"),
        under(&short),
        under(&link),
    ] {
        let mut holder = TestApp::start(&env, Some(&ws), &[]);
        let held = holder.tool(
            "test.hold",
            json!({"doc_id": "doc_alias", "path": path}),
            Some(&tkey()),
        );
        assert_eq!(held["status"], "ok", "{held}");
        let out = app_trash(&mut app);
        assert_eq!(out["error"]["code"], "asset.in_use", "{path}: {out}");
        assert!(crane.is_dir(), "{path}: nothing moved");
        drop(holder);
        wait_no_holds(&mut pipe);
    }
    remove_empty_outside(&link);
    let ran = app_trash(&mut app);
    assert_eq!(ran["status"], "ok", "{ran}");
}

/// A hold whose path runs through the asset folder counts as a use even when a junction inside
/// the folder leads outside the workspace (its final path is elsewhere): by its plain path,
/// relative or absolute.
#[test] // spec: CORE-157
fn a_hold_through_a_junction_out_of_the_folder_counts_as_in_use() {
    let env = TestEnv::new();
    let ws = served_workspace(&env, "hold-junction");
    let _core = app_core(&env, FailPoints::none());
    let mut pipe = cli_pipe(&env, &ws);
    let mut app = TestApp::start(&env, Some(&ws), &[]);
    let crane = asset_path(&ws, CRANE);
    let outside = env.root().join("outside_docs");
    write_file(&outside.join("doc.lil"), b"a document kept elsewhere");
    let work = crane.join("work");
    write_file(&work.join("keep.txt"), b"keep");
    let link = work.join("ext");
    junction(&link, &outside);
    let canonical = std::fs::canonicalize(&ws).unwrap();
    let text = canonical.to_string_lossy().into_owned();
    let absolute = PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text))
        .join("projects")
        .join(P4)
        .join("assets")
        .join(CRANE)
        .join("work")
        .join("ext")
        .join("doc.lil");
    for path in [
        format!("projects/{P4}/assets/{CRANE}/work/ext/doc.lil"),
        absolute.to_string_lossy().into_owned(),
    ] {
        let mut holder = TestApp::start(&env, Some(&ws), &[]);
        let held = holder.tool(
            "test.hold",
            json!({"doc_id": "doc_ext", "path": path}),
            Some(&tkey()),
        );
        assert_eq!(held["status"], "ok", "{held}");
        let out = app_trash(&mut app);
        assert_eq!(out["error"]["code"], "asset.in_use", "{path}: {out}");
        assert!(crane.is_dir(), "{path}: nothing moved");
        drop(holder);
        wait_no_holds(&mut pipe);
    }
    remove_empty_outside(&link);
    assert!(
        outside.join("doc.lil").exists(),
        "the outside document is untouched"
    );
    let ran = app_trash(&mut app);
    assert_eq!(ran["status"], "ok", "{ran}");
}

/// A core that starts finds the pending confirmations an app's sessions made in the previous core
/// run (an `EveryCaller` question, a cap prompt) and cancels them: those sessions ended with that
/// core, so no approvable question is left that would do nothing. An agent's question stays: the
/// agent retries with its token.
#[tokio::test] // spec: CORE-157, APP-044, ARCH-055
async fn a_core_restart_cancels_the_apps_pending_questions() {
    let env = TestEnv::new();
    let states = Arc::new(StateRegistry::open(&env.env, no_fatal()).expect("the suite state.db"));
    let fake = FakeClock::new();
    let clock: Arc<dyn Clock> = fake.clone();
    let events = Arc::new(EventBus::new(clock.clone()));
    let ids: Arc<dyn lil_platform::IdSource> = Arc::new(SeqIds::new());
    let confirm = |ids: Arc<dyn lil_platform::IdSource>| {
        Confirm::new(
            states.clone(),
            events.clone(),
            clock.clone(),
            ids,
            UiPresence::new(),
            Arc::new(NoNotificationPath),
            Duration::from_secs(30 * 60),
            McpConfirmation::Core,
            FailPoints::none(),
        )
    };
    let request = |caller: &str, session: &str, covers: Vec<lil_protocol::Cover>| {
        lil_core::confirm::ConfirmRequest {
            scope: format!("{caller}|none"),
            idem_key: tkey(),
            tool: "asset.trash".into(),
            args_hash: "h".into(),
            arguments: json!({}),
            caller_kind: caller.into(),
            session_id: session.into(),
            project: None,
            covers,
            cap: None,
            files: None,
            facts: None,
            facts_sha256: None,
        }
    };
    let before = confirm(ids.clone());
    let app_question = before
        .request(request(
            "ui:test",
            "s_app",
            vec![lil_protocol::Cover::Confirm],
        ))
        .await
        .unwrap();
    let app_cap = before
        .request(request("ui:test", "s_app", vec![lil_protocol::Cover::Cap]))
        .await
        .unwrap();
    let agent = before
        .request(request("cli", "s_cli", vec![lil_protocol::Cover::Confirm]))
        .await
        .unwrap();
    drop(before);

    // The next core run, a second later (the same id source, so its ids stay new).
    fake.advance(Duration::from_secs(1));
    let after = confirm(ids.clone());
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    events.attach(9, tx);
    events
        .subscribe(9, &["confirmations".to_string()], &Default::default())
        .await;
    after.load(states.suite()).await.unwrap();
    let pending: Vec<String> = after
        .list(ListState::Pending, 50)
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(
        pending,
        std::slice::from_ref(&agent.confirmation_id),
        "only the agent's stays"
    );
    let history = after.list(ListState::History, 50).await.unwrap();
    for id in [&app_question.confirmation_id, &app_cap.confirmation_id] {
        let row = history
            .iter()
            .find(|r| &r.id == id)
            .unwrap_or_else(|| panic!("{id}"));
        assert_eq!(row.state.wire(), "cancelled", "{id}");
    }
    let mut cancelled = Vec::new();
    let deadline = tokio::time::Instant::now() + DEADLINE;
    while cancelled.len() < 2 && tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(100), rx.recv()).await {
            Ok(Some(line)) => {
                let v: Value = serde_json::from_str(&line).unwrap();
                if v["params"]["data"]["kind"] == "cancelled" {
                    let id = &v["params"]["data"]["confirmation"]["id"];
                    cancelled.push(id.as_str().unwrap().to_string());
                }
            }
            Ok(None) => break,
            Err(_) => {}
        }
    }
    cancelled.sort();
    let mut want = vec![app_question.confirmation_id, app_cap.confirmation_id];
    want.sort();
    assert_eq!(cancelled, want, "each published as cancelled");
    states.close();
}

/// The two runs of a core's confirmations over one `state.db` registry, on one fake clock:
/// `before` makes rows, then the clock moves on, then `after` starts.
fn confirm_of(
    states: &Arc<StateRegistry>,
    clock: &Arc<FakeClock>,
    ids: &Arc<dyn lil_platform::IdSource>,
) -> Arc<Confirm> {
    let dyn_clock: Arc<dyn Clock> = clock.clone();
    Confirm::new(
        states.clone(),
        Arc::new(EventBus::new(dyn_clock.clone())),
        dyn_clock,
        ids.clone(),
        UiPresence::new(),
        Arc::new(NoNotificationPath),
        Duration::from_secs(30 * 60),
        McpConfirmation::Core,
        FailPoints::none(),
    )
}

fn ui_request(scope_ws: &str, key: &str) -> lil_core::confirm::ConfirmRequest {
    lil_core::confirm::ConfirmRequest {
        scope: format!("ui:test|{scope_ws}"),
        idem_key: key.into(),
        tool: "asset.trash".into(),
        args_hash: "h".into(),
        arguments: json!({}),
        caller_kind: "ui:test".into(),
        session_id: "s_app".into(),
        project: None,
        covers: vec![lil_protocol::Cover::Confirm],
        cap: None,
        files: None,
        facts: None,
        facts_sha256: None,
    }
}

/// An app's question made in a workspace the new core never `load`s (not the default) is
/// cancelled the first time this core sees it: by a list, or by the app's retry with its key
/// (`confirm.expired`, cancelled).
#[tokio::test] // spec: CORE-157, APP-044
async fn an_earlier_runs_app_question_in_another_workspace_ends_when_first_seen() {
    let (fx, _fake) = AssetFx::faked(|_| {}).await;
    let ws_id = fx.ws_id();
    let clock = FakeClock::new();
    let ids: Arc<dyn lil_platform::IdSource> = Arc::new(SeqIds::new());
    let before = confirm_of(&fx.states, &clock, &ids);
    let listed_one = before
        .request(ui_request(&ws_id, "k-listed"))
        .await
        .unwrap();
    let retried_one = before
        .request(ui_request(&ws_id, "k-retried"))
        .await
        .unwrap();
    drop(before);
    clock.advance(Duration::from_secs(1));
    let after = confirm_of(&fx.states, &clock, &ids);

    let pending = after.list(ListState::Pending, 50).await.unwrap();
    assert!(
        pending.is_empty(),
        "{:?}",
        pending.iter().map(|r| &r.id).collect::<Vec<_>>()
    );
    let history = after.list(ListState::History, 50).await.unwrap();
    let state_of = |id: &str| history.iter().find(|r| r.id == id).map(|r| r.state.wire());
    assert_eq!(state_of(&listed_one.confirmation_id), Some("cancelled"));
    assert_eq!(state_of(&retried_one.confirmation_id), Some("cancelled"));
    drop(after);

    // And through a retry first, in a third run.
    let third_run = {
        let again = confirm_of(&fx.states, &clock, &ids);
        let row = again
            .request(ui_request(&ws_id, "k-retry-first"))
            .await
            .unwrap();
        drop(again);
        clock.advance(Duration::from_secs(1));
        (confirm_of(&fx.states, &clock, &ids), row)
    };
    let (third, row) = third_run;
    let db = fx
        .states
        .workspace_db(&ws_id)
        .expect("the workspace's state.db");
    let scope = format!("ui:test|{ws_id}");
    let replay = third
        .on_replay(
            &db,
            lil_core::tools::IdemRef {
                scope: &scope,
                key: "k-retry-first",
                args_hash: "h",
            },
        )
        .await
        .unwrap();
    assert!(
        matches!(replay, lil_core::confirm::Replay::Cancelled),
        "{replay:?}"
    );
    let history = third.list(ListState::History, 50).await.unwrap();
    assert_eq!(
        history
            .iter()
            .find(|r| r.id == row.confirmation_id)
            .map(|r| r.state.wire()),
        Some("cancelled")
    );
    drop(third);
    fx.shutdown().await;
}

/// A question an app makes while the core starts (its row written before the workspace's `load`
/// reads the table, not yet tracked) is this run's, and `load` keeps it.
#[tokio::test] // spec: CORE-157, APP-044
async fn an_app_question_made_while_the_core_starts_survives_load() {
    let env = TestEnv::new();
    let states = Arc::new(StateRegistry::open(&env.env, no_fatal()).expect("the suite state.db"));
    let clock = FakeClock::new();
    let ids: Arc<dyn lil_platform::IdSource> = Arc::new(SeqIds::new());
    // This core run starts; another handle writes the app's row at the same instant, as
    // `request` does before it tracks the row.
    let core = confirm_of(&states, &clock, &ids);
    let writer = confirm_of(&states, &clock, &ids);
    let made = writer
        .request(ui_request("none", "k-startup"))
        .await
        .unwrap();
    core.load(states.suite()).await.unwrap();
    let pending: Vec<String> = core
        .list(ListState::Pending, 50)
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(pending, [made.confirmation_id], "kept");
    drop((core, writer));
    states.close();
}

/// A question an app makes in this run after the wall clock was moved back (so its creation time
/// is before this core's start) is this run's: this core tracks it, so a list keeps it pending
/// and it can be approved.
#[tokio::test] // spec: CORE-157, APP-044
async fn an_app_question_made_after_the_clock_moved_back_survives_a_list() {
    let env = TestEnv::new();
    let states = Arc::new(StateRegistry::open(&env.env, no_fatal()).expect("the suite state.db"));
    let clock = FakeClock::new();
    let ids: Arc<dyn lil_platform::IdSource> = Arc::new(SeqIds::new());
    let core = confirm_of(&states, &clock, &ids);
    clock.shift_utc(-60);
    let made = core
        .request(ui_request("none", "k-clock-back"))
        .await
        .unwrap();
    let pending: Vec<String> = core
        .list(ListState::Pending, 50)
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.id)
        .collect();
    assert_eq!(pending, std::slice::from_ref(&made.confirmation_id), "kept");
    let app = Session {
        id: "s_app".into(),
        caller: CallerKind::Ui("test".into()),
        non_interactive: false,
        workspace: None,
        capabilities: lil_protocol::CAPABILITIES
            .iter()
            .map(|c| (*c).to_string())
            .collect(),
        client_pid: 1,
        profile_id: None,
    };
    let answered = core
        .answer(
            &app,
            ConfirmationAnswerParams {
                confirmation_id: made.confirmation_id.clone(),
                answer: Answer::Approve,
                toast_token: None,
                cap: None,
            },
        )
        .await
        .unwrap_or_else(|e| panic!("it can be approved: {e:?}"));
    assert_eq!(answered.state.wire(), "approved");
    drop(core);
    states.close();
}
