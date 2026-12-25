//! The idle-time integrity pass reports and never repairs (spec OPS-109; Appendix L "The
//! integrity pass"). Driven through the real `lil` and a real core (QA-018): `lil call
//! integrity.run` answers with its job, the job finds a changed and a missing sealed file, `lil
//! call integrity.status` lists both, and both files stay exactly as the test left them.

mod support;

use lil_testkit::TestEnv;
use serde_json::{Value, json};
use support::{default_workspace, stdout_json};

/// `lil call <tool> <args>`, checked to exit 0; its `structured` result.
fn call(env: &TestEnv, tool: &str, args: &Value) -> Value {
    let out = env.lil(&["call", tool, &args.to_string()]);
    assert_eq!(out.code, 0, "lil call {tool}: {out:?}");
    let outcome = stdout_json(&out);
    assert_eq!(outcome["status"], "ok", "lil call {tool}: {outcome}");
    outcome["structured"].clone()
}

#[test] // spec: OPS-109
fn the_integrity_pass_reports_a_changed_and_a_missing_file_and_repairs_neither() {
    let env = TestEnv::new();
    let ws = default_workspace(&env, "w");
    let sealed = ws
        .join("projects")
        .join("sketchbook")
        .join("assets")
        .join("prop_signal_lamp")
        .join("v1.0.0");
    let notes = sealed.join("notes.txt");
    let image = sealed.join("signal_lamp_a.png");
    assert!(
        notes.is_file() && image.is_file(),
        "the sample's sealed files moved"
    );
    std::fs::write(&notes, b"not the sealed notes").unwrap();
    std::fs::remove_file(&image).unwrap();

    let run = call(&env, "integrity.run", &json!({"full": true}));
    let job_id = run["job"]["job_id"]
        .as_str()
        .unwrap_or_else(|| panic!("integrity.run gave no job: {run}"))
        .to_string();
    let job = loop {
        let waited = call(
            &env,
            "job.wait",
            &json!({"job_id": job_id, "timeout_s": 30}),
        );
        if waited["done"] == true {
            break waited["job"].clone();
        }
    };
    assert_eq!(job["status"], "succeeded", "{job}");
    assert_eq!(job["result"]["structured"]["found"], 2, "{job}");
    assert_eq!(job["result"]["structured"]["cycle_done"], true, "{job}");

    let status = call(&env, "integrity.status", &json!({}));
    assert_eq!(status["findings_total"], 2, "{status}");
    let mut found: Vec<(String, String)> = status["findings"]
        .as_array()
        .unwrap_or_else(|| panic!("no findings list: {status}"))
        .iter()
        .map(|f| {
            (
                f["path"].as_str().unwrap_or_default().to_string(),
                f["kind"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect();
    found.sort();
    let at = |name: &str| format!("projects/sketchbook/assets/prop_signal_lamp/v1.0.0/{name}");
    assert_eq!(
        found,
        [
            (at("notes.txt"), "changed".to_string()),
            (at("signal_lamp_a.png"), "missing".to_string()),
        ],
        "{status}"
    );

    // Reported, not repaired: the changed file keeps the test's bytes and the missing one stays
    // missing.
    assert_eq!(std::fs::read(&notes).unwrap(), b"not the sealed notes");
    assert!(!image.exists(), "the pass put a sealed file back");
}
