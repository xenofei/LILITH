//! Two backup drives: what a run does with the one that isn't here or is at fault, and what the
//! status says of it once the other has a later backup.

use super::*;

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
pub(super) fn renamed(from: &Path, to: &Path) {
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

/// The ways a drive can be found, each with another drive here: whether the status calls it `seen`,
/// merely `away` or connected with its `backups_missing`, what a run says of it, whether a run with no drive named leaves it out, and whether its failure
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
    let not_connected = "The backup drive BLUE isn't connected. Connect it, then back up again.";
    let without_backups = "The backup drive BLUE is connected, but LILITH's backups aren't on it. \
                           Nothing was written to it.";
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
    for (case, seen, away, backups_missing, says) in [
        ("here", true, false, false, ""),
        ("unplugged", false, true, false, not_connected),
        ("repository broken", true, false, false, without_backups),
        ("folder gone", false, false, true, without_backups),
        ("marker of another", false, false, true, without_backups),
        ("copy elsewhere", false, false, false, not_connected),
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
        let said = job["error"]["message"].as_str().unwrap_or_default();
        assert_eq!(said, says, "{case}: {job}");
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
            (&d["seen"], &d["away"], &d["backups_missing"]),
            (&json!(seen), &json!(away), &json!(backups_missing)),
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
