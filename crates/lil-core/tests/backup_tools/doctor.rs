//! `lil doctor`'s backup checks (OPS-103, QA-108): what the lines of `workspace.doctor` say, and the
//! same checks in Diagnostics: each one alone (`diagnostics.check_run`), by itself and as
//! `workspace.doctor` reports it, and what that does to its finding.

use super::two_drives::renamed;
use super::*;

/// The finding of the drive check `id` (`backup.drive.<destination id>`), if there is one.
pub(super) fn drive_finding(fx: &Fx, id: &str) -> Option<Value> {
    finding_at(&mut fx.cli(), id)
}

/// [`drive_finding`], over a session that is open already.
fn finding_at(pipe: &mut RawPipe, id: &str) -> Option<Value> {
    let listed = pipe.tool_ok("diagnostics.findings", json!({}), None);
    let place = format!("check:{id}");
    let mut findings = listed["findings"].as_array().unwrap().iter();
    findings.find(|f| f["place"] == place.as_str()).cloned()
}

/// `diagnostics.check_run` of `id`: the whole answer.
pub(super) fn check_run(fx: &Fx, id: &str) -> Value {
    check_run_over(&mut fx.cli(), id)
}

/// [`check_run`], over a session that is open already.
fn check_run_over(pipe: &mut RawPipe, id: &str) -> Value {
    pipe.tool(
        "diagnostics.check_run",
        json!({"id": id}),
        Some(&next_key()),
    )
}

/// A drive whose backups open, then not connected, then whose password doesn't open them; the
/// newest backup none yet, just now, then 8 days ago. No line names a path.
#[test] // spec: OPS-103
fn the_doctor_checks_each_drive_and_the_newest_backup() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let id = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let drive = format!("backup.drive.{id}");
    let tool = line(
        "backup.restic",
        "ok",
        "backup tool: restic 0.20.0, matching its pin",
    );
    assert_eq!(
        backup_lines(&fx),
        [
            tool.clone(),
            line(
                &drive,
                "ok",
                "backup drive BLUE: connected, and its backups open"
            ),
            line("backup.age", "warning", "last backup: none yet"),
        ]
    );

    assert_eq!(run_backup(&mut app)["status"], "succeeded");
    assert_eq!(
        backup_lines(&fx)[2],
        line("backup.age", "ok", "last backup: just now")
    );

    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.clock.advance(8 * DAY);
    let lines = backup_lines(&fx);
    assert_eq!(
        lines,
        [
            tool.clone(),
            line(&drive, "warning", "backup drive BLUE: not connected"),
            line(
                "backup.age",
                "warning",
                "last backup: 8 days ago; back up now"
            ),
        ]
    );

    fx.drive.mounted.store(true, Ordering::SeqCst);
    fx.drive.script(&[row(&["snapshots"], &[], 12)]);
    assert_eq!(
        backup_lines(&fx)[1],
        line(
            &drive,
            "problem",
            "backup drive BLUE: the password on this PC doesn't open its backups; run lil \
             backup reconnect"
        )
    );
    let root = fx.drive.root.display().to_string();
    assert!(
        backup_lines(&fx).iter().all(|l| !l.2.contains(&root)),
        "a line names a path"
    );
    drop(app);
    fx.stop();
}

/// A failed check is the drive's problem, in the check's own words, and stays so after a later
/// run whose second pass failed, while that run's step is `second pass`.
#[test] // spec: OPS-103, OPS-081
fn the_doctor_reports_a_failed_check_after_a_failed_second_pass_too() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let id = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let damaged = restic_failure("Fatal: repository contains errors");
    fx.drive
        .script(&[row(&["check"], std::slice::from_ref(&damaged), 1)]);
    run_backup(&mut app);
    let (_, state, detail) = drive_line(&fx, &id);
    assert_eq!(state, "problem", "{detail}");
    // The check's plain line, never restic's text.
    assert_eq!(
        detail,
        "backup drive BLUE: its last check found a problem: Some backup data on BLUE is \
         damaged; back up again to check it again"
    );

    fx.drive.script(&[
        row(
            &["backup", "--parent"],
            &[restic_failure("Fatal: the second pass broke")],
            1,
        ),
        row(&["check"], &[damaged], 1),
    ]);
    run_backup(&mut app);
    let learned = {
        let db = StateDb::open_read_only(
            &fx.env.env.local_dir().join("state.db"),
            StateScope::Suite,
            Arc::new(|what: &str| panic!("fatal: {what}")),
        )
        .unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let learned = rt
            .block_on(lil_core::backup::records::learned(&db, &id))
            .unwrap();
        db.close();
        learned
    };
    assert_eq!(
        learned.last_run.unwrap().failed_step,
        Some(lil_core::backup::records::Step::SecondPass)
    );
    assert!(learned.check_failed);
    let (_, state, again) = drive_line(&fx, &id);
    assert_eq!(
        (state.as_str(), again.as_str()),
        ("problem", detail.as_str())
    );
    drop(app);
    fx.stop();
}

/// Backups restic can't read for another reason than the password or for a lock that stays
/// (in at most [`lil_protocol::backup::PROBE_CALLS`] restic calls), a missing entry, a connected
/// drive without its backups (restic finds none, its marker is another's, its folder is gone), one
/// whose backups restic doesn't find though files of them are there, and a copy of the drive on another volume each have their line.
#[test] // spec: OPS-103, OPS-051
fn the_doctor_reports_unreadable_backups_a_missing_entry_and_an_imposter() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let id = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let drive = format!("backup.drive.{id}");
    fx.drive
        .script(&[row(&["snapshots"], &[restic_failure("Fatal: it broke")], 1)]);
    assert_eq!(
        drive_line(&fx, &id),
        line(
            &drive,
            "problem",
            "backup drive BLUE: its backups can't be read: The backup tool couldn't finish its \
             work on BLUE"
        )
    );

    // A lock that stays: `snapshots`, `unlock`, then `snapshots` once more, each within its
    // limit, and no more calls, so `lil doctor`'s minutes per drive hold.
    fx.drive.script(&[row(&["snapshots"], &[], 11)]);
    let calls = || restic_calls(&fx.drive, "snapshots") + restic_calls(&fx.drive, "unlock");
    let before = calls();
    assert_eq!(drive_line(&fx, &id).1, "problem");
    assert_eq!(
        u64::try_from(calls() - before).unwrap(),
        lil_protocol::backup::PROBE_CALLS
    );
    fx.drive.script(&[]);

    let password = fx.store.get(&entry(&id)).unwrap().unwrap();
    fx.store.remove(&entry(&id)).unwrap();
    assert_eq!(
        drive_line(&fx, &id),
        line(
            &drive,
            "problem",
            "backup drive BLUE: the password on this PC doesn't open its backups; run lil \
             backup reconnect"
        )
    );
    fx.store.set(&entry(&id), &password).unwrap();

    let without_backups = line(
        &drive,
        "problem",
        "backup drive BLUE: connected, but its backups weren't found",
    );
    fx.drive.script(&[row(&["snapshots"], &[], 10)]);
    assert_eq!(drive_line(&fx, &id), without_backups);
    let repo = fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID);
    let backup = repo.join("snapshots").join("1111aaaa");
    write_file(&backup, b"a backup");
    assert_eq!(
        drive_line(&fx, &id),
        line(
            &drive,
            "problem",
            "backup drive BLUE: connected, but its backups can't be opened: a file they need is \
             missing"
        )
    );
    fx.drive.script(&[]);

    let marker = fx
        .drive
        .root
        .join(BACKUPS_FOLDER)
        .join(REPO_ID)
        .join(MARKER_FILE);
    let own = std::fs::read(&marker).unwrap();
    write_file(
        &marker,
        json!({"id": "dst_77770000", "repo_id": REPO_ID, "created": "2026-12-01T10:00:00Z"})
            .to_string()
            .as_bytes(),
    );
    assert_eq!(drive_line(&fx, &id), without_backups);
    let folder = fx.drive.root.join(BACKUPS_FOLDER);
    let aside = fx.drive.root.join("aside");
    renamed(&folder, &aside);
    assert_eq!(drive_line(&fx, &id), without_backups);
    renamed(&aside, &folder);

    write_file(&marker, &own);
    fx.drive.swapped.store(true, Ordering::SeqCst);
    assert_eq!(
        drive_line(&fx, &id),
        line(
            &drive,
            "problem",
            "backup drive BLUE: the drive that holds its backups isn't the one that was added, \
             so nothing is written to it"
        )
    );
    drop(app);
    fx.stop();
}

/// Old backups a run couldn't remove are a warning; while a run is out the drive's backups
/// aren't opened and its line is ok.
#[test] // spec: OPS-103, OPS-081
fn the_doctor_warns_of_old_backups_and_leaves_a_running_drive_unopened() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let id = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    fx.drive.script(&[row(
        &["forget"],
        &[restic_failure("Fatal: forget broke")],
        1,
    )]);
    run_backup(&mut app);
    let (_, state, detail) = drive_line(&fx, &id);
    assert_eq!(state, "warning", "{detail}");
    // The plain line, never restic's text.
    assert_eq!(
        detail,
        "backup drive BLUE: old backups couldn't be removed: The backup tool couldn't finish its \
         work on BLUE"
    );

    let release = fx.env.root().join("release-backup");
    let mut held = row(&["backup"], &[summary(FIRST, 100)], 0);
    held["wait_for"] = json!(release.display().to_string());
    held["times"] = json!(1);
    fx.drive.script(&[held]);
    let backups = restic_calls(&fx.drive, "backup");
    let submitted = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(submitted["status"], "ok", "{submitted}");
    let job = submitted["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_until("the run's restic runs", || {
        restic_calls(&fx.drive, "backup") > backups
    });
    let snapshots = restic_calls(&fx.drive, "snapshots");
    assert_eq!(
        drive_line(&fx, &id),
        line(
            &format!("backup.drive.{id}"),
            "skipped",
            "backup drive BLUE: connected; its backups aren't opened while a backup or a \
             restore runs"
        )
    );
    assert_eq!(restic_calls(&fx.drive, "snapshots"), snapshots);
    write_file(&release, b"");
    let waited = app.tool("job.wait", json!({"job_id": job, "timeout_s": 60}), None);
    assert_eq!(
        waited["structured"]["job"]["status"], "succeeded",
        "{waited}"
    );
    drop(app);
    fx.stop();
}

/// A drive a stopped core left that is still checked is a warning, its backups unopened.
#[test] // spec: OPS-103, OPS-050
fn the_doctor_warns_of_a_drive_still_checked() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.start();
    let mut app = fx.app();
    assert_eq!(checking(&mut app), std::slice::from_ref(&id));
    wait_until("the pass finds the drive away", || {
        add_refused(&mut app, GUID2) == AWAY_BLUE
    });
    assert_eq!(
        drive_line(&fx, &id),
        line(
            &format!("backup.drive.{id}"),
            "warning",
            "backup drive BLUE: LILITH is checking this drive's backups"
        )
    );
    drop(app);
    fx.stop();
}

/// Destinations that can't be read are one problem line with nothing after it, naming the line
/// a TOML parse error points at; what a drive's runs learned that can't be read is the drive's
/// problem and the age's, never "none yet".
#[test] // spec: OPS-103
fn the_doctor_reports_records_it_cant_read() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let id = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let tool = line(
        "backup.restic",
        "ok",
        "backup tool: restic 0.20.0, matching its pin",
    );
    let unread = Arc::new(AtomicBool::new(true));
    {
        let unread = unread.clone();
        fx.fp.on(
            "backup.learned_read",
            Box::new(move || {
                if unread.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test fails the read"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    assert_eq!(
        backup_lines(&fx),
        [
            tool.clone(),
            line(
                &format!("backup.drive.{id}"),
                "problem",
                "backup drive BLUE: LILITH's record of its backups can't be read"
            ),
            line(
                "backup.age",
                "problem",
                "last backup: LILITH's record of its backups can't be read"
            ),
        ]
    );
    unread.store(false, Ordering::SeqCst);

    fx.env.suite_toml_set("[backup]\ndestinations = 5\n");
    assert_eq!(
        backup_lines(&fx),
        [
            tool.clone(),
            line(
                "backup.destinations",
                "problem",
                "backups: the list of backup drives in suite.toml is damaged"
            ),
        ]
    );
    // Text that isn't TOML is written as text (`suite_toml_set` merges only TOML), the
    // workspace registry before it kept: a table header that never closes, two lines on.
    // The connection is made first: a core can't take a new one while the registry in
    // suite.toml can't be read.
    let mut cli = fx.cli();
    let file = fx.env.env.suite_toml();
    let kept = std::fs::read_to_string(&file).unwrap();
    let kept = kept.trim_end();
    let broken = kept.lines().count() + 2;
    write_file(
        &file,
        format!("{kept}\n\n[backup.destinations.dst_0a1b2c3d\nkind = 'drive'\n").as_bytes(),
    );
    let out = cli.tool_ok("workspace.doctor", json!({"fix": false}), Some(&next_key()));
    let damaged: Vec<_> = out["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["id"].as_str().unwrap().starts_with("backup."))
        .map(|c| {
            assert_owner_words(c["id"].as_str().unwrap(), c["detail"].as_str().unwrap());
            line(
                c["id"].as_str().unwrap(),
                c["state"].as_str().unwrap(),
                c["detail"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        damaged,
        [
            tool,
            line(
                "backup.destinations",
                "problem",
                &format!(
                    "backups: the list of backup drives in suite.toml is damaged near line {broken}"
                ),
            ),
        ]
    );
    drop(app);
    fx.stop();
}

/// A drive check's problem opens its finding, from `lil doctor` and from the check run alone;
/// a warning and a skipped check leave the finding as it is, open or not; a pass verifies it. The
/// backup tool's check alone opens no drive.
#[test] // spec: OPS-103, QA-108, QA-114
fn a_backup_check_keeps_its_finding_in_step() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let dst = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let id = format!("backup.drive.{dst}");
    let broken = row(&["snapshots"], &[], 12);

    // A warning opens none.
    fx.drive.mounted.store(false, Ordering::SeqCst);
    assert_eq!(drive_line(&fx, &dst).1, "warning");
    assert_eq!(
        check_run(&fx, &id)["structured"]["check"]["state"],
        "warning"
    );
    assert_eq!(drive_finding(&fx, &id), None);
    fx.drive.mounted.store(true, Ordering::SeqCst);

    // A problem the doctor reports opens one that needs you.
    fx.drive.script(std::slice::from_ref(&broken));
    assert_eq!(drive_line(&fx, &dst).1, "problem");
    let found = drive_finding(&fx, &id).expect("the drive's finding");
    assert_eq!(found["code"], "check.backup.drive", "{found}");
    assert_eq!(
        (&found["state"], &found["needs_you"]),
        (&json!("new"), &json!(true))
    );

    // Neither a warning nor a check that couldn't look verifies it.
    fx.drive.mounted.store(false, Ordering::SeqCst);
    assert_eq!(drive_line(&fx, &dst).1, "warning");
    assert_eq!(drive_finding(&fx, &id).unwrap()["state"], "new");
    fx.drive.mounted.store(true, Ordering::SeqCst);
    let release = fx.env.root().join("release-backup");
    let mut held = row(&["backup"], &[summary(FIRST, 100)], 0);
    held["wait_for"] = json!(release.display().to_string());
    fx.drive.script(&[held]);
    let backups = restic_calls(&fx.drive, "backup");
    let submitted = app.tool("backup.run", json!({}), Some(&next_key()));
    let job = submitted["structured"]["job"]["job_id"].clone();
    wait_until("the run's restic runs", || {
        restic_calls(&fx.drive, "backup") > backups
    });
    assert_eq!(drive_line(&fx, &dst).1, "skipped");
    assert_eq!(drive_finding(&fx, &id).unwrap()["state"], "new");
    write_file(&release, b"");
    let waited = app.tool("job.wait", json!({"job_id": job, "timeout_s": 60}), None);
    assert_eq!(
        waited["structured"]["job"]["status"], "succeeded",
        "{waited}"
    );

    // The backup tool's check opens no drive; the drive's own passes and verifies.
    let snapshots = restic_calls(&fx.drive, "snapshots");
    let tool = check_run(&fx, "backup.restic");
    assert_eq!(tool["structured"]["check"]["state"], "ok", "{tool}");
    assert_eq!(restic_calls(&fx.drive, "snapshots"), snapshots);
    let passed = check_run(&fx, &id);
    assert_eq!(passed["structured"]["check"]["state"], "ok", "{passed}");
    assert_eq!(
        passed["structured"]["finding"]["state"], "verified_fixed",
        "{passed}"
    );

    // Run alone, a problem opens it again, and the doctor's pass verifies it.
    fx.drive.script(std::slice::from_ref(&broken));
    let failed = check_run(&fx, &id);
    assert_eq!(
        failed["structured"]["check"]["state"], "problem",
        "{failed}"
    );
    let finding = failed["structured"]["finding"]["id"].clone();
    fx.drive.script(&[]);
    assert_eq!(drive_line(&fx, &dst).1, "ok");
    let now = |fx: &Fx, finding: &Value| {
        let args = json!({"id": finding});
        fx.cli().tool_ok("diagnostics.finding", args, None)["finding"]["state"].clone()
    };
    assert_eq!(now(&fx, &finding), "verified_fixed");

    drop(app);
    fx.stop();
}

/// The backup checks `diagnostics.checks` lists, each with when it runs by itself.
pub(super) fn listed(fx: &Fx) -> Vec<(String, String)> {
    let checks = fx.cli().tool_ok("diagnostics.checks", json!({}), None);
    let mut backups = Vec::new();
    for c in checks["checks"].as_array().unwrap() {
        let id = c["id"].as_str().unwrap();
        if id.starts_with("backup.") {
            backups.push((id.to_string(), c["runs"].as_str().unwrap().to_string()));
        }
    }
    backups
}

/// A removed drive isn't its check passing again: what the check found stays open, not checked
/// any more and out of the count, and an open panel is told. The check looks at nothing then, so
/// it is skipped. With the drive listed again, or a list that can't be read, the finding counts as
/// before; and it can be dismissed.
#[test] // spec: QA-105, QA-113, QA-114, QA-116
fn a_removed_drives_finding_is_not_checked_any_more() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let dst = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let id = format!("backup.drive.{dst}");
    fx.drive.script(&[row(&["snapshots"], &[], 12)]);
    let found = check_run(&fx, &id)["structured"]["finding"]["id"].clone();
    let core = fx.core.as_ref().unwrap().core();
    let diagnostics = core.diagnostics().expect("the core's diagnostics");
    let healths = || {
        let log = diagnostics.event_history(None, None, 1000).events;
        log.iter()
            .filter(|e| e.event.data["kind"] == "health")
            .count()
    };
    // Open before the list is damaged, after which no new session finds its workspace.
    let mut pipe = fx.cli();
    let mut is = |not_checked: bool, needs_you: u64, what: &str| {
        let f = finding_at(&mut pipe, &id).expect("the drive's finding");
        assert_eq!(f["state"], "new", "{what}: {f}");
        assert_eq!(f["not_checked"] == true, not_checked, "{what}: {f}");
        assert_eq!(diagnostics.needs_you(), needs_you, "{what}");
    };
    let row_of = |id: &str, runs: &str| (id.to_string(), runs.to_string());
    let tool = row_of("backup.restic", "start");
    let drives = row_of("backup.destinations", "start");
    let age = row_of("backup.age", "start");
    is(false, 1, "listed");
    assert_eq!(
        listed(&fx),
        [
            tool.clone(),
            drives.clone(),
            row_of(&id, "doctor_only"),
            age.clone()
        ]
    );
    diagnostics.watch_itself();
    let before = healths();

    let suite = fx.env.env.suite_toml();
    let with_drive = std::fs::read(&suite).unwrap();
    let (removed, _) = approved(&mut app, "backup.destination_remove", json!({"id": dst}));
    assert_eq!(removed["status"], "ok", "{removed}");
    is(true, 0, "removed");
    diagnostics.watch_itself();
    assert_eq!(healths(), before + 1, "an open panel follows");
    assert_eq!(listed(&fx), [tool, drives, age]);
    let ran = check_run(&fx, &id);
    assert_eq!(ran["structured"]["check"]["state"], "skipped", "{ran}");
    assert_eq!(ran["structured"]["finding"], Value::Null, "{ran}");
    is(true, 0, "its check verifies nothing");
    let page = fx
        .cli()
        .tool_ok("diagnostics.finding", json!({"id": found}), None);
    assert_eq!(page["fixes"], json!([]), "{page}");

    // The list can't be read, then has the drive again: as any other finding.
    let without = std::fs::read(&suite).unwrap();
    write_file(&suite, b"backup = [broken");
    is(false, 1, "it can't be told");
    write_file(&suite, &with_drive);
    is(false, 1, "listed again");
    write_file(&suite, &without);
    is(true, 0, "removed again");

    diagnostics.dismiss(found.as_str().unwrap()).unwrap();
    assert_eq!(drive_finding(&fx, &id).unwrap()["state"], "dismissed");
    let unknown = check_run(&fx, "backup.drive.dst_nosuch");
    assert_eq!(
        unknown["error"]["code"], "diagnostics.finding_unknown",
        "{unknown}"
    );
    drop(app);
    fx.stop();
}

/// Another workspace is made the default while `lil doctor` opens a drive's backups: what it finds
/// of the drive counts all the same, as a drive belongs to no workspace, and the newest backup's
/// result doesn't, as that is the workspace's.
#[test] // spec: QA-108, OPS-103
fn a_drives_result_counts_whatever_the_default_workspace_is() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let dst = add_drive(&mut app)["destination"]["id"].clone();
    let id = format!("backup.drive.{}", dst.as_str().unwrap());
    assert_eq!(run_backup(&mut app)["status"], "succeeded");
    let unread = Arc::new(AtomicBool::new(true));
    {
        let unread = unread.clone();
        fx.fp.on(
            "backup.learned_read",
            Box::new(move || match unread.load(Ordering::SeqCst) {
                true => Err(std::io::Error::other("the test fails the read")),
                false => Ok(()),
            }),
        );
    }
    let age = check_run(&fx, "backup.age");
    assert_eq!(age["structured"]["check"]["state"], "problem", "{age}");
    unread.store(false, Ordering::SeqCst);

    let release = fx.env.root().join("release-snapshots");
    let mut held = row(&["snapshots"], &[], 12);
    held["wait_for"] = json!(release.display().to_string());
    fx.drive.script(&[held]);
    let snapshots = restic_calls(&fx.drive, "snapshots");
    let mut pipe = fx.cli();
    let doctor = std::thread::spawn(move || {
        pipe.tool_ok("workspace.doctor", json!({"fix": false}), Some(&next_key()))
    });
    wait_until("the drive's backups are being opened", || {
        restic_calls(&fx.drive, "snapshots") > snapshots
    });
    let other = fx.env.make_workspace("w2");
    fx.env.register_workspace(&other, true);
    // A call in it: the core reads which workspace is the default now.
    let mut app2 = fx.app_in(&other);
    status(&mut app2);
    write_file(&release, b"");
    let out = doctor.join().unwrap();
    let checks = out["checks"].as_array().unwrap();
    let newest = checks.iter().find(|c| c["id"] == "backup.age").unwrap();
    assert_eq!(newest["state"], "ok", "{out}");

    let mut pipe = fx.cli_in(&other);
    let found = finding_at(&mut pipe, &id).expect("the drive's finding");
    assert_eq!(found["state"], "new", "{found}");
    let found = finding_at(&mut pipe, "backup.age").unwrap();
    assert_eq!(found["state"], "new", "{found}");
    drop((app, app2, pipe));
    fx.stop();
}

/// The record of the backups can't be read: that is one fault, whose finding is the newest
/// backup's check's alone, though `lil doctor` and each drive's own check say it of the drive.
#[test] // spec: QA-105, QA-108, OPS-103
fn a_record_that_cant_be_read_is_one_finding() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let dst = add_drive(&mut app)["destination"]["id"].clone();
    let id = format!("backup.drive.{}", dst.as_str().unwrap());
    fx.fp.on(
        "backup.learned_read",
        Box::new(|| Err(std::io::Error::other("the test fails the read"))),
    );
    assert_eq!(drive_line(&fx, dst.as_str().unwrap()).1, "problem");
    assert_eq!(drive_finding(&fx, &id), None);
    let age = drive_finding(&fx, "backup.age").map(|f| f["state"].clone());
    assert_eq!(age, None, "a check that runs by itself opens its own");
    let ran = check_run(&fx, &id);
    let detail = "backup drive BLUE: LILITH's record of its backups can't be read";
    assert_eq!(
        ran["structured"]["check"],
        json!({"id": id, "state": "problem", "detail": detail}),
        "as `lil doctor` prints it"
    );
    assert_eq!(ran["structured"]["finding"], Value::Null, "{ran}");
    assert_eq!(drive_finding(&fx, &id), None);
    let ran = check_run(&fx, "backup.age");
    assert_eq!(ran["structured"]["check"]["state"], "problem", "{ran}");
    drop(app);
    fx.stop();
}

/// Takes the default workspace out of `suite.toml`, as a hand edit would.
fn no_default_workspace(fx: &Fx) {
    let suite = fx.env.env.suite_toml();
    let whole = std::fs::read_to_string(&suite).unwrap();
    let lines = whole
        .lines()
        .filter(|l| !l.starts_with("default_workspace"));
    let without: Vec<&str> = lines.collect();
    assert_ne!(without.len(), whole.lines().count(), "{whole}");
    write_file(&suite, without.join("\n").as_bytes());
}

/// With no default workspace the newest backup's check looks at nothing, so a drive's own finding
/// tells that the record of its backups can't be read.
#[test] // spec: QA-108, OPS-103
fn an_unreadable_record_is_a_finding_with_no_default_workspace() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let dst = add_drive(&mut app)["destination"]["id"].clone();
    let id = format!("backup.drive.{}", dst.as_str().unwrap());
    drop(app);
    fx.stop();
    no_default_workspace(&fx);
    fx.fp.on(
        "backup.learned_read",
        Box::new(|| Err(std::io::Error::other("the test fails the read"))),
    );
    fx.start();

    let mut pipe = fx.cli_at(None);
    let age = check_run_over(&mut pipe, "backup.age");
    let detail = &age["structured"]["check"]["detail"];
    assert_eq!(detail, "no default workspace; skipped", "{age}");
    let ran = check_run_over(&mut pipe, &id);
    assert_eq!(ran["structured"]["check"]["state"], "problem", "{ran}");
    let found = &ran["structured"]["finding"];
    assert_eq!(found["code"], "check.backup.drive", "{ran}");
    assert_eq!(found["state"], "new", "{ran}");
    drop(pipe);
    fx.stop();
}

/// `workspace.doctor` never runs without a default workspace: a new session in a workspace is
/// refused then, and so is a call of one that was open while its workspace was the default. So
/// only a check run alone meets the case above.
#[test] // spec: QA-003, OPS-103
fn no_doctor_pass_runs_with_no_default_workspace() {
    let mut fx = Fx::new();
    let other = fx.env.make_workspace("w2");
    let mut old = fx.cli();
    fx.env.register_workspace(&other, true);
    let mut last = fx.cli_in(&other);
    // A call in it: the core reads which workspace is the default now.
    last.tool_ok("backup.status", json!({}), None);
    no_default_workspace(&fx);

    let fix = json!({"fix": false});
    for (whose, pipe) in [
        ("an earlier default", &mut old),
        ("the last one", &mut last),
    ] {
        let out = pipe.tool("workspace.doctor", fix.clone(), Some(&next_key()));
        assert_eq!(
            out["error"]["code"], "workspace.unsupported",
            "{whose}: {out}"
        );
    }
    for ws in [&fx.ws, &other] {
        let id = fx.env.workspace_id(ws);
        let hello = RawPipe::connect(&fx.env).hello(json!({"workspace": id}));
        let code = &hello["result"]["error"]["code"];
        assert_eq!(code, "workspace.unsupported", "{hello}");
    }
    let no_workspace = fx
        .cli_at(None)
        .tool("workspace.doctor", fix, Some(&next_key()));
    assert_eq!(no_workspace["status"], "error", "{no_workspace}");
    drop((old, last));
    fx.stop();
}

/// The list of drives was damaged and is mended with no drive in it: it can be read, which is all
/// its check tells of, so the finding is verified, by the check alone and by `lil doctor`, though
/// both say to add a drive.
#[test] // spec: QA-114, OPS-103
fn a_mended_list_with_no_drive_is_a_pass() {
    let mut fx = Fx::new();
    // Open before the list is damaged, after which no new session finds its workspace.
    let mut pipe = fx.cli();
    wait_id_recorded(&fx);
    let suite = fx.env.env.suite_toml();
    let whole = std::fs::read(&suite).unwrap();
    let state =
        |pipe: &mut RawPipe| finding_at(pipe, "backup.destinations").unwrap()["state"].clone();
    for by_the_doctor in [false, true] {
        write_file(&suite, b"backup = [broken");
        let ran = check_run_over(&mut pipe, "backup.destinations");
        assert_eq!(ran["structured"]["check"]["state"], "problem", "{ran}");
        assert_ne!(state(&mut pipe), "verified_fixed");
        write_file(&suite, &whole);
        let detail = "backups: no backup drive yet; add one in the Backups panel";
        if by_the_doctor {
            assert_eq!(
                backup_lines(&fx)[1],
                line("backup.destinations", "warning", detail)
            );
        } else {
            let ran = check_run_over(&mut pipe, "backup.destinations");
            assert_eq!(
                ran["structured"]["check"],
                json!({"id": "backup.destinations", "state": "warning", "detail": detail})
            );
            assert_eq!(
                ran["structured"]["finding"]["state"], "verified_fixed",
                "{ran}"
            );
        }
        assert_eq!(state(&mut pipe), "verified_fixed", "{by_the_doctor}");
    }
    drop(pipe);
    fx.stop();
}

/// Opening a drive's backups can take minutes: the other checks don't wait for it.
#[test] // spec: QA-108
fn a_drives_check_holds_up_no_other_check() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let dst = add_drive(&mut app)["destination"]["id"].clone();
    let id = format!("backup.drive.{}", dst.as_str().unwrap());
    let release = fx.env.root().join("release-snapshots");
    let mut held = row(&["snapshots"], &[], 0);
    held["wait_for"] = json!(release.display().to_string());
    fx.drive.script(&[held]);
    let snapshots = restic_calls(&fx.drive, "snapshots");
    let mut pipe = fx.cli();
    let opening = std::thread::spawn(move || check_run_over(&mut pipe, &id));
    wait_until("the drive's backups are being opened", || {
        restic_calls(&fx.drive, "snapshots") > snapshots
    });
    let mut other = fx.cli();
    let tool = std::thread::spawn(move || check_run_over(&mut other, "backup.restic")).join();
    let opened_yet = opening.is_finished();
    write_file(&release, b"");
    let tool = tool.expect("the other check answers while the drive's runs");
    assert_eq!(tool["structured"]["check"]["state"], "ok", "{tool}");
    assert!(!opened_yet, "the drive's check was still out");
    let drive = opening.join().unwrap();
    assert_eq!(drive["structured"]["check"]["state"], "ok", "{drive}");
    drop(app);
    fx.stop();
}

/// Diagnostics' health has one line for every drive's check, with the newest run of any of them,
/// whichever drive's it was.
#[test] // spec: QA-117, QA-108
fn the_drives_checks_share_one_heartbeat() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let first = add_drive(&mut app)["destination"]["id"].clone();
    let (second, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID2}),
    );
    let second = second["structured"]["destination"]["id"].clone();
    let core = fx.core.as_ref().unwrap().core();
    let diagnostics = core.diagnostics().expect("the core's diagnostics");
    let last_run = || {
        let beats = diagnostics.health().heartbeats;
        let beat = beats.into_iter().find(|b| b.id == "backup.drive");
        beat.expect("the drives' line").last_run
    };
    assert_eq!(last_run(), None);
    for drive in [&first, &second, &first] {
        fx.clock.advance(Duration::from_secs(3600));
        let before = last_run();
        let ran = check_run(&fx, &format!("backup.drive.{}", drive.as_str().unwrap()));
        assert_eq!(ran["structured"]["check"]["state"], "ok", "{ran}");
        assert!(last_run() > before, "{before:?}");
    }
    drop(app);
    fx.stop();
}

/// The checks that open no drive run by themselves at the core's start, and their problem opens a
/// finding then; a drive's never does, so nothing wakes it.
#[test] // spec: QA-108, OPS-103
fn the_backup_checks_that_open_no_drive_run_by_themselves() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    add_drive(&mut app);
    drop(app);
    fx.stop();
    let snapshots = restic_calls(&fx.drive, "snapshots");
    fx.fp.on(
        "backup.learned_read",
        Box::new(|| Err(std::io::Error::other("the test fails the read"))),
    );
    fx.checks_every = Some(Duration::from_millis(20));
    fx.start();
    let states = || {
        let checks = fx.cli().tool_ok("diagnostics.checks", json!({}), None);
        let mut states = Vec::new();
        for c in checks["checks"].as_array().unwrap() {
            if c["id"].as_str().unwrap().starts_with("backup.") {
                states.push(c["state"].clone());
            }
        }
        // `git_floor` runs after them all.
        let git = |c: &&Value| c["id"] == "git_floor";
        let last = checks["checks"].as_array().unwrap().iter().find(git);
        (states, last.unwrap()["state"] != Value::Null)
    };
    wait_until("the start checks ran", || states().1);
    // The tool, the list, the drive and the newest backup, in this order.
    assert_eq!(
        states().0,
        [json!("ok"), json!("ok"), Value::Null, json!("problem")]
    );
    assert_eq!(restic_calls(&fx.drive, "snapshots"), snapshots);
    let listed = fx.cli().tool_ok("diagnostics.findings", json!({}), None);
    let of_backups: Vec<&Value> = listed["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["place"].as_str().unwrap().starts_with("check:backup."))
        .map(|f| &f["code"])
        .collect();
    assert_eq!(of_backups, ["check.backup.age"]);
    fx.stop();
}

/// The checks of the list of drives and of the newest backup, each run alone: a list that can't
/// be read is that check's problem and leaves the others unchecked, and once it is mended the
/// doctor, which has no line for it then, verifies its finding.
#[test] // spec: OPS-103, QA-108
fn the_list_of_drives_and_the_newest_backup_are_checks_of_their_own() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    // Open before the list is damaged, after which no new session finds its workspace.
    let mut pipe = fx.cli();
    let mut run = |id: &str| {
        let ran = check_run_over(&mut pipe, id);
        let check = &ran["structured"]["check"];
        assert_owner_words(id, check["detail"].as_str().unwrap());
        (check["state"].clone(), ran["structured"]["finding"].clone())
    };
    assert_eq!(run("backup.destinations").0, "warning", "no drive");
    add_drive(&mut app);
    assert_eq!(run("backup.destinations").0, "ok");
    assert_eq!(run("backup.age").0, "warning", "no backup yet");
    run_backup(&mut app);
    assert_eq!(run("backup.age").0, "ok");

    let suite = fx.env.env.suite_toml();
    let whole = std::fs::read(&suite).unwrap();
    write_file(&suite, b"backup = [broken");
    let (state, finding) = run("backup.destinations");
    assert_eq!(state, "problem");
    assert_eq!(finding["code"], "check.backup.destinations", "{finding}");
    let (state, none) = run("backup.age");
    assert_eq!((state, none), (json!("skipped"), Value::Null));
    write_file(&suite, &whole);
    assert!(
        backup_lines(&fx)
            .iter()
            .all(|l| l.0 != "backup.destinations")
    );
    let found = fx
        .cli()
        .tool_ok("diagnostics.finding", json!({"id": finding["id"]}), None);
    assert_eq!(found["finding"]["state"], "verified_fixed", "{found}");
    drop(app);
    fx.stop();
}
