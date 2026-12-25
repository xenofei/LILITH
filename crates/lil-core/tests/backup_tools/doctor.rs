//! The backup checks of Diagnostics (OPS-103, QA-108): each one alone (`diagnostics.check_run`), by
//! itself and as `workspace.doctor` reports it, and what that does to its finding. What the lines
//! themselves say is tested with the tools, in `backup_tools.rs`.

use super::*;

/// The finding of the drive check `id` (`backup.drive.<destination id>`), if there is one.
fn drive_finding(fx: &Fx, id: &str) -> Option<Value> {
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
fn check_run(fx: &Fx, id: &str) -> Value {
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
fn listed(fx: &Fx) -> Vec<(String, String)> {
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
