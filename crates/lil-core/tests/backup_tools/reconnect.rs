//! `lil backup reconnect`: `backup/reconnectable` and `backup/reconnect`.

use super::*;

/// A candidate says whether it holds LILITH backups no destination here names, as `lil backup
/// reconnect` would offer them: a plain drive doesn't, nor does a copy of a destination's own
/// folder (its marker names that destination); a repository no destination names does. It is
/// always there, and reading it changes nothing on the drive.
#[test] // spec: OPS-084, OPS-103
fn a_candidate_says_whether_it_holds_backups_no_destination_names() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    add_drive(&mut app);
    let plain = candidate(&mut app, GUID2);
    assert_eq!(plain["has_backups"], false, "{plain}");
    // A copy of the destination's own folder on the other drive.
    let marker = fx
        .drive
        .root
        .join(BACKUPS_FOLDER)
        .join(REPO_ID)
        .join(MARKER_FILE);
    let copy = fx
        .drive
        .root2
        .join(BACKUPS_FOLDER)
        .join(REPO_ID)
        .join(MARKER_FILE);
    write_file(&copy, &std::fs::read(&marker).unwrap());
    let copied = candidate(&mut app, GUID2);
    assert_eq!(copied["has_backups"], false, "{copied}");
    // A repository no destination here names.
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    let held = candidate(&mut app, GUID2);
    assert_eq!(held["has_backups"], true, "{held}");
    let mut cli = fx.cli();
    let found = reconnectable(&mut cli);
    assert_eq!(found["status"], "ok", "{found}");
    assert_eq!(found["drives"].as_array().unwrap().len(), 1, "{found}");
    // A drive that can't hold backups (a network drive) is never read for them: neither here
    // nor by lil backup reconnect, which offers it no more.
    fx.drive.fixed2.store(false, Ordering::SeqCst);
    let network = candidate(&mut app, GUID2);
    assert_eq!(network["why_not"], "not_fixed_or_removable", "{network}");
    assert_eq!(network["has_backups"], false, "{network}");
    let found = reconnectable(&mut cli);
    assert_eq!(found["status"], "ok", "{found}");
    assert!(
        found["drives"].as_array().is_none_or(Vec::is_empty),
        "{found}"
    );
    drop(cli);
    drop(app);
    fx.stop();
}

/// Two repositories on one volume are two entries, newest first, each with that volume; a
/// volume with none lists nothing. A non-interactive session, or one that doesn't share
/// `backups.v1`, is refused.
#[test] // spec: OPS-103, OPS-051
fn reconnectable_lists_each_repository_on_a_volume() {
    let mut fx = Fx::new();
    put_repository(&fx.drive.root, "aaaa1111", "2026-11-01T10:00:00Z");
    put_repository(&fx.drive.root, "bbbb2222", "2026-12-01T10:00:00Z");
    let mut cli = fx.cli();
    let found = reconnectable(&mut cli);
    assert_eq!(found["status"], "ok", "{found}");
    let root = fx.drive.root.display().to_string();
    assert_eq!(
        found["drives"],
        json!([
            {"volume_guid": GUID, "repo_id": "bbbb2222", "label": "BLUE", "root": root,
             "made": "2026-12-01T10:00:00Z"},
            {"volume_guid": GUID, "repo_id": "aaaa1111", "label": "BLUE", "root": root,
             "made": "2026-11-01T10:00:00Z"},
        ]),
        "{found}"
    );
    drop(cli);

    // (A caller this test process can't be resolved as is left to the router's own checks.)
    for hello in [
        json!({"non_interactive": true}),
        json!({"capabilities": ["events.v1", "tools.v1"]}),
    ] {
        let mut pipe = RawPipe::connect(&fx.env);
        let answered = pipe.hello(hello.clone());
        assert_eq!(answered["result"]["status"], "ok", "{answered}");
        let refused = reconnectable(&mut pipe);
        assert_eq!(
            refused["error"]["code"], "caller.not_allowed",
            "{hello}: {refused}"
        );
        assert_eq!(
            refused["error"]["message"],
            "lil backup reconnect asks for your recovery sheet's password, so it needs a terminal."
        );
    }
    fx.stop();
}

/// The password from the sheet, typed with spaces in lower case, opens the repository: the
/// destination is added with the volume's label, its marker's id and its repository, the
/// password goes to its entry as restic takes it, and no log line holds it.
#[test] // spec: OPS-103, OPS-050
fn reconnect_adds_the_drive_with_the_sheets_password() {
    let logs = captured();
    let mut fx = Fx::new();
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    let mut cli = fx.cli();
    let done = reconnect(&mut cli, GUID2, "cccc3333", SHEET);
    assert_eq!(done["status"], "ok", "{done}");
    assert_eq!(done["label"], "RED", "{done}");
    assert_eq!(done["added"], true, "{done}");
    let id = done["destination"].as_str().unwrap().to_string();
    assert_eq!(
        fx.store.get(&entry(&id)).unwrap().unwrap().expose(),
        SHEET_RESTIC
    );
    assert!(restic_calls(&fx.drive, "snapshots") >= 1);
    let mut app = fx.app();
    assert_eq!(destination_ids(&mut app), std::slice::from_ref(&id));
    let toml = std::fs::read_to_string(fx.env.env.suite_toml()).unwrap();
    assert!(toml.contains("marker = \"dst_9999eeee\""), "{toml}");
    assert!(toml.contains("repo_id = \"cccc3333\""), "{toml}");
    assert!(!toml.contains("ABCDEFGH"), "{toml}");
    let lines = logs.0.lock().unwrap().clone();
    assert!(
        !lines
            .iter()
            .any(|l| l.contains("ABCDEFGH") || l.contains("abcd efgh")),
        "the password was logged"
    );
    drop(app);
    drop(cli);
    fx.stop();
}

/// A drive whose add is left hidden (its undo skipped by `backup.before_unseen_undo`, as by a
/// core that stops first) holds a password that may never stand: a reconnect isn't held to it,
/// and adds its drive with the sheet's password.
#[test] // spec: OPS-050
fn a_reconnect_isnt_held_to_a_hidden_adds_password() {
    let mut fx = Fx::new();
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    let skipped = Arc::new(AtomicBool::new(false));
    {
        let skipped = skipped.clone();
        fx.fp.on(
            "backup.before_unseen_undo",
            Box::new(move || {
                skipped.store(true, Ordering::SeqCst);
                Err(std::io::Error::other("the test skips the undo"))
            }),
        );
    }
    let mut app = fx.app();
    let mut gone = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut gone, &args, &key);
    let added = gone.tool("backup.destination_add", args, Some(&key));
    let hidden = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    drop(gone);
    wait_until("the undo is skipped", || skipped.load(Ordering::SeqCst));
    let held = fx.store.get(&entry(&hidden)).unwrap().expect("its entry");
    assert_ne!(held.expose(), SHEET_RESTIC);
    assert_eq!(destination_ids(&mut app), Vec::<String>::new());

    let mut cli = fx.cli();
    let done = reconnect(&mut cli, GUID2, "cccc3333", SHEET);
    assert_eq!(done["status"], "ok", "{done}");
    let id = done["destination"].as_str().unwrap().to_string();
    assert_eq!(
        fx.store.get(&entry(&id)).unwrap().unwrap().expose(),
        SHEET_RESTIC
    );
    assert_eq!(destination_ids(&mut app), vec![id]);
    drop((app, cli));
    fx.stop();
}

/// Nothing on the drive, in `suite.toml` or in Credential Manager changes (no file, record or
/// entry is left).
fn assert_nothing_left(fx: &Fx, before: &[(PathBuf, Vec<u8>)], ids: &[String]) {
    let mut after = Vec::new();
    files_under(&fx.drive.root2, &mut after);
    assert_eq!(after, before, "the drive changed");
    let mut app = fx.app();
    assert_eq!(destination_ids(&mut app), ids);
    let saved = fx.store.saved.lock().unwrap().clone();
    let expected: Vec<String> = ids.iter().map(|id| entry(id)).collect();
    assert_eq!(saved, expected, "an entry was saved");
}

/// A password that doesn't open the repository (restic's exit code 12): Appendix L's words,
/// and nothing is left.
#[test] // spec: OPS-103, OPS-050
fn reconnect_with_a_wrong_password_leaves_nothing() {
    let mut fx = Fx::new();
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    fx.drive.script(&[row(&["snapshots"], &[], 12)]);
    let mut before = Vec::new();
    files_under(&fx.drive.root2, &mut before);
    let mut cli = fx.cli();
    let refused = reconnect(&mut cli, GUID2, "cccc3333", SHEET);
    assert_eq!(
        refused["error"]["code"], "backup.wrong_password",
        "{refused}"
    );
    assert_eq!(
        refused["error"]["message"],
        "That password doesn't open these backups. Nothing was changed."
    );
    drop(cli);
    assert_nothing_left(&fx, &before, &[]);
    fx.stop();
}

/// With a destination already here, a password that opens the repository but isn't that one's
/// is `backup.password_differs`, and nothing is left.
#[test] // spec: OPS-103, OPS-050
fn reconnect_with_another_password_than_the_others_leaves_nothing() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let blue = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    drop(app);
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    let mut before = Vec::new();
    files_under(&fx.drive.root2, &mut before);
    let mut cli = fx.cli();
    let refused = reconnect(&mut cli, GUID2, "cccc3333", SHEET);
    assert_eq!(
        refused["error"]["code"], "backup.password_differs",
        "{refused}"
    );
    assert_eq!(
        refused["error"]["message"],
        "These backups use another password than LILITH's other backups on this PC, and \
         LILITH keeps one password for all of them. Nothing was changed."
    );
    drop(cli);
    assert_nothing_left(&fx, &before, &[blue]);
    fx.stop();
}

/// While a drive a stopped core left is still checked, both methods are refused before
/// anything is read, as an add is, and nothing is left.
#[test] // spec: OPS-103, OPS-050
fn reconnect_while_a_drive_is_still_checked_leaves_nothing() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.start();
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    let mut before = Vec::new();
    files_under(&fx.drive.root2, &mut before);
    let calls = {
        let mut app = fx.app();
        assert_eq!(checking(&mut app), std::slice::from_ref(&id));
        wait_until("the pass finds the drive away", || {
            add_refused(&mut app, GUID2) == AWAY_BLUE
        });
        std::fs::read_to_string(&fx.drive.log).unwrap_or_default()
    };
    fx.store.saved.lock().unwrap().clear();
    let mut cli = fx.cli();
    let listed = reconnectable(&mut cli);
    assert_eq!(checking_words(&listed), AWAY_BLUE);
    let refused = reconnect(&mut cli, GUID2, "cccc3333", "ABCD");
    assert_eq!(checking_words(&refused), AWAY_BLUE);
    drop(cli);
    assert_eq!(
        std::fs::read_to_string(&fx.drive.log).unwrap_or_default(),
        calls,
        "restic ran"
    );
    let mut after = Vec::new();
    files_under(&fx.drive.root2, &mut after);
    assert_eq!(after, before);
    assert!(fx.store.saved.lock().unwrap().is_empty());
    let mut app = fx.app();
    assert_eq!(destination_ids(&mut app), [id]);
    drop(app);
    fx.stop();
}

/// A password without a recovery sheet's shape once its spaces are gone (52 characters of `A`
/// to `Z` and `2` to `7`), empty or blank too, is `backup.wrong_password` before restic runs,
/// and nothing is left.
#[test] // spec: OPS-103, OPS-050
fn reconnect_refuses_a_password_without_a_sheets_shape_before_restic_runs() {
    let mut fx = Fx::new();
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    let mut before = Vec::new();
    files_under(&fx.drive.root2, &mut before);
    let mut cli = fx.cli();
    let one = SHEET.replacen('a', "1", 1);
    let long = format!("{SHEET} a");
    for typed in ["", "   ", "abcd efgh", one.as_str(), long.as_str()] {
        let refused = reconnect(&mut cli, GUID2, "cccc3333", typed);
        assert_eq!(
            refused["error"]["code"], "backup.wrong_password",
            "{typed:?}: {refused}"
        );
        assert_eq!(
            refused["error"]["message"],
            "That isn't a recovery sheet's password, which has 52 letters and digits in groups \
             of four. Nothing was changed."
        );
    }
    assert_eq!(restic_calls(&fx.drive, "snapshots"), 0);
    drop(cli);
    assert_nothing_left(&fx, &before, &[]);
    fx.stop();
}

/// A password entry that can't be saved: `store.io`, and the new record is removed again, so
/// nothing is left. A `suite.toml` that can't be written: the call fails before any entry is
/// saved, and nothing is left either.
#[test] // spec: OPS-103, OPS-050
fn reconnect_that_cant_save_its_entry_or_record_leaves_nothing() {
    let mut fx = Fx::new();
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    let mut before = Vec::new();
    files_under(&fx.drive.root2, &mut before);
    let mut cli = fx.cli();
    fx.store.refuse_set.store(true, Ordering::SeqCst);
    let refused = reconnect(&mut cli, GUID2, "cccc3333", SHEET);
    fx.store.refuse_set.store(false, Ordering::SeqCst);
    assert_eq!(refused["error"]["code"], "store.io", "{refused}");
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .starts_with("The backup password can't be saved in Credential Manager:"),
        "{refused}"
    );
    assert_nothing_left(&fx, &before, &[]);

    fx.toml_fails.store(true, Ordering::SeqCst);
    let refused = reconnect(&mut cli, GUID2, "cccc3333", SHEET);
    fx.toml_fails.store(false, Ordering::SeqCst);
    assert_eq!(refused["status"], "error", "{refused}");
    assert_eq!(refused["error"]["code"], "store.io", "{refused}");
    drop(cli);
    assert_nothing_left(&fx, &before, &[]);
    fx.stop();
}

/// A destination here whose entry is gone is offered on its own drive; reconnecting it keeps
/// its record (`added: false`) and gives its entry the password typed.
#[test] // spec: OPS-103, OPS-050
fn reconnect_of_a_destination_here_keeps_its_record_and_replaces_its_entry() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let blue = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let password = fx.store.get(&entry(&blue)).unwrap().unwrap();
    fx.store.remove(&entry(&blue)).unwrap();
    let toml = std::fs::read_to_string(fx.env.env.suite_toml()).unwrap();
    let mut cli = fx.cli();
    let found = reconnectable(&mut cli);
    let drives = found["drives"].as_array().unwrap();
    assert_eq!(drives.len(), 1, "{found}");
    assert_eq!(drives[0]["volume_guid"], GUID, "{found}");
    assert_eq!(drives[0]["repo_id"], REPO_ID, "{found}");
    assert_eq!(drives[0]["label"], "BLUE", "{found}");
    fx.store.saved.lock().unwrap().clear();
    let typed = password.grouped().to_lowercase();
    let done = reconnect(&mut cli, GUID, REPO_ID, &typed);
    assert_eq!(done["status"], "ok", "{done}");
    assert_eq!(done["destination"], blue.as_str(), "{done}");
    assert_eq!(done["label"], "BLUE", "{done}");
    assert_eq!(done["added"], false, "{done}");
    assert_eq!(fx.store.get(&entry(&blue)).unwrap().unwrap(), password);
    assert_eq!(*fx.store.saved.lock().unwrap(), [entry(&blue)]);
    assert_eq!(
        std::fs::read_to_string(fx.env.env.suite_toml()).unwrap(),
        toml
    );
    assert_eq!(destination_ids(&mut app), std::slice::from_ref(&blue));
    drop(cli);
    drop(app);
    fx.stop();
}

/// A drive that holds a destination here offers no other repository on it, as an add refuses
/// that drive, and a reconnect of one is refused in the add's words. The destination's own
/// repository is offered when its password's probe meets a lock (exit code 11), and that
/// probe never runs `unlock`, so listing writes nothing.
#[test] // spec: OPS-103, OPS-051
fn a_drive_that_holds_a_destination_offers_only_its_own_repository() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    add_drive(&mut app);
    put_repository(&fx.drive.root, "dddd4444", "2026-12-01T10:00:00Z");
    let mut cli = fx.cli();
    let found = reconnectable(&mut cli);
    assert_eq!(found["drives"], json!([]), "{found}");
    let refused = reconnect(&mut cli, GUID, "dddd4444", SHEET);
    assert_eq!(refused["error"]["code"], "params.invalid", "{refused}");
    assert_eq!(
        refused["error"]["message"],
        "That drive already holds a backup destination."
    );

    fx.drive.script(&[row(&["snapshots"], &[], 11)]);
    let unlocks = restic_calls(&fx.drive, "unlock");
    let found = reconnectable(&mut cli);
    let drives = found["drives"].as_array().unwrap();
    assert_eq!(drives.len(), 1, "{found}");
    assert_eq!(drives[0]["repo_id"], REPO_ID, "{found}");
    assert_eq!(
        restic_calls(&fx.drive, "unlock"),
        unlocks,
        "listing unlocked"
    );
    drop(cli);
    drop(app);
    fx.stop();
}

/// A reconnect whose `snapshots` meets a stale lock (exit code 11) runs `unlock`, never with
/// `--remove-all`, and tries once more.
#[test] // spec: OPS-103, OPS-081
fn reconnect_meets_a_stale_lock_unlocks_and_tries_once_more() {
    let mut fx = Fx::new();
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    let mut locked = row(&["snapshots"], &[], 11);
    locked["times"] = json!(1);
    fx.drive.script(&[locked]);
    let mut cli = fx.cli();
    let done = reconnect(&mut cli, GUID2, "cccc3333", SHEET);
    assert_eq!(done["status"], "ok", "{done}");
    assert_eq!(restic_calls(&fx.drive, "snapshots"), 2);
    assert_eq!(restic_calls(&fx.drive, "unlock"), 1);
    assert_eq!(restic_calls(&fx.drive, "--remove-all"), 0);
    drop(cli);
    fx.stop();
}

/// A reconnect holds the backup lock to its end, as a restore does: a run, a restore and
/// another reconnect asked for while its restic runs are `backup.busy` in a reconnect's words,
/// and the doctor's drive line says a reconnect leaves the drive's backups unopened. A core
/// that drains meanwhile refuses a new reconnect call with `core.draining`, and the reconnect
/// in flight still ends.
#[test] // spec: OPS-103, OPS-075, ARCH-023
fn reconnect_holds_the_backup_lock_and_a_draining_core_refuses_new_ones() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let blue = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let typed = fx.store.get(&entry(&blue)).unwrap().unwrap().grouped();
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    let release = fx.env.root().join("release-snapshots");
    let mut held = row(&["snapshots"], &["[]".to_string()], 0);
    held["wait_for"] = json!(release.display().to_string());
    fx.drive.script(&[held]);
    let mut other = fx.cli();
    let mut cli = fx.cli();
    let reconnecting = std::thread::spawn(move || {
        let done = reconnect(&mut cli, GUID2, "cccc3333", &typed);
        (done, cli)
    });
    wait_until("the reconnect's restic runs", || {
        restic_calls(&fx.drive, "snapshots") == 1
    });
    let busy_words = "LILITH is reconnecting a backup drive. Wait for it to finish.";
    let run = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(run["error"]["code"], "backup.busy", "{run}");
    assert_eq!(run["error"]["message"], busy_words, "{run}");
    let restore = other.tool(
        "backup.restore",
        json!({
            "destination": blue,
            "backup_id": FIRST,
            "what": {"kind": "file", "path": "notes/a.txt"},
            "to": fx.env.root().join("restored").display().to_string(),
        }),
        Some(&next_key()),
    );
    assert_eq!(restore["error"]["code"], "backup.busy", "{restore}");
    assert_eq!(restore["error"]["message"], busy_words, "{restore}");
    for refused in [
        reconnectable(&mut other),
        reconnect(&mut other, GUID2, "cccc3333", SHEET),
    ] {
        assert_eq!(refused["error"]["code"], "backup.busy", "{refused}");
        assert_eq!(refused["error"]["message"], busy_words, "{refused}");
    }
    assert_eq!(
        drive_line(&fx, &blue),
        line(
            &format!("backup.drive.{blue}"),
            "skipped",
            "backup drive BLUE: connected; its backups aren't opened while LILITH reconnects \
             a backup drive"
        )
    );
    assert_eq!(
        restic_calls(&fx.drive, "snapshots"),
        1,
        "a probe ran meanwhile"
    );
    let drain = app.call("core/drain", json!({}));
    assert_eq!(drain["result"]["draining"], true, "{drain}");
    let refused = other.call("backup/reconnectable", json!({}));
    assert_eq!(
        refused["result"]["error"]["code"], "core.draining",
        "{refused}"
    );
    assert_eq!(
        refused["result"]["error"]["message"],
        "The core is shutting down, so this was not done. Call it again once a core runs."
    );
    write_file(&release, b"");
    let (done, cli) = reconnecting.join().unwrap();
    assert_eq!(done["status"], "ok", "{done}");
    assert_eq!(done["added"], true, "{done}");
    drop(cli);
    drop(other);
    drop(app);
    // What the last app's closed connection asks for may run as late as this, once nothing of
    // the core's is open: it reports no problem, which the core would drop.
    let core = fx.core.as_ref().unwrap().core();
    wait_until("the core has stopped", || core.has_stopped());
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(core.notifier().reconcile_confirmations());
    fx.stop();
}

/// While a run is out both methods are `backup.busy` in the run's words; while the marks of
/// the drives a stopped core left can't be read they are refused in the add's words.
#[test] // spec: OPS-103, OPS-050
fn reconnect_is_refused_while_a_run_is_out_or_the_marks_cant_be_read() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    add_drive(&mut app);
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    let release = fx.env.root().join("release-backup");
    let mut held = row(&["backup"], &[summary(FIRST, 100)], 0);
    held["wait_for"] = json!(release.display().to_string());
    held["times"] = json!(1);
    fx.drive.script(&[held]);
    let submitted = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(submitted["status"], "ok", "{submitted}");
    let job = submitted["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_until("the run's restic runs", || {
        restic_calls(&fx.drive, "backup") == 1
    });
    let mut cli = fx.cli();
    for refused in [
        reconnectable(&mut cli),
        reconnect(&mut cli, GUID2, "cccc3333", SHEET),
    ] {
        assert_eq!(refused["error"]["code"], "backup.busy", "{refused}");
        assert_eq!(
            refused["error"]["message"],
            "A backup is already running. Wait for it to finish."
        );
    }
    drop(cli);
    write_file(&release, b"");
    let waited = app.tool("job.wait", json!({"job_id": job, "timeout_s": 60}), None);
    assert_eq!(
        waited["structured"]["job"]["status"], "succeeded",
        "{waited}"
    );
    drop(app);
    fx.stop();

    let fails = Arc::new(AtomicBool::new(true));
    {
        let fails = fails.clone();
        fx.fp.on(
            "backup.unseen_read",
            Box::new(move || {
                if fails.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test fails the read"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    fx.start();
    let mut cli = fx.cli();
    for refused in [
        reconnectable(&mut cli),
        reconnect(&mut cli, GUID2, "cccc3333", SHEET),
    ] {
        assert_eq!(checking_words(&refused), MARKS_UNREAD_WORDS);
    }
    drop(cli);
    fx.stop();
    fails.store(false, Ordering::SeqCst);
}

/// An `mcp` session is refused both methods with the terminal sentence, before anything is
/// read.
#[test] // spec: OPS-103, ARCH-031
fn reconnect_methods_refuse_an_mcp_session() {
    let mut fx = Fx::new();
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    let mut agent = RawPipe::connect(&fx.env);
    let hello =
        agent.hello(json!({"workspace": fx.env.workspace_id(&fx.ws), "caller_kind": "mcp"}));
    assert_eq!(hello["result"]["caller_kind"], "mcp", "{hello}");
    for refused in [
        reconnectable(&mut agent),
        reconnect(&mut agent, GUID2, "cccc3333", SHEET),
    ] {
        assert_eq!(refused["error"]["code"], "caller.not_allowed", "{refused}");
        assert_eq!(
            refused["error"]["message"],
            "lil backup reconnect asks for your recovery sheet's password, so it needs a \
             terminal."
        );
    }
    assert_eq!(restic_calls(&fx.drive, "snapshots"), 0);
    drop(agent);
    fx.stop();
}
