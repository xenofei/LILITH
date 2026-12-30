//! The new drives a stopped core or an undo left marked as unseen: what is said of them, and how
//! the start's pass and its retries undo or keep each.

use super::*;

/// With no drive away and none due, the left drives' retry reads nothing at its looks:
/// no volume list (and no marks). Here the one left drive's backups couldn't be read, and its
/// retry is an hour away.
#[test] // spec: OPS-050
fn an_idle_left_retry_reads_nothing() {
    let mut fx = Fx::new();
    leave_unseen(&mut fx);
    fx.drive.script(&[row(&["snapshots"], &[], 1)]);
    fx.left_retry = Some(Duration::from_secs(3600));
    fx.away_poll = Some(Duration::from_millis(50));
    let looks = fx.count("backup.left_look");
    fx.start();
    let mut app = fx.app();
    wait_until("the read has failed", || {
        add_refused(&mut app, GUID) == FAILED_BLUE
    });
    let before = fx.drive.volume_calls.load(Ordering::SeqCst);
    // A look starts only once the one before it is done: two whole looks, with nothing due.
    let seen = looks.load(Ordering::SeqCst);
    wait_until("two more looks are done", || {
        looks.load(Ordering::SeqCst) >= seen + 3
    });
    assert_eq!(
        fx.drive.volume_calls.load(Ordering::SeqCst),
        before,
        "the retry listed the volumes while nothing was due"
    );
    drop(app);
    fx.stop();
}

/// A live undo (the sheet never acknowledged) whose record can't be removed
/// (`suite.toml` can't be written) leaves the drive hidden and marked, as a start's failed undo
/// does: an add of another drive gets that undo's words, from the moment the undo
/// failed, never a read failure's, and the left drives' retry undoes it with no restart once
/// the record can be removed.
#[test] // spec: OPS-050
fn a_live_undo_whose_record_stays_is_finished_by_the_retry() {
    let mut fx = Fx::new();
    fx.stop();
    fx.sheet_ack_within = Some(Duration::from_millis(500));
    fx.left_retry = Some(Duration::from_secs(2));
    fx.away_poll = Some(Duration::from_millis(100));
    fx.start();
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let added = add_approved(&mut app, &args, &next_key());
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    fx.toml_fails.store(true, Ordering::SeqCst);
    let other = json!({"kind": "drive", "volume_guid": GUID2});
    wait_until("the failed undo leaves the drive", || {
        let asked = app.tool("backup.destination_add", other.clone(), Some(&next_key()));
        assert_ne!(asked["error"]["message"], FAILED_BLUE, "{asked}");
        asked["error"]["message"] == UNREMOVED_BLUE
    });
    assert_owner_words("the add's refusal", UNREMOVED_BLUE);
    // Left as a start's undo is: `undoing`, with no reason a waiting sheet could act on.
    assert_eq!(add_state_read(&mut app, &id), ("undoing".to_string(), None));
    assert!(!undone(&fx), "its record stays");
    fx.toml_fails.store(false, Ordering::SeqCst);
    fx.retry_due();
    wait_until("the retry undoes it", || {
        add_state_read(&mut app, &id) == ("undone".to_string(), None)
    });
    wait_until("nothing is left", || undone(&fx));
    let asked = app.tool("backup.destination_add", other, Some(&next_key()));
    assert_eq!(
        asked["status"], "pending_confirmation",
        "the words are gone: {asked}"
    );
    drop(app);
    fx.stop();
}

/// A left add whose drive is away at the next start (Appendix L "The recovery sheet"):
/// `undoing` with no reason while the start's pass hasn't reached it, then `undoing` with
/// `drive_away` once the pass found its drive away; `undone` once the drive is back and the
/// pass undid it.
#[test] // spec: OPS-050
fn a_left_add_whose_drive_is_away_reads_drive_away() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.drive.mounted.store(false, Ordering::SeqCst);
    let pass = Arc::new(AtomicBool::new(true));
    {
        let pass = pass.clone();
        fx.fp.on(
            "backup.before_unseen_pass",
            Box::new(move || {
                if pass.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test holds the pass"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    fx.start();
    let mut app = fx.app();
    assert_eq!(add_state_read(&mut app, &id), ("undoing".to_string(), None));
    pass.store(false, Ordering::SeqCst);
    wait_until("the pass finds the drive away", || {
        add_state_read(&mut app, &id).1.is_some()
    });
    let away = ("undoing".to_string(), Some("drive_away".to_string()));
    assert_eq!(add_state_read(&mut app, &id), away);
    assert_eq!(add_state_read(&mut fx.cli(), &id), away);
    drop(app);
    fx.stop();

    fx.drive.mounted.store(true, Ordering::SeqCst);
    fx.start();
    wait_unmarked(&fx.env);
    let mut app = fx.app();
    assert_eq!(add_state_read(&mut app, &id), ("undone".to_string(), None));
    drop(app);
    fx.stop();
}

/// A left add whose undo can't remove its record at the next start (here `suite.toml` can't
/// be written): `undoing`, with no reason a waiting sheet could act on (it is decided,
/// only its record stays), and an add of another drive gets that undo's words.
#[test] // spec: OPS-050
fn a_left_add_whose_record_stays_reads_undoing() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.toml_fails.store(true, Ordering::SeqCst);
    fx.start();
    let mut app = fx.app();
    wait_until("the undo has failed", || {
        add_refused(&mut app, GUID2) == UNREMOVED_BLUE
    });
    assert_eq!(add_state_read(&mut app, &id), ("undoing".to_string(), None));
    drop(app);
    fx.stop();
    fx.toml_fails.store(false, Ordering::SeqCst);
}

/// A left add whose drive is away at the start is decided once its drive is connected
/// again, with no restart (the core looks every `Setup::away_poll`): `drive_away` and the words
/// for a drive away while it is away, then `undone`, its drive undone and its mark cleared.
#[test] // spec: OPS-050
fn a_left_add_is_decided_once_its_drive_is_back_with_no_restart() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.away_poll = Some(Duration::from_millis(200));
    let looks = fx.count("backup.left_look");
    fx.start();
    let mut app = fx.app();
    wait_until("the pass finds the drive away", || {
        add_state_read(&mut app, &id).1.is_some()
    });
    let away = ("undoing".to_string(), Some("drive_away".to_string()));
    assert_eq!(add_state_read(&mut app, &id), away);
    assert_eq!(add_refused(&mut app, GUID2), AWAY_BLUE);
    // Looked at again and again while it is away (two whole looks): nothing is decided.
    let seen = looks.load(Ordering::SeqCst);
    wait_until("two more looks are done", || {
        looks.load(Ordering::SeqCst) >= seen + 3
    });
    assert_eq!(add_state_read(&mut app, &id), away);
    assert_eq!(unseen_marks(&fx.env), std::slice::from_ref(&id));
    fx.drive.mounted.store(true, Ordering::SeqCst);
    wait_until("the retry decides the add", || {
        add_state_read(&mut app, &id) == ("undone".to_string(), None)
    });
    wait_unmarked(&fx.env);
    assert!(!fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).exists());
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    assert!(checking(&mut app).is_empty());
    drop(app);
    fx.stop();
}

/// `drive_away` only while the drive is away now. Connected again, before a retry has
/// decided the add (here none comes within the test), it reads `undoing` with no reason;
/// away again, `drive_away` again.
#[test] // spec: OPS-050
fn a_left_drive_connected_again_has_no_reason_before_it_is_decided() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.away_poll = Some(Duration::from_secs(3600));
    fx.start();
    let mut app = fx.app();
    wait_until("the pass finds the drive away", || {
        add_state_read(&mut app, &id).1.is_some()
    });
    let away = ("undoing".to_string(), Some("drive_away".to_string()));
    assert_eq!(add_state_read(&mut app, &id), away);
    fx.drive.mounted.store(true, Ordering::SeqCst);
    assert_eq!(add_state_read(&mut app, &id), ("undoing".to_string(), None));
    assert_eq!(
        add_state_read(&mut fx.cli(), &id),
        ("undoing".to_string(), None)
    );
    fx.drive.mounted.store(false, Ordering::SeqCst);
    assert_eq!(add_state_read(&mut app, &id), away);
    assert_eq!(unseen_marks(&fx.env), std::slice::from_ref(&id));
    drop(app);
    fx.stop();
}

/// A left add whose undo failed (here `suite.toml` can't be written) is decided again
/// every `Setup::left_retry`, not at each look for an away drive, with no restart: once the
/// failure is gone, the next retry undoes it. Counted, not timed: looks with no retry due decide
/// nothing, and the one retry the clock makes due decides it.
#[test] // spec: OPS-050
fn a_left_add_whose_undo_failed_is_decided_again_by_the_retry() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.toml_fails.store(true, Ordering::SeqCst);
    fx.left_retry = Some(Duration::from_secs(60));
    fx.away_poll = Some(Duration::from_millis(50));
    let looks = fx.count("backup.left_look");
    let retries = fx.count("backup.before_left_retry");
    fx.start();
    let mut app = fx.app();
    wait_until("the undo has failed", || {
        add_refused(&mut app, GUID2) == UNREMOVED_BLUE
    });
    let unreadable = ("undoing".to_string(), None);
    assert_eq!(add_state_read(&mut app, &id), unreadable);
    fx.toml_fails.store(false, Ordering::SeqCst);
    let (seen, tried) = (looks.load(Ordering::SeqCst), retries.load(Ordering::SeqCst));
    wait_until("two more looks are done", || {
        looks.load(Ordering::SeqCst) >= seen + 3
    });
    assert_eq!(
        retries.load(Ordering::SeqCst),
        tried,
        "a look decided again before its retry was due"
    );
    assert_eq!(
        add_state_read(&mut app, &id),
        unreadable,
        "not decided again before its retry"
    );
    fx.retry_due();
    wait_until("the retry decides the add", || {
        add_state_read(&mut app, &id) == ("undone".to_string(), None)
    });
    assert_eq!(
        retries.load(Ordering::SeqCst),
        tried + 1,
        "decided by the one retry that was due"
    );
    wait_unmarked(&fx.env);
    assert!(!fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).exists());
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    drop(app);
    fx.stop();
}

/// A left add whose key (in the suite `state.db`, which the core releases at once) the
/// start couldn't release is tried again every `Setup::left_retry` with no restart: held while
/// the release fails, then released, and its drive decided.
#[test] // spec: OPS-050
fn a_left_add_whose_key_was_held_is_decided_once_the_key_is_released() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen_at(&mut fx, None);
    // Every release tried, counted before the hook that fails it.
    let releases = fx.count("backup.key_release");
    let fails = Arc::new(AtomicBool::new(true));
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
    }
    fx.left_retry = Some(Duration::from_secs(60));
    fx.away_poll = Some(Duration::from_millis(50));
    fx.start();
    let mut app = fx.app();
    assert_eq!(add_refused(&mut app, GUID2), HELD_BLUE);
    // Two retries, each failing to release the key: held all the while.
    for n in 0..2 {
        let tried = releases.load(Ordering::SeqCst);
        fx.retry_due();
        wait_until("a retry tries the release again", || {
            releases.load(Ordering::SeqCst) > tried
        });
        assert_eq!(unseen_released(&fx.env), [(id.clone(), false)], "retry {n}");
        assert_eq!(checking(&mut app), std::slice::from_ref(&id), "retry {n}");
    }
    fails.store(false, Ordering::SeqCst);
    fx.retry_due();
    wait_until("the retry decides the add", || {
        add_state_read(&mut app, &id) == ("undone".to_string(), None)
    });
    wait_unmarked(&fx.env);
    assert!(!fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).exists());
    drop(app);
    fx.stop();
}

/// A retry decides under the destinations' lock, as the start's pass does: a remove
/// of the same drive, sent while a retry holds it (at `backup.before_left_retry`), is answered
/// only once that retry has decided.
#[test] // spec: OPS-050
fn a_retry_and_a_remove_never_decide_one_drive_at_once() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    let (hold, entered) = (
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(false)),
    );
    // Let go however the test ends, a failed assertion included, so the core can stop.
    let _let_go = ClearOnDrop(hold.clone());
    {
        let (hold, entered) = (hold.clone(), entered.clone());
        fx.fp.on(
            "backup.before_left_retry",
            Box::new(move || {
                entered.store(true, Ordering::SeqCst);
                tokio::task::block_in_place(|| {
                    while hold.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                });
                Ok(())
            }),
        );
    }
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.away_poll = Some(Duration::from_millis(100));
    fx.start();
    let mut app = fx.app();
    wait_until("the pass finds the drive away", || {
        add_state_read(&mut app, &id).1.is_some()
    });
    // The remove's confirmation first; its answer is sent while the retry holds the lock.
    let key = next_key();
    let args = json!({"id": id});
    let first = app.tool("backup.destination_remove", args.clone(), Some(&key));
    assert_eq!(first["status"], "pending_confirmation", "{first}");
    let answered = app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": first["confirmation_id"], "answer": "approve"}),
    );
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
    fx.drive.mounted.store(true, Ordering::SeqCst);
    wait_until("a retry holds the lock", || entered.load(Ordering::SeqCst));
    let at_lock = fx.count("backup.before_remove_lock");
    let done = Arc::new(AtomicBool::new(false));
    let remover = {
        let done = done.clone();
        std::thread::spawn(move || {
            let removed = app.tool("backup.destination_remove", args, Some(&key));
            done.store(true, Ordering::SeqCst);
            (app, removed)
        })
    };
    // The remove is at the destinations' lock, which the held retry has: it can't have
    // decided anything yet, and once the retry goes on it finds the add undone (below).
    wait_until("the remove reaches the lock", || {
        at_lock.load(Ordering::SeqCst) == 1
    });
    assert!(
        !done.load(Ordering::SeqCst),
        "the remove waits for the retry"
    );
    hold.store(false, Ordering::SeqCst);
    let (mut app, removed) = remover.join().unwrap();
    // The retry undid the add first: nothing is left for the remove.
    assert_ne!(removed["status"], "ok", "{removed}");
    assert_eq!(add_state_read(&mut app, &id), ("undone".to_string(), None));
    wait_unmarked(&fx.env);
    drop(app);
    fx.stop();
}

/// The words for a drive found away are said only while the core's last look
/// at it (every `Setup::away_poll`) found it away. Connected again, the next look finds it
/// (the retry that then decides it is held at `backup.before_left_retry`): an add, a run and a
/// list are told it is being checked, never to connect it. Away again when that retry decides,
/// the next look finds it away: told to connect it.
#[test] // spec: OPS-050
fn a_connected_drive_is_never_told_to_be_connected() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    let (hold, entered) = (
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(false)),
    );
    // Let go however the test ends, a failed assertion included, so the core can stop.
    let _let_go = ClearOnDrop(hold.clone());
    {
        let (hold, entered) = (hold.clone(), entered.clone());
        fx.fp.on(
            "backup.before_left_retry",
            Box::new(move || {
                entered.store(true, Ordering::SeqCst);
                tokio::task::block_in_place(|| {
                    while hold.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                });
                Ok(())
            }),
        );
    }
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.away_poll = Some(Duration::from_millis(100));
    let looks = fx.count("backup.left_look");
    fx.start();
    let mut app = fx.app();
    wait_until("the pass finds the drive away", || {
        add_state_read(&mut app, &id).1.is_some()
    });
    let words = |app: &mut TestApp| {
        let run = app.tool("backup.run", json!({"destination": id}), Some(&next_key()));
        let list = app.tool("backup.list", json!({"destination": id}), None);
        (
            add_refused(app, GUID2),
            checking_words(&run),
            checking_words(&list),
        )
    };
    let away = (
        AWAY_BLUE.to_string(),
        AWAY_BLUE_USE.to_string(),
        AWAY_BLUE_USE.to_string(),
    );
    // A whole look of the retry since the pass: it found the drive away.
    let seen = looks.load(Ordering::SeqCst);
    wait_until("a whole look is done", || {
        looks.load(Ordering::SeqCst) >= seen + 2
    });
    assert_eq!(words(&mut app), away);
    fx.drive.mounted.store(true, Ordering::SeqCst);
    wait_until("a look finds the drive and its retry holds", || {
        entered.load(Ordering::SeqCst)
    });
    let checking = (
        CHECKING_BLUE.to_string(),
        CHECKING_BLUE.to_string(),
        CHECKING_BLUE.to_string(),
    );
    assert_eq!(words(&mut app), checking);
    fx.drive.mounted.store(false, Ordering::SeqCst);
    hold.store(false, Ordering::SeqCst);
    wait_until("the next look finds the drive away", || {
        words(&mut app) == away
    });
    assert_eq!(unseen_marks(&fx.env), std::slice::from_ref(&id));
    drop(app);
    fx.stop();
}

/// A refusal for a drive left checking reads no volume; only the retries' look does,
/// on the blocking pool. With no look due (the away poll an hour), an add, a run and a list
/// refused for a drive found away enumerate no volume.
#[test] // spec: OPS-050
fn a_refusal_for_a_left_drive_reads_no_volume() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.away_poll = Some(Duration::from_secs(3600));
    fx.start();
    let mut app = fx.app();
    wait_until("the pass finds the drive away", || {
        add_state_read(&mut app, &id).1.is_some()
    });
    let before = fx.drive.volume_calls.load(Ordering::SeqCst);
    assert_eq!(add_refused(&mut app, GUID2), AWAY_BLUE);
    let run = app.tool("backup.run", json!({"destination": id}), Some(&next_key()));
    assert_eq!(checking_words(&run), AWAY_BLUE_USE);
    let list = app.tool("backup.list", json!({"destination": id}), None);
    assert_eq!(checking_words(&list), AWAY_BLUE_USE);
    assert_eq!(fx.drive.volume_calls.load(Ordering::SeqCst), before);
    drop(app);
    fx.stop();
}

/// An add the app asked for, its answer delivered, its connection closed before the sheet is
/// acknowledged, and the drive removed meanwhile: the undo looks its drive up by its volume
/// (never the mount path the add saw), so nothing on any drive is removed; its record and entry
/// go, its mark stays, and nothing is listed. Once the drive is back, the left drives' look
/// removes its folders and its mark.
fn caller_leaves_after_the_drive_changes(fx: &mut Fx, change: impl FnOnce(&Fx)) -> String {
    let mut app = fx.app();
    let mut panel = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut panel, &args, &key);
    let added = panel.tool("backup.destination_add", args, Some(&key));
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    change(fx);
    let mut seen = Vec::new();
    drop(panel);
    // The undo announces the destination once it is done.
    while next_change(&mut app, &mut seen)["destination"] != id.as_str() {}
    assert!(
        lil_core::backup::records::load(&fx.env.env)
            .unwrap()
            .is_empty()
    );
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    assert_eq!(
        unseen_marks(&fx.env),
        std::slice::from_ref(&id),
        "its mark stays"
    );
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    id
}

#[test] // spec: OPS-050
fn a_live_undo_whose_drive_is_away_leaves_its_folders_till_it_is_back() {
    let mut fx = Fx::new();
    fx.stop();
    fx.away_poll = Some(Duration::from_millis(50));
    fx.start();
    caller_leaves_after_the_drive_changes(&mut fx, |fx| {
        fx.drive.mounted.store(false, Ordering::SeqCst);
    });
    let repo = fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID);
    assert!(repo.is_dir(), "nothing removed while the drive is away");
    fx.drive.mounted.store(true, Ordering::SeqCst);
    wait_until("the drive's folders and mark go once it is back", || {
        undone(&fx)
    });
    let mut app = fx.app();
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    assert!(checking(&mut app).is_empty(), "nothing left in the panel");
    drop(app);
    fx.stop();
}

/// As above, but another volume has taken the old mount path, and it holds an empty
/// `LILITH-Backups` of its own (here the add's own folders moved off it): the undo never
/// touches it, since its drive is found by its volume.
#[test] // spec: OPS-050
fn a_live_undo_never_removes_folders_at_a_mount_path_another_drive_took() {
    let mut fx = Fx::new();
    let away = fx.env.root().join("first drive, unplugged");
    let moved = away.clone();
    caller_leaves_after_the_drive_changes(&mut fx, move |fx| {
        // The add's own repository goes with its drive; the other drive mounted there holds an
        // empty LILITH-Backups.
        let backups = fx.drive.root.join(BACKUPS_FOLDER);
        lil_core::store::fsops::ensure_dir(&moved).unwrap();
        lil_core::store::fsops::move_new(&backups.join(REPO_ID), &moved.join(REPO_ID)).unwrap();
        fx.drive.swapped.store(true, Ordering::SeqCst);
    });
    let theirs = fx.drive.root.join(BACKUPS_FOLDER);
    assert!(theirs.is_dir(), "the other drive's LILITH-Backups stays");
    assert!(away.join(REPO_ID).is_dir());
    fx.stop();
}

/// An add whose sheet didn't reach the app that asked, with the core stopped before it undid
/// the add: the next start hides it before anything is served and, its repository holding no
/// backup, undoes it (no record, entry or folder left); its key is released, so the same key
/// adds the drive again as a new call.
#[test] // spec: OPS-050
fn an_add_a_stopped_core_left_unseen_is_undone_at_its_next_start() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen(&mut fx);
    fx.start();
    let mut app = fx.app();
    wait_unmarked(&fx.env);
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    assert!(!fx.drive.root.join(BACKUPS_FOLDER).exists());
    assert_eq!(restic_calls(&fx.drive, "snapshots"), 1);

    let args = json!({"kind": "drive", "volume_guid": GUID});
    let mut cli = fx.panel();
    approve_from(&mut app, &mut cli, &args, &key);
    let added = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(added["status"], "ok", "{added}");
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    drop(cli);
    drop(app);
    fx.stop();
}

/// An add left unseen whose drive isn't connected at the next start: it stays as it is,
/// shown as `checking` but never backed up to, listed or restored from, and marked, and a later
/// start with the drive back undoes it and clears the mark.
#[test] // spec: OPS-050
fn an_unseen_add_whose_drive_is_away_is_undone_once_it_is_back() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.start();
    let mut app = fx.app();
    assert_eq!(checking(&mut app), std::slice::from_ref(&id));
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    // No other drive is added meanwhile: refused at once, with no restic call, in the words
    // for a drive away once the pass has found it so.
    let calls = std::fs::read_to_string(&fx.drive.log).unwrap_or_default();
    let other = json!({"kind": "drive", "volume_guid": GUID2});
    wait_until("the pass finds the drive away", || {
        add_refused(&mut app, GUID2) == AWAY_BLUE
    });
    // A run naming it, a run with nothing else to use, and a list of it say so too.
    for args in [json!({"destination": id}), json!({})] {
        let run = app.tool("backup.run", args, Some(&next_key()));
        assert_eq!(checking_words(&run), AWAY_BLUE_USE);
    }
    let list = app.tool("backup.list", json!({"destination": id}), None);
    assert_eq!(checking_words(&list), AWAY_BLUE_USE);
    assert_eq!(
        std::fs::read_to_string(&fx.drive.log).unwrap_or_default(),
        calls
    );
    drop(app);
    fx.stop();
    assert_eq!(
        unseen_marks(&fx.env),
        std::slice::from_ref(&id),
        "still marked"
    );

    fx.drive.mounted.store(true, Ordering::SeqCst);
    fx.start();
    wait_unmarked(&fx.env);
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    assert!(!fx.drive.root.join(BACKUPS_FOLDER).exists());
    // Resolved: an add goes through.
    let mut app = fx.app();
    let (added, _) = approved(&mut app, "backup.destination_add", other);
    assert_eq!(added["status"], "ok", "{added}");
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    drop(app);
    fx.stop();
}

/// An add left unseen whose record the next start can't remove (`suite.toml` can't be
/// written): the record and its entry stay till a later start, and meanwhile it is shown as
/// `checking` only, a run refuses it, and an add is refused in the words for an undo LILITH
/// couldn't finish.
#[test] // spec: OPS-050
fn an_unseen_add_whose_record_stays_is_never_used() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.toml_fails.store(true, Ordering::SeqCst);
    fx.start();
    let mut app = fx.app();
    wait_until("the backups are read", || {
        restic_calls(&fx.drive, "snapshots") == 1
    });
    assert_eq!(checking(&mut app), std::slice::from_ref(&id));
    wait_until("the undo has failed", || {
        add_refused(&mut app, GUID2) == UNREMOVED_BLUE
    });
    let run = app.tool("backup.run", json!({"destination": id}), Some(&next_key()));
    assert_eq!(checking_words(&run), UNREMOVED_BLUE);
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    drop(app);
    fx.stop();
    assert_eq!(
        unseen_marks(&fx.env),
        std::slice::from_ref(&id),
        "still marked"
    );

    fx.toml_fails.store(false, Ordering::SeqCst);
    fx.start();
    wait_unmarked(&fx.env);
    fx.stop();
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    assert!(!fx.drive.root.join(BACKUPS_FOLDER).exists());
}

/// An add left unseen whose record the next start removes, but whose password entry it can't:
/// with no record it has nothing to name, so it is shown nowhere and refuses nothing; an add
/// of another drive goes on. An add of its own drive finishes it first, and while it can't, is
/// refused in words true of it: no read failure, no drive to remove in the Backups panel, only
/// that LILITH is finishing the undo and tries again every minute. Its folders stay meanwhile.
/// The retry finishes it with no restart, and the drive is then added.
#[test] // spec: OPS-050
fn an_unseen_add_whose_entry_stays_is_finished_by_the_retry() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.store.refuse_remove.store(true, Ordering::SeqCst);
    fx.left_retry = Some(Duration::from_millis(300));
    fx.start();
    let mut app = fx.app();
    wait_until("its record is removed", || {
        lil_core::backup::records::load(&fx.env.env)
            .unwrap()
            .is_empty()
    });
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    assert!(checking(&mut app).is_empty());
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    assert_eq!(add_state_read(&mut app, &id), ("undone".to_string(), None));
    let other = app.tool(
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID2}),
        Some(&next_key()),
    );
    assert_eq!(other["status"], "pending_confirmation", "{other}");
    // Refused at the ask, before an approval is asked for.
    let same = json!({"kind": "drive", "volume_guid": GUID});
    let refused = app.tool("backup.destination_add", same.clone(), Some(&next_key()));
    assert_eq!(refused["error"]["code"], "backup.busy", "{refused}");
    assert_eq!(refused["error"]["message"], REMNANTS, "{refused}");
    assert_owner_words("the add's refusal", REMNANTS);
    assert!(!REMNANTS.contains("couldn't read") && !REMNANTS.contains("Backups panel"));
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    fx.store.refuse_remove.store(false, Ordering::SeqCst);
    fx.retry_until("the retry finishes the undo", || undone(&fx));
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    let (added, _) = approved(&mut app, "backup.destination_add", same);
    assert_eq!(added["status"], "ok", "{added}");
    drop(app);
    fx.stop();
}

/// An add left unseen whose record is gone (here never saved), its drive unplugged at the next
/// start: with no record it has nothing to name, so it refuses nothing and no "Backup drive"
/// stands for it anywhere; its password's entry goes at once, and only its folders wait for the
/// drive. Once the drive is back, an add of it removes them first (the retries, set an hour off
/// here, haven't), so no folder of the earlier add is left beside the new destination's.
#[test] // spec: OPS-050
fn a_recordless_mark_whose_drive_is_away_blocks_nothing() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    drop_record(&fx, &id);
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.left_retry = Some(Duration::from_secs(3600));
    fx.away_poll = Some(Duration::from_secs(3600));
    fx.start();
    let mut app = fx.app();
    wait_until("its entry is removed, the drive away", || {
        fx.store.get(&entry(&id)).unwrap().is_none()
    });
    assert!(checking(&mut app).is_empty());
    assert_eq!(add_state_read(&mut app, &id), ("undone".to_string(), None));
    let other = app.tool(
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID2}),
        Some(&next_key()),
    );
    assert_eq!(other["status"], "pending_confirmation", "{other}");
    for (name, args) in [
        ("backup.run", json!({})),
        ("backup.run", json!({"destination": id})),
        ("backup.list", json!({"destination": id})),
    ] {
        let read = app.tool(name, args, Some(&next_key()));
        assert!(!read.to_string().contains("Backup drive"), "{name}: {read}");
    }
    assert_eq!(unseen_marks(&fx.env), std::slice::from_ref(&id));
    fx.drive.mounted.store(true, Ordering::SeqCst);
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    let (added, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID}),
    );
    assert_eq!(added["status"], "ok", "{added}");
    assert!(
        !unseen_marks(&fx.env).contains(&id),
        "the earlier mark is gone"
    );
    let saved = lil_core::backup::records::load(&fx.env.env).unwrap();
    assert_eq!(saved.len(), 1, "{saved:?}");
    assert_ne!(saved[0].id, id);
    drop(app);
    fx.stop();
}

/// A new drive left unseen while `suite.toml` can't be read: whether it has a record isn't
/// known, so an add is refused in words that name no drive and point at nothing to remove,
/// only that LILITH couldn't read its list of backup drives and tries again every minute. Its
/// add reads `undoing` with the reason `unreadable` till the retry decides it, which it does
/// once the list can be read, with no restart; till then, readable again, it keeps those words.
#[test] // spec: OPS-050
fn a_left_drive_whose_list_cant_be_read_names_no_drive() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    // Its backup part damaged (`backup` not a table), the rest (the workspaces) as it was.
    let toml = fx.env.env.suite_toml();
    let kept = std::fs::read_to_string(&toml).unwrap();
    let mut damaged = String::from("backup = \"damaged\"\n");
    let mut in_backup = false;
    for line in kept.lines() {
        if line.starts_with('[') {
            in_backup = line.starts_with("[backup");
        }
        if !in_backup {
            damaged.push_str(line);
            damaged.push('\n');
        }
    }
    write_file(&toml, damaged.as_bytes());
    // The retry waits at its fail point while `hold` is set; `entered` says one has reached
    // it, so the file is restored only once no retry round can read it before the test does.
    let (hold, entered) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    // Let go however the test ends, a failed assertion included, so the core can stop.
    let _let_go = ClearOnDrop(hold.clone());
    {
        let (hold, entered) = (hold.clone(), entered.clone());
        fx.fp.on(
            "backup.before_left_retry",
            Box::new(move || {
                if hold.load(Ordering::SeqCst) {
                    entered.store(true, Ordering::SeqCst);
                }
                tokio::task::block_in_place(|| {
                    while hold.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                });
                Ok(())
            }),
        );
    }
    fx.left_retry = Some(Duration::from_millis(300));
    fx.away_poll = Some(Duration::from_millis(100));
    fx.start();
    let mut app = fx.app();
    wait_until("the list can't be read", || {
        add_refused(&mut app, GUID2) == LEFT_UNREADABLE
    });
    assert!(!LEFT_UNREADABLE.contains("Backup drive") && !LEFT_UNREADABLE.contains("remove"));
    hold.store(true, Ordering::SeqCst);
    fx.retry_until("a retry round waits at the fail point", || {
        entered.load(Ordering::SeqCst)
    });
    write_file(&toml, kept.as_bytes());
    // Readable again, the retry held: its words are still the list's, never a read failure of
    // the drive's backups.
    assert_eq!(add_refused(&mut app, GUID2), LEFT_UNREADABLE);
    assert_eq!(
        add_state_read(&mut app, &id),
        ("undoing".to_string(), Some("unreadable".to_string()))
    );
    assert_eq!(
        unseen_marks(&fx.env),
        std::slice::from_ref(&id),
        "still marked"
    );
    hold.store(false, Ordering::SeqCst);
    wait_until("the retry undoes it", || undone(&fx));
    drop(app);
    fx.stop();
}

/// A left drive whose list of destinations couldn't be read.
const LEFT_UNREADABLE: &str =
    "LILITH couldn't read its list of backup drives. It tries again every minute.";

/// A live undo whose record is removed but whose password entry can't be: its mark stays, so
/// no entry is left with nothing to finish it; it reads `undone` and refuses no other add, and
/// the retry removes the entry with no restart.
#[test] // spec: OPS-050
fn a_live_undo_whose_entry_stays_keeps_its_mark_till_the_retry() {
    let mut fx = Fx::new();
    fx.stop();
    fx.sheet_ack_within = Some(Duration::from_millis(500));
    fx.left_retry = Some(Duration::from_millis(300));
    fx.away_poll = Some(Duration::from_millis(100));
    fx.start();
    let mut app = fx.app();
    fx.store.refuse_remove.store(true, Ordering::SeqCst);
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let added = add_approved(&mut app, &args, &next_key());
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_until("the undo removes its record", || {
        lil_core::backup::records::load(&fx.env.env)
            .unwrap()
            .is_empty()
            && add_state_read(&mut app, &id) == ("undone".to_string(), None)
    });
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    assert_eq!(
        unseen_marks(&fx.env),
        std::slice::from_ref(&id),
        "still marked"
    );
    let other = app.tool(
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID2}),
        Some(&next_key()),
    );
    assert_eq!(other["status"], "pending_confirmation", "{other}");
    fx.store.refuse_remove.store(false, Ordering::SeqCst);
    fx.retry_until("the retry removes the entry", || {
        fx.store.get(&entry(&id)).unwrap().is_none() && undone(&fx)
    });
    assert_eq!(add_state_read(&mut app, &id), ("undone".to_string(), None));
    drop(app);
    fx.stop();
}

/// A live undo whose record stays, which the retry then keeps (its repository holds a backup
/// by then): the add stands, and its state reads `stood`, not its live undo's `undone`.
#[test] // spec: OPS-050
fn a_live_undo_the_retry_keeps_reads_stood() {
    let mut fx = Fx::new();
    fx.stop();
    fx.sheet_ack_within = Some(Duration::from_millis(500));
    fx.left_retry = Some(Duration::from_millis(300));
    fx.away_poll = Some(Duration::from_millis(100));
    fx.start();
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let added = add_approved(&mut app, &args, &next_key());
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    fx.toml_fails.store(true, Ordering::SeqCst);
    let other = json!({"kind": "drive", "volume_guid": GUID2});
    wait_until("the failed undo leaves the drive", || {
        let asked = app.tool("backup.destination_add", other.clone(), Some(&next_key()));
        asked["error"]["message"] == UNREMOVED_BLUE
    });
    assert_eq!(add_state_read(&mut app, &id), ("undoing".to_string(), None));
    put_snapshot_file(&fx.drive);
    fx.toml_fails.store(false, Ordering::SeqCst);
    fx.retry_until("the retry keeps it", || {
        add_state_read(&mut app, &id) == ("stood".to_string(), None)
    });
    assert_eq!(
        lil_core::backup::records::load(&fx.env.env).unwrap()[0].id,
        id
    );
    drop(app);
    fx.stop();
}

/// A retry with its key of an add a stopped core left whose record is gone and whose key the
/// start couldn't release: no record gives its label, so the refusal names no drive.
#[test] // spec: OPS-050
fn a_held_key_with_no_record_is_refused_in_words_naming_no_drive() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen_at(&mut fx, None);
    drop_record(&fx, &id);
    fx.fp.on(
        "backup.key_release",
        Box::new(|| Err(std::io::Error::other("the test fails the release"))),
    );
    fx.start();
    let mut cli = fx.panel_at(None);
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let retried = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(retried["error"]["code"], "state.unavailable", "{retried}");
    assert_eq!(retried["error"]["message"], NOTHING_ADDED, "{retried}");
    assert_owner_words("a held key's refusal", NOTHING_ADDED);
    assert!(!NOTHING_ADDED.contains("Backup drive"));
    drop(cli);
    fx.stop();
}

/// An undone add's refusal when no record gives its label.
const NOTHING_ADDED: &str = "Nothing was added. Add the backup drive again.";

/// An add of a drive whose earlier, undone add left folders that can't be removed first.
const REMNANTS: &str = "LILITH is still finishing undoing an earlier add of a backup drive. It \
                        tries again every minute, so try again in a minute or two. If you \
                        keep seeing this, make sure the drive isn't write-protected, then \
                        restart this PC.";

/// An add left unseen whose repository lists a backup at the next start: it is kept, listed
/// again, with its entry and folder, and its mark cleared.
#[test] // spec: OPS-050
fn an_unseen_add_whose_repository_holds_a_backup_is_kept() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    let one = json!([{"id": "aaaa1111", "time": "2026-12-01T10:00:00Z", "tags": ["manual"]}]);
    fx.drive
        .script(&[row(&["snapshots"], &[one.to_string()], 0)]);
    fx.start();
    wait_unmarked(&fx.env);
    let mut app = fx.app();
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(
        listed["structured"]["destinations"][0]["id"], id,
        "{listed}"
    );
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    drop(app);
    fx.stop();
}

/// An add left unseen whose repository's backups can't be read at the next start: never
/// undone on that, it stays marked and shown as `checking` only, with its entry and folder.
/// While the pass is held before it starts, an add is refused in the words for a check still
/// running; once the read has failed, in the words for a failed check, on its own drive too.
#[test] // spec: OPS-050
fn an_unseen_add_whose_backups_cant_be_read_stays_unused() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.drive.script(&[row(&["snapshots"], &[], 1)]);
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
    assert_eq!(add_refused(&mut app, GUID2), CHECKING_BLUE);
    assert_eq!(restic_calls(&fx.drive, "snapshots"), 0);
    holding.store(false, Ordering::SeqCst);
    wait_until("the backups are read", || {
        restic_calls(&fx.drive, "snapshots") == 1
    });
    assert_eq!(checking(&mut app), std::slice::from_ref(&id));
    let run = app.tool("backup.run", json!({"destination": id}), Some(&next_key()));
    checking_words(&run);
    // Unresolved, it holds every add back, on its own drive too.
    wait_until("the read has failed", || {
        add_refused(&mut app, GUID) == FAILED_BLUE
    });
    drop(app);
    fx.stop();
    assert_eq!(
        unseen_marks(&fx.env),
        std::slice::from_ref(&id),
        "still marked"
    );
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
}

/// A drive a stopped core left marked, its drive away: shown as `checking`, it can be removed
/// with its confirmation, which drops its record, its entry and its mark and leaves the drive
/// as it is; an add then goes through.
#[test] // spec: OPS-050
fn a_drive_left_checking_can_be_removed() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.start();
    let mut app = fx.app();
    assert_eq!(checking(&mut app), std::slice::from_ref(&id));
    let (removed, _) = approved(&mut app, "backup.destination_remove", json!({"id": id}));
    assert_eq!(removed["status"], "ok", "{removed}");
    assert!(unseen_marks(&fx.env).is_empty());
    assert!(
        lil_core::backup::records::load(&fx.env.env)
            .unwrap()
            .is_empty()
    );
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    let (added, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID2}),
    );
    assert_eq!(added["status"], "ok", "{added}");
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    drop(app);
    fx.stop();
}

/// The password can't be saved and the record can't be forgotten either: nothing else is
/// removed, so no drive is listed without its repository. The add (a new password) keeps its
/// mark, stays hidden and is left checking; the retry finishes it once the record can be
/// removed, with no password entry and nothing in the repository.
#[test] // spec: OPS-050
fn a_failed_add_whose_record_stays_keeps_its_mark_till_the_retry() {
    let mut fx = Fx::new();
    fx.stop();
    fx.away_poll = Some(Duration::from_millis(50));
    fx.start();
    let mut app = fx.app();
    // The default workspace's open records its id in suite.toml, after the app has connected:
    // that write comes first, so the add's are the only ones counted below.
    wait_id_recorded(&fx);
    fx.store.refuse_set.store(true, Ordering::SeqCst);
    // The add's record is written; the write that would forget it fails.
    let (writes, failing) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicBool::new(true)),
    );
    {
        let (writes, failing) = (writes.clone(), failing.clone());
        fx.fp.on(
            "store.suite_toml",
            Box::new(move || {
                if failing.load(Ordering::SeqCst) && writes.fetch_add(1, Ordering::SeqCst) >= 1 {
                    Err(std::io::Error::other("the test fails the record's removal"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    let (added, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID}),
    );
    assert_eq!(added["error"]["code"], "store.io", "{added}");
    let records = lil_core::backup::records::load(&fx.env.env).unwrap();
    assert_eq!(records.len(), 1, "the record stays");
    let id = records[0].id.clone();
    assert_eq!(
        unseen_marks(&fx.env),
        std::slice::from_ref(&id),
        "the mark stays"
    );
    assert!(
        fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir(),
        "the folders stay"
    );
    assert_eq!(
        checking(&mut app),
        std::slice::from_ref(&id),
        "hidden, left checking"
    );
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    failing.store(false, Ordering::SeqCst);
    fx.store.refuse_set.store(false, Ordering::SeqCst);
    fx.retry_until("the retry finishes the undo", || undone(&fx));
    drop(app);
    fx.stop();
}

/// The stand-in's `init` answers `repo_id` from now on (each add then makes its own folder).
fn init_as(fx: &Fx, repo_id: &str) {
    fx.drive.script(&[row(
        &["init"],
        &[json!({"message_type": "initialized", "id": repo_id, "repository": "x"}).to_string()],
        0,
    )]);
}

/// Removes the suite `state.db` and its side files, as `lil doctor` setting it aside leaves
/// the channel: the core starts with a fresh one.
#[allow(clippy::disallowed_methods)] // the test's own channel, its core stopped
fn fresh_suite_db(env: &TestEnv) {
    let db = env.env.suite_state_db();
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut name = db.clone().into_os_string();
        name.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(name));
    }
}

/// What `lil doctor`'s warning after a suite set-aside says (Appendix L "`lil doctor`'s backup
/// checks"), clause by clause: the marks went with the database, so an add whose sheet wasn't
/// known to be seen is listed as any other; a second drive takes the same password and shows
/// no sheet; removing one drive and adding it again shows none either; only once every drive
/// is removed does an add make a new password and show its sheet, and the old repository on
/// the drive stays as it was.
#[test] // spec: OPS-050, OPS-103
fn a_set_aside_suite_database_lists_an_undecided_add_and_only_removing_every_drive_gives_a_sheet() {
    let mut fx = Fx::new();
    let (first, _) = leave_unseen(&mut fx);
    fresh_suite_db(&fx.env);
    fx.start();
    let mut app = fx.app();
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(
        listed["structured"]["destinations"][0]["id"],
        json!(first),
        "{listed}"
    );
    assert_eq!(
        listed["structured"]["destinations"][0]["checking"], false,
        "{listed}"
    );
    let old_password = fx.shared.secrets.get(&entry(&first)).unwrap().unwrap();
    let old_marker = fx
        .drive
        .root
        .join(BACKUPS_FOLDER)
        .join(REPO_ID)
        .join(MARKER_FILE);
    let old_marker_text = std::fs::read(&old_marker).unwrap();
    let add = |app: &mut TestApp, guid: &str| {
        let (added, _) = approved(
            app,
            "backup.destination_add",
            json!({"kind": "drive", "volume_guid": guid}),
        );
        assert_eq!(added["status"], "ok", "{added}");
        added["structured"].clone()
    };
    let remove = |app: &mut TestApp, id: &str| {
        let (removed, _) = approved(app, "backup.destination_remove", json!({"id": id}));
        assert_eq!(removed["structured"], json!({"id": id}), "{removed}");
    };
    // A second drive: the same password, no sheet.
    init_as(&fx, "bbbb2222");
    let second = add(&mut app, GUID2);
    assert_eq!(second["recovery_sheet"], Value::Null, "{second}");
    let second = second["destination"]["id"].as_str().unwrap().to_string();
    // Only the first removed and added again: still no sheet.
    remove(&mut app, &first);
    init_as(&fx, "cccc3333");
    let again = add(&mut app, GUID);
    assert_eq!(again["recovery_sheet"], Value::Null, "{again}");
    let again = again["destination"]["id"].as_str().unwrap().to_string();
    // Every drive removed: the next add makes a new password and shows its sheet.
    remove(&mut app, &again);
    remove(&mut app, &second);
    // The drive still holds the old repositories, which no destination names now: the panel
    // says it holds backups, and adding it anyway works.
    assert_eq!(candidate(&mut app, GUID)["has_backups"], true);
    init_as(&fx, "dddd4444");
    let fresh = add(&mut app, GUID);
    assert!(fresh["recovery_sheet"].is_object(), "{fresh}");
    let fresh_id = fresh["destination"]["id"].as_str().unwrap().to_string();
    shown(&mut app, &json!({"structured": fresh}));
    let new_password = fx.shared.secrets.get(&entry(&fresh_id)).unwrap().unwrap();
    assert_ne!(
        new_password.expose(),
        old_password.expose(),
        "a new password"
    );
    // The old repository is untouched.
    assert_eq!(std::fs::read(&old_marker).unwrap(), old_marker_text);
    drop(app);
    fx.stop();
}

/// The password can't be saved for an add that took the existing password, and its record
/// can't be forgotten either: its record and empty repository stay, listed, and the answer says
/// so and what to do; a run says to reconnect it, and `lil backup reconnect` offers it.
#[test] // spec: OPS-050, OPS-103
fn a_failed_add_of_a_second_drive_whose_record_stays_says_how_to_fix_it() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    add_drive(&mut app);
    // As above: the open's write of the workspace id comes before the counted ones.
    wait_id_recorded(&fx);
    fx.store.refuse_set.store(true, Ordering::SeqCst);
    // The second add's record is written; the write that would forget it fails.
    let writes = Arc::new(AtomicUsize::new(0));
    {
        let writes = writes.clone();
        fx.fp.on(
            "store.suite_toml",
            Box::new(move || {
                if writes.fetch_add(1, Ordering::SeqCst) >= 1 {
                    Err(std::io::Error::other("the test fails the record's removal"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    init_as(&fx, "bbbb2222");
    let (added, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID2}),
    );
    assert_eq!(added["error"]["code"], "store.io", "{added}");
    let words = added["error"]["message"].as_str().unwrap().to_string();
    assert!(
        words.starts_with("The backup password can't be saved in Credential Manager: "),
        "{words}"
    );
    assert!(
        words.ends_with(
            ". RED is still listed, but its password isn't on this PC: run lil backup reconnect, \
             or remove RED in the Backups panel."
        ),
        "{words}"
    );
    assert_owner_words("the add's answer", &words);
    // Announced, so the panel shows the card its answer speaks of.
    let mut seen = Vec::new();
    let mut changed = Value::Null;
    while changed["destination"].is_null() {
        let next = next_change(&mut app, &mut seen);
        if lil_core::backup::records::load(&fx.env.env)
            .unwrap()
            .iter()
            .any(|r| next["destination"] == r.id.as_str() && r.volume_guid == GUID2)
        {
            changed = next;
        }
    }
    // Nothing removed: its record and its empty repository, listed as any other.
    let records = lil_core::backup::records::load(&fx.env.env).unwrap();
    assert_eq!(records.len(), 2, "{records:?}");
    let second = records
        .iter()
        .find(|r| r.volume_guid == GUID2)
        .unwrap()
        .id
        .clone();
    assert!(
        fx.drive
            .root2
            .join(BACKUPS_FOLDER)
            .join("bbbb2222")
            .is_dir()
    );
    assert!(checking(&mut app).is_empty());
    assert!(fx.store.get(&entry(&second)).unwrap().is_none());
    // A run of it says to reconnect it.
    let submitted = app.tool(
        "backup.run",
        json!({"destination": second}),
        Some(&next_key()),
    );
    let reconnect_words = lil_core::backup::run::wrong_password_message("RED");
    assert_eq!(submitted["status"], "ok", "{submitted}");
    let job = submitted["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    let waited = app.tool("job.wait", json!({"job_id": job, "timeout_s": 60}), None);
    let ended = &waited["structured"]["job"];
    assert_eq!(ended["status"], "failed", "{waited}");
    assert_eq!(ended["error"]["code"], "backup.wrong_password", "{waited}");
    assert_eq!(ended["error"]["message"], reconnect_words, "{waited}");
    // lil backup reconnect offers it.
    let mut cli = fx.cli();
    let found = reconnectable(&mut cli);
    assert_eq!(found["status"], "ok", "{found}");
    assert!(
        found["drives"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["volume_guid"] == GUID2),
        "{found}"
    );
    drop(cli);
    drop(app);
    fx.stop();
}
