//! A retry of an add with its key, answered from its stored `ok` or refused: what is known of the
//! add's drive and its key at that moment decides.

use super::*;

/// Holds every replay whose tool has a `replay` hook at `tools.before_replay_hook` while the
/// first flag is set; the second says one got there.
fn hold_replays(fx: &Fx) -> (Arc<AtomicBool>, Arc<AtomicBool>) {
    let holding = Arc::new(AtomicBool::new(true));
    let reached = Arc::new(AtomicBool::new(false));
    {
        let (holding, reached) = (holding.clone(), reached.clone());
        fx.fp.on(
            "tools.before_replay_hook",
            Box::new(move || {
                reached.store(true, Ordering::SeqCst);
                if holding.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test holds the replay"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    (holding, reached)
}

/// Sends a retry of the add with `key` from `cli` on its own thread: its answer, and `cli`.
fn retry_on_a_thread(cli: RawPipe, key: &str) -> std::thread::JoinHandle<(RawPipe, Value)> {
    let (mut cli, key) = (cli, key.to_string());
    std::thread::spawn(move || {
        let args = json!({"kind": "drive", "volume_guid": GUID});
        let answer = cli.tool("backup.destination_add", args, Some(&key));
        (cli, answer)
    })
}

/// A retry that read its add's stored `ok` while the key was held,
/// and is asked about only once the key is released, the add undone and the same drive added
/// again under a new id (the fail point `tools.before_replay_hook` holds it meanwhile), is
/// refused by what the `ok` says: its destination has no record now, so that add didn't stay.
/// No guard is left by then, so only that check refuses it.
#[test] // spec: OPS-050
fn an_undone_adds_replay_after_a_re_add_is_refused_by_content() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen(&mut fx);
    let fails = Arc::new(AtomicBool::new(true));
    erring_while(&fx, "backup.key_release", &fails);
    let (holding, reached) = hold_replays(&fx);
    fx.left_retry = Some(Duration::from_millis(300));
    fx.start();
    let mut cli = fx.panel();
    let wrote = cli.tool("test.write", json!({"label": "w"}), Some(&next_key()));
    assert_eq!(wrote["status"], "ok", "{wrote}");
    wait_until("its drive is done with", || {
        unseen_removed(&fx.env) == [(id.clone(), true)]
    });
    let retry = retry_on_a_thread(cli, &key);
    wait_until("the retry read its stored ok", || {
        reached.load(Ordering::SeqCst)
    });
    fails.store(false, Ordering::SeqCst);
    // The key goes first, then the record of its release drops the mark: wait for both.
    wait_until("the retry released the key and dropped the mark", || {
        key_rows(&fx.env, &key) == 0 && unseen_marks(&fx.env).is_empty()
    });
    // The same drive, added again: a new id.
    fx.drive.script(&[]);
    let mut app = fx.app();
    let again = add_drive(&mut app);
    assert_ne!(again["destination"]["id"], id, "{again}");
    holding.store(false, Ordering::SeqCst);
    let (cli, answer) = retry.join().unwrap();
    assert_eq!(answer["error"]["code"], "state.unavailable", "{answer}");
    let message = answer["error"]["message"].as_str().unwrap();
    assert_eq!(
        message,
        "That add of BLUE didn't stay. Check the Backups panel, and add it again if it isn't \
         listed."
    );
    assert_owner_words("the replay of an add that didn't stay", message);
    drop(cli);
    drop(app);
    fx.stop();
}

/// A retry that read its add's stored `ok` while the key was held, and is asked
/// about once the key is released while the drive is still left (hidden, its record still
/// there: its backups can't be read), is refused in the still-checking words for that drive,
/// never answered with the `ok`.
#[test] // spec: OPS-050
fn a_replay_of_a_hidden_drives_add_gets_the_still_checking_words() {
    let mut fx = Fx::new();
    let (_, key) = leave_unseen(&mut fx);
    fx.drive.script(&[row(&["snapshots"], &[], 1)]);
    let fails = Arc::new(AtomicBool::new(true));
    erring_while(&fx, "backup.key_release", &fails);
    let (holding, reached) = hold_replays(&fx);
    fx.left_retry = Some(Duration::from_millis(300));
    fx.start();
    let mut app = fx.app();
    wait_until("the read has failed", || {
        add_refused(&mut app, GUID) == FAILED_BLUE
    });
    let cli = fx.panel();
    let retry = retry_on_a_thread(cli, &key);
    wait_until("the retry read its stored ok", || {
        reached.load(Ordering::SeqCst)
    });
    fails.store(false, Ordering::SeqCst);
    wait_until("the retry released the key", || {
        key_rows(&fx.env, &key) == 0
    });
    holding.store(false, Ordering::SeqCst);
    let (cli, answer) = retry.join().unwrap();
    assert_eq!(
        answer["error"]["code"], "backup.destination_missing",
        "{answer}"
    );
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(
        [FAILED_BLUE, CHECKING_BLUE].contains(&message),
        "the still-checking words: {answer}"
    );
    drop(cli);
    drop(app);
    fx.stop();
}

/// A retry that read a live add's stored `ok` (held at `tools.before_replay_hook`) while its
/// sheet was still awaited, asked about once the add is undone with its record gone but its
/// entry kept (hidden, its mark left for the retry): refused by what the `ok` says, the add's
/// own label, "didn't stay". The undo waits for the retry to reach the hold.
#[test] // spec: OPS-050
fn a_replay_read_before_a_live_undo_is_refused_as_an_add_that_didnt_stay() {
    let mut fx = Fx::new();
    fx.stop();
    fx.sheet_ack_within = Some(Duration::from_millis(300));
    let (holding, reached) = hold_replays(&fx);
    {
        let reached = reached.clone();
        fx.fp.on(
            "backup.before_unseen_undo",
            Box::new(move || {
                tokio::task::block_in_place(|| {
                    while !reached.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                });
                Ok(())
            }),
        );
    }
    // However the test ends, the holds let go, so a failure never leaves the core held.
    let _let_go = LetGo {
        set: vec![reached.clone()],
        clear: vec![holding.clone()],
    };
    fx.start();
    let mut app = fx.app();
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut cli, &args, &key);
    let added = cli.tool("backup.destination_add", args, Some(&key));
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    fx.store.refuse_remove.store(true, Ordering::SeqCst);
    let retry = retry_on_a_thread(fx.panel(), &key);
    wait_until("the retry read its stored ok", || {
        reached.load(Ordering::SeqCst)
    });
    wait_until("the add is undone, its entry kept", || {
        lil_core::backup::records::load(&fx.env.env)
            .unwrap()
            .is_empty()
            && add_state_read(&mut app, &id) == ("undone".to_string(), None)
    });
    assert_eq!(
        unseen_marks(&fx.env),
        std::slice::from_ref(&id),
        "its mark is left"
    );
    holding.store(false, Ordering::SeqCst);
    let (retried, answer) = retry.join().unwrap();
    assert_eq!(answer["error"]["code"], "state.unavailable", "{answer}");
    let message = answer["error"]["message"].as_str().unwrap();
    assert_eq!(
        message,
        "That add of BLUE didn't stay. Check the Backups panel, and add it again if it isn't \
         listed."
    );
    assert!(!message.contains("Backup drive"));
    fx.store.refuse_remove.store(false, Ordering::SeqCst);
    drop(retried);
    drop(cli);
    drop(app);
    fx.stop();
}

/// A retry asked about while its drive is still checked (its backups unreadable, hidden),
/// held between `refuse_gone`'s read of the hidden drives and its check by name
/// (`backup.before_gone_check`), while the left drives' retry (held at its fail point till
/// then) keeps the drive: the check by name finds nothing left, reads the hidden drives again,
/// and the kept add's stored `ok` is its answer, never "can't tell yet".
#[test] // spec: OPS-050
fn a_replay_while_its_drive_is_kept_gets_the_stored_ok() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen(&mut fx);
    fx.drive.script(&[row(&["snapshots"], &[], 1)]);
    let fails = Arc::new(AtomicBool::new(true));
    erring_while(&fx, "backup.key_release", &fails);
    let (holding, reached) = hold_replays(&fx);
    let (gate, gated) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (gone, gone_held, gone_release) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    {
        let (gate, gated, gone_held) = (gate.clone(), gated.clone(), gone_held.clone());
        fx.fp.on(
            "backup.before_left_retry",
            Box::new(move || {
                if gate.load(Ordering::SeqCst) {
                    gated.store(true, Ordering::SeqCst);
                    tokio::task::block_in_place(|| {
                        while !gone_held.load(Ordering::SeqCst) {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                    });
                }
                Ok(())
            }),
        );
    }
    {
        let (gone, gone_held, gone_release) =
            (gone.clone(), gone_held.clone(), gone_release.clone());
        fx.fp.on(
            "backup.before_gone_check",
            Box::new(move || {
                if gone.load(Ordering::SeqCst) {
                    gone_held.store(true, Ordering::SeqCst);
                    tokio::task::block_in_place(|| {
                        while !gone_release.load(Ordering::SeqCst) {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                    });
                }
                Ok(())
            }),
        );
    }
    // However the test ends, the holds let go, so a failure never leaves the core held.
    let _let_go = LetGo {
        set: vec![reached.clone(), gone_held.clone(), gone_release.clone()],
        clear: vec![holding.clone()],
    };
    // The replay is let go only once its key is released and no longer held, by whichever path
    // released it: a retry round (`Backups::decide_left`, on `Release::Done`) or the workspace's
    // key retry (`Backups::release_pending`). Each drops the held key after it records the key
    // released, then hits `backup.key_unheld`. Else the replay would be refused as a held key's,
    // never reaching the check by content this test is about.
    let unheld = Arc::new(AtomicBool::new(false));
    {
        let unheld = unheld.clone();
        fx.fp.on(
            "backup.key_unheld",
            Box::new(move || {
                unheld.store(true, Ordering::SeqCst);
                Ok(())
            }),
        );
    }
    fx.left_retry = Some(Duration::from_millis(300));
    fx.start();
    let mut app = fx.app();
    wait_until("the read has failed", || {
        add_refused(&mut app, GUID) == FAILED_BLUE
    });
    let retry = retry_on_a_thread(fx.panel(), &key);
    wait_until("the retry read its stored ok", || {
        reached.load(Ordering::SeqCst)
    });
    fails.store(false, Ordering::SeqCst);
    wait_until("the key is released and no longer held", || {
        unheld.load(Ordering::SeqCst) && unseen_released(&fx.env) == [(id.clone(), true)]
    });
    // A retry round waits, with the lock, till the replay is held; then it keeps the drive.
    gate.store(true, Ordering::SeqCst);
    fx.retry_until("a retry round waits at its fail point", || {
        gated.load(Ordering::SeqCst)
    });
    put_snapshot_file(&fx.drive);
    gone.store(true, Ordering::SeqCst);
    holding.store(false, Ordering::SeqCst);
    wait_until("the round keeps the drive", || {
        unseen_marks(&fx.env).is_empty() && checking(&mut app).is_empty()
    });
    gone_release.store(true, Ordering::SeqCst);
    let (cli, answer) = retry.join().unwrap();
    assert_eq!(answer["status"], "ok", "{answer}");
    assert_eq!(answer["structured"]["destination"]["id"], id, "{answer}");
    drop(cli);
    drop(app);
    fx.stop();
}

/// A retry with the key of an add left as a core that stopped right after it would leave it
/// (its undo skipped by `backup.before_unseen_undo`: hidden, marked, its record there, never
/// checked by this core): nothing can tell yet whether it was added, and the refusal says so.
#[test] // spec: OPS-050
fn a_replay_of_an_add_left_unchecked_cant_be_told_yet() {
    let mut fx = Fx::new();
    let ws = fx.ws.clone();
    let (id, key) = leave_unseen_running(&mut fx, Some(&ws));
    let (holding, reached) = hold_replays(&fx);
    let retry = retry_on_a_thread(fx.panel(), &key);
    wait_until("the retry read its stored ok", || {
        reached.load(Ordering::SeqCst)
    });
    holding.store(false, Ordering::SeqCst);
    let (cli, answer) = retry.join().unwrap();
    assert_eq!(answer["error"]["code"], "state.unavailable", "{answer}");
    assert_eq!(
        answer["error"]["message"],
        "LILITH can't tell yet whether that backup drive was added. Check the Backups panel \
         before you add it again.",
        "{answer}"
    );
    assert_eq!(
        lil_core::backup::records::load(&fx.env.env).unwrap()[0].id,
        id
    );
    drop(cli);
    fx.stop();
}

/// An ask to add drive B never waits for the destinations' lock over a mark whose record is
/// gone on drive A: here a retry round holds the lock (at `backup.before_left_retry`) while the
/// ask runs on its own thread, and it is answered.
#[test] // spec: OPS-050
fn an_ask_for_another_drive_never_waits_for_a_remnants_lock() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.store.refuse_remove.store(true, Ordering::SeqCst);
    let (gate, gated) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    {
        let (gate, gated) = (gate.clone(), gated.clone());
        fx.fp.on(
            "backup.before_left_retry",
            Box::new(move || {
                if gate.load(Ordering::SeqCst) {
                    gated.store(true, Ordering::SeqCst);
                    tokio::task::block_in_place(|| {
                        while gate.load(Ordering::SeqCst) {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                    });
                }
                Ok(())
            }),
        );
    }
    fx.left_retry = Some(Duration::from_millis(300));
    fx.start();
    wait_until("its record is removed, its entry kept", || {
        lil_core::backup::records::load(&fx.env.env)
            .unwrap()
            .is_empty()
    });
    assert_eq!(unseen_marks(&fx.env), std::slice::from_ref(&id));
    gate.store(true, Ordering::SeqCst);
    // Lets the round go however the test ends, so a failure here never leaves the core held.
    let _let_go = ClearOnDrop(gate.clone());
    fx.retry_until("a retry round holds the lock", || {
        gated.load(Ordering::SeqCst)
    });
    let mut asker = fx.app();
    let asked = Arc::new(Mutex::new(None));
    let ask = {
        let asked = asked.clone();
        std::thread::spawn(move || {
            let answer = asker.tool(
                "backup.destination_add",
                json!({"kind": "drive", "volume_guid": GUID2}),
                Some(&next_key()),
            );
            *asked.lock().unwrap() = Some(answer);
            asker
        })
    };
    wait_until("the ask is answered while the lock is held", || {
        asked.lock().unwrap().is_some()
    });
    let answer = asked.lock().unwrap().take().unwrap();
    assert_eq!(answer["status"], "pending_confirmation", "{answer}");
    gate.store(false, Ordering::SeqCst);
    drop(ask.join().unwrap());
    fx.store.refuse_remove.store(false, Ordering::SeqCst);
    fx.stop();
}

/// When dropped, a panic's unwinding included, sets each flag of `set` and clears each of
/// `clear`: the release flags of a test's holds, so a failure never leaves the core held.
struct LetGo {
    set: Vec<Arc<AtomicBool>>,
    clear: Vec<Arc<AtomicBool>>,
}

impl Drop for LetGo {
    fn drop(&mut self) {
        for flag in &self.set {
            flag.store(true, Ordering::SeqCst);
        }
        for flag in &self.clear {
            flag.store(false, Ordering::SeqCst);
        }
    }
}

/// A key its workspace's open couldn't release is held, then the start's pass
/// keeps the drive (its repository holds a backup): the kept add's stored `ok` is right, so a
/// retry with its key gets it, the held entry dropped.
#[test] // spec: OPS-050
fn a_held_key_whose_drive_is_kept_replays_its_stored_ok() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen(&mut fx);
    let one = json!([{"id": "aaaa1111", "time": "2026-12-01T10:00:00Z", "tags": ["manual"]}]);
    fx.drive
        .script(&[row(&["snapshots"], &[one.to_string()], 0)]);
    let fails = Arc::new(AtomicBool::new(true));
    erring_while(&fx, "backup.key_release", &fails);
    let holding = Arc::new(AtomicBool::new(true));
    erring_while(&fx, "backup.before_unseen_pass", &holding);
    fx.start();
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    // The open of `w` couldn't release the key: it is held, and its replay refused in the
    // words for its drive still being checked.
    let refused = cli.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(refused["status"], "error", "{refused}");
    holding.store(false, Ordering::SeqCst);
    wait_unmarked(&fx.env);
    let replay = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(replay["status"], "ok", "{replay}");
    assert_eq!(replay["structured"]["destination"]["id"], id, "{replay}");
    assert_eq!(key_rows(&fx.env, &key), 1, "the kept add's key stays");
    drop(cli);
    fx.stop();
}

/// A read-write open whose release of a pending key fails (the fail point
/// `backup.key_release`) opens as usual: the workspace stays writable for other calls, a retry
/// with that key is refused in the words for an undone add's key that can't be released, and
/// the retry every `Setup::left_retry` releases it, so the same key then runs as a new call.
#[test] // spec: OPS-050
fn a_pending_key_that_cant_be_released_is_refused_till_a_retry_releases_it() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen(&mut fx);
    let fails = Arc::new(AtomicBool::new(true));
    let tried = fx.count("backup.key_release");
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
    // The start's pass and the workspace's open run side by side: the pass waits till the
    // open has tried the key, so the key is held while the add's record still gives its label.
    let pass_held = Arc::new(AtomicBool::new(true));
    erring_while(&fx, "backup.before_unseen_pass", &pass_held);
    fx.left_retry = Some(Duration::from_millis(300));
    fx.start();
    let mut cli = fx.panel();
    wait_until("the open tries the key", || {
        tried.load(Ordering::SeqCst) > 0
    });
    pass_held.store(false, Ordering::SeqCst);
    let wrote = cli.tool("test.write", json!({"label": "w"}), Some(&next_key()));
    assert_eq!(
        wrote["status"], "ok",
        "the workspace stays writable: {wrote}"
    );
    wait_until("its drive is done with", || {
        unseen_removed(&fx.env) == [(id.clone(), true)]
    });
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let retry = cli.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(retry["error"]["code"], "state.unavailable", "{retry}");
    let message = retry["error"]["message"].as_str().unwrap();
    assert_eq!(
        message,
        "Nothing was added. Add BLUE as a backup drive again."
    );
    assert_owner_words(
        "the retry of a key its workspace's open couldn't release",
        message,
    );
    assert_eq!(key_rows(&fx.env, &key), 1);
    fails.store(false, Ordering::SeqCst);
    wait_unmarked(&fx.env);
    assert_eq!(key_rows(&fx.env, &key), 0);
    // An app to ask, so the new call stops at its confirmation.
    let app = fx.app();
    let again = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(
        again["status"], "pending_confirmation",
        "a new call: {again}"
    );
    drop(cli);
    drop(app);
    fx.stop();
}

/// A read-write open that can't read the new drives' marks at all (the fail point
/// `backup.unseen_read`) opens as usual: a write goes through and another tool's retry is
/// replayed as usual, but a retry of a stored `backup.destination_add` is refused in its own
/// words. Once the marks can be read, the retry every `Setup::left_retry` releases the key and
/// lifts the refusal: the same key then runs as a new call.
#[test] // spec: OPS-050
fn while_the_marks_are_unreadable_an_adds_replay_is_refused() {
    let mut fx = Fx::new();
    let (_, key) = leave_unseen(&mut fx);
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
    fx.left_retry = Some(Duration::from_millis(300));
    fx.start();
    let mut cli = fx.panel();
    let write_key = next_key();
    let wrote = cli.tool("test.write", json!({"label": "w"}), Some(&write_key));
    assert_eq!(
        wrote["status"], "ok",
        "the workspace stays writable: {wrote}"
    );
    let again = cli.tool("test.write", json!({"label": "w"}), Some(&write_key));
    assert_eq!(again, wrote, "another tool's retry is replayed");
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let retry = cli.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(retry["error"]["code"], "state.unavailable", "{retry}");
    let message = retry["error"]["message"].as_str().unwrap();
    assert_eq!(
        message,
        "LILITH can't tell yet whether that backup drive was added. Check the Backups panel \
         before you add it again."
    );
    assert_owner_words(
        "the retry of an add while the marks are unreadable",
        message,
    );
    assert_eq!(key_rows(&fx.env, &key), 1);
    fails.store(false, Ordering::SeqCst);
    wait_until("the retry releases the key", || {
        key_rows(&fx.env, &key) == 0
    });
    // A new call: this start couldn't read the marks, so its add is refused at its ask.
    let again = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(
        again["error"]["message"],
        "LILITH couldn't read which backup drives it is still checking. Start LILITH again \
         before adding a drive.",
        "{again}"
    );
    drop(cli);
    fx.stop();
}

/// A key left pending (its add undone in `w` while `w2` is the default) stays pending
/// across a restart with `w2` still the default: the next start neither drops the mark nor
/// touches `w`'s `state.db`. Made the default again, `w`'s open by a call releases it, and that
/// call runs as a new one.
#[test] // spec: OPS-050
fn a_pending_key_stays_pending_across_a_restart_till_its_workspace_opens() {
    let logs = captured();
    let mut fx = Fx::new();
    let (id, key) = leave_unseen(&mut fx);
    let other = fx.env.make_workspace("w2");
    fx.env.register_workspace(&other, true);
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
    fx.stop();
    assert_eq!(unseen_released(&fx.env), [(id.clone(), false)]);
    let before = logs.0.lock().unwrap().len();
    fx.start();
    wait_until("the start's pass keeps the mark", || {
        logs.0.lock().unwrap()[before..]
            .iter()
            .any(|l| l.contains("keeps its mark till its add's key is released") && l.contains(&id))
    });
    assert_eq!(unseen_released(&fx.env), [(id.clone(), false)]);
    assert_eq!(unseen_removed(&fx.env), [(id.clone(), true)]);
    assert_eq!(key_rows(&fx.env, &key), 1);
    let mut app = fx.app_in(&other);
    assert_eq!(add_state_read(&mut app, &id), ("undone".to_string(), None));
    drop(app);
    fx.env.register_workspace(&fx.ws, true);
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let again = app.tool("backup.destination_add", args, Some(&key));
    assert_eq!(
        again["status"], "pending_confirmation",
        "a new call: {again}"
    );
    assert!(unseen_marks(&fx.env).is_empty());
    drop(app);
    fx.stop();
}
