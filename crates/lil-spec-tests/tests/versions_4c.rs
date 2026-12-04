//! Plan 4c's restore that leaves open runs open: `asset.restore_version` leaves the asset's other
//! open candidate runs exactly as they were, not rejected and not pinned, and a run left open
//! signs off later by the usual rule, sealing the version after the one the restore sealed (spec
//! CORE-177; Appendix J "Restore as new version", Appendix H "Restore as new version and version
//! detail"). Driven through the asset tools from a `cli` connection and the files on disk
//! (QA-018).

mod p4b;
mod support;

use p4b::*;
use serde_json::json;
use support::*;

const KITE: &str = "prop_kite";

#[test] // spec: CORE-177
fn restore_leaves_other_open_runs_open() {
    let mut s = Served::start();
    // One sealed version, 1.0.0, and an open run.
    let first = run_id_of(&import(
        &mut s.pipe,
        &s.env,
        KITE,
        &[("kite.png", b"kite one")],
    ));
    assert_eq!(
        signoff(&mut s.pipe, KITE, &first, &["kite.png"])["version"],
        "1.0.0"
    );
    let open = run_id_of(&import(
        &mut s.pipe,
        &s.env,
        KITE,
        &[("kite_two.png", b"kite two")],
    ));
    let before = run_of(&s.manifest(KITE), &open).clone();
    assert_eq!(before["status"], "open", "{before}");

    let restored = write_ok(
        &mut s.pipe,
        "asset.restore_version",
        json!({"project": PROJECT, "asset_id": KITE, "version": "1.0.0"}),
    );
    assert_eq!(restored["version"], "1.1.0", "{restored}");
    assert_eq!(restored["restored_from"], "1.0.0", "{restored}");

    // The open run is exactly as it was: still open, not pinned, nothing in it rewritten.
    let manifest = s.manifest(KITE);
    assert_eq!(manifest["approved_version"], "1.1.0", "{manifest}");
    let after = run_of(&manifest, &open);
    assert_eq!(after["status"], "open", "{manifest}");
    assert!(after.get("pinned").is_none_or(|p| p == false), "{after}");
    assert_eq!(after, &before, "the open run is rewritten: {manifest}");

    // It signs off later by the usual rule: the version after the restored one.
    let sealed = signoff(&mut s.pipe, KITE, &open, &["kite_two.png"]);
    assert_eq!(sealed["version"], "1.2.0", "{sealed}");
    let copy = s.asset_dir(KITE).join(r"v1.2.0\kite_two.png");
    assert_eq!(
        std::fs::read(&copy).unwrap_or_else(|e| panic!("{}: {e}", copy.display())),
        b"kite two"
    );
    let manifest = s.manifest(KITE);
    assert_eq!(manifest["approved_version"], "1.2.0", "{manifest}");
    assert_eq!(run_of(&manifest, &open)["status"], "selected", "{manifest}");
}
