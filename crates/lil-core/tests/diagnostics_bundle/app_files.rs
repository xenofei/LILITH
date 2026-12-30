//! What an app keeps beside the core's files stays out of a bundle: the Generate panel's state holds
//! your last prompt (Appendix J "App state").

use super::*;

/// `generate.json`, its backup, a set-aside copy of it and the temporary file of a write lie in the
/// shared panels' folder, and no bundle holds any of them: not the plain one, and neither form of
/// one made from the finding that the file can't be used. No entry is named after them, and none
/// holds a word of them. The finding itself names the file, by its name alone.
#[tokio::test] // spec: ARCH-121, QA-084
async fn no_bundle_holds_the_generate_panels_state() {
    let t = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics_on(&t.env, &clock);
    let ctx = common::ctx(&t, CallerKind::Cli, &bus);
    let shell = t.env.local_dir().join("shell");
    for name in [
        "generate.json",
        "generate.json.bak",
        "generate.json.bad-20270115T080000Z",
        ".generate.json.lil-tmp",
    ] {
        write_file(
            &shell.join(name),
            br#"{"version": 1, "prompt": "a turquoise cube on a table"}"#,
        );
    }
    Reporter::report(
        &*d,
        &codes::APP_STATE_UNUSABLE,
        PlaceComponent::File,
        "generate.json",
        Op::of("generate_state.load"),
        "The Generate panel's state can't be read.",
        json!({}),
    );
    let found = d.findings(None, None).findings;
    let id = found
        .iter()
        .find(|f| f.place == "file:generate.json")
        .map(|f| f.id.clone())
        .expect("the finding");

    let plain = d.bundle(&ctx, None, None).await.unwrap();
    let (shareable, full) = both_forms(&d, &ctx, &id).await;
    for (what, held) in [
        ("the plain bundle", by_name(Path::new(&plain.path))),
        ("the shareable form", shareable.clone()),
        ("the full form", full.clone()),
    ] {
        assert!(
            !held.keys().any(|name| name.contains("generate")),
            "{what}: {:?}",
            held.keys()
        );
        assert!(
            !joined(&held).contains("turquoise"),
            "{what} holds the prompt"
        );
    }
    for form in [&shareable, &full] {
        let finding: Value = serde_json::from_str(&form["finding.json"]).unwrap();
        assert_eq!(finding["finding"]["place"], "file:generate.json");
    }
}
