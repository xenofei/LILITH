//! `lil backup` against the real `lil` and `lil-core` (OPS-050, OPS-078; Appendix L "`lil
//! backup`", "The password").
//!
//! `password-command` is run the way a script or an agent would run it, with stdout piped: with
//! no core it starts none, and with a core it is refused, since its parent is this test and not
//! a restic the core started. Either way it prints nothing, on either stream, and exits 2.
//!
//! `status`, `run` and `list` run against a test core, which sees no drive at all (OPS-090):
//! its destinations are records written into the test's `suite.toml`, never connected, so a
//! run of each ends `backup.destination_missing` before any restic would start. The outcomes
//! only a connected drive gives (a backup made, a partial one, a list of backups) are the unit
//! tests' of `user::backup`, against a scripted core.

use lil_testkit::{CoreFixture, TestEnv};
use serde_json::Value;

const DST: &str = "dst_0123abcd";

/// The first destination in `suite.toml`'s order, though its id sorts after the second's.
const BLUE: &str = "dst_bbbb0002";
const RED: &str = "dst_aaaa0001";

const NO_DESTINATION: &str = "There is no backup drive yet. Add one in the Backups panel.";

fn missing(label: &str) -> String {
    format!("{label}: The backup drive {label} isn't connected. Connect it, then back up again.")
}

/// A registered default workspace, and the two drive records BLUE then RED appended to
/// `suite.toml` as text, so the file's order is kept.
fn with_two_drives(env: &TestEnv) {
    let ws = env.make_workspace("w");
    env.register_workspace(&ws, true);
    let file = env.env.suite_toml();
    let mut text = std::fs::read_to_string(&file).unwrap();
    for (id, label, guid) in [
        (BLUE, "BLUE", "{aaaaaaaa-0000-0000-0000-000000000002}"),
        (RED, "RED", "{aaaaaaaa-0000-0000-0000-000000000001}"),
    ] {
        text.push_str(&format!(
            "\n[backup.destinations.{id}]\nkind = \"drive\"\nlabel = \"{label}\"\n\
             created = \"2026-12-01T10:00:00Z\"\nrepo_id = \"5f1e00aa\"\n\
             volume_guid = \"{guid}\"\nmarker = \"{id}\"\npath = 'LILITH-Backups\\5f1e00aa'\n"
        ));
    }
    lil_testkit::files::write_file(&file, text.as_bytes());
}

/// The lines of `stdout` that aren't a phase.
fn outcome_lines(stdout: &str) -> Vec<&str> {
    stdout
        .lines()
        .filter(|l| !l.ends_with(": Getting ready"))
        .collect()
}

#[test] // spec: OPS-050
fn with_no_core_it_starts_none_and_prints_nothing() {
    let env = TestEnv::new();
    let out = env.lil(&["backup", "password-command", DST]);
    assert_eq!(out.code, 2, "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let status = env.lil(&["status", "--no-start"]);
    assert_eq!(status.code, 3, "no core was started: {status:?}");
}

/// For a destination `suite.toml` holds: the core answers an id no record knows with
/// `params.invalid` before it looks at who asks.
#[test] // spec: OPS-050
fn a_script_running_it_is_refused_and_it_prints_nothing() {
    let env = TestEnv::new();
    with_two_drives(&env);
    let _core = CoreFixture::start(&env);
    let out = env.lil(&["backup", "password-command", BLUE]);
    assert_eq!(out.code, 2, "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
}

/// `run` needs a running core and starts none: it says so and exits 2.
#[test] // spec: OPS-078
fn run_with_no_core_says_so_and_starts_none() {
    let env = TestEnv::new();
    with_two_drives(&env);
    for args in [
        &["backup", "run"][..],
        &["backup", "run", "--destination", BLUE],
    ] {
        let out = env.lil(args);
        assert_eq!(out.code, 2, "{out:?}");
        assert!(out.stdout.is_empty(), "{out:?}");
        assert_eq!(
            out.stderr.trim_end(),
            "No LILITH core is running, and lil backup run starts none. Open LILITH, then run \
             it again.",
            "{out:?}"
        );
    }
    let status = env.lil(&["status", "--no-start"]);
    assert_eq!(status.code, 3, "no core was started: {status:?}");
}

/// No destination: the status line says so; `run` prints `backup.no_destination`'s message.
#[test] // spec: OPS-078, APP-134
fn with_no_destination_status_says_so_and_run_exits_1() {
    let env = TestEnv::new();
    let ws = env.make_workspace("w");
    env.register_workspace(&ws, true);
    let _core = CoreFixture::start(&env);

    let out = env.lil(&["backup", "status"]);
    assert_eq!(out.code, 0, "{out:?}");
    assert_eq!(
        out.stdout,
        "No backups yet: your work exists only on this disk\n"
    );

    let out = env.lil(&["backup", "status", "--json"]);
    assert_eq!(out.code, 0, "{out:?}");
    let answer: Value = serde_json::from_str(&out.stdout).unwrap();
    assert_eq!(answer["state"], "none", "{answer}");
    assert_eq!(answer["destinations"], serde_json::json!([]), "{answer}");
    assert_eq!(answer["running"], Value::Null, "{answer}");

    let out = env.lil(&["backup", "run"]);
    assert_eq!(out.code, 1, "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert_eq!(out.stderr.trim_end(), NO_DESTINATION, "{out:?}");
}

/// Each destination's line in `suite.toml`'s order, and the answer as JSON.
#[test] // spec: OPS-078, APP-134
fn status_lists_each_destination_and_json_is_the_answer() {
    let env = TestEnv::new();
    with_two_drives(&env);
    let _core = CoreFixture::start(&env);

    let out = env.lil(&["backup", "status"]);
    assert_eq!(out.code, 0, "{out:?}");
    assert_eq!(
        out.stdout,
        "No backups yet: your work exists only on this disk\n\
         BLUE: No backups yet; not connected\n\
         RED: No backups yet; not connected\n"
    );

    let out = env.lil(&["backup", "status", "--json"]);
    assert_eq!(out.code, 0, "{out:?}");
    let answer: Value = serde_json::from_str(&out.stdout).unwrap();
    assert_eq!(answer["state"], "none", "{answer}");
    assert_eq!(
        answer["line"], "No backups yet: your work exists only on this disk",
        "{answer}"
    );
    let ids: Vec<&str> = answer["destinations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [BLUE, RED], "{answer}");
    let blue = &answer["destinations"][0];
    assert_eq!(blue["kind"], "drive", "{answer}");
    assert_eq!(blue["label"], "BLUE", "{answer}");
    assert_eq!(blue["seen"], false, "{answer}");
    assert_eq!(blue["last_ok"], Value::Null, "{answer}");
    assert_eq!(blue["protection"], "this PC", "{answer}");
}

/// Every destination in order, or the one named; a destination that isn't connected says so,
/// and the run exits 1. An id that isn't a destination is the core's refusal.
#[test] // spec: OPS-078
fn run_goes_through_every_destination_or_the_one_named() {
    let env = TestEnv::new();
    with_two_drives(&env);
    let _core = CoreFixture::start(&env);

    let out = env.lil(&["backup", "run"]);
    assert_eq!(out.code, 1, "{out:?}");
    assert_eq!(
        outcome_lines(&out.stdout),
        [missing("BLUE"), missing("RED")],
        "{out:?}"
    );
    assert!(out.stderr.is_empty(), "{out:?}");

    let out = env.lil(&["backup", "run", "--destination", RED]);
    assert_eq!(out.code, 1, "{out:?}");
    assert_eq!(outcome_lines(&out.stdout), [missing("RED")], "{out:?}");

    let out = env.lil(&["backup", "run", "--destination", "dst_ffff0000"]);
    assert_eq!(out.code, 1, "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert!(
        out.stderr.contains("no backup destination has this id"),
        "{out:?}"
    );

    // The runs are the status's now.
    let out = env.lil(&["backup", "status"]);
    assert_eq!(out.code, 0, "{out:?}");
    assert!(
        out.stdout
            .starts_with("Last backup failed: open the Backups panel to see why\n"),
        "{out:?}"
    );
}

/// `list` of a destination that isn't connected, or of an id that isn't one: the core's
/// refusal on stderr, exit 1.
#[test] // spec: OPS-078
fn list_says_why_it_cant_read_the_backups() {
    let env = TestEnv::new();
    with_two_drives(&env);
    let _core = CoreFixture::start(&env);

    let out = env.lil(&["backup", "list", BLUE]);
    assert_eq!(out.code, 1, "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert_eq!(
        out.stderr.trim_end(),
        "The backup drive BLUE isn't connected. Connect it, then back up again.",
        "{out:?}"
    );

    let out = env.lil(&["backup", "list", "dst_ffff0000"]);
    assert_eq!(out.code, 1, "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert!(
        out.stderr.contains("no backup destination has this id"),
        "{out:?}"
    );
}
