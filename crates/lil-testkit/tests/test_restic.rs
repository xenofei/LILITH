//! The stand-in `restic` (`lil-test-restic`, OPS-090): it replays its script and logs each call's
//! arguments and the names, never the values, of the variables it was given.

use std::path::Path;
use std::process::Command;

const STAND_IN: &str = env!("CARGO_BIN_EXE_lil-test-restic");

fn run(dir: &Path, args: &[&str]) -> std::process::Output {
    Command::new(STAND_IN)
        .args(args)
        .env("LIL_TEST_RESTIC_SCRIPT", dir.join("script.json"))
        .env("LIL_TEST_RESTIC_LOG", dir.join("calls.jsonl"))
        .env(
            "LIL_TEST_RESTIC_SAMPLE_SECRET",
            "value-that-must-not-be-logged",
        )
        .output()
        .unwrap()
}

#[test] // spec: OPS-090
fn the_stand_in_replays_its_script_and_logs_each_call_without_values() {
    let dir = tempfile::tempdir().unwrap();
    let script = serde_json::json!([
        { "args_contain": ["snapshots", "--json"], "stdout": ["[]"], "exit": 0 },
        { "args_contain": ["backup"], "stdout": [
            "{\"message_type\":\"status\",\"percent_done\":0.5}",
            "{\"message_type\":\"summary\",\"snapshot_id\":\"abc\"}"
        ], "exit": 3 },
    ]);
    std::fs::write(dir.path().join("script.json"), script.to_string()).unwrap();

    let out = run(dir.path(), &["--json", "backup", "--repo", r"X:\repo"]);
    assert_eq!(out.status.code(), Some(3));
    let stdout = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(
        lines,
        [
            "{\"message_type\":\"status\",\"percent_done\":0.5}",
            "{\"message_type\":\"summary\",\"snapshot_id\":\"abc\"}"
        ]
    );

    let out = run(dir.path(), &["snapshots", "--json"]);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8(out.stdout).unwrap().trim_end(), "[]");

    // No row matches: exit 2, and the call is still logged.
    let out = run(dir.path(), &["prune"]);
    assert_eq!(out.status.code(), Some(2));

    let log = std::fs::read_to_string(dir.path().join("calls.jsonl")).unwrap();
    assert!(!log.contains("value-that-must-not-be-logged"));
    let calls: Vec<serde_json::Value> = log
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(calls.len(), 3);
    assert_eq!(
        calls[0]["args"],
        serde_json::json!(["--json", "backup", "--repo", r"X:\repo"])
    );
    assert_eq!(calls[2]["args"], serde_json::json!(["prune"]));
    let names: Vec<&str> = calls[0]["env"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_str().unwrap())
        .collect();
    assert!(names.contains(&"LIL_TEST_RESTIC_SAMPLE_SECRET"));
    assert!(names.contains(&"LIL_TEST_RESTIC_SCRIPT"));
    assert!(names.is_sorted());
    // Each call names the process that started it: this test.
    for call in &calls {
        assert_eq!(call["parent"], std::process::id(), "{call}");
    }
}

/// A row with `times` matches only its first uses, so a retry can meet another row; `stderr`
/// lines go to standard error.
#[test] // spec: OPS-090
fn a_row_with_times_matches_only_its_first_uses() {
    let dir = tempfile::tempdir().unwrap();
    let script = serde_json::json!([
        { "args_contain": ["backup"], "stderr": ["Fatal: repository is already locked"],
          "exit": 11, "times": 1 },
        { "args_contain": ["backup"], "stdout": ["ok"], "exit": 0 },
    ]);
    std::fs::write(dir.path().join("script.json"), script.to_string()).unwrap();
    let first = run(dir.path(), &["backup"]);
    assert_eq!(first.status.code(), Some(11));
    assert!(String::from_utf8_lossy(&first.stderr).contains("already locked"));
    for _ in 0..2 {
        let next = run(dir.path(), &["backup"]);
        assert_eq!(next.status.code(), Some(0));
        assert_eq!(String::from_utf8(next.stdout).unwrap().trim_end(), "ok");
    }
}
