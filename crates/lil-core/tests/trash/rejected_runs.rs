//! Rejected runs (CORE-032).

use super::*;

#[tokio::test(start_paused = true)] // spec: CORE-032
async fn rejected_runs_go_to_trash_90_days_after_signoff_unless_pinned() {
    let ws = workspace();
    let store = ws.store();
    let run = |id: &str, status: &str, extra: Value| {
        let mut run = json!({
            "run_id": id,
            "path": format!("candidates/{id}/"),
            "status": status,
            "created": "2027-01-10T08:00:00Z",
            "target_version": "1.0.0",
            "files": [{"path": format!("candidates/{id}/x.png"), "role": "candidate"}],
            "selected": null,
            "signed_off": null,
        });
        for (k, v) in extra.as_object().unwrap() {
            run[k] = v.clone();
        }
        run
    };
    let manifest = json!({
        "schema_version": 1,
        "asset_id": "crane",
        "project": "sketchbook",
        "approved_version": "1.0.0",
        "candidate_runs": [
            run("r_20270110_0800", "selected", json!({
                "selected": ["x.png"],
                "signed_off": {"by": "user", "date": "2027-01-15", "version": "1.0.0"},
            })),
            run("r_20270110_0801", "rejected", json!({})),
            run("r_20270110_0802", "rejected", json!({"pinned": true})),
            run("r_20270110_0803", "open", json!({})),
            // Rejected at a later sign-off whose version differs from its target.
            run("r_20270120_0800", "rejected", json!({"created": "2027-01-20T08:00:00Z",
                                                     "target_version": "1.1.0"})),
            run("r_20270120_0900", "selected", json!({
                "created": "2027-01-20T09:00:00Z",
                "selected": ["x.png"],
                "signed_off": {"by": "cli", "date": "2027-02-01", "version": "2.0.0"},
            })),
        ],
        "notes": "Ünïcödé space",
    });
    let text = serde_json::to_string_pretty(&manifest).unwrap() + "\n";
    write_file(&ws.file(MANIFEST), text.as_bytes());
    for id in [
        "r_20270110_0801",
        "r_20270110_0802",
        "r_20270110_0803",
        "r_20270120_0800",
    ] {
        write_file(
            &ws.file(&format!("{ASSET}/candidates/{id}/x.png")),
            id.as_bytes(),
        );
    }
    let before = ws.manifest();

    // The clock starts at the first sign-off (2027-01-15): 89 days later nothing moves.
    let early = store.maintenance(ws.after_days(89)).await.unwrap();
    assert!(early.runs_trashed.is_empty(), "{early:?}");
    assert_eq!(ws.manifest(), before);

    let later = store.maintenance(ws.after_days(2)).await.unwrap();
    let rejected = format!("{ASSET}/candidates/r_20270110_0801");
    assert_eq!(
        later
            .runs_trashed
            .iter()
            .map(WsPath::as_str)
            .collect::<Vec<_>>(),
        [rejected.as_str()]
    );
    assert!(!ws.exists(&rejected));
    for kept in ["r_20270110_0802", "r_20270110_0803", "r_20270120_0800"] {
        assert!(
            ws.exists(&format!("{ASSET}/candidates/{kept}/x.png")),
            "{kept}"
        );
    }
    let listed = store.trash_list().await.unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].original_path, rejected);

    // The run gained `trashed_utc` (last, RFC 3339) and nothing else changed.
    let after = ws.manifest();
    let mut want = before.clone();
    // 91 days after the clock's start, 2027-01-15T08:00:00Z.
    assert_eq!(utc::parse_rfc3339("2027-04-16T08:00:00Z"), ws.now());
    want["candidate_runs"][1]["trashed_utc"] = json!("2027-04-16T08:00:00Z");
    assert_eq!(after, want);
    let keys: Vec<&String> = after["candidate_runs"][1]
        .as_object()
        .unwrap()
        .keys()
        .collect();
    assert_eq!(keys.last().map(|k| k.as_str()), Some("trashed_utc"));

    // The run rejected at the 2027-02-01 sign-off goes 90 days after that one, once.
    let again = store.maintenance(ws.after_days(16)).await.unwrap();
    assert_eq!(
        again
            .runs_trashed
            .iter()
            .map(WsPath::as_str)
            .collect::<Vec<_>>(),
        [format!("{ASSET}/candidates/r_20270120_0800").as_str()]
    );
    let none = store.maintenance(ws.after_days(1)).await.unwrap();
    assert!(none.runs_trashed.is_empty(), "{none:?}");
    assert!(ws.exists(&format!("{ASSET}/candidates/r_20270110_0802/x.png")));
}

/// A rejected, due run whose `trashed_utc` isn't a string (null, a number) reads as not trashed,
/// so the maintenance trashes it: it then gets the string stamp, and a second pass changes
/// nothing.
#[tokio::test(start_paused = true)] // spec: CORE-032, CORE-180
async fn a_rejected_run_with_a_non_string_trashed_utc_gets_the_stamp_once() {
    let ws = workspace();
    let store = ws.store();
    let run = |id: &str, status: &str, extra: Value| {
        let mut run = json!({
            "run_id": id,
            "path": format!("candidates/{id}/"),
            "status": status,
            "created": "2027-01-10T08:00:00Z",
            "target_version": "1.0.0",
            "files": [{"path": format!("candidates/{id}/x.png"), "role": "candidate"}],
        });
        for (k, v) in extra.as_object().unwrap() {
            run[k] = v.clone();
        }
        run
    };
    let manifest = json!({
        "schema_version": 1,
        "asset_id": "crane",
        "project": "sketchbook",
        "approved_version": "1.0.0",
        "candidate_runs": [
            run("r_20270110_0800", "selected", json!({
                "selected": ["x.png"],
                "signed_off": {"by": "user", "date": "2027-01-15", "version": "1.0.0"},
            })),
            run("r_20270110_0801", "rejected", json!({"trashed_utc": null})),
            run("r_20270110_0802", "rejected", json!({"trashed_utc": 7})),
        ],
    });
    let text = serde_json::to_string_pretty(&manifest).unwrap() + "\n";
    write_file(&ws.file(MANIFEST), text.as_bytes());
    for id in ["r_20270110_0801", "r_20270110_0802"] {
        write_file(
            &ws.file(&format!("{ASSET}/candidates/{id}/x.png")),
            id.as_bytes(),
        );
    }

    let first = store.maintenance(ws.after_days(91)).await.unwrap();
    assert_eq!(first.runs_trashed.len(), 2, "{first:?}");
    let after = ws.manifest();
    for i in [1, 2] {
        assert_eq!(
            after["candidate_runs"][i]["trashed_utc"],
            json!("2027-04-16T08:00:00Z"),
            "{after}"
        );
    }
    let second = store.maintenance(ws.after_days(1)).await.unwrap();
    assert!(second.runs_trashed.is_empty(), "{second:?}");
    assert_eq!(ws.manifest(), after, "a second pass changes nothing");
}
