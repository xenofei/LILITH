//! What an agent's session (`mcp`, `assistant`) may call and is told: no detail of a failure, and
//! nothing of a state database's own error, which no other caller is told either.

use super::*;

/// Agents read the backup state and never start a backup or a restore or change the
/// destinations: `caller.not_allowed` with Appendix L's words, before anything runs or is asked.
/// `lil` (`cli`) can't add a drive either: its own words point to the Backups panel, and no
/// confirmation is made for it.
#[tokio::test] // spec: CORE-108, OPS-078
async fn agents_read_but_never_start_or_change_backups() {
    let _turn = ONE.lock().await;
    let env = TestEnv::new();
    let drive = Drive::new(&env);
    let Bare {
        dispatcher,
        confirm,
        ..
    } = Bare::new(&env, &drive);
    let call = |s: Arc<Session>, name: &str, args: Value| {
        let Value::Object(arguments) = args else {
            unreachable!()
        };
        dispatcher.call(
            s,
            ToolCallParams {
                name: name.into(),
                arguments,
                idempotency_key: Some(next_key()),
                trace_id: None,
            },
        )
    };
    for caller in [CallerKind::Mcp, CallerKind::Assistant] {
        let s = session(caller.clone());
        let read = call(s.clone(), "backup.status", json!({})).await;
        let Outcome::Ok(out) = read else {
            panic!("{caller}: {read:?}")
        };
        assert_eq!(out.structured["state"], "none");
        let read = call(s.clone(), "backup.destinations", json!({})).await;
        assert!(matches!(read, Outcome::Ok(_)), "{caller}: {read:?}");
        for (name, args) in [
            ("backup.run", json!({})),
            (
                "backup.destination_add",
                json!({"kind": "drive", "volume_guid": GUID}),
            ),
            ("backup.destination_remove", json!({"id": "dst_00000001"})),
            (
                "backup.restore",
                json!({
                    "destination": "dst_00000001",
                    "backup_id": "abcd1234",
                    "what": {"kind": "workspace"},
                    "to": "restored",
                }),
            ),
        ] {
            let refused = call(s.clone(), name, args).await;
            assert_eq!(
                code(&refused),
                ("caller.not_allowed".to_string(), NOT_ALLOWED.to_string()),
                "{caller} {name}"
            );
        }
    }
    assert!(
        confirm
            .list(ListState::Pending, 50)
            .await
            .unwrap()
            .is_empty(),
        "no confirmation was made for an agent"
    );
    let refused = call(
        session(CallerKind::Cli),
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID}),
    )
    .await;
    assert_eq!(
        code(&refused),
        ("caller.not_allowed".to_string(), ADD_IN_PANEL.to_string())
    );
    assert!(
        confirm
            .list(ListState::Pending, 50)
            .await
            .unwrap()
            .is_empty(),
        "no confirmation was made for lil's add"
    );
    assert!(!drive.root.join(BACKUPS_FOLDER).exists());
    // `ui:*` and `cli` get past the caller rule (here to "no destination yet").
    for caller in [CallerKind::Cli, CallerKind::Ui("test".into())] {
        let out = call(session(caller), "backup.run", json!({})).await;
        assert_eq!(code(&out).0, "backup.no_destination");
    }
}

/// A state database that fails a tool (here the suite `state.db` lost its destinations' table,
/// so SQLite's own error names it): an app's and an agent's `backup.status` get
/// `state.unavailable` in plain words, with no path and none of SQLite's text, and the log lines
/// name only the error's kind (OPS-103): the tool's, and the status's own line for the drive's
/// sighting it couldn't record, a database error that is only logged.
#[test] // spec: OPS-103
fn a_state_error_is_answered_in_plain_words_naming_no_path_or_sqlite_text() {
    let logs = captured();
    let mut fx = Fx::new();
    let mut app = fx.app();
    let dst = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    {
        let db = rusqlite::Connection::open(fx.env.env.suite_state_db()).unwrap();
        db.busy_timeout(DEADLINE).unwrap();
        db.execute_batch("ALTER TABLE backup_destinations RENAME TO destinations_gone;")
            .unwrap();
    }
    let mut agent = RawPipe::connect(&fx.env);
    let hello =
        agent.hello(json!({"workspace": fx.env.workspace_id(&fx.ws), "caller_kind": "mcp"}));
    assert_eq!(hello["result"]["caller_kind"], "mcp", "{hello}");
    let words = lil_core::tools::backup_tools::STATE_UNREAD;
    assert_owner_words("a state database's failure", words);
    let root = fx.env.root().display().to_string();
    for (who, out) in [
        ("the app", app.tool("backup.status", json!({}), None)),
        ("an agent", agent.tool("backup.status", json!({}), None)),
    ] {
        assert_eq!(out["error"]["code"], "state.unavailable", "{who}: {out}");
        assert_eq!(out["error"]["message"], words, "{who}: {out}");
        let text = out.to_string();
        for leak in [
            root.as_str(),
            "backup_destinations",
            "no such table",
            "state.db",
        ] {
            assert!(!text.contains(leak), "{who}: {leak} in {out}");
        }
    }
    let lines: Vec<String> = logs
        .0
        .lock()
        .unwrap()
        .iter()
        .filter(|l| l.contains("a state database failed a backup or integrity tool"))
        .cloned()
        .collect();
    assert!(
        lines.iter().any(|l| l.contains("kind=\"io\"")),
        "{lines:#?}"
    );
    for line in &lines {
        assert!(!line.contains("no such table"), "{line}");
    }
    let sighting: Vec<String> = logs
        .0
        .lock()
        .unwrap()
        .iter()
        .filter(|l| {
            l.contains("the backup drive's last sighting can't be recorded") && l.contains(&dst)
        })
        .cloned()
        .collect();
    assert!(!sighting.is_empty(), "the sighting's line is logged");
    for line in &sighting {
        assert!(line.contains("kind=\"io\""), "{line}");
        for leak in [root.as_str(), "no such table", "backup_destinations"] {
            assert!(!line.contains(leak), "{leak} in {line}");
        }
    }
    drop(agent);
    drop(app);
    fx.stop();
}

/// A failed run's detail (restic's own text) reaches only a caller that may see paths: an
/// `mcp` caller's `backup.status` has neither the detail nor the " Details below." that points
/// at it, only the plain line; the app's has both.
#[test] // spec: OPS-076, APP-134
fn an_mcp_callers_status_has_the_plain_line_and_no_detail() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    add_drive(&mut app);
    fx.drive
        .script(&[row(&["backup"], &[restic_failure("it broke")], 1)]);
    run_backup(&mut app);
    let line = "The backup tool couldn't finish its work on BLUE.";
    let shown = status(&mut app);
    let run = &shown["destinations"][0]["last_run"];
    assert_eq!(run["message"], format!("{line} Details below."), "{shown}");
    assert_eq!(run["detail"], "it broke", "{shown}");
    let mut agent = RawPipe::connect(&fx.env);
    let hello =
        agent.hello(json!({"workspace": fx.env.workspace_id(&fx.ws), "caller_kind": "mcp"}));
    assert_eq!(hello["result"]["caller_kind"], "mcp", "{hello}");
    let out = agent.tool("backup.status", json!({}), None);
    assert_eq!(out["status"], "ok", "{out}");
    let run = out["structured"]["destinations"][0]["last_run"]
        .as_object()
        .unwrap();
    assert_eq!(run["message"], line, "{run:?}");
    assert!(!run.contains_key("detail"), "{run:?}");
    drop(agent);
    drop(app);
    fx.stop();
}

/// A failed backup job's error reaches a caller that may not see paths as its plain line, with
/// no detail and no " Details below.", wherever jobs are read: `job.wait`, `jobs.list`, and the
/// `jobs` and `job:<id>` events (replayed from the start here), and a `job:<id>` snapshot. The
/// app gets both, in its `job.wait` and its snapshot.
#[test] // spec: OPS-076, APP-134
fn an_mcp_callers_jobs_have_the_plain_line_and_no_detail() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    add_drive(&mut app);
    fx.drive
        .script(&[row(&["backup"], &[restic_failure("it broke")], 1)]);
    let job = run_backup(&mut app);
    let line = "The backup tool couldn't finish its work on BLUE.";
    assert_eq!(job["status"], "failed", "{job}");
    assert_eq!(
        job["error"]["message"],
        format!("{line} Details below."),
        "{job}"
    );
    assert_eq!(job["error"]["detail"]["text"], "it broke", "{job}");
    let id = job["job_id"].as_str().unwrap().to_string();

    let mut agent = RawPipe::connect(&fx.env);
    let hello =
        agent.hello(json!({"workspace": fx.env.workspace_id(&fx.ws), "caller_kind": "mcp"}));
    assert_eq!(hello["result"]["caller_kind"], "mcp", "{hello}");
    let plain = |job: &Value, what: &str| {
        assert_eq!(job["job_id"], id.as_str(), "{what}: {job}");
        assert_eq!(job["error"]["message"], line, "{what}: {job}");
        assert!(job["error"].get("detail").is_none(), "{what}: {job}");
    };
    let waited = agent.tool_ok("job.wait", json!({"job_id": id, "timeout_s": 5}), None);
    plain(&waited["job"], "job.wait");
    let listed = agent.tool_ok("jobs.list", json!({"ids": [id]}), None);
    plain(&listed["jobs"][0], "jobs.list");
    let topic = format!("job:{id}");
    let subscribed = agent.call(
        "lil/subscribe",
        json!({"topics": ["jobs", topic], "since_seq": {"jobs": 0, topic.clone(): 0}}),
    );
    assert!(subscribed.get("result").is_some(), "{subscribed}");
    let (mut on_jobs, mut on_job) = (false, false);
    while !(on_jobs && on_job) {
        let event = agent
            .next_event(Duration::from_secs(10))
            .unwrap_or_else(|| panic!("the failed job's events (jobs {on_jobs}, job {on_job})"));
        let job = &event["data"]["job"];
        if job["job_id"] != id.as_str() || job["status"] != "failed" {
            continue;
        }
        plain(job, &format!("the {} event", event["topic"]));
        if event["topic"] == "jobs" {
            on_jobs = true;
        } else {
            on_job = true;
        }
    }
    drop(agent);
    // A cursor past the topic's seq always gets a snapshot, a bare job summary: plain for an
    // mcp caller, with the detail for the app.
    let beyond = json!({"topics": [topic.clone()], "since_seq": {topic.clone(): 1_000_000}});
    let snapshot = |events: &mut dyn FnMut() -> Option<Value>| loop {
        let event = events().expect("the job's snapshot");
        if event["topic"] == topic.as_str() && event["kind"] == "snapshot" {
            return event["data"].clone();
        }
    };
    let mut late = RawPipe::connect(&fx.env);
    late.hello(json!({"workspace": fx.env.workspace_id(&fx.ws), "caller_kind": "mcp"}));
    let subscribed = late.call("lil/subscribe", beyond.clone());
    assert!(subscribed.get("result").is_some(), "{subscribed}");
    plain(
        &snapshot(&mut || late.next_event(Duration::from_secs(10))),
        "the snapshot",
    );
    drop(late);
    let subscribed = app.call("lil/subscribe", beyond);
    assert!(subscribed.get("result").is_some(), "{subscribed}");
    let shown = snapshot(&mut || app.next_event(Duration::from_secs(10)));
    assert_eq!(
        shown["error"]["message"],
        format!("{line} Details below."),
        "{shown}"
    );
    assert_eq!(shown["error"]["detail"]["text"], "it broke", "{shown}");
    drop(app);
    fx.stop();
}
