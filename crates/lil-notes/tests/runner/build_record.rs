//! The record of the runner's build (`build.json`), and the scrub of what a run writes into the
//! store.

use super::*;

/// The runner's `build.json`, parsed.
fn build_record(fx: &Fixture) -> Option<Value> {
    let bytes = std::fs::read(fx.store.dir().join("runner").join("build.json")).ok()?;
    Some(serde_json::from_slice(&bytes).unwrap())
}

#[test] // spec: QA-095
fn the_runners_build_is_lil_image_in_its_own_build_folders_deploy_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let env = lil_platform::Env::with_roots(
        lil_platform::Channel::Test("notes".into()),
        lil_platform::Roots {
            roaming: tmp.path().join("R"),
            local: tmp.path().join("L"),
            user_profile: tmp.path().join("U"),
        },
        "S-1-5-21-1-2-3-1001".to_string(),
    );
    let exe = lil_notes::runner::runner_exe(&env);
    assert_eq!(
        exe,
        env.dev_notes_dir()
            .join("runner")
            .join("build")
            .join("deploy")
            .join("lil-image.exe")
    );
    // The folder the QML checks build in, never the runner worktree's own `build\dev`.
    assert_eq!(
        exe.parent().unwrap().parent().unwrap(),
        lil_notes::runner::RunnerPaths::of(&env.dev_notes_dir()).build
    );
}

#[test] // spec: QA-095
fn a_proposed_notes_passed_build_holds_until_another_note_builds() {
    let fx = Fixture::new();
    let a = fx.note("Make the label bold.");
    let b = fx.note("Make the icon larger.");
    let mut runner = fx.runner("small").unwrap();
    assert!(!fx.store.build_holds(&a));
    run_one(&mut runner, &a);
    assert_eq!(fx.state(&a).state, State::Proposed);
    let record = build_record(&fx).unwrap();
    assert_eq!(record["note"], a.as_str());
    assert_eq!(record["commit"], fx.store.commit(&a).unwrap().as_str());
    assert_eq!(record["built"], fx.clock.unix());
    assert!(fx.store.build_holds(&a));
    assert!(!fx.store.build_holds(&b));
    // A build for B: the build folder is B's now.
    run_one(&mut runner, &b);
    assert_eq!(fx.state(&b).state, State::Proposed);
    assert!(fx.store.build_holds(&b));
    assert!(!fx.store.build_holds(&a));
    assert_eq!(build_record(&fx).unwrap()["note"], b.as_str());
}

#[test] // spec: QA-095
fn a_note_without_suites_still_builds_and_a_failed_build_clears_the_record() {
    let mut fx = Fixture::new();
    let a = fx.note("Make the label bold.");
    let c = fx.note("Make the label italic.");
    let b = fx.note("Make the icon larger.");
    let mut runner = fx.runner("small,nosuites").unwrap();
    run_one(&mut runner, &a);
    // A report that names no suite still builds (P4e-R13): the folder holds C's build now.
    run_one(&mut runner, &c);
    assert_eq!(fx.state(&c).state, State::Proposed);
    assert!(fx.store.build_holds(&c));
    assert!(!fx.store.build_holds(&a));
    drop(runner);
    // A build that starts and fails leaves the folder half rebuilt: nothing holds.
    fx.checks.fail = vec!["--build".into()];
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &b);
    assert_eq!(fx.state(&b).state, State::Failed);
    assert!(build_record(&fx).is_none());
    assert!(!fx.store.build_holds(&a));
    assert!(!fx.store.build_holds(&b));
}

#[test] // spec: QA-095
fn a_run_that_reached_build_json_or_the_build_folder_never_leaves_a_wrong_record() {
    let fx = Fixture::new();
    let a = fx.note("Make the label bold.");
    let b = fx.note("Make the icon larger.");
    let c = fx.note("Make the label italic.");
    let mut runner = fx.runner("small,reach_buildjson,reach_build").unwrap();
    run_one(&mut runner, &a);
    let held = std::fs::read(fx.store.dir().join("runner").join("build.json")).unwrap();
    // B rewrote build.json: it escalates, and the record is A's again.
    run_one(&mut runner, &b);
    assert_eq!(fx.state(&b).state, State::Escalated);
    let detail = fx.state(&b).detail.unwrap();
    assert!(detail.contains("build.json"), "{detail}");
    assert_eq!(
        std::fs::read(fx.store.dir().join("runner").join("build.json")).unwrap(),
        held
    );
    assert!(fx.store.build_holds(&a));
    // C changed the build folder: it is removed, and the record with it.
    run_one(&mut runner, &c);
    assert_eq!(fx.state(&c).state, State::Escalated);
    assert!(!fx.store.dir().join("runner").join("build").exists());
    assert!(build_record(&fx).is_none());
    assert!(!fx.store.build_holds(&a));
}

#[test] // spec: QA-095
fn land_takes_the_build_record_away() {
    let fx = Fixture::new();
    let a = fx.note("Make the label bold.");
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &a);
    approve(&fx, &a);
    drop(runner);
    assert!(fx.store.build_holds(&a));
    // Refused before anything else: the record stays.
    land_note(&fx, &a, Some("main")).unwrap_err();
    assert!(fx.store.build_holds(&a));
    // Land builds the landed commit in the same folder.
    land_note(&fx, &a, Some("plan-4e")).unwrap();
    assert!(!fx.store.build_holds(&a));
    assert!(build_record(&fx).is_none());
}

/// A scrubber that knows the name `Hidden Name`, as one that knows a profile label does.
fn hidden_name_scrubber() -> lil_notes::Scrubber {
    lil_notes::Scrubber::new(&lil_notes::Terms {
        names: vec!["Hidden Name".into()],
        ..lil_notes::Terms::default()
    })
}

#[test] // spec: ARCH-121
fn what_a_run_writes_into_the_store_goes_through_the_scrub() {
    let fx = Fixture::new();
    let id = fx.note("Make the label bold.");
    let mut runner = fx
        .runner_with(Options {
            scrubber: hidden_name_scrubber(),
            ..fx.options("secret")
        })
        .unwrap();
    run_one(&mut runner, &id);
    assert_eq!(fx.state(&id).state, State::Proposed);
    let run = fx.run_dir(&id);
    let note = fx.store.dir().join(id.as_str());
    for path in [
        run.join("log.jsonl"),
        run.join("report.json"),
        run.join("diff.patch"),
        note.join("state.json"),
    ] {
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            !text.contains("Hidden Name") && !text.contains("someone@mail.invalid"),
            "{}: {text}",
            path.display()
        );
    }
    // The scrubbed lines are still JSON the panel reads.
    let log = std::fs::read_to_string(run.join("log.jsonl")).unwrap();
    for line in log.lines() {
        serde_json::from_str::<Value>(line).unwrap();
    }
    assert!(log.contains("<redacted>"), "{log}");
    let detail = fx.state(&id).detail.unwrap();
    assert!(
        detail.starts_with("Made the label bold for <redacted>"),
        "{detail}"
    );
    // The commit holds the change as the model made it: only what the store keeps is scrubbed.
    let commit = fx.store.commit(&id).unwrap();
    let shown = git(
        &fx.checkout,
        &["show", &commit, "--", "apps/lil-ui-kit/qml/A.qml"],
    );
    assert!(shown.contains("someone@mail.invalid"), "{shown}");
}

#[test] // spec: ARCH-121
fn the_masked_git_file_diff_goes_through_the_scrub_too() {
    let fx = Fixture::new();
    let b = fx.note("Make the label bold.");
    let c = fx.note("Make the icon larger.");
    let mut runner = fx
        .runner_with(Options {
            scrubber: hidden_name_scrubber(),
            ..fx.options("small")
        })
        .unwrap();
    run_one(&mut runner, &b);
    let config = fx.checkout.join(".git").join("config");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str(
        "[user]\n\tname = Hidden Name\n\temail = someone@mail.invalid\n[remote \"x\"]\n\
         \turl = https://user:tok123@host.invalid/r\n",
    );
    std::fs::write(&config, text).unwrap();
    let message = runner.run_next().unwrap_err().to_string();
    assert!(message.starts_with("notes.checkout_changed"), "{message}");
    // Task 10's own masking first, then the scrub.
    assert!(
        message.contains("+\tremote.x.url = https://<masked>@host.invalid/r\n"),
        "{message}"
    );
    assert!(message.contains("+\tuser.name = <redacted>"), "{message}");
    assert!(message.contains("+\tuser.email = "), "{message}");
    assert!(
        !message.contains("Hidden Name")
            && !message.contains("someone@mail.invalid")
            && !message.contains("tok123"),
        "{message}"
    );
    assert_eq!(fx.state(&c).state, State::Queued);
}
