//! A backup drive whose entry in `suite.toml` isn't valid (Appendix L): what `lil doctor` and the
//! status line say of it, and that what is recorded of its backups counts.

use super::doctor::{check_run, drive_finding, listed};
use super::owner_words::appendix_l;
use super::*;

const NO_BACKUPS: &str = "No backups yet: your work exists only on this disk";

/// What is told when the damaged entry's id is damaged too, and no other drive has a backup.
const NOT_KNOWN: [&str; 4] = [
    "warning",
    "LILITH can't tell when you last backed up: a backup drive's entry in suite.toml isn't valid",
    "warning",
    "last backup: not known, because a backup drive's entry in suite.toml isn't valid",
];

/// What is told of a backup saved `when`, less than 7 days ago, while every drive's entry is
/// damaged.
fn none_can_run(when: &str) -> [String; 4] {
    let why = "but no backup can run now: a backup drive's entry in suite.toml isn't valid";
    let (line, age) = (
        format!("Backed up {when}, {why}"),
        format!("last backup: {when}"),
    );
    ["warning".into(), line, "ok".into(), age]
}

/// A drive's `kind` as its entry holds it.
const KIND: &str = "kind = \"drive\"";

fn suite_toml(fx: &Fx) -> String {
    std::fs::read_to_string(fx.env.env.suite_toml()).unwrap()
}

/// Adds the second drive: its id.
fn add_second(app: &mut TestApp) -> String {
    let args = json!({"kind": "drive", "volume_guid": GUID2});
    let (added, _) = approved(app, "backup.destination_add", args);
    let id = &added["structured"]["destination"]["id"];
    id.as_str().expect("the second drive's id").to_string()
}

/// Runs a backup to the drive `id` alone, and waits for its end.
fn back_up_to(app: &mut TestApp, id: &str) {
    let run = app.tool("backup.run", json!({"destination": id}), Some(&next_key()));
    let job = &run["structured"]["job"]["job_id"];
    let waited = app.tool("job.wait", json!({"job_id": job, "timeout_s": 60}), None);
    let ended = &waited["structured"]["job"]["status"];
    assert_eq!(ended, "succeeded", "{run} {waited}");
}

/// What is told of the newest backup: the status's state and line, and `backup.age`'s state and
/// words, which `lil doctor` and the check alone say alike.
fn told(fx: &Fx, app: &mut TestApp) -> [String; 4] {
    let s = status(app);
    let (id, state, detail) = backup_lines(fx).pop().unwrap();
    assert_eq!(id, "backup.age");
    let alone = check_run(fx, &id);
    assert_eq!(
        alone["structured"]["check"],
        json!({"id": id, "state": state, "detail": detail})
    );
    let text = |v: &Value| v.as_str().unwrap().to_string();
    [text(&s["state"]), text(&s["line"]), state, detail]
}

/// What a drive's check says when its entry in `suite.toml` is damaged, alone and in `lil doctor`.
const ENTRY_DAMAGED: &str =
    "a backup drive wasn't checked: its entry in suite.toml isn't valid; skipped";

/// `lil doctor` says of a drive whose entry in `suite.toml` is damaged that it wasn't checked, beside
/// a good drive and alone, and never that there is no backup drive.
#[test] // spec: OPS-103
fn the_doctor_says_that_a_damaged_entry_wasnt_checked() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let bad = add_drive(&mut app)["destination"]["id"].clone();
    let bad = bad.as_str().unwrap();
    let good = add_second(&mut app);
    damage_entry(&fx, bad);
    let damaged = line(&format!("backup.drive.{bad}"), "skipped", ENTRY_DAMAGED);
    let after_restic = |fx: &Fx| -> Vec<(String, String)> {
        let lines = backup_lines(fx).into_iter().skip(1);
        lines.map(|(id, state, _)| (id, state)).collect()
    };
    let is = |id: &str, state: &str| (id.to_string(), state.to_string());
    assert!(backup_lines(&fx).contains(&damaged));
    assert_eq!(
        after_restic(&fx),
        [
            is(&format!("backup.drive.{good}"), "ok"),
            is(&damaged.0, "skipped"),
            is("backup.age", "warning"),
        ]
    );

    let (removed, _) = approved(&mut app, "backup.destination_remove", json!({"id": good}));
    assert_eq!(removed["status"], "ok", "{removed}");
    assert_eq!(
        after_restic(&fx),
        [is(&damaged.0, "skipped"), is("backup.age", "warning")]
    );
    let alone = check_run(&fx, "backup.destinations");
    assert_eq!(alone["structured"]["check"]["state"], "ok", "{alone}");
    drop(app);
    fx.stop();
}

/// A drive whose entry in `suite.toml` is damaged is listed all the same: its finding counts as
/// before, and its check says why it looked at nothing, never that the drive was removed.
#[test] // spec: QA-113, QA-116, OPS-103
fn a_drive_whose_entry_is_damaged_wasnt_removed() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let dst = add_drive(&mut app)["destination"]["id"].clone();
    let id = format!("backup.drive.{}", dst.as_str().unwrap());
    fx.drive.script(&[row(&["snapshots"], &[], 12)]);
    let found = check_run(&fx, &id)["structured"]["finding"]["id"].clone();

    damage_entry(&fx, dst.as_str().unwrap());
    let f = drive_finding(&fx, &id).expect("the drive's finding");
    assert_ne!(f["not_checked"], true, "{f}");
    assert!(listed(&fx).iter().any(|(listed, _)| *listed == id));
    let ran = check_run(&fx, &id);
    assert_eq!(
        ran["structured"]["check"],
        json!({"id": id, "state": "skipped", "detail": ENTRY_DAMAGED})
    );
    let f = drive_finding(&fx, &id).unwrap();
    assert_eq!((&f["id"], &f["state"]), (&found, &json!("new")));
    drop(app);
    fx.stop();
}

/// The only drive's entry is damaged after a backup: the backup's age is told all the same, in a
/// session with no workspace too, and, till it is 7 days old, that no backup can run. Once
/// its entry is gone, the drive was removed, and what is still recorded of it doesn't count.
#[test] // spec: APP-134, OPS-084, OPS-103
fn the_backups_of_a_drive_with_a_damaged_entry_count() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let without = suite_toml(&fx);
    let dst = add_drive(&mut app)["destination"]["id"].clone();
    let none = ["none", NO_BACKUPS, "warning", "last backup: none yet"];
    let whole = suite_toml(&fx);
    damage_entry(&fx, dst.as_str().unwrap());
    assert_eq!(told(&fx, &mut app), none, "nothing is recorded of it");
    write_file(&fx.env.env.suite_toml(), whole.as_bytes());
    assert_eq!(run_backup(&mut app)["status"], "succeeded");
    damage_entry(&fx, dst.as_str().unwrap());

    fx.clock.advance(Duration::from_secs(3 * 3_600));
    let now = none_can_run("3 hours ago");
    assert_eq!(told(&fx, &mut app), now);
    assert_eq!(status(&mut app)["destinations"], json!([]));
    let mut suite = fx.app_at(None);
    assert_eq!(status(&mut suite)["line"], now[1]);
    let refused = app.tool("backup.run", json!({}), Some(&next_key()));
    let code = &refused["error"]["code"];
    assert_eq!(code, "backup.no_destination", "{refused}");

    fx.clock
        .advance(7 * DAY - Duration::from_secs(3 * 3_600 + 1));
    assert_eq!(told(&fx, &mut app), none_can_run("6 days ago"));
    fx.clock.advance(Duration::from_secs(1));
    assert_eq!(
        told(&fx, &mut app),
        [
            "warning",
            "Not backed up for 7 days",
            "warning",
            "last backup: 7 days ago; back up now"
        ]
    );

    write_file(&fx.env.env.suite_toml(), without.as_bytes());
    let s = status(&mut app);
    assert_eq!(
        (&s["state"], &s["line"]),
        (&json!("none"), &json!(NO_BACKUPS))
    );
    let age = backup_lines(&fx).pop().unwrap();
    assert_eq!(age, line("backup.age", "warning", "last backup: none yet"));
    drop((app, suite));
    fx.stop();
}

/// Beside a good drive, the newest backup is told, whichever drive holds it; a removed drive's
/// newer one isn't.
#[test] // spec: APP-134, OPS-084, OPS-103
fn the_newest_backup_is_told_beside_a_damaged_entry() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let first = add_drive(&mut app)["destination"]["id"].clone();
    let first = first.as_str().unwrap();
    let only_first = suite_toml(&fx);
    let second = add_second(&mut app);
    back_up_to(&mut app, first);
    fx.clock.advance(Duration::from_secs(3 * 3_600));
    back_up_to(&mut app, &second);
    fx.clock.advance(Duration::from_secs(3_600));

    damage_entry(&fx, &second);
    let newest = [
        "ok",
        "Backed up 1 hour ago",
        "ok",
        "last backup: 1 hour ago",
    ];
    assert_eq!(told(&fx, &mut app), newest);
    let shown = status(&mut app)["destinations"].clone();
    assert_eq!(shown.as_array().unwrap().len(), 1, "{shown}");
    assert_eq!(shown[0]["id"], first);

    write_file(&fx.env.env.suite_toml(), only_first.as_bytes());
    damage_entry(&fx, first);
    assert_eq!(told(&fx, &mut app), none_can_run("4 hours ago"));
    drop(app);
    fx.stop();
}

/// An entry whose `kind` is missing, isn't text or is mistyped is a drive's damaged entry as well.
/// Only `b2`, which is reserved, is something else.
#[test] // spec: APP-134, OPS-051, OPS-103
fn an_entry_whose_kind_is_damaged_is_a_drives() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let dst = add_drive(&mut app)["destination"]["id"].clone();
    let id = format!("backup.drive.{}", dst.as_str().unwrap());
    assert_eq!(run_backup(&mut app)["status"], "succeeded");
    let whole = suite_toml(&fx);
    assert_eq!(whole.matches(KIND).count(), 1, "{whole}");
    for kind in ["", "kind = 3", "kind = \"Drive\"", "kind = \"b2\""] {
        let entry = whole.replace(KIND, kind);
        write_file(&fx.env.env.suite_toml(), entry.as_bytes());
        let is_a_drives = !kind.contains("b2");
        let lines = backup_lines(&fx);
        let damaged = lines.contains(&line(&id, "skipped", ENTRY_DAMAGED));
        assert_eq!(damaged, is_a_drives, "{kind}: {lines:?}");
        let none_yet = lines.iter().any(|l| l.0 == "backup.destinations");
        assert_eq!(none_yet, !is_a_drives, "{kind}: {lines:?}");
        let expected = match is_a_drives {
            true => none_can_run("just now"),
            false => ["none", NO_BACKUPS, "warning", "last backup: none yet"].map(String::from),
        };
        assert_eq!(told(&fx, &mut app), expected, "{kind}");
    }
    drop(app);
    fx.stop();
}

/// An entry that is no table, in double brackets or a plain value, is a drive's damaged entry as
/// well, and Diagnostics tells of it.
#[test] // spec: QA-106, APP-134, OPS-103
fn an_entry_that_is_no_table_is_a_drives() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let without = suite_toml(&fx);
    let dst = add_drive(&mut app)["destination"]["id"].clone();
    let dst = dst.as_str().unwrap();
    assert_eq!(run_backup(&mut app)["status"], "succeeded");
    let whole = suite_toml(&fx);
    let table = format!("[backup.destinations.{dst}]");
    assert_eq!(whole.matches(&table).count(), 1, "{whole}");
    for entry in [
        whole.replace(&table, &format!("[{table}]")),
        format!("{without}\n[backup.destinations]\n{dst} = 1\n"),
    ] {
        write_file(&fx.env.env.suite_toml(), entry.as_bytes());
        let lines = backup_lines(&fx);
        let damaged = line(&format!("backup.drive.{dst}"), "skipped", ENTRY_DAMAGED);
        assert!(lines.contains(&damaged), "{entry}: {lines:?}");
        assert_eq!(told(&fx, &mut app), none_can_run("just now"), "{entry}");
    }
    let found = app.tool("diagnostics.findings", json!({}), None);
    let findings = found["structured"]["findings"].as_array().unwrap();
    let unusable = findings.iter().find(|f| f["code"] == "store.file_unusable");
    let place = unusable.map(|f| f["place"].clone());
    assert_eq!(place, Some(json!("file:suite.toml")), "{found}");
    drop(app);
    fx.stop();
}

/// A damaged entry whose id isn't a destination's: what is recorded of the drive can't be found,
/// so with no other backup known it is told that the last one isn't, whatever the entry looks like
/// and with a good drive that has none. A known backup is told as ever, on a good drive or of
/// another damaged entry.
#[test] // spec: APP-134, OPS-084, OPS-103
fn a_damaged_id_leaves_the_last_backup_not_known() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let without = suite_toml(&fx);
    let first = add_drive(&mut app)["destination"]["id"].clone();
    let first = first.as_str().unwrap();
    let only_first = suite_toml(&fx);
    let second = add_second(&mut app);
    back_up_to(&mut app, first);
    let both = suite_toml(&fx);
    let bad_id =
        |toml: &str| toml.replace(&format!("destinations.{first}]"), "destinations.dst_X]");
    for entry in [
        bad_id(&only_first),
        format!("{without}\n[[backup.destinations.dst_X]]\nkind = \"drive\"\n"),
        format!("{without}\n[backup.destinations]\ndst_X = 1\n"),
        bad_id(&both),
    ] {
        write_file(&fx.env.env.suite_toml(), entry.as_bytes());
        assert_eq!(told(&fx, &mut app), NOT_KNOWN, "{entry}");
    }
    let mut suite = fx.app_at(None);
    assert_eq!(status(&mut suite)["line"], NOT_KNOWN[1]);
    let age = format!("`{}: {}`", NOT_KNOWN[2], NOT_KNOWN[3]);
    assert!(appendix_l().contains(&age), "{age}: not in Appendix L");
    assert_owner_words("backup.age", NOT_KNOWN[3]);

    back_up_to(&mut app, &second);
    let known = ["ok", "Backed up just now", "ok", "last backup: just now"];
    assert_eq!(told(&fx, &mut app), known);
    damage_entry(&fx, &second);
    assert_eq!(told(&fx, &mut app), none_can_run("just now"));
    drop((app, suite));
    fx.stop();
}

/// What is recorded of its backups can't be read: that is told as for any other drive.
#[test] // spec: OPS-084, OPS-103
fn an_unreadable_record_of_a_damaged_entry_is_told() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let dst = add_drive(&mut app)["destination"]["id"].clone();
    damage_entry(&fx, dst.as_str().unwrap());
    {
        let db = rusqlite::Connection::open(fx.env.env.suite_state_db()).unwrap();
        db.busy_timeout(DEADLINE).unwrap();
        db.execute_batch("ALTER TABLE backup_destinations RENAME TO destinations_gone;")
            .unwrap();
    }
    let unread = "last backup: LILITH's record of its backups can't be read";
    let age = backup_lines(&fx).pop().unwrap();
    assert_eq!(age, line("backup.age", "problem", unread));
    let read = app.tool("backup.status", json!({}), None);
    assert_eq!(read["error"]["code"], "state.unavailable", "{read}");
    drop(app);
    fx.stop();
}
