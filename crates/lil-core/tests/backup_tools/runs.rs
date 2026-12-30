//! `backup.run`: its job, its changes in their order, the lock it holds and its cancel; the status
//! line and the list.

use super::*;

/// `backup.run` is a job: `backup_changed` when it starts and ends, its phases on the job,
/// the status after it `ok` with the backup's age; 7 days on `warning`, a drive unseen for 7
/// days `warning` with its own line, a failed run `failed`.
#[test] // spec: OPS-078, CORE-058
fn a_run_is_a_job_and_the_status_follows_it() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();
    add_drive(&mut app);
    next_change(&mut app, &mut seen);

    let job = run_backup(&mut app);
    assert_eq!(job["status"], "succeeded", "{job}");
    let started = next_change(&mut app, &mut seen);
    assert_eq!(started["state"], "running", "{started}");
    let mut last = started;
    while last["state"] == "running" {
        last = next_change(&mut app, &mut seen);
    }
    assert_eq!(last["state"], "ok", "{last}");
    assert_eq!(last["line"], "Backed up just now", "{last}");
    let s = status(&mut app);
    assert_eq!(s["state"], "ok", "{s}");
    assert_eq!(s["destinations"][0]["last_run"]["outcome"], "ok", "{s}");
    assert!(s["destinations"][0]["last_ok"].is_string(), "{s}");
    assert_eq!(
        job["result"]["structured"]["results"][0]["backup_id"], SECOND,
        "{job}"
    );

    fx.clock.advance(Duration::from_secs(3 * 3_600));
    assert_eq!(status(&mut app)["line"], "Backed up 3 hours ago");
    fx.clock.advance(8 * DAY);
    let s = status(&mut app);
    assert_eq!(s["state"], "warning", "{s}");
    assert_eq!(s["line"], "Not backed up for 8 days", "{s}");
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.clock.advance(7 * DAY);
    let s = status(&mut app);
    assert_eq!(s["line"], "Backup drive not seen for 7 days", "{s}");
    assert_eq!(s["destinations"][0]["seen"], false, "{s}");

    // A failed run.
    fx.drive.mounted.store(true, Ordering::SeqCst);
    fx.drive.script(&[row(&["backup"], &[], 1)]);
    let job = run_backup(&mut app);
    assert_eq!(job["status"], "failed", "{job}");
    let s = status(&mut app);
    assert_eq!(s["state"], "failed", "{s}");
    assert_eq!(
        s["line"],
        "Last backup failed: open the Backups panel to see why"
    );
    drop(app);
    fx.stop();
}

/// Two drives added, the second with its own repository id, as restic gives every repository
/// (with the first's it would be a copy of that drive): their ids.
fn add_two_drives(fx: &Fx, app: &mut TestApp) -> (Value, Value) {
    let first = add_drive(app)["destination"]["id"].clone();
    let made = json!({"message_type": "initialized", "id": "5f1e00bb", "repository": "x"});
    fx.drive.script(&[row(&["init"], &[made.to_string()], 0)]);
    let (added, _) = approved(
        app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID2}),
    );
    assert_eq!(added["status"], "ok", "{added}");
    (first, added["structured"]["destination"]["id"].clone())
}

#[allow(clippy::disallowed_methods)] // a folder of the test's own drive
fn renamed(from: &Path, to: &Path) {
    std::fs::rename(from, to).unwrap();
}

/// Each destination of a run's `job` with its error code.
fn run_rows(job: &Value) -> Vec<(Value, Value)> {
    job["result"]["structured"]["results"]
        .as_array()
        .unwrap_or_else(|| panic!("{job}"))
        .iter()
        .map(|r| (r["destination"].clone(), r["code"].clone()))
        .collect()
}

/// Two drives used in turn. A run with no drive named leaves out the one that isn't connected:
/// the job succeeds with the other's row, nothing is recorded of the one left out and the
/// status is `ok`. Naming it still fails, and that failure makes the status `failed` only until
/// the other drive has a later backup. With neither connected the job fails and the status says
/// so.
#[test] // spec: OPS-078, OPS-085, APP-134
fn a_run_leaves_out_a_drive_that_isnt_connected_while_another_is() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let (first, second) = add_two_drives(&fx, &mut app);
    let missing = json!("backup.destination_missing");
    let failed = "Last backup failed: open the Backups panel to see why";
    let job = run_backup(&mut app);
    assert_eq!(
        run_rows(&job),
        [(first.clone(), Value::Null), (second.clone(), Value::Null)]
    );
    let before = status(&mut app)["destinations"][0]["last_run"].clone();

    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.clock.advance(Duration::from_secs(3_600));
    let job = run_backup(&mut app);
    assert_eq!(job["status"], "succeeded", "{job}");
    assert_eq!(run_rows(&job), [(second.clone(), Value::Null)]);
    let s = status(&mut app);
    assert_eq!(
        (&s["state"], &s["line"]),
        (&json!("ok"), &json!("Backed up just now"))
    );
    assert_eq!(s["destinations"][0]["seen"], false, "{s}");
    assert_eq!(s["destinations"][0]["last_run"], before, "{s}");

    fx.clock.advance(Duration::from_secs(3_600));
    let job = run_backup_with(&mut app, json!({"destination": first}));
    assert_eq!(job["status"], "failed", "{job}");
    assert_eq!(job["error"]["code"], missing, "{job}");
    assert_eq!(status(&mut app)["line"], failed);
    fx.clock.advance(Duration::from_secs(60));
    assert_eq!(run_backup(&mut app)["status"], "succeeded");
    assert_eq!(status(&mut app)["line"], "Backed up just now");

    fx.drive.mounted2.store(false, Ordering::SeqCst);
    fx.clock.advance(Duration::from_secs(3_600));
    let job = run_backup(&mut app);
    assert_eq!(job["status"], "failed", "{job}");
    assert_eq!(job["error"]["code"], missing, "{job}");
    let s = status(&mut app);
    assert_eq!(
        (&s["state"], &s["line"]),
        (&json!("failed"), &json!(failed))
    );
    for d in s["destinations"].as_array().unwrap() {
        assert_eq!(d["last_run"]["code"], missing, "none is left out: {s}");
    }
    drop(app);
    fx.stop();
}

/// The ways a drive can be found, each with another drive here: whether the status calls it `seen`
/// or merely `away`, whether a run with no drive named leaves it out, and whether its failure
/// still makes the status `failed` once the other has a later backup. Only an unplugged drive is
/// left out and forgiven, also once it is plugged in again. One that is plugged in with a broken
/// repository, its backup folder gone or another's marker, and a copy of it on another volume, are
/// faults: kept, and still seen to fail, also once the drive is unplugged and a run then finds no
/// drive.
#[test] // spec: OPS-051, OPS-078, OPS-085, APP-134
fn only_an_unplugged_drive_is_left_out_and_forgiven() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let (first, second) = add_two_drives(&fx, &mut app);
    let missing = json!("backup.destination_missing");
    let folder = fx.drive.root.join(BACKUPS_FOLDER);
    let aside = fx.drive.root.join("aside");
    let marker = folder.join(REPO_ID).join(MARKER_FILE);
    let own = std::fs::read(&marker).unwrap();
    let anothers =
        json!({"id": "dst_77770000", "repo_id": "5f1e00cc", "created": "2026-12-01T10:00:00Z"});
    // The other drive's later backup.
    let other_backed_up = |app: &mut TestApp| {
        fx.clock.advance(Duration::from_secs(60));
        let job = run_backup_with(app, json!({"destination": second}));
        assert_eq!(job["status"], "succeeded", "{job}");
    };
    for (case, seen, away) in [
        ("here", true, false),
        ("unplugged", false, true),
        ("repository broken", true, false),
        ("folder gone", false, false),
        ("marker of another", false, false),
        ("copy elsewhere", false, false),
    ] {
        fx.drive
            .mounted
            .store(case != "unplugged", Ordering::SeqCst);
        fx.drive
            .swapped
            .store(case == "copy elsewhere", Ordering::SeqCst);
        if case == "repository broken" {
            let repo = folder.join(REPO_ID).display().to_string();
            fx.drive.script(&[row(&["backup", &repo], &[], 10)]);
        }
        if case == "folder gone" {
            renamed(&folder, &aside);
        }
        if case == "marker of another" {
            write_file(&marker, anothers.to_string().as_bytes());
        }

        // Named, it is tried whatever became of it.
        fx.clock.advance(Duration::from_secs(3_600));
        let job = run_backup_with(&mut app, json!({"destination": first}));
        let ended = if case == "here" {
            Value::Null
        } else {
            missing.clone()
        };
        assert_eq!(job["error"]["code"], ended, "{case}: {job}");
        // With none named.
        fx.clock.advance(Duration::from_secs(60));
        let job = run_backup(&mut app);
        assert_eq!(job["status"], "succeeded", "{case}: {job}");
        let mut rows = vec![(first.clone(), ended), (second.clone(), Value::Null)];
        if away {
            rows.remove(0);
        }
        assert_eq!(run_rows(&job), rows, "{case}");
        other_backed_up(&mut app);
        let s = status(&mut app);
        let d = &s["destinations"][0];
        assert_eq!(
            (&d["seen"], &d["away"]),
            (&json!(seen), &json!(away)),
            "{case}: {s}"
        );
        let fault = !(case == "here" || away);
        let state = if fault { "failed" } else { "ok" };
        assert_eq!(s["state"], state, "{case}: {s}");

        // Plugged in again, or unplugged.
        fx.drive
            .mounted
            .store(case == "unplugged", Ordering::SeqCst);
        fx.drive.swapped.store(false, Ordering::SeqCst);
        assert_eq!(status(&mut app)["state"], state, "{case}, later");
        if fault {
            fx.clock.advance(Duration::from_secs(60));
            let job = run_backup_with(&mut app, json!({"destination": first}));
            assert_eq!(job["error"]["code"], missing, "{case}: {job}");
            other_backed_up(&mut app);
            assert_eq!(status(&mut app)["state"], state, "{case}, unplugged");
        }

        fx.drive.script(&[]);
        if case == "folder gone" {
            renamed(&aside, &folder);
        }
        write_file(&marker, &own);
    }
    drop(app);
    fx.stop();
}

/// A drive whose backup was saved but whose second pass, clean-up or check failed, then in the
/// drawer: the status goes on saying that something is wrong, also after a run that finds no drive
/// and the other drive's later backup. A failed check keeps its own words; the others are a failed
/// backup to a drive that has to be connected again, until a run to it succeeds.
#[test] // spec: APP-134, OPS-080, OPS-085
fn a_failed_step_isnt_forgotten_with_the_drive_in_the_drawer() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let (first, second) = add_two_drives(&fx, &mut app);
    let repo = fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID);
    let repo = repo.display().to_string();
    let to = |app: &mut TestApp, id: &Value| {
        fx.clock.advance(Duration::from_secs(60));
        run_backup_with(app, json!({"destination": id}))
    };
    let failed = "Last backup failed: open the Backups panel to see why";
    for (step, args, before, after) in [
        (
            "check",
            &["check"][..],
            "The last check of ",
            ("warning", "The last check of "),
        ),
        (
            "second pass",
            &["backup", "--parent"][..],
            "Backed up ",
            ("failed", failed),
        ),
        (
            "prune",
            &["prune"][..],
            "Old backups on ",
            ("failed", failed),
        ),
    ] {
        let args: Vec<&str> = args.iter().copied().chain([repo.as_str()]).collect();
        fx.drive.script(&[row(&args, &[], 1)]);
        let job = to(&mut app, &first);
        assert_eq!(job["status"], "succeeded", "{step}: {job}");
        let s = status(&mut app);
        assert_eq!(s["destinations"][0]["last_run"]["failed_step"], step);
        assert_eq!(s["state"], "warning", "{step}: {s}");
        assert!(s["line"].as_str().unwrap().starts_with(before), "{s}");

        fx.drive.mounted.store(false, Ordering::SeqCst);
        let job = to(&mut app, &first);
        assert_eq!(job["error"]["code"], "backup.destination_missing", "{job}");
        assert_eq!(to(&mut app, &second)["status"], "succeeded");
        let s = status(&mut app);
        assert_eq!(s["state"], after.0, "{step}: {s}");
        assert!(s["line"].as_str().unwrap().starts_with(after.1), "{s}");

        fx.drive.mounted.store(true, Ordering::SeqCst);
        fx.drive.script(&[]);
        assert_eq!(to(&mut app, &first)["status"], "succeeded");
        assert_eq!(status(&mut app)["state"], "ok", "{step}");
    }
    drop(app);
    fx.stop();
}

/// One run to two connected drives, the repository of one being broken (restic's exit code 10): the
/// state is `failed`, whichever of them stands first in `suite.toml`, though the other's backup is
/// saved, and later when it is the second.
#[test] // spec: APP-134, OPS-085
fn a_broken_repository_keeps_the_status_failed_in_either_order() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let (first, second) = add_two_drives(&fx, &mut app);
    let ids = [first, second.clone()];
    let missing = json!("backup.destination_missing");
    let repos = [(&fx.drive.root, REPO_ID), (&fx.drive.root2, "5f1e00bb")]
        .map(|(root, id)| root.join(BACKUPS_FOLDER).join(id).display().to_string());
    let mut seen = Vec::new();
    for broken in [0, 1] {
        let go = fx.env.root().join(format!("go-{broken}"));
        let mut rows = vec![
            row(&["backup", &repos[0]], &[summary(FIRST, 100)], 0),
            row(&["backup", &repos[1]], &[summary(FIRST, 100)], 0),
        ];
        rows[broken] = row(&["backup", &repos[broken]], &[], 10);
        // The second drive's part is held until the clock has moved on.
        rows[1]["wait_for"] = json!(go.display().to_string());
        fx.drive.script(&rows);
        let submitted = app.tool("backup.run", json!({}), Some(&next_key()));
        assert_eq!(submitted["status"], "ok", "{submitted}");
        let job = submitted["structured"]["job"]["job_id"].clone();
        loop {
            let change = next_change(&mut app, &mut seen);
            if change["job"] == job && change["destination"] == second {
                break;
            }
        }
        fx.clock.advance(Duration::from_secs(60));
        write_file(&go, b"");
        let waited = app.tool("job.wait", json!({"job_id": job, "timeout_s": 60}), None);
        let ended = |i: usize| {
            if i == broken {
                missing.clone()
            } else {
                Value::Null
            }
        };
        assert_eq!(
            run_rows(&waited["structured"]["job"]),
            [(ids[0].clone(), ended(0)), (ids[1].clone(), ended(1))]
        );
        let s = status(&mut app);
        assert_eq!(s["state"], "failed", "{broken}: {s}");
        assert_eq!(s["destinations"][broken]["seen"], true, "{s}");
        assert!(
            s["destinations"][broken]["last_run"].get("away").is_none(),
            "{s}"
        );
    }
    drop(app);
    fx.stop();
}

/// The status line, and the doctor's last backup, are the session's workspace's: once w is
/// backed up, w2, never backed up, reads the no-backup words and its doctor "none yet", though
/// the drive's own last backup is w's; a session with no workspace reads the newest backup of
/// any. Once w2 is backed up 3 hours later, w reads its own age, "3 hours ago", while the
/// drive's own last backup is w2's. (A core serves the default workspace only, so each part
/// runs while its workspace is the default.)
#[test] // spec: APP-134, OPS-084, OPS-103
fn the_status_line_is_of_the_sessions_workspace() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    add_drive(&mut app);
    assert_eq!(run_backup(&mut app)["status"], "succeeded");
    let age = |lines: Vec<(String, String, String)>| lines.into_iter().last().unwrap();
    assert_eq!(
        age(backup_lines(&fx)),
        line("backup.age", "ok", "last backup: just now")
    );
    let ours = status(&mut app)["destinations"][0]["last_ok"].clone();
    assert!(ours.is_string(), "{ours}");

    let other = fx.env.make_workspace("w2");
    fx.env.register_workspace(&other, true);
    let mut app2 = fx.app_in(&other);
    let s2 = status(&mut app2);
    assert_eq!(
        (&s2["state"], &s2["line"]),
        (
            &json!("none"),
            &json!("No backups yet: your work exists only on this disk")
        ),
        "{s2}"
    );
    assert_eq!(
        s2["destinations"][0]["last_ok"], ours,
        "the drive's own: {s2}"
    );
    assert_eq!(
        age(backup_lines_in(&fx, &other)),
        line("backup.age", "warning", "last backup: none yet")
    );
    let mut suite = fx.app_at(None);
    assert_eq!(status(&mut suite)["line"], "Backed up just now");

    fx.clock.advance(Duration::from_secs(3 * 3_600));
    assert_eq!(run_backup(&mut app2)["status"], "succeeded");
    assert_eq!(status(&mut app2)["line"], "Backed up just now");

    fx.env.register_workspace(&fx.ws, true);
    let s = status(&mut app);
    assert_eq!(
        (&s["state"], &s["line"]),
        (&json!("ok"), &json!("Backed up 3 hours ago")),
        "{s}"
    );
    assert_ne!(s["destinations"][0]["last_ok"], ours, "w2's is newer: {s}");
    assert_eq!(status(&mut suite)["line"], "Backed up just now");
    drop((app, app2, suite));
    fx.stop();
}

/// `backup_changed` names the destination each change is about, by id, the phase a run is in
/// for it and the run's job: a run of two destinations starts on the first's staging, moves to
/// the second's, and ends about neither. An add names no job. No payload holds a label or a
/// path.
#[test] // spec: OPS-078, ARCH-032
fn each_change_names_its_destination_and_phase() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();
    let first = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let added = next_change(&mut app, &mut seen);
    assert_eq!(added["destination"], first.as_str(), "{added}");
    assert_eq!(added["phase"], Value::Null, "{added}");
    assert_eq!(added["job"], Value::Null, "{added}");
    let (second, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID2}),
    );
    assert_eq!(second["status"], "ok", "{second}");
    let second = second["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        next_change(&mut app, &mut seen)["destination"],
        second.as_str()
    );

    let job = run_backup(&mut app);
    assert_eq!(job["status"], "succeeded", "{job}");
    let job_id = job["job_id"].as_str().unwrap();
    let mut changes = vec![next_change(&mut app, &mut seen)];
    while changes.last().unwrap()["state"] == "running" {
        changes.push(next_change(&mut app, &mut seen));
    }
    let about: Vec<(Value, Value)> = changes
        .iter()
        .map(|c| (c["destination"].clone(), c["phase"].clone()))
        .collect();
    assert_eq!(about[0], (json!(first), json!("staging")), "{about:?}");
    let at_second = about
        .iter()
        .position(|a| *a == (json!(second), json!("staging")))
        .unwrap_or_else(|| panic!("the second destination's staging: {about:?}"));
    assert!(
        about[1..at_second]
            .iter()
            .all(|(d, p)| *d == json!(first) && p.is_string()),
        "{about:?}"
    );
    assert!(
        about[at_second..about.len() - 1]
            .iter()
            .all(|(d, p)| *d == json!(second) && p.is_string()),
        "{about:?}"
    );
    assert_eq!(
        about.last().unwrap(),
        &(Value::Null, Value::Null),
        "{about:?}"
    );
    let roots = [&fx.drive.root, &fx.drive.root2].map(|r| r.display().to_string());
    for change in &changes {
        let keys: Vec<&str> = change
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys.len(),
            6,
            "kind, state, line, destination, phase, job: {change}"
        );
        assert_eq!(change["job"], job_id, "{change}");
        for value in change.as_object().unwrap().values() {
            let text = value.as_str().unwrap_or_default();
            for word in ["BLUE", "RED", roots[0].as_str(), roots[1].as_str()] {
                assert!(!text.contains(word), "{word} in {change}");
            }
        }
    }
    drop(app);
    fx.stop();
}

/// `backup.list` reads the drive's backups, newest first, the workspace from its tag.
#[test] // spec: OPS-078
fn the_list_is_newest_first() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let dst = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let snapshots = json!([
        {"id": "aaaa1111", "time": "2026-12-01T10:00:00.5+01:00", "tags": ["manual", "ws-0123456789abcdef"],
         "summary": {"total_files_processed": 3, "total_bytes_processed": 300}},
        {"id": "bbbb2222", "time": "2026-12-02T10:00:00Z", "tags": ["manual"]}
    ]);
    fx.drive
        .script(&[row(&["snapshots"], &[snapshots.to_string()], 0)]);
    let out = app.tool("backup.list", json!({"destination": dst}), None);
    assert_eq!(out["status"], "ok", "{out}");
    let backups = &out["structured"]["backups"];
    assert_eq!(backups[0]["id"], "bbbb2222", "{out}");
    assert_eq!(backups[1]["id"], "aaaa1111");
    assert_eq!(backups[1]["time"], "2026-12-01T09:00:00Z");
    assert_eq!(backups[1]["workspace"], "0123456789abcdef");
    assert_eq!(backups[1]["files"], 3);
    assert_eq!(backups[1]["bytes"], 300);
    assert_eq!(backups[0]["workspace"], Value::Null);
    let unknown = app.tool("backup.list", json!({"destination": "dst_ffffffff"}), None);
    assert_eq!(unknown["error"]["code"], "params.invalid", "{unknown}");
    fx.drive.mounted.store(false, Ordering::SeqCst);
    let missing = app.tool("backup.list", json!({"destination": dst}), None);
    assert_eq!(
        missing["error"]["code"], "backup.destination_missing",
        "{missing}"
    );
    drop(app);
    fx.stop();
}

/// While a run is out: its status `running` with its phase and percent, another run or a remove
/// `backup.busy`; a cancelled run ends cancelled, lets the lock go, and the next run starts.
#[test] // spec: OPS-078, CORE-058
fn a_run_holds_the_lock_until_it_ends_or_is_cancelled() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();
    let dst = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    next_change(&mut app, &mut seen);
    let status_line = json!({"message_type": "status", "percent_done": 0.4}).to_string();
    let mut slow = row(
        &["backup"],
        &[
            status_line.clone(),
            status_line.clone(),
            status_line.clone(),
            status_line,
            summary(FIRST, 100),
        ],
        0,
    );
    slow["line_ms"] = json!(1_500);
    slow["times"] = json!(1);
    fx.drive.script(&[slow]);

    let submitted = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(submitted["status"], "ok", "{submitted}");
    let job = submitted["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    // Wait for restic's percent.
    let mut running = Value::Null;
    wait_until("restic's percent", || {
        running = status(&mut app);
        running["running"]["percent"] == 40
    });
    assert_eq!(running["state"], "running", "{running}");
    assert_eq!(running["line"], "Backing up… 40%", "{running}");
    assert_eq!(running["running"]["phase"], "backup", "{running}");
    assert_eq!(running["running"]["destination"], dst.as_str());
    let again = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(again["error"]["code"], "backup.busy", "{again}");
    let remove = app.tool(
        "backup.destination_remove",
        json!({"id": dst}),
        Some(&next_key()),
    );
    assert_eq!(remove["error"]["code"], "backup.busy", "{remove}");

    let cancelled = app.tool("job.cancel", json!({"job_id": job}), Some(&next_key()));
    assert_eq!(cancelled["status"], "ok", "{cancelled}");
    let waited = app.tool("job.wait", json!({"job_id": job, "timeout_s": 60}), None);
    assert_eq!(
        waited["structured"]["job"]["status"], "cancelled",
        "{waited}"
    );
    let after = status(&mut app);
    assert_eq!(after["running"], Value::Null, "{after}");
    assert_ne!(after["state"], "running", "{after}");
    let job = run_backup(&mut app);
    assert_eq!(job["status"], "succeeded", "{job}");
    drop(app);
    fx.stop();
}

/// A run of one destination that fails its checks at once (its drive is gone) still sends its
/// announcement, (destination, staging, job), before its end.
#[test] // spec: OPS-078, ARCH-032
fn a_run_that_fails_at_once_is_announced_before_its_end() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();
    let dst = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    next_change(&mut app, &mut seen);
    fx.drive.mounted.store(false, Ordering::SeqCst);
    // The call waits, after it submitted the job, until another app has heard the job's end:
    // its own announcement comes late.
    let ended = Arc::new(AtomicBool::new(false));
    let mut watcher = fx.app();
    let watching = {
        let ended = ended.clone();
        std::thread::spawn(move || {
            let mut heard = Vec::new();
            loop {
                let change = next_change(&mut watcher, &mut heard);
                if change["job"].is_string() && change["phase"].is_null() {
                    ended.store(true, Ordering::SeqCst);
                    return watcher;
                }
            }
        })
    };
    {
        let ended = ended.clone();
        fx.fp.on(
            "backup.run_submitted",
            Box::new(move || {
                if ended.load(Ordering::SeqCst) {
                    Ok(())
                } else {
                    Err(std::io::Error::other("the test holds the call"))
                }
            }),
        );
    }
    let job = run_backup(&mut app);
    assert!(
        ended.load(Ordering::SeqCst),
        "the call was held until the end was heard"
    );
    drop(watching.join().unwrap());
    assert_eq!(job["status"], "failed", "{job}");
    let job_id = job["job_id"].as_str().unwrap().to_string();
    let mut changes = vec![next_change(&mut app, &mut seen)];
    while changes.last().unwrap()["phase"] != Value::Null {
        changes.push(next_change(&mut app, &mut seen));
    }
    let about: Vec<(Value, Value, Value)> = changes
        .iter()
        .map(|c| {
            (
                c["destination"].clone(),
                c["phase"].clone(),
                c["job"].clone(),
            )
        })
        .collect();
    assert_eq!(
        about.first().unwrap(),
        &(json!(dst), json!("staging"), json!(job_id)),
        "{about:?}"
    );
    assert_eq!(
        about.last().unwrap(),
        &(json!(dst), Value::Null, json!(job_id)),
        "{about:?}"
    );
    assert_eq!(changes.first().unwrap()["state"], "running", "{changes:?}");
    assert_eq!(changes.last().unwrap()["state"], "failed", "{changes:?}");
    drop(app);
    fx.stop();
}

/// A fail point action that errs (holding the core there) till `go`, after it set `reached`.
fn hold_till(
    reached: &Arc<AtomicBool>,
    go: &Arc<AtomicBool>,
) -> Box<dyn Fn() -> std::io::Result<()> + Send + Sync> {
    let (reached, go) = (reached.clone(), go.clone());
    Box::new(move || {
        reached.store(true, Ordering::SeqCst);
        if go.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err(std::io::Error::other("the test holds the run here"))
        }
    })
}

/// A run's end change has the state the run left, never that of a run started between its
/// release and its end change: the second run is out while the first's end is sent.
#[test] // spec: OPS-078, ARCH-032
fn a_runs_end_change_has_its_own_state_not_the_next_runs() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();
    add_drive(&mut app);
    next_change(&mut app, &mut seen);
    let (reached, go) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    fx.fp.on("backup.run_ended", hold_till(&reached, &go));
    let first = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(first["status"], "ok", "{first}");
    let first = first["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_until("the first run let go of its slot", || {
        reached.load(Ordering::SeqCst)
    });

    // The second run is out, held in restic, while the first run's end change is queued.
    let release = fx.env.root().join("release-second-run");
    let mut held = row(&["backup"], &[summary(SECOND, 20)], 0);
    held["wait_for"] = json!(release.display().to_string());
    held["times"] = json!(1);
    fx.drive.script(&[held]);
    let second = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(second["status"], "ok", "{second}");
    let second = second["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(status(&mut app)["state"], "running");
    go.store(true, Ordering::SeqCst);
    let end = loop {
        let change = next_change(&mut app, &mut seen);
        if change["job"] == first.as_str() && change["phase"].is_null() {
            break change;
        }
    };
    assert_eq!(end["state"], "ok", "the first run's own end: {end}");
    assert!(
        !end["line"].as_str().unwrap().starts_with("Backing up"),
        "{end}"
    );
    fx.released_every_hold();

    write_file(&release, b"");
    for (job, what) in [(&first, "first"), (&second, "second")] {
        let waited = app.tool("job.wait", json!({"job_id": job, "timeout_s": 60}), None);
        assert_eq!(
            waited["structured"]["job"]["status"], "succeeded",
            "the {what} run: {waited}"
        );
    }
    drop(app);
    fx.stop();
}

/// A run cancelled after its claim and before its first destination reports no phase, yet
/// while its call's announcement comes late (the call is held until the job's end was heard)
/// its first change, (destination, staging, job), still comes before its end, and the job ends
/// cancelled.
#[test] // spec: OPS-078, ARCH-032
fn a_run_cancelled_before_its_first_drive_is_announced_before_its_end() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();
    let dst = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    next_change(&mut app, &mut seen);
    let (claimed, cancelled) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    fx.fp
        .on("backup.run_claimed", hold_till(&claimed, &cancelled));
    let (heard, ended) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    fx.fp.on("backup.run_submitted", hold_till(&heard, &ended));
    let mut watcher = fx.app();
    let watching = {
        let ended = ended.clone();
        std::thread::spawn(move || {
            let mut changes = Vec::new();
            loop {
                let change = next_change(&mut watcher, &mut changes);
                if change["job"].is_string() && change["phase"].is_null() {
                    ended.store(true, Ordering::SeqCst);
                    return watcher;
                }
            }
        })
    };
    let mut jobs = TestApp::start_with_capabilities(
        &fx.env,
        Some(&fx.ws),
        &["jobs"],
        &backup_app_capabilities(),
    );
    let calling = std::thread::spawn(move || {
        let submitted = app.tool("backup.run", json!({}), Some(&next_key()));
        (submitted, app)
    });
    wait_until("the job holds after its claim", || {
        claimed.load(Ordering::SeqCst)
    });
    let job = loop {
        let event = jobs
            .next_event(DEADLINE)
            .expect("the run's job on the jobs topic");
        let job = &event["data"]["job"];
        if event["topic"] == "jobs" && job["kind"] == "backup.run" {
            break job["job_id"].as_str().unwrap().to_string();
        }
    };
    let cancel = jobs.tool("job.cancel", json!({"job_id": job}), Some(&next_key()));
    assert_eq!(cancel["status"], "ok", "{cancel}");
    cancelled.store(true, Ordering::SeqCst);
    let (submitted, mut app) = calling.join().unwrap();
    assert!(
        ended.load(Ordering::SeqCst),
        "the call was held until the end was heard"
    );
    fx.released_every_hold();
    drop(watching.join().unwrap());
    assert_eq!(submitted["status"], "ok", "{submitted}");
    assert_eq!(submitted["structured"]["job"]["job_id"], job.as_str());
    let waited = app.tool("job.wait", json!({"job_id": job, "timeout_s": 60}), None);
    assert_eq!(
        waited["structured"]["job"]["status"], "cancelled",
        "{waited}"
    );
    assert_eq!(
        restic_calls(&fx.drive, "backup"),
        0,
        "no destination was begun"
    );
    let mut changes = vec![next_change(&mut app, &mut seen)];
    while !changes.last().unwrap()["phase"].is_null() {
        changes.push(next_change(&mut app, &mut seen));
    }
    let about: Vec<(Value, Value, Value)> = changes
        .iter()
        .map(|c| {
            (
                c["destination"].clone(),
                c["phase"].clone(),
                c["job"].clone(),
            )
        })
        .collect();
    assert_eq!(
        about,
        [
            (json!(dst), json!("staging"), json!(job)),
            (json!(dst), Value::Null, json!(job)),
        ],
        "{about:?}"
    );
    drop(jobs);
    drop(app);
    fx.stop();
}

/// A run cancelled while its job waits in its lane ends with its own state, never that of a
/// run reserved between its release and its end change: the second run is out while the
/// first's end is sent.
#[test] // spec: OPS-078, ARCH-032
fn a_run_cancelled_in_its_lane_ends_with_its_own_state_not_the_next_runs() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();
    add_drive(&mut app);
    next_change(&mut app, &mut seen);
    // A job holds the lane, so the run's job waits behind it.
    let gate = app.tool(
        "test.job",
        json!({"lane": "cpu", "gated": true}),
        Some(&next_key()),
    );
    assert_eq!(gate["status"], "ok", "{gate}");
    let gate = gate["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    let (reached, go) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    fx.fp.on("backup.run_never_ran", hold_till(&reached, &go));
    let first = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(first["status"], "ok", "{first}");
    assert_eq!(first["structured"]["job"]["status"], "queued", "{first}");
    let first = first["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    let mut jobs = TestApp::start_with_capabilities(
        &fx.env,
        Some(&fx.ws),
        &["jobs"],
        &backup_app_capabilities(),
    );
    let cancelling = {
        let first = first.clone();
        std::thread::spawn(move || {
            let cancel = jobs.tool("job.cancel", json!({"job_id": first}), Some(&next_key()));
            (cancel, jobs)
        })
    };
    wait_until("the cancelled run let go of its slot", || {
        reached.load(Ordering::SeqCst)
    });

    // The second run is out while the first run's end change is queued.
    let second = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(second["status"], "ok", "{second}");
    let second = second["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(status(&mut app)["state"], "running");
    go.store(true, Ordering::SeqCst);
    let (cancel, jobs) = cancelling.join().unwrap();
    assert_eq!(cancel["status"], "ok", "{cancel}");
    fx.released_every_hold();
    let end = loop {
        let change = next_change(&mut app, &mut seen);
        if change["job"] == first.as_str() && change["phase"].is_null() {
            break change;
        }
    };
    assert_ne!(end["state"], "running", "the first run's own end: {end}");
    assert!(
        !end["line"].as_str().unwrap().starts_with("Backing up"),
        "{end}"
    );

    let released = app.tool(
        "test.job_release",
        json!({"job_id": gate}),
        Some(&next_key()),
    );
    assert_eq!(released["status"], "ok", "{released}");
    for (job, what, then) in [
        (&first, "first", "cancelled"),
        (&second, "second", "succeeded"),
    ] {
        let waited = app.tool("job.wait", json!({"job_id": job, "timeout_s": 60}), None);
        assert_eq!(
            waited["structured"]["job"]["status"], then,
            "the {what} run: {waited}"
        );
    }
    drop(jobs);
    drop(app);
    fx.stop();
}

/// A run that reports a phase it moved to while its stage holds the state databases parked:
/// the change is queued and sent once the pause ends, the job ends, and its changes come in
/// order, from its announcement to its end.
#[test] // spec: OPS-078
fn a_phase_reported_in_the_pause_is_sent_in_order() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();
    let dst = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    next_change(&mut app, &mut seen);
    fx.drive.pause.armed.store(true, Ordering::SeqCst);
    let submitted = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(submitted["status"], "ok", "{submitted}");
    let job_id = submitted["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_until("the stage is in its pause", || {
        fx.drive.pause.paused.load(Ordering::SeqCst)
    });
    fx.drive.pause.released.store(true, Ordering::SeqCst);
    let waited = app.tool("job.wait", json!({"job_id": job_id, "timeout_s": 60}), None);
    assert_eq!(
        waited["structured"]["job"]["status"], "succeeded",
        "{waited}"
    );
    let mut changes = vec![next_change(&mut app, &mut seen)];
    while changes.last().unwrap()["phase"] != Value::Null {
        changes.push(next_change(&mut app, &mut seen));
    }
    let phases: Vec<Value> = changes.iter().map(|c| c["phase"].clone()).collect();
    assert_eq!(phases.first().unwrap(), "staging", "{phases:?}");
    assert!(phases.contains(&json!("backup")), "{phases:?}");
    assert!(
        changes
            .iter()
            .all(|c| c["destination"] == dst.as_str() && c["job"] == job_id.as_str()),
        "{changes:?}"
    );
    drop(app);
    fx.stop();
}

/// `backup.run` queues its announcement and answers: it never waits for the changes before it
/// to be sent. Here the sending task is held in the status of an add's change (as a stage's
/// pause would hold it in the state database), and the run is answered meanwhile.
#[test] // spec: OPS-078
fn a_run_is_answered_while_an_earlier_change_waits_to_be_sent() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut cli = fx.panel();
    let mut seen = Vec::new();
    let first = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    next_change(&mut app, &mut seen);
    let release = fx.env.root().join("release-init");
    fx.drive.script(&[held_init(&release)]);
    let args = json!({"kind": "drive", "volume_guid": GUID2});
    let key = next_key();
    let pending = cli.tool("backup.destination_add", args.clone(), Some(&key));
    let id = pending["confirmation_id"].as_str().unwrap().to_string();
    app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    // The run's drive is gone, so its job ends at its checks, before any pause.
    fx.drive.mounted.store(false, Ordering::SeqCst);
    let drive = fx.drive.clone();
    let added = std::thread::spawn(move || {
        let added = cli.tool("backup.destination_add", args, Some(&key));
        settle(&mut cli, &added);
        (added, cli)
    });
    wait_until("the add is in restic init", || {
        restic_calls(&drive, "init") == 2
    });
    // The add's next listing of the volumes is its `backup_changed`'s status, after its body.
    drive.hold.arm();
    write_file(&release, b"");
    drive.hold.wait_holding();
    let (answered, heard) = std::sync::mpsc::channel();
    let run_args = json!({"destination": first});
    let running = std::thread::spawn(move || {
        let submitted = app.tool("backup.run", run_args, Some(&next_key()));
        let _ = answered.send(submitted);
        app
    });
    let submitted = heard.recv_timeout(DEADLINE);
    if submitted.is_err() {
        drive.hold.release();
    }
    let submitted = submitted.expect("backup.run answers while a change waits to be sent");
    assert_eq!(submitted["status"], "ok", "{submitted}");
    let mut app = running.join().unwrap();
    // The run has ended (its drive is gone) while its changes wait behind the add's: they are
    // sent with the run as it was when they were queued.
    wait_until("the run has ended", || {
        let now = status(&mut app);
        now["state"] == "failed" && now["running"].is_null()
    });
    drive.hold.release();
    let (added, _cli) = added.join().unwrap();
    assert_eq!(added["status"], "ok", "{added}");
    let job_id = submitted["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    let waited = app.tool("job.wait", json!({"job_id": job_id, "timeout_s": 60}), None);
    assert_eq!(waited["structured"]["job"]["status"], "failed", "{waited}");
    let mut changes = vec![next_change(&mut app, &mut seen)];
    while changes.last().unwrap()["job"] != job_id.as_str()
        || changes.last().unwrap()["phase"] != Value::Null
    {
        changes.push(next_change(&mut app, &mut seen));
    }
    let of_run: Vec<(Value, Value)> = changes
        .iter()
        .filter(|c| c["job"] == job_id.as_str())
        .map(|c| (c["state"].clone(), c["phase"].clone()))
        .collect();
    assert_eq!(
        of_run.first().unwrap(),
        &(json!("running"), json!("staging")),
        "the announcement: {changes:?}"
    );
    assert_eq!(
        of_run.last().unwrap(),
        &(json!("failed"), Value::Null),
        "the end: {changes:?}"
    );
    drop(app);
    fx.stop();
}
