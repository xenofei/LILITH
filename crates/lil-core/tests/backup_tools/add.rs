//! `backup.destination_add`: the first drive and the next, an add that fails or can't be answered,
//! its undo and its key, and a caller that left before the answer.

use super::*;

/// The first drive: its confirmation's facts, its answer with the recovery sheet once, the
/// repository and marker on the drive, `backup_changed`; then that neither the password nor the
/// sheet's words are in any log line, event, answer kept for a retry, confirmation or job
/// record, or any file the suite keeps (its state databases included): only in the password's
/// entry.
#[test] // spec: OPS-050, OPS-078, CORE-109
fn the_first_drive_gives_the_sheet_once_and_nothing_keeps_the_password() {
    let logs = captured();
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();

    let before = status(&mut app);
    assert_eq!(before["state"], "none", "{before}");
    assert_eq!(
        before["line"],
        "No backups yet: your work exists only on this disk"
    );
    assert_eq!(before["destinations"], json!([]), "{before}");
    assert_eq!(before["running"], Value::Null, "{before}");
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    let drive = &listed["structured"]["candidates"][0];
    assert_eq!(drive["volume_guid"], GUID, "{listed}");
    assert_eq!(drive["label"], "BLUE");
    assert_eq!(drive["why_not"], Value::Null, "{listed}");

    // The confirmation's facts: the drive, the label it gets, a new password, a sheet to the
    // panel.
    let key = next_key();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let first = app.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(first["status"], "pending_confirmation", "{first}");
    let id = first["confirmation_id"].as_str().unwrap().to_string();
    let pending = app.call("app/confirmations.list", json!({"state": "pending"}));
    let facts = &pending["result"]["confirmations"][0]["facts"];
    assert_eq!(facts["volume_guid"], GUID, "{pending}");
    assert_eq!(facts["label"], "BLUE");
    assert_eq!(facts["new_password"], true);
    assert_eq!(facts["sheet_to"], "panel");
    let answered = app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
    let added = app.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(added["status"], "ok", "{added}");
    shown(&mut app, &added);
    let out = &added["structured"];
    let dst = out["destination"]["id"].as_str().unwrap().to_string();
    assert!(dst.starts_with("dst_"), "{out}");
    assert_eq!(out["destination"]["label"], "BLUE");
    assert_eq!(out["destination"]["kind"], "drive");
    assert_eq!(out["destination"]["repo_id"], REPO_ID);
    assert_eq!(out["destination"]["volume_guid"], GUID);
    assert_eq!(
        out["destination"]["path"],
        format!("{BACKUPS_FOLDER}\\{REPO_ID}")
    );
    let grouped = out["recovery_sheet"]["password"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(grouped.len(), 52 + 12, "{grouped}");
    let text = out["recovery_sheet"]["text"].as_str().unwrap().to_string();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "LILITH backup recovery sheet");
    assert!(lines[1].starts_with("Made "), "{text}");
    assert_eq!(lines[2], format!("Password: {grouped}"));
    assert_eq!(lines.len(), 6, "{text}");

    // The password is the entry's, and the repository and marker are on the drive.
    let password = fx
        .shared
        .secrets
        .get(&entry(&dst))
        .unwrap()
        .expect("the entry");
    assert_eq!(password.expose(), grouped.replace(' ', ""));
    let repo = fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID);
    let marker: Value =
        serde_json::from_slice(&std::fs::read(repo.join(MARKER_FILE)).unwrap()).unwrap();
    assert_eq!(marker["id"], dst.as_str());
    assert_eq!(marker["repo_id"], REPO_ID);
    let left: Vec<_> = std::fs::read_dir(fx.drive.root.join(BACKUPS_FOLDER))
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(left, vec![std::ffi::OsString::from(REPO_ID)]);
    let changed = next_change(&mut app, &mut seen);
    assert_eq!(changed["state"], "none", "{changed}");
    let after = status(&mut app);
    let one = &after["destinations"][0];
    assert_eq!(one["id"], dst.as_str(), "{after}");
    assert_eq!(one["seen"], true);
    assert_eq!(one["pending_copies"], 0);
    assert_eq!(one["monthly_cost"], Value::Null);
    assert_eq!(one["protection"], "this PC");

    // A retry with the key gets the stored answer: no sheet.
    let replay = app.tool("backup.destination_add", args, Some(&key));
    assert_eq!(replay["status"], "ok", "{replay}");
    assert_eq!(
        replay["structured"]["recovery_sheet"],
        Value::Null,
        "{replay}"
    );
    assert_eq!(replay["structured"]["destination"], out["destination"]);

    // Nothing keeps the password or the sheet but the entry.
    let words = [
        password.expose().to_string(),
        grouped.clone(),
        lines[2].to_string(),
    ];
    let history = app.call("app/confirmations.list", json!({"state": "history"}));
    let jobs = app.tool("jobs.list", json!({}), None);
    drop(app);
    fx.stop();
    let lines = logs.0.lock().unwrap().clone();
    assert!(
        lines
            .iter()
            .any(|l| l.contains("a backup drive was added") && l.contains(dst.as_str())),
        "the capture holds the add's own log line"
    );
    for line in &lines {
        for w in &words {
            assert!(
                !line.contains(w.as_str()),
                "a log line holds a secret: {line}"
            );
        }
    }
    for text in seen
        .iter()
        .chain([&history, &jobs, &replay])
        .map(Value::to_string)
    {
        for w in &words {
            assert!(!text.contains(w.as_str()), "a secret in {text}");
        }
    }
    let mut files = Vec::new();
    files_under(fx.env.root(), &mut files);
    assert!(
        files.iter().any(|(p, _)| p.ends_with("state.db")),
        "the search covers the state databases"
    );
    for (path, bytes) in &files {
        for w in &words {
            assert!(!contains(bytes, w), "{} holds a secret", path.display());
        }
    }
}

/// What goes wrong beside a call reaches Diagnostics: a backup drive's entry in `suite.toml`
/// that isn't valid is one finding at the file, however often the drives are read.
#[test] // spec: QA-106, OPS-084
fn an_invalid_drive_entry_is_one_finding() {
    let mut fx = Fx::new();
    fx.env
        .suite_toml_set("[backup.destinations.dst_broken]\nkind = \"drive\"\n");
    let mut app = fx.app();
    for _ in 0..3 {
        let listed = app.tool("backup.destinations", json!({}), None);
        assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    }
    let found = app.tool("diagnostics.findings", json!({}), None);
    let found: Vec<_> = found["structured"]["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .filter(|f| f["code"] == "store.file_unusable")
        .map(|f| (f["place"].clone(), f["occurrences"].clone()))
        .collect();
    assert_eq!(found, [(json!("file:suite.toml"), json!(1))]);
    drop(app);
    fx.stop();
}

/// A failed `restic init` leaves nothing: no folder on the drive, no record, no entry.
#[test] // spec: OPS-078
fn a_failed_add_is_undone() {
    let mut fx = Fx::new();
    fx.drive.script(&[row(&["init"], &[], 1)]);
    let mut app = fx.app();
    let (failed, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID, "label": "Blue drive"}),
    );
    assert_eq!(failed["status"], "error", "{failed}");
    assert_eq!(failed["error"]["code"], "backup.tool", "{failed}");
    assert!(!fx.drive.root.join(BACKUPS_FOLDER).exists());
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    assert!(fx.store.saved.lock().unwrap().is_empty(), "no entry saved");

    // A folder that was there stays, empty or not, with what it holds.
    lil_core::store::fsops::ensure_dir(&fx.drive.root.join(BACKUPS_FOLDER)).unwrap();
    let (failed, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID}),
    );
    assert_eq!(failed["error"]["code"], "backup.tool", "{failed}");
    assert!(fx.drive.root.join(BACKUPS_FOLDER).is_dir());
    write_file(
        &fx.drive.root.join(BACKUPS_FOLDER).join("other").join("x"),
        b"kept",
    );
    let (failed, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID}),
    );
    assert_eq!(failed["error"]["code"], "backup.tool", "{failed}");
    let left: Vec<_> = std::fs::read_dir(fx.drive.root.join(BACKUPS_FOLDER))
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(left, vec![std::ffi::OsString::from("other")]);
    drop(app);
    fx.stop();
}

/// The names in `folder`.
fn names_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// The later failures undo the earlier steps: a `suite.toml` that can't be written removes the
/// new repository folder and saves no entry; an entry that can't be saved removes the record
/// and the folder; a folder already named for the new repository id is never touched.
#[test] // spec: OPS-078
fn each_later_failure_of_an_add_undoes_the_earlier_steps() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let backups = fx.drive.root.join(BACKUPS_FOLDER);

    // The record can't be saved.
    fx.toml_fails.store(true, Ordering::SeqCst);
    let (failed, _) = approved(&mut app, "backup.destination_add", args.clone());
    assert_eq!(failed["status"], "error", "{failed}");
    fx.toml_fails.store(false, Ordering::SeqCst);
    assert!(!backups.exists(), "the repository folder went");
    assert!(fx.store.saved.lock().unwrap().is_empty(), "no entry saved");

    // The entry can't be saved.
    fx.store.refuse_set.store(true, Ordering::SeqCst);
    let (failed, _) = approved(&mut app, "backup.destination_add", args.clone());
    assert_eq!(failed["error"]["code"], "store.io", "{failed}");
    fx.store.refuse_set.store(false, Ordering::SeqCst);
    assert!(!backups.exists(), "the repository folder went");
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");

    // A folder with the repository id's name is there already: the rename fails, and that
    // folder keeps what it holds.
    write_file(&backups.join(REPO_ID).join("config"), b"another repository");
    let (failed, _) = approved(&mut app, "backup.destination_add", args);
    assert_eq!(failed["status"], "error", "{failed}");
    assert_eq!(names_in(&backups), vec![REPO_ID.to_string()]);
    assert_eq!(names_in(&backups.join(REPO_ID)), vec!["config".to_string()]);
    assert_eq!(
        std::fs::read(backups.join(REPO_ID).join("config")).unwrap(),
        b"another repository"
    );
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    assert!(fx.store.saved.lock().unwrap().is_empty(), "no entry saved");
    drop(app);
    fx.stop();
}

/// Two adds at once, from the app and from `lil`: the app's waits in `restic init` while the
/// cli's, told it makes the password too, is refused once approved: the app's holds the new
/// password, and nothing is added till its sheet is acknowledged. Once the
/// app's stands, the cli's adds its drive normally: one password covers both destinations, and
/// only one add gives a recovery sheet (Appendix L "The password", "The recovery sheet").
#[test] // spec: OPS-050
fn two_adds_at_once_make_one_password() {
    let mut fx = Fx::new();
    let release = fx.env.root().join("release-init");
    fx.drive.script(&[held_init(&release)]);
    let mut app = fx.app();
    let mut cli = fx.panel();
    // Both asked and approved before either runs: each was told it makes the password.
    let first_args = json!({"kind": "drive", "volume_guid": GUID});
    let second_args = json!({"kind": "drive", "volume_guid": GUID2});
    let (app_key, cli_key) = (next_key(), next_key());
    for (pending, key) in [
        (
            app.tool("backup.destination_add", first_args.clone(), Some(&app_key)),
            &app_key,
        ),
        (
            cli.tool(
                "backup.destination_add",
                second_args.clone(),
                Some(&cli_key),
            ),
            &cli_key,
        ),
    ] {
        assert_eq!(
            pending["status"], "pending_confirmation",
            "{key}: {pending}"
        );
        let id = pending["confirmation_id"].as_str().unwrap();
        let listed = app.call("app/confirmations.list", json!({"state": "pending"}));
        let facts = listed["result"]["confirmations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .map(|c| c["facts"].clone())
            .unwrap();
        assert_eq!(facts["new_password"], true, "{facts}");
        let answered = app.call(
            "app/confirmation.answer",
            json!({"confirmation_id": id, "answer": "approve"}),
        );
        assert_eq!(answered["result"]["status"], "ok", "{answered}");
    }
    let (by_app, refused) = std::thread::scope(|scope| {
        // The app shows the sheet its answer has.
        let from_app = scope.spawn(|| {
            let added = app.tool("backup.destination_add", first_args, Some(&app_key));
            settle(&mut app, &added);
            added
        });
        wait_until("the app's add is in restic init", || {
            restic_calls(&fx.drive, "init") == 1
        });
        // The app's add holds the new password: the cli's, approved, is refused at once when
        // its checks run again, before it reads a volume or waits for the lock.
        let listed = fx.drive.volume_calls.load(Ordering::SeqCst);
        let refused = cli.tool(
            "backup.destination_add",
            second_args.clone(),
            Some(&cli_key),
        );
        assert_eq!(fx.drive.volume_calls.load(Ordering::SeqCst), listed);
        write_file(&release, b"");
        (from_app.join().unwrap(), refused)
    });
    assert_eq!(by_app["status"], "ok", "{by_app}");
    // Past its approval, the cli's add finds the app's holding the password: refused, nothing
    // made.
    assert_eq!(refused["error"]["code"], "backup.busy", "{refused}");
    assert_eq!(refused["error"]["message"], SHEET_WAITING, "{refused}");
    assert_owner_words("an add while another waits for its sheet", SHEET_WAITING);
    // Once the app's stands, the cli's adds its drive with the same password, and no sheet.
    let again = next_key();
    approve_from(&mut app, &mut cli, &second_args, &again);
    let by_cli = cli.tool("backup.destination_add", second_args, Some(&again));
    assert_eq!(by_cli["status"], "ok", "{by_cli}");
    let sheets: Vec<&Value> = [&by_app, &by_cli]
        .into_iter()
        .filter(|a| !a["structured"]["recovery_sheet"].is_null())
        .collect();
    assert_eq!(sheets.len(), 1, "one sheet: {by_app} {by_cli}");
    assert!(
        by_app["structured"]["recovery_sheet"].is_object(),
        "{by_app}"
    );
    let shown = sheets[0]["structured"]["recovery_sheet"]["password"]
        .as_str()
        .unwrap()
        .replace(' ', "");
    for added in [&by_app, &by_cli] {
        let id = added["structured"]["destination"]["id"].as_str().unwrap();
        let password = fx
            .shared
            .secrets
            .get(&entry(id))
            .unwrap()
            .expect("the entry");
        assert_eq!(password.expose(), shown, "{id} has the one password");
    }
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(
        listed["structured"]["destinations"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "{listed}"
    );
    drop((app, cli));
    fx.stop();
}

/// `lil` (a `cli` caller, which an agent's shell may be) can't add a drive: `caller.not_allowed`
/// pointing to the Backups panel, before any confirmation is asked, and it can't acknowledge a
/// sheet. The panel adds one, its sheet to the panel; the remove asks with the destination's id
/// and label, forgets the record and the entry, keeps the backups and sends `backup_changed`.
#[test] // spec: OPS-078, CORE-109
fn lil_cant_add_a_drive_the_panel_does_and_a_remove_keeps_the_backups() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();
    let args = json!({"kind": "drive", "volume_guid": GUID, "label": "Blue drive"});
    let mut lil = fx.cli();
    let refused = lil.tool("backup.destination_add", args.clone(), Some(&next_key()));
    assert_eq!(refused["error"]["code"], "caller.not_allowed", "{refused}");
    assert_eq!(refused["error"]["message"], ADD_IN_PANEL, "{refused}");
    assert_owner_words("lil's add", ADD_IN_PANEL);
    let none = app.call("app/confirmations.list", json!({"state": "pending"}));
    assert_eq!(
        none["result"]["confirmations"],
        json!([]),
        "no card: {none}"
    );
    let acknowledged = lil.call("backup/sheet_shown", json!({"destination": "dst_00000001"}));
    assert_eq!(
        acknowledged["result"]["error"]["code"], "caller.not_allowed",
        "{acknowledged}"
    );
    drop(lil);

    let mut cli = fx.panel();
    let key = next_key();
    let first = cli.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(first["status"], "pending_confirmation", "{first}");
    let id = first["confirmation_id"].as_str().unwrap();
    let pending = app.call("app/confirmations.list", json!({"state": "pending"}));
    assert_eq!(
        pending["result"]["confirmations"][0]["facts"]["sheet_to"], "panel",
        "{pending}"
    );
    let answered = app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
    let added = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(added["status"], "ok", "{added}");
    assert!(added["structured"]["recovery_sheet"]["text"].is_string());
    shown(&mut cli, &added);
    let dst = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(added["structured"]["destination"]["label"], "Blue drive");
    next_change(&mut app, &mut seen);

    let key = next_key();
    let first = app.tool("backup.destination_remove", json!({"id": dst}), Some(&key));
    let id = first["confirmation_id"].as_str().unwrap().to_string();
    let pending = app.call("app/confirmations.list", json!({"state": "pending"}));
    assert_eq!(
        pending["result"]["confirmations"][0]["facts"],
        json!({"id": dst, "label": "Blue drive"}),
        "{pending}"
    );
    app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    let removed = app.tool("backup.destination_remove", json!({"id": dst}), Some(&key));
    assert_eq!(removed["structured"], json!({"id": dst}), "{removed}");
    let changed = next_change(&mut app, &mut seen);
    assert_eq!(changed["state"], "none", "{changed}");
    assert!(fx.shared.secrets.get(&entry(&dst)).unwrap().is_none());
    assert!(
        fx.drive
            .root
            .join(BACKUPS_FOLDER)
            .join(REPO_ID)
            .join(MARKER_FILE)
            .exists()
    );
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    let run = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(run["error"]["code"], "backup.no_destination", "{run}");
    drop((app, cli));
    fx.stop();
}

/// Makes every state database refuse to finish the idempotency row of `key`, as a full disk or
/// a failing database would: the call runs, and its answer can't be stored. `false`: stops
/// refusing.
fn refuse_to_store(env: &TestEnv, key: &str, refuse: bool) {
    let mut files = Vec::new();
    files_under(env.root(), &mut files);
    let mut armed = 0;
    for (path, _) in files.iter().filter(|(p, _)| p.ends_with("state.db")) {
        let db = rusqlite::Connection::open(path).unwrap();
        db.busy_timeout(DEADLINE).unwrap();
        let has_table: bool = db
            .query_row(
                "SELECT count(*) > 0 FROM sqlite_master WHERE name = 'idempotency'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        if has_table && !refuse {
            db.execute_batch(&format!("DROP TRIGGER \"refuse {key}\";"))
                .unwrap();
            armed += 1;
        } else if has_table {
            db.execute_batch(&format!(
                "CREATE TRIGGER \"refuse {key}\" BEFORE UPDATE ON idempotency \
                 WHEN NEW.key = '{key}' AND NEW.state = 'done' \
                 BEGIN SELECT RAISE(ABORT, 'the test refuses to store this outcome'); END;"
            ))
            .unwrap();
            armed += 1;
        }
    }
    assert!(armed > 0, "no state database to arm");
}

/// An add that made the password, whose answer can't be stored, would leave a password whose
/// recovery sheet nobody saw: it is undone (no record, no folder, no entry) and the caller is
/// told to add the drive again, with no sheet. An add that took the existing password made no
/// sheet: it is kept, and the answer is the usual "ran but not saved".
#[test] // spec: OPS-050
fn an_add_whose_sheet_cant_be_kept_is_undone() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    let pending = app.tool("backup.destination_add", args.clone(), Some(&key));
    let id = pending["confirmation_id"].as_str().unwrap().to_string();
    let answered = app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
    refuse_to_store(&fx.env, &key, true);
    let out = app.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(out["status"], "error", "{out}");
    assert_eq!(out["error"]["code"], "state.unavailable", "{out}");
    assert_eq!(
        out["error"]["message"],
        "Nothing was added. Add BLUE as a backup drive again."
    );
    assert!(out.get("structured").is_none(), "no sheet: {out}");
    assert!(!out.to_string().contains("recovery"), "{out}");
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    assert!(
        !fx.drive.root.join(BACKUPS_FOLDER).exists(),
        "no folder left"
    );
    let saved = fx.store.saved.lock().unwrap().clone();
    assert_eq!(saved.len(), 1, "the add had saved its entry: {saved:?}");
    let dst = saved[0].rsplit('/').next().unwrap().to_string();
    assert!(
        fx.shared.secrets.get(&entry(&dst)).unwrap().is_none(),
        "no entry left"
    );

    // The key was released: a retry with it, stored this time, adds the drive as a new call.
    refuse_to_store(&fx.env, &key, false);
    let again = app.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(again["status"], "pending_confirmation", "{again}");
    let id = again["confirmation_id"].as_str().unwrap().to_string();
    app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    let first = app.tool("backup.destination_add", args, Some(&key));
    assert_eq!(first["status"], "ok", "{first}");
    assert!(first["structured"]["recovery_sheet"].is_object(), "{first}");
    shown(&mut app, &first);

    // A second drive whose answer can't be stored: it took the first's password, so it is
    // kept.
    let args = json!({"kind": "drive", "volume_guid": GUID2});
    let key = next_key();
    let pending = app.tool("backup.destination_add", args.clone(), Some(&key));
    let id = pending["confirmation_id"].as_str().unwrap().to_string();
    app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    refuse_to_store(&fx.env, &key, true);
    let out = app.tool("backup.destination_add", args, Some(&key));
    assert_eq!(out["error"]["code"], "state.unavailable", "{out}");
    assert_eq!(out["error"]["data"]["ran"], true, "{out}");
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(
        listed["structured"]["destinations"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "{listed}"
    );
    drop(app);
    fx.stop();
}

/// While an add that made the password waits for its answer to be stored, another call of
/// `backup.destination_add` (a fresh ask from you, an agent's refused add) ends without
/// touching it: when that answer then can't be stored, the add is still the one undone, and its
/// caller is told so.
#[tokio::test(flavor = "multi_thread")] // spec: OPS-050
async fn other_adds_meanwhile_leave_an_unsaved_add_alone() {
    let _turn = ONE.lock().await;
    let env = TestEnv::new();
    let drive = Drive::new(&env);
    let release = env.root().join("release-init");
    drive.script(&[held_init(&release)]);
    let bare = Bare::new(&env, &drive);
    let you = session(CallerKind::Ui("test".into()));
    let agent = session(CallerKind::Mcp);
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let other = json!({"kind": "drive", "volume_guid": GUID2});
    let key = next_key();
    let asked = bare
        .call(&you, "backup.destination_add", args.clone(), Some(&key))
        .await;
    bare.approve(&you, &asked).await;
    refuse_to_store(&env, &key, true);

    let add = bare.call(&you, "backup.destination_add", args, Some(&key));
    let meanwhile = async {
        let log = drive.clone();
        tokio::task::spawn_blocking(move || {
            wait_until("the add is in restic init", || {
                restic_calls(&log, "init") == 1
            });
        })
        .await
        .unwrap();
        // The add's next listing of the volumes is its `backup_changed`, after its body.
        drive.hold.arm();
        write_file(&release, b"");
        let hold = drive.hold.clone();
        tokio::task::spawn_blocking(move || hold.wait_holding())
            .await
            .unwrap();
        let asked = bare
            .call(
                &you,
                "backup.destination_add",
                other.clone(),
                Some(&next_key()),
            )
            .await;
        assert!(
            matches!(asked, Outcome::PendingConfirmation(_)),
            "{asked:?}"
        );
        let refused = bare
            .call(&agent, "backup.destination_add", other, Some(&next_key()))
            .await;
        assert_eq!(code(&refused).0, "caller.not_allowed");
        drive.hold.release();
    };
    let (added, ()) = tokio::join!(add, meanwhile);
    assert_eq!(
        code(&added),
        (
            "state.unavailable".to_string(),
            "Nothing was added. Add BLUE as a backup drive again.".to_string()
        )
    );
    let listed = bare
        .call(&you, "backup.destinations", json!({}), None)
        .await;
    let Outcome::Ok(listed) = listed else {
        panic!("{listed:?}")
    };
    assert_eq!(listed.structured["destinations"], json!([]));
    assert!(!drive.root.join(BACKUPS_FOLDER).exists(), "no folder left");
    let saved = bare.store.saved.lock().unwrap().clone();
    assert_eq!(saved.len(), 1, "the add had saved its entry: {saved:?}");
    assert!(
        bare.store.get(&saved[0]).unwrap().is_none(),
        "no entry left"
    );
}

/// An add with no idempotency key (the dispatcher refuses a write without one first; the tool
/// is reached here directly) is refused before it takes the lock or writes anything: an add
/// with a key runs right after it.
#[tokio::test(flavor = "multi_thread")] // spec: OPS-050
async fn an_add_without_a_key_is_refused_before_it_starts() {
    let _turn = ONE.lock().await;
    let env = TestEnv::new();
    let drive = Drive::new(&env);
    let bare = Bare::new(&env, &drive);
    let mut reg = Registry::new();
    register_backup_tools(&mut reg, &bare.backups);
    reg.seal();
    let ctx = common::ctx(&env, CallerKind::Ui("test".into()), &bare.events);
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let refused = common::call(&reg, &ctx, "backup.destination_add", args.clone())
        .await
        .unwrap_err();
    assert_eq!(refused.code, "idempotency.key_required", "{refused:?}");
    assert!(!drive.root.join(BACKUPS_FOLDER).exists());
    assert_eq!(restic_calls(&drive, "init"), 0);
    let you = session(CallerKind::Ui("test".into()));
    let key = next_key();
    let asked = bare
        .call(&you, "backup.destination_add", args.clone(), Some(&key))
        .await;
    bare.approve(&you, &asked).await;
    let added = tokio::time::timeout(
        DEADLINE,
        bare.call(&you, "backup.destination_add", args, Some(&key)),
    )
    .await
    .expect("the add isn't kept waiting");
    let Outcome::Ok(added) = added else {
        panic!("{added:?}")
    };
    assert!(added.structured["recovery_sheet"].is_object());
}

/// An add whose answer was cut (too large to send whole) lost its sheet: it is undone, and its
/// stored answer goes with it, so its key runs again as a new call rather than replaying an
/// `ok` for a drive that is no destination.
#[test] // spec: OPS-050
fn an_add_whose_answer_was_cut_is_undone_and_its_key_runs_again() {
    let mut fx = Fx::new();
    let cut = Arc::new(AtomicBool::new(false));
    {
        let cut = cut.clone();
        fx.fp.on(
            "tools.result_too_large",
            Box::new(move || {
                if cut.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test cuts the answer"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    let pending = app.tool("backup.destination_add", args.clone(), Some(&key));
    let id = pending["confirmation_id"].as_str().unwrap().to_string();
    app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    cut.store(true, Ordering::SeqCst);
    let out = app.tool("backup.destination_add", args.clone(), Some(&key));
    cut.store(false, Ordering::SeqCst);
    assert_eq!(out["error"]["code"], "state.unavailable", "{out}");
    assert_eq!(
        out["error"]["message"],
        "Nothing was added. Add BLUE as a backup drive again."
    );
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    assert!(
        !fx.drive.root.join(BACKUPS_FOLDER).exists(),
        "no folder left"
    );
    let again = app.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(again["status"], "pending_confirmation", "{again}");
    let id = again["confirmation_id"].as_str().unwrap().to_string();
    app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    let added = app.tool("backup.destination_add", args, Some(&key));
    assert_eq!(added["status"], "ok", "{added}");
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    drop(app);
    fx.stop();
}

/// A call that panics after its add made the password, before the dispatcher's hook: the add
/// is undone by the drop of what it held, its key is released, and the lock goes once that is
/// done, so the same drive is added again within the deadline.
#[test] // spec: OPS-050
fn a_call_that_ends_before_its_hook_still_undoes_its_add() {
    let mut fx = Fx::new();
    let panics = Arc::new(AtomicBool::new(false));
    {
        let panics = panics.clone();
        fx.fp.on(
            "tools.before_finished",
            Box::new(move || {
                assert!(
                    !panics.swap(false, Ordering::SeqCst),
                    "the test panics before the finished hook"
                );
                Ok(())
            }),
        );
    }
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    let pending = app.tool("backup.destination_add", args.clone(), Some(&key));
    let id = pending["confirmation_id"].as_str().unwrap().to_string();
    app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    panics.store(true, Ordering::SeqCst);
    let out = app.call(
        "tools/call",
        json!({"name": "backup.destination_add", "arguments": args, "idempotency_key": key}),
    );
    assert_eq!(out["result"]["error"]["code"], "core.bug", "{out}");
    assert!(!out.to_string().contains("recovery"), "{out}");
    let (done, heard) = std::sync::mpsc::channel();
    let (env, root) = (fx.env.env.clone(), fx.drive.root.clone());
    std::thread::spawn(move || {
        // The undo's end, not the list (a new password's drive is hidden till its answer is
        // settled): its record and its folder gone; then an ask, refused only while the undo
        // lets go of the drive.
        wait_until("the add is undone", || {
            lil_core::backup::records::load(&env).unwrap().is_empty()
                && !root.join(BACKUPS_FOLDER).exists()
        });
        let again = asked_once_undone(&mut app, &args, &key);
        let id = again["confirmation_id"].as_str().unwrap().to_string();
        app.call(
            "app/confirmation.answer",
            json!({"confirmation_id": id, "answer": "approve"}),
        );
        let added = app.tool("backup.destination_add", args, Some(&key));
        let _ = done.send((added, app));
    });
    let (added, app) = heard
        .recv_timeout(DEADLINE)
        .expect("the add after the panic isn't kept waiting");
    assert_eq!(added["status"], "ok", "{added}");
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    drop(app);
    fx.stop();
}

/// A call that panics after its add made the password, held before its stored row is released:
/// a retry with its key is refused, never answered with the stored `ok` of an add being undone,
/// and an add of the same drive with another key is refused in the same words, not as a drive
/// that holds a destination; once the undo is done, the drive is added again.
#[test] // spec: OPS-050
fn an_add_being_undone_is_never_replayed_and_its_drive_waits() {
    let mut fx = Fx::new();
    let (panics, holding) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(true)),
    );
    {
        let panics = panics.clone();
        fx.fp.on(
            "tools.before_finished",
            Box::new(move || {
                assert!(
                    !panics.swap(false, Ordering::SeqCst),
                    "the test panics before the finished hook"
                );
                Ok(())
            }),
        );
        let holding = holding.clone();
        fx.fp.on(
            "tools.before_unsettled_release",
            Box::new(move || {
                if holding.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test holds the release"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    let pending = app.tool("backup.destination_add", args.clone(), Some(&key));
    let id = pending["confirmation_id"].as_str().unwrap().to_string();
    app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    panics.store(true, Ordering::SeqCst);
    let out = app.call(
        "tools/call",
        json!({"name": "backup.destination_add", "arguments": args, "idempotency_key": key}),
    );
    assert_eq!(out["result"]["error"]["code"], "core.bug", "{out}");
    // Held: the add's `ok` is still stored for its key, and its record is still there.
    assert_eq!(
        lil_core::backup::records::load(&fx.env.env).unwrap().len(),
        1
    );
    let replay = app.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(replay["error"]["code"], "backup.busy", "{replay}");
    assert_eq!(replay["error"]["message"], ADD_UNDOING, "{replay}");
    assert_owner_words("the retry of an add being undone", ADD_UNDOING);
    let other = app.tool("backup.destination_add", args.clone(), Some(&next_key()));
    assert_eq!(other["error"]["code"], "backup.busy", "{other}");
    assert_eq!(other["error"]["message"], ADD_UNDOING, "{other}");
    assert_eq!(
        lil_core::backup::records::load(&fx.env.env).unwrap().len(),
        1,
        "the undo is still held"
    );
    holding.store(false, Ordering::SeqCst);
    wait_until("the add is undone", || {
        lil_core::backup::records::load(&fx.env.env)
            .unwrap()
            .is_empty()
            && !fx.drive.root.join(BACKUPS_FOLDER).exists()
    });
    let again = asked_once_undone(&mut app, &args, &key);
    let id = again["confirmation_id"].as_str().unwrap().to_string();
    app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    let added = app.tool("backup.destination_add", args, Some(&key));
    assert_eq!(added["status"], "ok", "{added}");
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    drop(app);
    fx.stop();
}

/// A call that panics before its add's hook, whose key can't be released: the add is undone,
/// and a retry with the key is refused (never its stored `ok`) till a start releases the key
/// and drops the add's mark, recorded as removed, without touching the drive.
#[test] // spec: OPS-050
fn an_undone_adds_key_that_cant_be_released_stays_refused() {
    let mut fx = Fx::new();
    let (panics, kept) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(true)),
    );
    {
        let panics = panics.clone();
        fx.fp.on(
            "tools.before_finished",
            Box::new(move || {
                assert!(
                    !panics.swap(false, Ordering::SeqCst),
                    "the test panics before the finished hook"
                );
                Ok(())
            }),
        );
        let kept = kept.clone();
        fx.fp.on(
            "tools.row_release",
            Box::new(move || {
                if kept.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test fails the release"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    let pending = app.tool("backup.destination_add", args.clone(), Some(&key));
    let confirmation = pending["confirmation_id"].as_str().unwrap().to_string();
    app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": confirmation, "answer": "approve"}),
    );
    panics.store(true, Ordering::SeqCst);
    let out = app.call(
        "tools/call",
        json!({"name": "backup.destination_add", "arguments": args, "idempotency_key": key}),
    );
    assert_eq!(out["result"]["error"]["code"], "core.bug", "{out}");
    let id = fx.store.saved.lock().unwrap()[0].clone();
    let mut retry = Value::Null;
    wait_until("the undo keeps the key refused", || {
        retry = app.tool("backup.destination_add", args.clone(), Some(&key));
        if retry["error"]["code"] == "state.unavailable" {
            return true;
        }
        assert_eq!(retry["error"]["message"], ADD_UNDOING, "{retry}");
        false
    });
    let message = retry["error"]["message"].as_str().unwrap();
    assert_eq!(
        message,
        "Nothing was added. Add BLUE as a backup drive again."
    );
    assert_owner_words("the retry of an undone add whose key stays", message);
    assert!(
        lil_core::backup::records::load(&fx.env.env)
            .unwrap()
            .is_empty()
    );
    assert!(!fx.drive.root.join(BACKUPS_FOLDER).exists());
    let mark = id.trim_start_matches(&*entry(""));
    assert_eq!(unseen_removed(&fx.env), [(mark.to_string(), true)]);
    assert_eq!(unseen_released(&fx.env), [(mark.to_string(), false)]);
    drop(app);
    fx.stop();
    kept.store(false, Ordering::SeqCst);
    fx.start();
    wait_unmarked(&fx.env);
    let mut app = fx.app();
    let again = app.tool("backup.destination_add", args, Some(&key));
    assert_eq!(again["status"], "pending_confirmation", "{again}");
    drop(app);
    fx.stop();
}

/// A retry with an add's key while the add waits to know its answer reached the app, and then
/// for its sheet's acknowledgement: refused in plain words, never its stored `ok`, till the add
/// stands; then it replays the stored answer, which holds no sheet.
#[test] // spec: OPS-050
fn a_retry_while_an_adds_answer_is_unsettled_is_refused() {
    let mut fx = Fx::new();
    let (holding, reached) = (
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(false)),
    );
    {
        let (holding, reached) = (holding.clone(), reached.clone());
        fx.fp.on(
            "backup.before_delivery_wait",
            Box::new(move || {
                reached.store(true, Ordering::SeqCst);
                if holding.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test holds the add"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    let added = add_approved(&mut app, &args, &key);
    assert_eq!(added["status"], "ok", "{added}");
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    wait_until("the add waits for its delivery", || {
        reached.load(Ordering::SeqCst)
    });
    let retry = app.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(retry["error"]["code"], "backup.busy", "{retry}");
    assert_eq!(retry["error"]["message"], ADD_SETTLING, "{retry}");
    assert_owner_words("the retry of an add not settled yet", ADD_SETTLING);
    holding.store(false, Ordering::SeqCst);
    // In the pipe, it waits for the sheet's acknowledgement: still refused.
    let retry = app.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(retry["error"]["message"], ADD_SETTLING, "{retry}");
    shown(&mut app, &added);
    let mut replayed = Value::Null;
    wait_until("the add stands", || {
        replayed = app.tool("backup.destination_add", args.clone(), Some(&key));
        if replayed["status"] == "ok" {
            return true;
        }
        assert_eq!(replayed["error"]["message"], ADD_SETTLING, "{replayed}");
        false
    });
    assert_eq!(
        replayed["structured"]["recovery_sheet"],
        Value::Null,
        "{replayed}"
    );
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    drop(app);
    fx.stop();
}

/// A fault in an add's hook after it took the add, before its sheet is acknowledged (here, a
/// panic before it waits for its delivery): the add is still undone, its key first, so the
/// same key adds the drive again.
#[test] // spec: OPS-050
fn a_fault_while_an_add_is_settled_still_undoes_it() {
    let mut fx = Fx::new();
    let panics = Arc::new(AtomicBool::new(true));
    {
        let panics = panics.clone();
        fx.fp.on(
            "backup.before_delivery_wait",
            Box::new(move || {
                assert!(
                    !panics.swap(false, Ordering::SeqCst),
                    "the test panics while the add is settled"
                );
                Ok(())
            }),
        );
    }
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    let added = add_approved(&mut app, &args, &key);
    assert_eq!(added["status"], "ok", "{added}");
    wait_until("the add is undone", || {
        lil_core::backup::records::load(&fx.env.env)
            .unwrap()
            .is_empty()
            && !fx.drive.root.join(BACKUPS_FOLDER).exists()
    });
    wait_unmarked(&fx.env);
    let again = asked_once_undone(&mut app, &args, &key);
    assert_eq!(again["status"], "pending_confirmation", "{again}");
    drop(app);
    fx.stop();
}

/// A fault in an add's hook once the app acknowledged its sheet (here, a panic before the add
/// lets go of its lock): the sheet was seen, so the add stands and the drive is listed.
#[test] // spec: OPS-050
fn a_fault_after_the_sheet_was_seen_keeps_the_add() {
    let mut fx = Fx::new();
    let panics = Arc::new(AtomicBool::new(true));
    {
        let panics = panics.clone();
        fx.fp.on(
            "backup.before_unseen_clear",
            Box::new(move || {
                assert!(
                    !panics.swap(false, Ordering::SeqCst),
                    "the test panics before the drive is listed"
                );
                Ok(())
            }),
        );
    }
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    let added = add_approved(&mut app, &args, &key);
    assert_eq!(added["status"], "ok", "{added}");
    shown(&mut app, &added);
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_until("the drive is listed", || {
        let listed = app.tool("backup.destinations", json!({}), None);
        listed["structured"]["destinations"]
            .as_array()
            .is_some_and(|all| {
                all.iter()
                    .any(|d| d["id"] == id.as_str() && d["checking"] == false)
            })
    });
    wait_unmarked(&fx.env);
    assert!(!panics.load(Ordering::SeqCst), "the fault happened");
    assert_eq!(
        lil_core::backup::records::load(&fx.env.env).unwrap().len(),
        1
    );
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    drop(app);
    fx.stop();
}

/// An add that made the password, whose caller's connection closed before its answer: the
/// sheet reached nobody, so the add is undone (no record, folder or entry) and its key
/// released. The same key then adds the drive as a new call, from a caller that stays, and
/// that add stands: a later add, which waits for the lock the first holds until its answer
/// is delivered, finds it.
#[test] // spec: OPS-050
fn an_add_whose_caller_left_is_undone_and_its_key_runs_again() {
    let mut fx = Fx::new();
    let release = fx.env.root().join("release-init");
    fx.drive.script(&[held_init(&release)]);
    let mut app = fx.app();
    let mut gone = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut gone, &args, &key);
    send_add(&mut gone, &args, &key);
    wait_until("the add is in restic init", || {
        restic_calls(&fx.drive, "init") == 1
    });
    drop(gone);
    write_file(&release, b"");
    let (store, root) = (fx.store.clone(), fx.drive.root.clone());
    wait_until("the add is undone", || {
        let saved = store.saved.lock().unwrap().clone();
        let listed = app.tool("backup.destinations", json!({}), None);
        saved.len() == 1
            && store.get(&saved[0]).unwrap().is_none()
            && listed["structured"]["destinations"] == json!([])
            && !root.join(BACKUPS_FOLDER).exists()
    });

    let mut cli = fx.panel();
    approve_from(&mut app, &mut cli, &args, &key);
    let added = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(added["status"], "ok", "{added}");
    shown(&mut cli, &added);
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let second = json!({"kind": "drive", "volume_guid": GUID2});
    let second_key = next_key();
    approve_from(&mut app, &mut cli, &second, &second_key);
    let also = cli.tool("backup.destination_add", second, Some(&second_key));
    assert_eq!(also["status"], "ok", "{also}");
    assert!(also["structured"]["recovery_sheet"].is_null(), "{also}");
    let listed = app.tool("backup.destinations", json!({}), None);
    let ids: Vec<&str> = listed["structured"]["destinations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["id"].as_str().unwrap())
        .collect();
    assert!(
        ids.contains(&id.as_str()),
        "the delivered add stands: {listed}"
    );
    assert_eq!(ids.len(), 2, "{listed}");
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    drop(app);
    fx.stop();
}

/// An add that took the existing password made no sheet: when its caller's connection closes
/// before its answer, the add is kept, and its stored answer stays for its key.
#[test] // spec: OPS-050
fn an_add_that_took_the_password_is_kept_when_its_caller_left() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();
    let first = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    next_change(&mut app, &mut seen);
    let release = fx.env.root().join("release-init");
    fx.drive.script(&[held_init(&release)]);
    let mut gone = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID2});
    let key = next_key();
    approve_from(&mut app, &mut gone, &args, &key);
    send_add(&mut gone, &args, &key);
    wait_until("the add is in restic init", || {
        restic_calls(&fx.drive, "init") == 2
    });
    drop(gone);
    write_file(&release, b"");
    let added = next_change(&mut app, &mut seen);
    let second = added["destination"].as_str().unwrap().to_string();
    assert_ne!(second, first, "{added}");
    // A remove takes the lock an add holds while it settles: after it, any undo is done.
    let (removed, _) = approved(&mut app, "backup.destination_remove", json!({"id": first}));
    assert_eq!(removed["status"], "ok", "{removed}");
    let listed = app.tool("backup.destinations", json!({}), None);
    let ids: Vec<&str> = listed["structured"]["destinations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [second.as_str()], "{listed}");
    assert!(
        fx.store.get(&entry(&second)).unwrap().is_some(),
        "the kept add's entry"
    );
    assert!(
        fx.drive.root2.join(BACKUPS_FOLDER).exists(),
        "the kept add's folder"
    );
    let mut cli = fx.panel();
    let replayed = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(replayed["status"], "ok", "the stored answer: {replayed}");
    assert_eq!(
        replayed["structured"]["destination"]["id"],
        second.as_str(),
        "{replayed}"
    );
    drop(app);
    fx.stop();
}

/// A new password's answer that can't reach the pipe in time, its caller subscribed but not
/// reading and lines queued before the answer filling the pipe, counts as not delivered: the
/// connection closes without the answer, and the add is undone.
#[test] // spec: OPS-050
fn an_add_whose_answer_waits_behind_an_unread_backlog_is_undone() {
    let mut fx = Fx::new();
    fx.stop();
    fx.deliver_within = Some(Duration::from_secs(1));
    fx.start();
    let mut app = fx.app();
    let mut slow = fx.panel();
    let subscribed = slow.call("lil/subscribe", json!({"topics": ["backups"]}));
    assert!(subscribed["result"].is_object(), "{subscribed}");
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut slow, &args, &key);
    for id in 0..8 {
        let list = json!({"jsonrpc": "2.0", "id": id, "method": "tools/list", "params": {}});
        slow.send_line(&list.to_string());
    }
    send_add(&mut slow, &args, &key);
    let (store, root) = (fx.store.clone(), fx.drive.root.clone());
    wait_until("the add is undone", || {
        let saved = store.saved.lock().unwrap().clone();
        saved.len() == 1
            && store.get(&saved[0]).unwrap().is_none()
            && !root.join(BACKUPS_FOLDER).exists()
    });
    let mut ids = Vec::new();
    while let Some(line) = slow.read_line(Duration::from_secs(5)) {
        ids.push(serde_json::from_str::<Value>(&line).unwrap()["id"].clone());
    }
    assert!(
        !ids.contains(&json!(900)),
        "the answer is never written: {ids:?}"
    );
    assert!(slow.wait_closed(Duration::from_secs(5)));
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    drop(app);
    fx.stop();
}
