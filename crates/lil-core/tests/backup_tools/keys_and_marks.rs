//! The idempotency keys of the adds left unseen, and the marks themselves: when each key is
//! released and each mark cleared, and what is refused while they can't be read.

use super::*;

/// Marks a start can't read refuse every add till the next start, in words that say
/// so; a later read that works (the workspaces' key retries read them again) doesn't lift the
/// refusal, and the next start does.
#[test] // spec: OPS-050
fn marks_a_start_couldnt_read_refuse_an_add_till_the_next_start() {
    let mut fx = Fx::new();
    fx.stop();
    let fails = Arc::new(AtomicBool::new(true));
    erring_while(&fx, "backup.unseen_read", &fails);
    // Counts only the reads that work: the hook before it errs while `fails` is set.
    let reads = fx.count("backup.unseen_read");
    fx.left_retry = Some(Duration::from_millis(200));
    fx.start();
    let mut app = fx.app();
    assert_eq!(add_refused(&mut app, GUID), MARKS_UNREAD_WORDS);
    fails.store(false, Ordering::SeqCst);
    // A read that works again: the workspace's key retry, which then stops reading them.
    let seen = reads.load(Ordering::SeqCst);
    wait_until("a read of the marks works", || {
        reads.load(Ordering::SeqCst) > seen
    });
    assert_eq!(add_refused(&mut app, GUID), MARKS_UNREAD_WORDS);
    drop(app);
    fx.stop();
    fx.start();
    let mut app = fx.app();
    let asked = app.tool(
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID}),
        Some(&next_key()),
    );
    assert_eq!(asked["status"], "pending_confirmation", "{asked}");
    drop(app);
    fx.stop();
}

/// An add whose sheet the app that asked acknowledged leaves no mark: the next start keeps it.
#[test] // spec: OPS-050
fn a_delivered_add_leaves_no_mark() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let id = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    // A second add waits for the lock the first holds till its sheet is acknowledged.
    let (also, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID2}),
    );
    assert_eq!(also["status"], "ok", "{also}");
    drop(app);
    fx.stop();
    assert!(unseen_marks(&fx.env).is_empty());
    fx.start();
    let mut app = fx.app();
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(
        listed["structured"]["destinations"][0]["id"], id,
        "{listed}"
    );
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    drop(app);
    fx.stop();
}

/// A mark a stopped core left for a destination since removed, whose repository's `snapshots`
/// folder holds a file: with no record and no password's entry, the folder alone shows the
/// backup, and the repository is kept (no restic call); the mark is cleared.
#[test] // spec: OPS-050
fn a_stale_mark_whose_repository_holds_a_backup_keeps_it() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    forget_record(&fx, &id);
    put_snapshot_file(&fx.drive);
    fx.start();
    wait_unmarked(&fx.env);
    fx.stop();
    assert!(
        fx.drive
            .root
            .join(BACKUPS_FOLDER)
            .join(REPO_ID)
            .join("snapshots")
            .join("aaaa1111bbbb2222")
            .is_file()
    );
    assert_eq!(restic_calls(&fx.drive, "snapshots"), 0);
}

/// A mark whose repository another destination names: kept as it is (its record, its entry,
/// the repository), with no restic call, and the mark cleared.
#[test] // spec: OPS-050
fn a_mark_whose_repository_another_destination_names_is_kept() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    let saved = lil_core::backup::records::load(&fx.env.env).unwrap();
    let other = lil_core::backup::records::Record {
        id: "dst_3333cccc".into(),
        label: "Other".into(),
        ..saved[0].clone()
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    rt.block_on(lil_core::backup::records::add(
        &fx.env.env,
        &other,
        &FailPoints::none(),
    ))
    .unwrap();
    fx.start();
    wait_unmarked(&fx.env);
    let mut app = fx.app();
    assert!(checking(&mut app).is_empty());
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
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    assert_eq!(restic_calls(&fx.drive, "snapshots"), 0);
}

/// A mark whose add stopped before it saved its record (and so its password's entry), its
/// repository holding no backup: undone (its folders go, no restic call: there is no password
/// to ask with), the mark cleared, and an add then goes through.
#[test] // spec: OPS-050
fn a_mark_whose_record_was_never_saved_is_undone() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    forget_record(&fx, &id);
    fx.start();
    wait_unmarked(&fx.env);
    assert!(!fx.drive.root.join(BACKUPS_FOLDER).exists());
    assert_eq!(restic_calls(&fx.drive, "snapshots"), 0);
    let mut app = fx.app();
    assert!(checking(&mut app).is_empty());
    let (added, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID}),
    );
    assert_eq!(added["status"], "ok", "{added}");
    drop(app);
    fx.stop();
}

/// A remove of a drive a stopped core left marked flags the mark first: when even that can't
/// be written, the remove is refused and nothing changes; when the mark then can't be cleared,
/// the remove still stands, and the next start, with the drive back, clears the flagged mark
/// without touching the drive.
#[test] // spec: OPS-050
fn a_removed_drives_mark_is_cleared_without_touching_the_drive() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    let (flag_fails, clear_fails) = (
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(false)),
    );
    for (name, fails) in [
        ("backup.unseen_flag", flag_fails.clone()),
        ("backup.unseen_clear", clear_fails.clone()),
    ] {
        fx.fp.on(
            name,
            Box::new(move || {
                if fails.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test fails the write"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.start();
    let mut app = fx.app();
    assert_eq!(checking(&mut app), std::slice::from_ref(&id));
    let (refused, _) = approved(&mut app, "backup.destination_remove", json!({"id": id}));
    assert_eq!(refused["error"]["code"], "state.unavailable", "{refused}");
    assert_eq!(
        refused["error"]["message"],
        "LILITH couldn't record the remove of BLUE, so nothing was removed. Try again."
    );
    assert_eq!(checking(&mut app), std::slice::from_ref(&id));
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    assert_eq!(unseen_marks(&fx.env), std::slice::from_ref(&id));

    flag_fails.store(false, Ordering::SeqCst);
    clear_fails.store(true, Ordering::SeqCst);
    let (removed, _) = approved(&mut app, "backup.destination_remove", json!({"id": id}));
    assert_eq!(removed["status"], "ok", "{removed}");
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    assert_eq!(unseen_marks(&fx.env), std::slice::from_ref(&id));
    drop(app);
    fx.stop();

    clear_fails.store(false, Ordering::SeqCst);
    fx.drive.mounted.store(true, Ordering::SeqCst);
    fx.start();
    wait_unmarked(&fx.env);
    let mut app = fx.app();
    assert!(checking(&mut app).is_empty());
    assert_eq!(restic_calls(&fx.drive, "snapshots"), 0);
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    drop(app);
    fx.stop();
}

/// An add left unseen in the default workspace: the start leaves its key pending, and the
/// workspace's open, as the core starts, releases it before the workspace serves anything, so
/// a retry with it straight after the start runs as a new call (refused while the drive is
/// checked) instead of replaying the stored `ok`.
#[test] // spec: OPS-050
fn a_default_workspace_key_is_released_by_its_open_before_it_serves() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen(&mut fx);
    let holding = Arc::new(AtomicBool::new(true));
    {
        let holding = holding.clone();
        fx.fp.on(
            "backup.before_unseen_pass",
            Box::new(move || {
                if holding.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test holds the pass"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    fx.start();
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let retry = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(checking_words(&retry), CHECKING_BLUE);
    assert_eq!(unseen_released(&fx.env), [(id, true)]);
    drop(cli);
    holding.store(false, Ordering::SeqCst);
    wait_unmarked(&fx.env);
    fx.stop();
}

/// An add left unseen from a session in no workspace keeps its key in the suite
/// `state.db`: the start releases it at once, before the core serves, so a retry with it runs
/// as a new call (refused while the drive is checked).
#[test] // spec: OPS-050
fn a_suite_key_is_released_before_the_core_serves() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen_at(&mut fx, None);
    let holding = Arc::new(AtomicBool::new(true));
    {
        let holding = holding.clone();
        fx.fp.on(
            "backup.before_unseen_pass",
            Box::new(move || {
                if holding.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test holds the pass"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    assert_eq!(key_rows(&fx.env, &key), 1);
    fx.start();
    assert_eq!(unseen_released(&fx.env), [(id, true)]);
    assert_eq!(key_rows(&fx.env, &key), 0);
    let mut cli = fx.panel_at(None);
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let retry = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(checking_words(&retry), CHECKING_BLUE);
    drop(cli);
    holding.store(false, Ordering::SeqCst);
    wait_unmarked(&fx.env);
    fx.stop();
}

/// A drive being checked that is removed once the core serves, before the start's pass takes
/// the lock: the pass, holding marks read at the start, doesn't check it, so its folder stays,
/// and the remove has dropped its mark.
#[test] // spec: OPS-050
fn a_drive_removed_before_the_pass_is_not_checked() {
    let logs = captured();
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    let holding = Arc::new(AtomicBool::new(true));
    {
        let holding = holding.clone();
        fx.fp.on(
            "backup.before_unseen_pass",
            Box::new(move || {
                if holding.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test holds the pass"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    fx.start();
    let mut app = fx.app();
    assert_eq!(checking(&mut app), std::slice::from_ref(&id));
    let (removed, _) = approved(&mut app, "backup.destination_remove", json!({"id": id}));
    assert_eq!(removed["status"], "ok", "{removed}");
    assert!(unseen_marks(&fx.env).is_empty());
    holding.store(false, Ordering::SeqCst);
    wait_until("the pass skips it", || {
        logs.0
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("removed once the core served") && l.contains(&id))
    });
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    assert!(unseen_marks(&fx.env).is_empty());
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    drop(app);
    fx.stop();
}

/// A remove that can't read the marks fails closed: it flags the destination's mark as a remove
/// of a marked drive does, and is refused, changing nothing, when even the flag can't be
/// written; once flagged, the mark stays and the next start drops it without touching the drive.
#[test] // spec: OPS-050
fn a_remove_that_cant_read_the_marks_flags_the_mark() {
    let logs = captured();
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    let (holding, unreadable, flag_fails) = (
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    for (name, on) in [
        ("backup.before_unseen_pass", holding.clone()),
        ("backup.unseen_read", unreadable.clone()),
        ("backup.unseen_flag", flag_fails.clone()),
    ] {
        fx.fp.on(
            name,
            Box::new(move || {
                if on.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test fails it"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    fx.start();
    unreadable.store(true, Ordering::SeqCst);
    flag_fails.store(true, Ordering::SeqCst);
    let mut app = fx.app();
    let (refused, _) = approved(&mut app, "backup.destination_remove", json!({"id": id}));
    assert_eq!(refused["error"]["code"], "state.unavailable", "{refused}");
    assert_eq!(
        refused["error"]["message"],
        "LILITH couldn't record the remove of BLUE, so nothing was removed. Try again."
    );
    assert_eq!(checking(&mut app), std::slice::from_ref(&id));
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    assert_eq!(unseen_removed(&fx.env), [(id.clone(), false)]);
    flag_fails.store(false, Ordering::SeqCst);
    let (removed, _) = approved(&mut app, "backup.destination_remove", json!({"id": id}));
    assert_eq!(removed["status"], "ok", "{removed}");
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    assert_eq!(unseen_removed(&fx.env), [(id.clone(), true)]);
    holding.store(false, Ordering::SeqCst);
    wait_until("the pass skips it", || {
        logs.0
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("removed once the core served") && l.contains(&id))
    });
    drop(app);
    fx.stop();
    unreadable.store(false, Ordering::SeqCst);
    fx.start();
    wait_unmarked(&fx.env);
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    fx.stop();
}

/// An add left unseen in the default workspace while another core holds that workspace's
/// locks: its key isn't released, the workspace is served read-only, and a retry with the key
/// is refused as a write there, never answered with the stored `ok`.
#[test] // spec: OPS-050
fn a_retry_while_the_default_workspace_is_read_only_is_refused() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen(&mut fx);
    let locks = lil_core::workspace::take_core_locks(
        &fx.ws,
        &lil_platform::fs::SystemProbe,
        &PlacedSink::default(),
    )
    .unwrap()
    .expect("the workspace's locks");
    fx.start();
    assert_eq!(unseen_released(&fx.env), [(id, false)]);
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let retry = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(retry["error"]["code"], "workspace.read_only", "{retry}");
    assert_eq!(
        retry["error"]["message"],
        "another LILITH core serves this workspace, so it is read-only here"
    );
    drop(cli);
    fx.stop();
    drop(locks);
}

/// An add left unseen whose key (in the suite `state.db`, which a start releases at once) the
/// start can't release: its drive is left as it is, unchecked and shown as `checking`; every
/// add is refused, a retry with its key too (never its stored `ok`), also once it is removed;
/// its mark stays, flagged, till a start releases the key and drops it without touching the
/// drive.
#[test] // spec: OPS-050
fn a_key_that_cant_be_released_leaves_its_drive_for_the_next_start() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen_at(&mut fx, None);
    let (fails, passed) = (
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(false)),
    );
    {
        let fails = fails.clone();
        fx.fp.on(
            "backup.key_release",
            Box::new(move || {
                if fails.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test fails the release"))
                } else {
                    Ok(())
                }
            }),
        );
        let passed = passed.clone();
        fx.fp.on(
            "backup.before_unseen_pass",
            Box::new(move || {
                passed.store(true, Ordering::SeqCst);
                Ok(())
            }),
        );
    }
    fx.start();
    assert_eq!(unseen_released(&fx.env), [(id.clone(), false)]);
    let mut app = fx.app();
    assert_eq!(checking(&mut app), std::slice::from_ref(&id));
    assert_eq!(add_refused(&mut app, GUID2), HELD_BLUE);
    let mut cli = fx.panel_at(None);
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let retry = cli.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(checking_words(&retry), HELD_BLUE);
    // The pass leaves it alone: a remove, which waits for the pass, finds it as it was.
    wait_until("the pass starts", || passed.load(Ordering::SeqCst));
    let (removed, _) = approved(&mut app, "backup.destination_remove", json!({"id": id}));
    assert_eq!(removed["status"], "ok", "{removed}");
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    let retry = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(retry["error"]["code"], "state.unavailable", "{retry}");
    assert_eq!(
        retry["error"]["message"],
        "Nothing was added. Add BLUE as a backup drive again."
    );
    assert_eq!(unseen_marks(&fx.env), std::slice::from_ref(&id));
    drop(cli);
    drop(app);
    fx.stop();

    fails.store(false, Ordering::SeqCst);
    fx.start();
    wait_unmarked(&fx.env);
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    fx.stop();
}

/// An add left unseen in the default workspace while another core holds that
/// workspace's locks: it is opened read-only here, so its key stays pending (its `state.db`
/// untouched) while the drive is undone without it, and `backup/add_state` reads `undone`. A
/// retry with the key is refused as a write there. The next start, with the locks free, opens
/// it read-write, which releases the key and drops the mark before it serves: the same key then
/// runs as a new call.
#[test] // spec: OPS-050
fn a_pending_key_waits_for_a_read_write_open_of_its_workspace() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen(&mut fx);
    let locks = lil_core::workspace::take_core_locks(
        &fx.ws,
        &lil_platform::fs::SystemProbe,
        &PlacedSink::default(),
    )
    .unwrap()
    .expect("the workspace's locks");
    fx.start();
    let mut app = fx.app();
    wait_until("the add is undone", || {
        add_state_read(&mut app, &id) == ("undone".to_string(), None)
    });
    // The mark is flagged once the folders are gone too.
    wait_until("its drive is done with", || {
        unseen_removed(&fx.env) == [(id.clone(), true)]
    });
    assert!(!fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).exists());
    assert_eq!(unseen_released(&fx.env), [(id.clone(), false)]);
    assert_eq!(unseen_removed(&fx.env), [(id.clone(), true)]);
    assert_eq!(key_rows(&fx.env, &key), 1);
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let retry = app.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(retry["error"]["code"], "workspace.read_only", "{retry}");
    drop(app);
    fx.stop();
    assert_eq!(unseen_released(&fx.env), [(id, false)]);
    drop(locks);
    fx.start();
    let mut app = fx.app();
    let again = app.tool("backup.destination_add", args, Some(&key));
    assert_eq!(again["status"], "pending_confirmation", "{again}");
    assert!(unseen_marks(&fx.env).is_empty());
    drop(app);
    fx.stop();
}

/// A remove of a destination with no mark writes nothing to the suite database: it goes
/// through even while the flag can't be written.
#[test] // spec: OPS-050
fn an_ordinary_remove_writes_no_flag() {
    let mut fx = Fx::new();
    fx.fp.on(
        "backup.unseen_flag",
        Box::new(|| Err(std::io::Error::other("the test fails the flag"))),
    );
    let mut app = fx.app();
    let id = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (removed, _) = approved(&mut app, "backup.destination_remove", json!({"id": id}));
    assert_eq!(removed["status"], "ok", "{removed}");
    drop(app);
    fx.stop();
}

/// Marks a start can't read: every add is refused till a start reads them, with no restic
/// call, and the failure is logged.
#[test] // spec: OPS-050
fn marks_that_cant_be_read_hold_every_add_back() {
    let logs = captured();
    let mut fx = Fx::new();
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
    let mut app = fx.app();
    assert_eq!(
        add_refused(&mut app, GUID),
        "LILITH couldn't read which backup drives it is still checking. Start LILITH again \
         before adding a drive."
    );
    assert_eq!(restic_calls(&fx.drive, "init"), 0);
    assert!(
        logs.0
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("the new backup drives whose sheet nobody saw can't be read")),
        "the failure is logged"
    );
    drop(app);
    fx.stop();
    fails.store(false, Ordering::SeqCst);
    fx.start();
    let mut app = fx.app();
    add_drive(&mut app);
    drop(app);
    fx.stop();
}

/// An add left unseen in `w` while `w2` is the default: the core never opens `w` or
/// touches its `state.db` (no lock of it held, its key's row still there), the drive is undone
/// without the key, which stays pending in the mark (flagged as done with), and
/// `backup/add_state` reads `undone`. Made the default again and opened by a call, `w` releases
/// the key and drops the mark before it serves anything (held at
/// `workspace.pending_keys_released`), and that call, the first with the key, runs as a new
/// call.
#[test] // spec: OPS-050
fn a_pending_key_is_released_by_its_workspaces_open_before_it_serves() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen(&mut fx);
    let other = fx.env.make_workspace("w2");
    fx.env.register_workspace(&other, true);
    let (armed, hold, entered) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(false)),
    );
    // Let go however the test ends, a failed assertion included, so the core can stop.
    let _let_go = ClearOnDrop(hold.clone());
    // Every open's pass of the point, `w2`'s at the start included.
    let passed = fx.count("workspace.pending_keys_released");
    {
        let (armed, hold, entered) = (armed.clone(), hold.clone(), entered.clone());
        fx.fp.on(
            "workspace.pending_keys_released",
            Box::new(move || {
                if armed.load(Ordering::SeqCst) {
                    entered.store(true, Ordering::SeqCst);
                    tokio::task::block_in_place(|| {
                        while hold.load(Ordering::SeqCst) {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                    });
                }
                Ok(())
            }),
        );
    }
    fx.start();
    let mut app = fx.app_in(&other);
    wait_until("the add is undone", || {
        add_state_read(&mut app, &id) == ("undone".to_string(), None)
    });
    // The mark is flagged once the folders are gone too.
    wait_until("its drive is done with", || {
        unseen_removed(&fx.env) == [(id.clone(), true)]
    });
    drop(app);
    assert!(!fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).exists());
    assert_eq!(unseen_released(&fx.env), [(id.clone(), false)]);
    assert_eq!(unseen_removed(&fx.env), [(id.clone(), true)]);
    assert_eq!(key_rows(&fx.env, &key), 1);
    let locks = lil_core::workspace::take_core_locks(
        &fx.ws,
        &lil_platform::fs::SystemProbe,
        &PlacedSink::default(),
    )
    .unwrap();
    assert!(locks.is_some(), "no lock of w is held here");
    drop(locks);
    // `w2`, the default at the start, opens in the background: armed only once its open has
    // passed the point, so the hold catches `w`'s open and no other.
    wait_until("w2's open passed the point", || {
        passed.load(Ordering::SeqCst) >= 1
    });
    armed.store(true, Ordering::SeqCst);
    fx.env.register_workspace(&fx.ws, true);
    let opener = {
        let mut app = fx.app();
        let key = key.clone();
        std::thread::spawn(move || {
            let args = json!({"kind": "drive", "volume_guid": GUID});
            app.tool("backup.destination_add", args, Some(&key))
        })
    };
    wait_until("w's open is held after its keys", || {
        entered.load(Ordering::SeqCst)
    });
    // Before `w` serves anything: the key is gone and the mark dropped.
    assert_eq!(key_rows(&fx.env, &key), 0);
    assert!(unseen_marks(&fx.env).is_empty());
    hold.store(false, Ordering::SeqCst);
    let again = opener.join().unwrap();
    assert_eq!(
        again["status"], "pending_confirmation",
        "a new call: {again}"
    );
    fx.stop();
}
