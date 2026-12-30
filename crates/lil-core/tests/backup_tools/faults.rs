//! What Diagnostics is told of a step of an add, a reconnect or a remove that fails (QA-106,
//! QA-114): a fault in any task the new drive passes through on its way to being settled, and
//! what stays behind, whose finding is verified once it is gone or is no trouble any more. What
//! becomes of the drive itself is tested in the files beside this one.

use super::*;

/// Panics the first time the fail point `name` is met from now on.
fn panic_once(fx: &Fx, name: &'static str) {
    let panics = AtomicBool::new(true);
    fx.fp.on(
        name,
        Box::new(move || {
            assert!(!panics.swap(false, Ordering::SeqCst), "a fault at {name}");
            Ok(())
        }),
    );
}

/// The findings of `code`, each whole.
fn findings(pipe: &mut RawPipe, code: &str) -> Vec<Value> {
    let listed = pipe.tool_ok("diagnostics.findings", json!({}), None);
    let of_code = |f: &&Value| f["code"] == code;
    let found = listed["findings"].as_array().unwrap().iter();
    found
        .filter(of_code)
        .map(|f| pipe.tool_ok("diagnostics.finding", json!({"id": f["id"]}), None))
        .collect()
}

/// Marks the one finding of the core's upkeep as fixed, and returns its id.
fn mark_fixed(pipe: &mut RawPipe) -> Value {
    let mut found = Vec::new();
    wait_until("the failure is reported", || {
        found = findings(pipe, "core.upkeep_failed");
        !found.is_empty()
    });
    assert_eq!(found.len(), 1, "{found:?}");
    let id = found[0]["finding"]["id"].clone();
    pipe.tool_ok(
        "diagnostics.mark_fixed",
        json!({"id": id}),
        Some(&next_key()),
    );
    assert_ne!(state_of(pipe, &id), "verified_fixed");
    id
}

/// The state of the finding `id` now.
fn state_of(pipe: &mut RawPipe, id: &Value) -> Value {
    pipe.tool_ok("diagnostics.finding", json!({"id": id}), None)["finding"]["state"].clone()
}

/// The second write of `suite.toml` from now on fails, at the fail point its writes meet.
fn second_toml_write_fails(fx: &Fx) {
    let writes = AtomicUsize::new(0);
    fx.fp.on(
        "store.suite_toml",
        Box::new(move || match writes.fetch_add(1, Ordering::SeqCst) {
            1 => Err(std::io::Error::other("the test fails the write")),
            _ => Ok(()),
        }),
    );
}

/// A core whose left drives' retry looks every 50 ms.
fn quick_retry() -> Fx {
    let mut fx = Fx::new();
    fx.stop();
    fx.away_poll = Some(Duration::from_millis(50));
    fx.start();
    fx
}

/// A panic in any task that holds a new drive whose add isn't settled is a `core.bug` that says
/// where it happened: the task that waits for the sheet, before and after it was seen, the
/// dispatcher's that frees the key of a call that ended before its hook, and the one that undoes
/// what that call held. A panic in the call itself is its answer, kept among the recent errors.
#[test] // spec: QA-106, QA-113, OPS-050
fn a_fault_in_any_task_that_holds_a_new_drive_is_reported() {
    for (faults, seen) in [
        (&["backup.before_delivery_wait"][..], false),
        (&["backup.before_unseen_clear"], true),
        (
            &["tools.before_finished", "tools.before_unsettled_release"],
            false,
        ),
        (&["tools.before_finished", "backup.unseen_clear"], false),
    ] {
        let mut fx = Fx::new();
        let mut app = fx.app();
        let args = json!({"kind": "drive", "volume_guid": GUID});
        let key = next_key();
        let pending = app.tool("backup.destination_add", args.clone(), Some(&key));
        app.call(
            "app/confirmation.answer",
            json!({"confirmation_id": pending["confirmation_id"], "answer": "approve"}),
        );
        // From here, so the ask's own call meets none of them.
        for fault in faults {
            panic_once(&fx, fault);
        }
        let added = app.tool("backup.destination_add", args, Some(&key));
        let last = *faults.last().unwrap();
        if faults.len() == 1 {
            assert_eq!(added["status"], "ok", "{last}: {added}");
        } else {
            assert_eq!(added["error"]["code"], "core.bug", "{last}: {added}");
            let recent = fx.cli().tool_ok("diagnostics.recent", json!({}), None);
            let kept = recent["errors"].as_array().unwrap().iter();
            let call =
                |e: &&Value| e["code"] == "core.bug" && e["last_tool"] == "backup.destination_add";
            assert_eq!(kept.filter(call).count(), 1, "{last}: {recent}");
        }
        if seen {
            shown(&mut app, &added);
        }
        let mut pipe = fx.cli();
        let mut bugs = Vec::new();
        wait_until("the fault is reported", || {
            bugs = findings(&mut pipe, "core.bug");
            !bugs.is_empty()
        });
        assert_eq!(bugs.len(), 1, "{last}: {bugs:?}");
        let data = &bugs[0]["occurrences"][0]["data"];
        assert_eq!(data["panic"], format!("a fault at {last}"), "{bugs:?}");
        drop((app, pipe));
        fx.stop();
    }
}

/// The call number `nth` (from 0) of the fail point `fault` panics in a task of the core's own
/// that nobody waits for, and the one before it fails: the panic is a `core.bug` that says where it
/// happened.
fn a_fault_nobody_waits_for_is_reported(fault: &'static str, nth: usize) {
    let mut fx = Fx::new();
    fx.stop();
    fx.away_poll = Some(Duration::from_millis(50));
    fx.left_retry = Some(Duration::from_millis(50));
    let calls = AtomicUsize::new(0);
    fx.fp.on(
        fault,
        Box::new(move || {
            let call = calls.fetch_add(1, Ordering::SeqCst);
            assert!(call != nth, "a fault at {fault}");
            match call + 1 == nth {
                true => Err(std::io::Error::other("the test fails the call")),
                false => Ok(()),
            }
        }),
    );
    fx.start();
    let mut pipe = fx.cli();
    let mut bugs = Vec::new();
    wait_until("the fault is reported", || {
        bugs = findings(&mut pipe, "core.bug");
        !bugs.is_empty()
    });
    assert_eq!(bugs.len(), 1, "{bugs:?}");
    let data = &bugs[0]["occurrences"][0]["data"];
    assert_eq!(data["panic"], format!("a fault at {fault}"), "{bugs:?}");
    drop(pipe);
    fx.stop();
}

#[test] // spec: QA-106, QA-113, OPS-050
fn a_fault_in_the_left_drives_retry_is_reported() {
    a_fault_nobody_waits_for_is_reported("backup.left_look", 0);
}

/// The marks are read as the core starts, then as the workspace opens, which fails: the keys'
/// retry reads them next.
#[test] // spec: QA-106, QA-113, OPS-050
fn a_fault_in_the_keys_retry_is_reported() {
    a_fault_nobody_waits_for_is_reported("backup.unseen_read", 2);
}

#[test] // spec: QA-106, QA-113, OPS-109
fn a_fault_in_the_integrity_pass_looks_is_reported() {
    a_fault_nobody_waits_for_is_reported("integrity.look", 0);
}

/// Opens `path` as another program that lets others read it, not remove it.
#[allow(clippy::disallowed_methods)] // the stand-in for a program outside the suite
fn open_unremovable(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;
    std::fs::File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(path)
}

/// The new folder of an add that failed is in use, so it can't be removed: that is a finding,
/// and once marked fixed it is verified when the retry has removed the folder.
#[test] // spec: QA-114, OPS-050
fn a_new_folder_that_stayed_is_verified_gone_by_the_retry() {
    let mut fx = quick_retry();
    let mut app = fx.app();
    wait_id_recorded(&fx);
    fx.store.refuse_set.store(true, Ordering::SeqCst);
    // The add's second write of suite.toml forgets its record: its folder goes next.
    let in_use = Arc::new(Mutex::new(None));
    {
        let (in_use, writes) = (in_use.clone(), AtomicUsize::new(0));
        let repo = fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID);
        let marker = repo.join(lil_core::backup::drive::MARKER_FILE);
        fx.fp.on(
            "store.suite_toml",
            Box::new(move || {
                if writes.fetch_add(1, Ordering::SeqCst) == 1 {
                    *in_use.lock().unwrap() = Some(open_unremovable(&marker)?);
                }
                Ok(())
            }),
        );
    }
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let added = add_approved(&mut app, &args, &next_key());
    assert_eq!(added["error"]["code"], "store.io", "{added}");
    assert!(in_use.lock().unwrap().is_some(), "the folder was in use");
    let mut pipe = fx.cli();
    let id = mark_fixed(&mut pipe);

    *in_use.lock().unwrap() = None;
    fx.retry_until("the retry removes the folder", || undone(&fx));
    wait_until("the finding is verified", || {
        state_of(&mut pipe, &id) == "verified_fixed"
    });
    drop((app, pipe));
    fx.stop();
}

/// An add that failed can't take its drive out of the list again: once the retry has, the
/// finding is verified.
#[test] // spec: QA-114, OPS-050
fn a_drive_that_stayed_listed_is_verified_gone_by_the_retry() {
    let mut fx = quick_retry();
    let mut app = fx.app();
    wait_id_recorded(&fx);
    fx.store.refuse_set.store(true, Ordering::SeqCst);
    second_toml_write_fails(&fx);
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let added = add_approved(&mut app, &args, &next_key());
    assert_eq!(added["error"]["code"], "store.io", "{added}");
    let mut pipe = fx.cli();
    let id = mark_fixed(&mut pipe);

    fx.retry_until("the retry undoes the add", || undone(&fx));
    wait_until("the finding is verified", || {
        state_of(&mut pipe, &id) == "verified_fixed"
    });
    drop((app, pipe));
    fx.stop();
}

/// A reconnect that couldn't save the password can't take the drive out of the list again. The
/// next one saves it, so the drive is rightly listed, and the finding is verified.
#[test] // spec: QA-114, OPS-103
fn a_drive_that_stayed_listed_is_settled_by_its_next_reconnect() {
    let mut fx = Fx::new();
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    let mut pipe = fx.cli();
    wait_id_recorded(&fx);
    fx.store.refuse_set.store(true, Ordering::SeqCst);
    second_toml_write_fails(&fx);
    let failed = reconnect(&mut pipe, GUID2, "cccc3333", SHEET);
    assert_eq!(failed["error"]["code"], "store.io", "{failed}");
    let id = mark_fixed(&mut pipe);

    fx.store.refuse_set.store(false, Ordering::SeqCst);
    let done = reconnect(&mut pipe, GUID2, "cccc3333", SHEET);
    assert_eq!(done["status"], "ok", "{done}");
    assert_eq!(done["added"], false, "it was listed: {done}");
    assert_eq!(state_of(&mut pipe, &id), "verified_fixed");
    drop(pipe);
    fx.stop();
}

/// An add a stopped core left can't be undone, and then its drive is removed: nothing is left to
/// undo, so the finding is verified.
#[test] // spec: QA-114, OPS-050
fn an_add_that_cant_be_undone_is_over_once_its_drive_is_removed() {
    let mut fx = Fx::new();
    let (dst, _) = leave_unseen(&mut fx);
    fx.drive
        .script(&[row(&["snapshots"], &[restic_failure("Fatal: it broke")], 1)]);
    fx.start();
    let mut app = fx.app();
    let mut pipe = fx.cli();
    let id = mark_fixed(&mut pipe);

    let (removed, _) = approved(&mut app, "backup.destination_remove", json!({"id": dst}));
    assert_eq!(removed["status"], "ok", "{removed}");
    assert_eq!(state_of(&mut pipe, &id), "verified_fixed");
    drop((app, pipe));
    fx.stop();
}

/// The password of a removed drive stays in the store of passwords: the retry removes it, and
/// the finding is verified.
#[test] // spec: QA-114, OPS-051
fn a_removed_drives_password_that_stayed_is_removed_by_the_retry() {
    let mut fx = quick_retry();
    let mut app = fx.app();
    let dst = add_drive(&mut app)["destination"]["id"].clone();
    let password = entry(dst.as_str().unwrap());
    fx.store.refuse_remove.store(true, Ordering::SeqCst);
    let (removed, _) = approved(&mut app, "backup.destination_remove", json!({"id": dst}));
    assert_eq!(removed["status"], "ok", "{removed}");
    assert!(fx.store.get(&password).unwrap().is_some());
    let mut pipe = fx.cli();
    let id = mark_fixed(&mut pipe);

    fx.store.refuse_remove.store(false, Ordering::SeqCst);
    fx.retry_until("the retry removes the password", || {
        fx.store.get(&password).unwrap().is_none()
    });
    wait_until("the finding is verified", || {
        state_of(&mut pipe, &id) == "verified_fixed"
    });
    drop((app, pipe));
    fx.stop();
}

/// The password of a removed drive stays, and you put its entry back in `suite.toml` by hand, whole
/// or damaged: the password is rightly there, so the retry lets go of it and verifies the finding,
/// and it stays when the entry is missing for a moment later.
#[test] // spec: QA-114, OPS-051
fn a_password_is_kept_once_its_drive_is_listed_again() {
    for damaged in [false, true] {
        let mut fx = quick_retry();
        let mut app = fx.app();
        let dst = add_drive(&mut app)["destination"]["id"].clone();
        let dst = dst.as_str().unwrap();
        let suite = fx.env.env.suite_toml();
        let listed = std::fs::read(&suite).unwrap();
        fx.store.refuse_remove.store(true, Ordering::SeqCst);
        let (removed, _) = approved(&mut app, "backup.destination_remove", json!({"id": dst}));
        assert_eq!(removed["status"], "ok", "{removed}");
        fx.store.refuse_remove.store(false, Ordering::SeqCst);
        let mut pipe = fx.cli();
        let id = mark_fixed(&mut pipe);
        let looks = Arc::new(AtomicUsize::new(0));
        {
            let looks = looks.clone();
            fx.fp.on(
                "backup.left_look",
                Box::new(move || {
                    looks.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                }),
            );
        }
        // A retry is due at the next look, and has ended by the one after it.
        let one_retry = || {
            let before = looks.load(Ordering::SeqCst);
            fx.retry_due();
            wait_until("a retry", || looks.load(Ordering::SeqCst) >= before + 3);
        };

        let unlisted = std::fs::read(&suite).unwrap();
        write_file(&suite, &listed);
        if damaged {
            damage_entry(&fx, dst);
        }
        one_retry();
        write_file(&suite, &unlisted);
        one_retry();
        let password = fx.store.get(&entry(dst)).unwrap();
        assert!(password.is_some(), "damaged: {damaged}");
        assert_eq!(state_of(&mut pipe, &id), "verified_fixed", "{damaged}");
        drop((app, pipe));
        fx.stop();
    }
}
