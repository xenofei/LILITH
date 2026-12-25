//! What Diagnostics is told of an add that doesn't end as it should (QA-106, QA-114): a fault in
//! any task the new drive passes through on its way to being settled, and the new folder that
//! can't be removed. What becomes of the add itself is tested in `backup_tools.rs`.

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
    let mut fx = Fx::new();
    fx.stop();
    fx.away_poll = Some(Duration::from_millis(50));
    fx.start();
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
    let found = findings(&mut pipe, "core.upkeep_failed");
    assert_eq!(found.len(), 1, "{found:?}");
    let id = found[0]["finding"]["id"].clone();
    pipe.tool_ok(
        "diagnostics.mark_fixed",
        json!({"id": id}),
        Some(&next_key()),
    );

    *in_use.lock().unwrap() = None;
    fx.retry_until("the retry removes the folder", || undone(&fx));
    let mut state = Value::Null;
    wait_until("the finding is verified", || {
        let read = pipe.tool_ok("diagnostics.finding", json!({"id": id}), None);
        state = read["finding"]["state"].clone();
        state == "verified_fixed"
    });
    drop((app, pipe));
    fx.stop();
}
