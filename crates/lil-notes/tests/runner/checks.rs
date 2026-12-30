//! The checks of a proposed note: the suites and the picture grabs, how they run and for which
//! commit.

use super::*;

/// The environment `checks` added to each `ctest` call: the suites'.
fn suite_envs(checks: &Recorded) -> Vec<CheckEnv> {
    let commands = checks.commands.lock().unwrap();
    let envs = checks.envs.lock().unwrap();
    commands
        .iter()
        .zip(envs.iter())
        .filter(|(command, _)| command.iter().any(|word| word == "ctest"))
        .map(|(_, env)| env.clone())
        .collect()
}

/// Each suite ran on the offscreen platform, so no window shows and Qt.openUrlExternally opens
/// nothing (offscreen has no shell to hand it to), and in the test runner's untrusted mode,
/// which fences what the model's QML can reach.
fn assert_offscreen_and_untrusted(envs: &[CheckEnv]) {
    assert!(!envs.is_empty(), "no suite ran");
    for env in envs {
        let has = |name: &str, value: &str| {
            env.iter()
                .any(|(k, v)| k == OsStr::new(name) && v == OsStr::new(value))
        };
        assert!(has("QT_QPA_PLATFORM", "offscreen"), "{env:?}");
        assert!(has("LIL_UNTRUSTED_QML", "1"), "{env:?}");
    }
}

/// The `LIL_GRAB_DIR` a check added, if any.
fn grab_dir(env: &CheckEnv) -> Option<PathBuf> {
    env.iter()
        .find(|(k, _)| k == OsStr::new("LIL_GRAB_DIR"))
        .map(|(_, v)| PathBuf::from(v))
}

#[test] // spec: QA-096
fn run_checks_runs_the_suites_and_grabs_in_untrusted_mode_and_writes_the_pictures() {
    use lil_notes::checks::ChecksState;
    let mut fx = Fixture::new();
    fx.checks.pngs = vec!["a-default.png", "a-hover.png"];
    let id = fx.note("Make the label bold.");
    let mut runner = fx.runner("small").unwrap();
    let commit = proposed(&fx, &mut runner, &id);
    let at_proposal = fx.commands().len();
    // Nothing runs until the owner asks.
    assert_eq!(runner.check_next().unwrap(), None);
    assert_eq!(fx.commands().len(), at_proposal);

    fx.store.request_checks(&id).unwrap();
    assert_eq!(fx.store.checks_state(&id), ChecksState::Requested);
    assert_eq!(runner.check_next().unwrap().as_ref(), Some(&id));
    assert_eq!(runner.check_next().unwrap(), None, "one request, one check");
    // The note stays proposed, its checks passed.
    assert_eq!(fx.state(&id).state, State::Proposed);
    assert_eq!(fx.store.checks_state(&id), ChecksState::Passed);

    // The base's build and its grab, then the note's build, its suite and its grab: A.qml
    // changed, and grab_a names A.
    let shell = bash(&fx.checkout.join("tools").join("dev-shell.ps1"));
    let build = bash(&fx.store.dir().join("runner").join("build"));
    let line = |c: &Vec<String>| bash(Path::new(&c.join(" ")));
    let ran: Vec<String> = fx.commands()[at_proposal..].iter().map(line).collect();
    let pwsh = format!("pwsh -NoProfile -File {shell}");
    let worktree = bash(&fx.worktree);
    let configure = format!("{pwsh} cmake --preset dev -S {worktree} -B {build}");
    let make = format!("{pwsh} cmake --build {build} --target all deploy");
    let ctest = |label: &str, name: &str| {
        format!(
            "{pwsh} ctest --test-dir {build} -L ^{label}$ -R ^{name}$ --output-on-failure \
             --no-tests=error"
        )
    };
    assert_eq!(
        ran,
        [
            configure.clone(),
            make.clone(),
            ctest("grabs", "grab_a"),
            configure,
            make,
            ctest("qml", "tst_a"),
            ctest("grabs", "grab_a"),
        ]
    );
    // Every suite and grab ran offscreen in untrusted mode; each grab into a folder of its own.
    let envs = fx.checks.envs.lock().unwrap()[at_proposal..].to_vec();
    let ctests: Vec<CheckEnv> = envs
        .iter()
        .zip(&ran)
        .filter(|(_, c)| c.contains(" ctest "))
        .map(|(env, _)| env.clone())
        .collect();
    assert_eq!(ctests.len(), 3);
    assert_offscreen_and_untrusted(&ctests);
    let before = grab_dir(&ctests[0]).unwrap();
    let after = grab_dir(&ctests[2]).unwrap();
    assert_ne!(before, after);
    assert_eq!(grab_dir(&ctests[1]), None, "a suite writes no pictures");
    assert!(!before.starts_with(&fx.worktree) && !after.starts_with(&fx.worktree));

    // The pictures, paired by name: run/before-<n>.png beside run/after-<n>.png.
    let run = fx.run_dir(&id);
    let pictures = fx.store.run_pictures(&id).unwrap();
    assert_eq!(pictures.len(), 2, "{pictures:?}");
    for (n, name) in [(1, "a-default.png"), (2, "a-hover.png")] {
        let b = std::fs::read_to_string(run.join(format!("before-{n}.png"))).unwrap();
        let a = std::fs::read_to_string(run.join(format!("after-{n}.png"))).unwrap();
        assert!(b.starts_with(name) && a.starts_with(name), "{b} / {a}");
        assert_ne!(a, b);
    }
    // checks.json: passed, the files and their grabs, the pictures, the suites.
    let checks: Value =
        serde_json::from_str(&std::fs::read_to_string(run.join("checks.json")).unwrap()).unwrap();
    assert_eq!(checks["state"], "passed");
    assert_eq!(checks["commit"], commit.as_str());
    assert_eq!(checks["suites"], json!(["tst_a"]));
    assert_eq!(
        checks["files"],
        json!([{"path": "apps/lil-ui-kit/qml/A.qml", "grabs": ["grab_a"]}])
    );
    assert_eq!(checks["pictures"][0]["n"], 1);
    assert_eq!(checks["pictures"][0]["grab"], "grab_a");
    assert_eq!(checks["pictures"][0]["name"], "a-default.png");
    // The runner's build is the note's again, and the worktree is the proposed commit, clean.
    assert!(fx.store.build_holds(&id));
    assert_eq!(git(&fx.worktree, &["rev-parse", "HEAD"]), commit);
    assert_eq!(
        git(
            &fx.worktree,
            &[
                "status",
                "--porcelain",
                "--ignored",
                "--untracked-files=all"
            ]
        ),
        ""
    );
    assert!(!fx.marker.exists());
    // It lands as any approved note does.
    approve(&fx, &id);
    drop(runner);
    land_note(&fx, &id, Some("plan-4e")).unwrap();
}

#[test] // spec: QA-096
fn failed_checks_say_why_and_a_part_with_no_grab_gets_no_picture() {
    use lil_notes::checks::ChecksState;
    let mut fx = Fixture::new();
    fx.checks.fail = vec!["^qml$".into()];
    fx.checks.pngs = vec!["a-default.png"];
    let id = fx.note("Make the label bold.");
    let mut runner = fx.runner("small").unwrap();
    proposed(&fx, &mut runner, &id);
    fx.store.request_checks(&id).unwrap();
    assert_eq!(runner.check_next().unwrap().as_ref(), Some(&id));
    assert_eq!(fx.state(&id).state, State::Proposed);
    match fx.store.checks_state(&id) {
        ChecksState::Failed(words) => assert_eq!(words, "the suite tst_a failed"),
        other => panic!("{other:?}"),
    }
    // The pictures are still made, to judge by.
    assert_eq!(fx.store.run_pictures(&id).unwrap().len(), 1);

    // A change to B.qml, which no grab names: no pair, and the file is listed with no grab.
    let fx = Fixture::new();
    let id = fx.note("Make the label bold.");
    let mut runner = fx.runner("other_file").unwrap();
    proposed(&fx, &mut runner, &id);
    fx.store.request_checks(&id).unwrap();
    assert_eq!(runner.check_next().unwrap().as_ref(), Some(&id));
    assert_eq!(fx.store.checks_state(&id), ChecksState::Passed);
    let checks: Value = serde_json::from_str(
        &std::fs::read_to_string(fx.run_dir(&id).join("checks.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        checks["files"],
        json!([{"path": "apps/lil-ui-kit/qml/B.qml", "grabs": []}])
    );
    assert_eq!(fx.store.run_pictures(&id).unwrap(), Vec::new());
    // No grab, so no base build either: the note's build and its suite only.
    assert!(
        fx.commands()
            .iter()
            .all(|c| !c.contains(&"^grabs$".to_string())),
        "{:?}",
        fx.commands()
    );
}

#[test] // spec: QA-096
fn checks_run_only_on_a_proposed_small_note() {
    let fx = Fixture::new();
    let id = fx.note("Make the label bold.");
    // Queued: refused in words, and nothing is written.
    let err = fx.store.request_checks(&id).unwrap_err();
    let words = err.to_string();
    assert!(
        words.contains("queued") && words.contains("proposed"),
        "{words}"
    );
    assert!(!fx.run_dir(&id).join("checks.json").exists());
    // Approved: refused too; land runs the suites then.
    let mut runner = fx.runner("small").unwrap();
    proposed(&fx, &mut runner, &id);
    approve(&fx, &id);
    let words = fx.store.request_checks(&id).unwrap_err().to_string();
    assert!(words.contains("approved"), "{words}");
    assert!(!fx.run_dir(&id).join("checks.json").exists());
    assert_eq!(runner.check_next().unwrap(), None);
    assert!(
        fx.commands()
            .iter()
            .all(|c| !c.contains(&"ctest".to_string()))
    );
}

#[test] // spec: QA-096
fn a_refusal_by_the_recheck_after_the_checks_escalates_and_runs_no_git() {
    let fx = Fixture::new();
    let id = fx.note("Make the label bold.");
    let next = fx.note("Make the icon larger.");
    // While the note's suite runs, hooks appear in the runner's hooks folder: each would leave a
    // line behind if any git ran after the checks.
    let hooks = fx.store.dir().join("runner").join("hooks");
    let ran = fx._tmp.path().join("runner-hook-ran");
    let sentinel = bash(&ran);
    let planted = hooks.clone();
    let checks = During::on("^qml$", move || {
        for name in [
            "reference-transaction",
            "post-checkout",
            "post-index-change",
            "pre-commit",
        ] {
            let script = format!("#!/bin/sh\necho {name} >> \"{sentinel}\"\n");
            std::fs::write(planted.join(name), script).unwrap();
        }
    });
    let mut runner = fx
        .runner_with(Options {
            checks: Box::new(checks),
            ..fx.options("small")
        })
        .unwrap();
    let commit = proposed(&fx, &mut runner, &id);
    let head = git(&fx.worktree, &["rev-parse", "HEAD"]);
    fx.store.request_checks(&id).unwrap();
    assert_eq!(runner.check_next().unwrap().as_ref(), Some(&id));
    // Escalated by the worker, the checks failed with the reason, and no git ran: no hook, and
    // the hooks folder is empty again.
    let state = fx.state(&id);
    assert_eq!(
        (state.state, state.by.as_str()),
        (State::Escalated, "worker")
    );
    let detail = state.detail.unwrap();
    assert!(detail.contains("hooks folder"), "{detail}");
    match fx.store.checks_state(&id) {
        lil_notes::checks::ChecksState::Failed(words) => {
            assert!(words.contains("hooks folder"), "{words}")
        }
        other => panic!("{other:?}"),
    }
    assert!(
        !ran.exists(),
        "{}",
        std::fs::read_to_string(&ran).unwrap_or_default()
    );
    assert!(std::fs::read_dir(&hooks).unwrap().next().is_none());
    assert_eq!(
        git(&fx.checkout, &["rev-parse", &format!("note/{id}")]),
        commit
    );
    let _ = head;
    // The next note runs as usual, and no hook runs then either.
    run_one(&mut runner, &next);
    assert_eq!(fx.state(&next).state, State::Proposed);
    assert!(
        !ran.exists(),
        "{}",
        std::fs::read_to_string(&ran).unwrap_or_default()
    );
    assert!(!fx.marker.exists());
}

#[test] // spec: QA-096
fn checks_left_running_fail_at_the_next_start_and_hold_land_meanwhile() {
    let fx = Fixture::new();
    let id = fx.note("Make the label bold.");
    let mut runner = fx.runner("small").unwrap();
    proposed(&fx, &mut runner, &id);
    drop(runner);
    // A worker that stopped during the checks left them running.
    std::fs::write(
        fx.run_dir(&id).join("checks.json"),
        r#"{"schema": 1, "state": "running"}"#,
    )
    .unwrap();
    approve(&fx, &id);
    // Land never shares the worktree with checks.
    let err = land_note(&fx, &id, Some("plan-4e")).unwrap_err();
    assert!(err.contains("checks") && err.contains(id.as_str()), "{err}");
    // The next worker's start ends them, in words.
    let _runner = fx.runner("small").unwrap();
    match fx.store.checks_state(&id) {
        lil_notes::checks::ChecksState::Failed(words) => {
            assert!(words.contains("stopped"), "{words}")
        }
        other => panic!("{other:?}"),
    }
    drop(_runner);
    land_note(&fx, &id, Some("plan-4e")).unwrap();
}

#[test] // spec: QA-096
fn lands_suites_run_offscreen_in_untrusted_mode() {
    let fx = Fixture::new();
    let b = approved_note(&fx);
    let mut checks = Recorded::default();
    land_with(&fx, &b, Some("plan-4e"), &mut checks).unwrap();
    assert_offscreen_and_untrusted(&suite_envs(&checks));
}

#[test] // spec: QA-095
fn a_hook_put_in_the_runners_hooks_folder_during_the_workers_build_never_runs() {
    let fx = Fixture::new();
    let id = fx.note("Make the label bold.");
    let next = fx.note("Make the icon larger.");
    // While the build runs, hooks appear in the runner's hooks folder, the one its git is pinned
    // to: each would leave a line behind if the commit after the build, or any git after it,
    // ran it.
    let hooks = fx.store.dir().join("runner").join("hooks");
    let ran = fx._tmp.path().join("runner-hook-ran");
    let sentinel = bash(&ran);
    let planted = hooks.clone();
    let checks = During::on("--build", move || {
        for name in [
            "pre-commit",
            "prepare-commit-msg",
            "commit-msg",
            "post-commit",
            "reference-transaction",
            "post-checkout",
            "post-index-change",
        ] {
            let script = format!("#!/bin/sh\necho {name} >> \"{sentinel}\"\n");
            std::fs::write(planted.join(name), script).unwrap();
        }
    });
    let commands = checks.commands.clone();
    let mut runner = fx
        .runner_with(Options {
            checks: Box::new(checks),
            ..fx.options("small")
        })
        .unwrap();
    run_one(&mut runner, &id);
    assert!(
        commands
            .lock()
            .unwrap()
            .iter()
            .any(|c| c.contains(&"--build".to_string()))
    );
    // Refused before the commit, as land refuses before its git after the suites: no hook ran,
    // no commit was made, and the hooks folder is empty again.
    assert!(
        !ran.exists(),
        "{}",
        std::fs::read_to_string(&ran).unwrap_or_default()
    );
    let state = fx.state(&id);
    assert_eq!(state.state, State::Escalated);
    let detail = state.detail.unwrap();
    assert!(detail.contains("hooks folder"), "{detail}");
    assert_eq!(
        git(&fx.checkout, &["rev-parse", &format!("note/{id}")]),
        fx.commit
    );
    assert!(std::fs::read_dir(&hooks).unwrap().next().is_none());
    // The next note runs as usual, and no hook runs then either.
    run_one(&mut runner, &next);
    assert_eq!(fx.state(&next).state, State::Proposed);
    assert!(
        !ran.exists(),
        "{}",
        std::fs::read_to_string(&ran).unwrap_or_default()
    );
    assert!(!fx.marker.exists());
}

/// Checks that pass and record their commands; while the first suite (`^qml$`) runs they plant
/// hooks in `hooks`, each appending its name to `sentinel` if any git ran it, and every grab
/// after that fails to start, as a check that didn't start after the suites.
struct PlantThenFail {
    hooks: PathBuf,
    sentinel: String,
    planted: bool,
}

impl Checks for PlantThenFail {
    fn run(
        &mut self,
        _dir: &Path,
        command: &[String],
        _env: &[(OsString, OsString)],
    ) -> std::io::Result<CheckRun> {
        if self.planted && command.iter().any(|w| w == "^grabs$") {
            return Err(std::io::Error::other("the grab didn't start"));
        }
        if command.iter().any(|w| w == "^qml$") {
            for name in [
                "post-index-change",
                "reference-transaction",
                "post-checkout",
                "pre-commit",
            ] {
                let script = format!("#!/bin/sh\necho {name} >> \"{}\"\n", self.sentinel);
                std::fs::write(self.hooks.join(name), script).unwrap();
            }
            self.planted = true;
        }
        Ok(CheckRun {
            passed: true,
            tail: String::new(),
        })
    }
}

#[test] // spec: QA-096
fn a_check_that_didnt_start_after_the_suites_is_rechecked_before_any_git() {
    let fx = Fixture::new();
    let id = fx.note("Make the label bold.");
    let next = fx.note("Make the icon larger.");
    let hooks = fx.store.dir().join("runner").join("hooks");
    let ran = fx._tmp.path().join("runner-hook-ran");
    let checks = PlantThenFail {
        hooks: hooks.clone(),
        sentinel: bash(&ran),
        planted: false,
    };
    let mut runner = fx
        .runner_with(Options {
            checks: Box::new(checks),
            ..fx.options("small")
        })
        .unwrap();
    let commit = proposed(&fx, &mut runner, &id);
    fx.store.request_checks(&id).unwrap();
    // The after grab fails to start once the suite planted its hooks: land's re-check still
    // runs, refuses, and the note goes to the orchestrator with the reason.
    assert_eq!(runner.check_next().unwrap().as_ref(), Some(&id));
    let state = fx.state(&id);
    assert_eq!(
        (state.state, state.by.as_str()),
        (State::Escalated, "worker")
    );
    let detail = state.detail.unwrap();
    assert!(detail.contains("hooks folder"), "{detail}");
    match fx.store.checks_state(&id) {
        lil_notes::checks::ChecksState::Failed(words) => {
            assert!(words.contains("hooks folder"), "{words}")
        }
        other => panic!("{other:?}"),
    }
    // The hooks folder is empty again, and no hook ran.
    assert!(std::fs::read_dir(&hooks).unwrap().next().is_none());
    assert!(
        !ran.exists(),
        "{}",
        std::fs::read_to_string(&ran).unwrap_or_default()
    );
    assert_eq!(
        git(&fx.checkout, &["rev-parse", &format!("note/{id}")]),
        commit
    );
    // The next note's git is safe: it runs, and still no hook runs.
    run_one(&mut runner, &next);
    assert_eq!(fx.state(&next).state, State::Proposed);
    assert!(
        !ran.exists(),
        "{}",
        std::fs::read_to_string(&ran).unwrap_or_default()
    );
    assert!(!fx.marker.exists());
}

#[test] // spec: QA-095, QA-096
fn a_check_request_written_by_a_run_never_runs_anything() {
    use lil_notes::checks::ChecksState;
    // Into another proposed note's checks.json: the run escalates, the file is taken away, and
    // nothing runs.
    let fx = Fixture::new();
    let a = fx.note("Make the label bold.");
    let b = fx.note("Make the icon larger.");
    let mut runner = fx.runner("small,reach_checks").unwrap();
    proposed(&fx, &mut runner, &a);
    let at_proposal = fx.commands().len();
    run_one(&mut runner, &b);
    let state = fx.state(&b);
    assert_eq!(state.state, State::Escalated);
    let detail = state.detail.unwrap();
    assert!(detail.contains("checks.json"), "{detail}");
    assert_eq!(fx.store.checks_state(&a), ChecksState::NotRun);
    assert!(!fx.run_dir(&a).join("checks.json").exists());
    assert_eq!(runner.check_next().unwrap(), None);
    assert_eq!(fx.commands().len(), at_proposal, "nothing ran");
    assert_eq!(fx.state(&a).state, State::Proposed);

    // Into its own note's: taken away before the note is proposed, so nothing runs either.
    let fx = Fixture::new();
    let c = fx.note("Make the label bold.");
    let mut runner = fx.runner("reach_ownchecks").unwrap();
    proposed(&fx, &mut runner, &c);
    let at_proposal = fx.commands().len();
    assert_eq!(fx.store.checks_state(&c), ChecksState::NotRun);
    assert_eq!(runner.check_next().unwrap(), None);
    assert_eq!(fx.commands().len(), at_proposal, "nothing ran");
}

#[test] // spec: QA-096
fn a_check_request_is_for_its_commit_only() {
    use lil_notes::checks::ChecksState;
    let fx = Fixture::new();
    let id = fx.note("Make the label bold.");
    let mut runner = fx.runner("small").unwrap();
    let commit = proposed(&fx, &mut runner, &id);
    let at_proposal = fx.commands().len();
    // The request records the proposed commit it is for.
    fx.store.request_checks(&id).unwrap();
    assert_eq!(
        fx.store.checks(&id).unwrap().commit.as_deref(),
        Some(commit.as_str())
    );
    // The note's recorded commit moves on (another change): the older request runs nothing and
    // is taken away.
    git_nohooks(&fx, &["update-ref", "refs/heads/view-other", &commit]);
    let other = commit_on(
        &fx,
        "refs/heads/view-other",
        "apps/lil-ui-kit/qml/A.qml",
        "Item { }\n",
    );
    std::fs::write(
        fx.store.dir().join(id.as_str()).join("commit.json"),
        json!({ "commit": other }).to_string(),
    )
    .unwrap();
    assert_eq!(runner.check_next().unwrap(), None);
    assert_eq!(fx.store.checks_state(&id), ChecksState::NotRun);
    assert_eq!(fx.commands().len(), at_proposal, "nothing ran");
    // A request with no commit at all is refused the same way.
    std::fs::write(
        fx.run_dir(&id).join("checks.json"),
        r#"{"schema": 1, "state": "requested"}"#,
    )
    .unwrap();
    assert_eq!(runner.check_next().unwrap(), None);
    assert_eq!(fx.store.checks_state(&id), ChecksState::NotRun);
    assert_eq!(fx.commands().len(), at_proposal, "nothing ran");
}

#[test] // spec: QA-096
fn checks_asked_for_before_a_reply_never_run_the_new_change() {
    use lil_notes::checks::ChecksState;
    let fx = Fixture::new();
    let id = fx.note("Make the label bold.");
    let mut runner = fx.runner("small").unwrap();
    proposed(&fx, &mut runner, &id);
    let at_proposal = fx.commands().len();
    // "Run checks", then "Reply" before the worker reached the checks.
    fx.store.request_checks(&id).unwrap();
    fx.store.reply(&id, "Make it larger too.").unwrap();
    assert_eq!(fx.state(&id).state, State::Queued);
    // The new run starts with no request: the model's run doesn't see one.
    let new = proposed(&fx, &mut runner, &id);
    let seen = std::fs::read_to_string(fx.fake.join("checks-2.txt")).unwrap();
    assert!(!seen.contains(id.as_str()), "{seen}");
    // Its proposal has no checks asked for, and nothing runs.
    assert_eq!(fx.store.checks_state(&id), ChecksState::NotRun);
    assert_eq!(runner.check_next().unwrap(), None);
    assert_eq!(
        fx.commands().len(),
        at_proposal + 2,
        "only the new run's build: {:?}",
        fx.commands()
    );
    assert!(
        fx.commands()
            .iter()
            .all(|c| !c.contains(&"ctest".to_string()))
    );
    assert_eq!(fx.store.commit(&id).as_deref(), Some(new.as_str()));
}

#[test] // spec: QA-094
fn the_proposed_commit_has_one_fixed_message() {
    let fx = Fixture::new();
    let id = fx.note("Make the label bold.");
    let mut runner = fx.runner("small").unwrap();
    let commit = proposed(&fx, &mut runner, &id);
    let message = git(&fx.checkout, &["log", "-1", "--format=%B", &commit]);
    assert_eq!(message.trim(), "Point and note change");
    assert!(!message.contains(id.as_str()));
}

#[test] // spec: QA-096
fn the_change_is_shown_only_against_its_own_parent() {
    use lil_notes::change_view::change_view;
    let fx = Fixture::new();
    let id = fx.note("Make the label bold.");
    let mut runner = fx.runner("hostile").unwrap();
    let commit = proposed(&fx, &mut runner, &id);
    // A build commit moved to a commit that already holds part of the change (a run can write
    // its own note.json): the view would show only the rest, so it shows nothing and says why.
    git_nohooks(&fx, &["update-ref", "refs/heads/view-part", &commit]);
    let part = commit_on(
        &fx,
        "refs/heads/view-part",
        "apps/lil-ui-kit/qml/B.qml",
        "Item { }\n",
    );
    rewrite_note(&fx, &id, |note| note["build"]["commit"] = json!(part));
    let words = change_view(&fx.store, &id, &fx.checkout).unwrap_err();
    assert!(words.contains("isn't one commit on its build"), "{words}");
    // Its own parent shows the change whole.
    let parent = git(&fx.checkout, &["rev-parse", &format!("{commit}^")]);
    rewrite_note(&fx, &id, |note| {
        note["build"]["commit"] = json!(parent[..12])
    });
    let view = change_view(&fx.store, &id, &fx.checkout).unwrap();
    assert!(view.text.contains("eval(tokenText)"), "{}", view.text);
}

#[test] // spec: QA-096
fn a_replace_ref_changes_neither_the_view_nor_what_is_checked_out() {
    use lil_notes::change_view::change_view;
    let fx = Fixture::new();
    let id = fx.note("Make the label bold.");
    let mut runner = fx.runner("hostile").unwrap();
    let commit = proposed(&fx, &mut runner, &id);
    // A replace ref in the runner's git dir swaps the note's commit for one with its parent's
    // tree: honoured, the change would look empty and a harmless tree would be checked out.
    let parent = git(&fx.checkout, &["rev-parse", &format!("{commit}^")]);
    let tree = git(&fx.checkout, &["rev-parse", &format!("{parent}^{{tree}}")]);
    let swap = git_nohooks(
        &fx,
        &[
            "commit-tree",
            &tree,
            "-p",
            &parent,
            "-m",
            "Point and note change",
        ],
    );
    git_nohooks(&fx, &["replace", &commit, &swap]);
    assert_eq!(
        git(&fx.checkout, &["rev-parse", &format!("{commit}^{{tree}}")]),
        tree,
        "the replace ref is honoured by a plain git"
    );

    // The view shows the note's own commit.
    let view = change_view(&fx.store, &id, &fx.checkout).unwrap();
    assert!(view.text.contains("eval(tokenText)"), "{}", view.text);

    // Run checks checks out the note's own commit.
    let file = fx
        .worktree
        .join("apps")
        .join("lil-ui-kit")
        .join("qml")
        .join("A.qml");
    fx.store.request_checks(&id).unwrap();
    assert_eq!(runner.check_next().unwrap().as_ref(), Some(&id));
    let checked_out = std::fs::read_to_string(&file).unwrap();
    assert!(checked_out.contains("eval(tokenText)"), "{checked_out}");
}
