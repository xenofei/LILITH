//! What a run may do to git's files, to other notes and to the runner's own copies, and what the
//! runner's own git reads.

use super::*;

#[test] // spec: QA-095
fn a_nested_repository_escalates() {
    // A folder named like a QML file that git stages as a gitlink (mode 160000).
    let fx = Fixture::new();
    let id = fx.note("Make the label bold.");
    let mut runner = fx.runner("nested").unwrap();
    run_one(&mut runner, &id);
    let state = fx.state(&id);
    assert_eq!(state.state, State::Escalated);
    let detail = state.detail.unwrap();
    assert!(detail.contains("nested repository"), "{detail}");
    assert!(detail.contains("apps/lil-ui-kit/qml/evil.qml"), "{detail}");
    assert!(fx.commands().is_empty());
    assert!(!fx.marker.exists());
}

/// A shell command for git config that appends `what` to the fixture's marker file.
fn marker_command(fx: &Fixture, what: &str) -> String {
    format!("echo {what} >> \"{}\"", bash(&fx.marker))
}

#[test] // spec: QA-095
fn the_repositorys_fsmonitor_never_runs() {
    // The fixture checkout's own config (a temporary repository) names an fsmonitor command;
    // the runner's git turns fsmonitor off.
    let fx = Fixture::new();
    let id = fx.note("Make the label bold.");
    git(
        &fx.checkout,
        &[
            "config",
            "core.fsmonitor",
            &marker_command(&fx, "fsmonitor"),
        ],
    );
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &id);
    assert_eq!(fx.state(&id).state, State::Proposed);
    assert!(
        !fx.marker.exists(),
        "{}",
        std::fs::read_to_string(&fx.marker).unwrap_or_default()
    );
}

#[test] // spec: QA-095
fn a_global_git_config_is_never_read() {
    // The worker's environment names a global config (a temporary file, never a real one) whose
    // clean filter, given to QML files by its attributes file, would run on `git add`.
    let mut fx = Fixture::new();
    let dir = fx.checkout.parent().unwrap().to_path_buf();
    let attributes = dir.join("global-attributes");
    std::fs::write(&attributes, "*.qml filter=evil\n").unwrap();
    let global = dir.join("global-gitconfig");
    std::fs::write(
        &global,
        format!(
            "[core]\n\tattributesFile = {}\n[filter \"evil\"]\n\tclean = {}; cat\n",
            bash(&attributes),
            marker_command(&fx, "filter")
        ),
    )
    .unwrap();
    fx.env.push(("GIT_CONFIG_GLOBAL".into(), global.into()));
    let id = fx.note("Make the label bold.");
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &id);
    assert_eq!(fx.state(&id).state, State::Proposed);
    assert!(
        !fx.marker.exists(),
        "{}",
        std::fs::read_to_string(&fx.marker).unwrap_or_default()
    );
}

#[test] // spec: QA-095
fn every_worktree_git_is_pinned_to_its_git_dir() {
    let mut fx = Fixture::new();
    let shim = fx.checkout.parent().unwrap().join("shim");
    std::fs::create_dir_all(&shim).unwrap();
    std::fs::copy(FAKE, shim.join("git.exe")).unwrap();
    let real_git = lil_platform::process::find_on_path("git").expect("git is on PATH");
    let env_log = fx.fake.join("git-env.jsonl");
    let mut path = OsString::from(shim.as_os_str());
    path.push(";");
    path.push(std::env::var_os("PATH").unwrap());
    fx.env = vec![
        ("PATH".into(), path),
        ("FAKE_GIT_LOG".into(), fx.fake.join("git.jsonl").into()),
        ("FAKE_GIT_ENV_LOG".into(), env_log.clone().into()),
        ("FAKE_GIT_REAL".into(), real_git.into()),
    ];
    let id = fx.note("Make the label bold.");
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &id);
    assert_eq!(fx.state(&id).state, State::Proposed);
    let calls: Vec<Value> = std::fs::read_to_string(&env_log)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let same = |a: &str, b: &Path| {
        let a = std::fs::canonicalize(a).unwrap();
        a == std::fs::canonicalize(b).unwrap()
    };
    let in_worktree: Vec<&Value> = calls
        .iter()
        .filter(|c| same(c["cwd"].as_str().unwrap(), &fx.worktree))
        .collect();
    // reset, clean, checkout, add, the diffs, status, commit and the clean after it.
    assert!(in_worktree.len() >= 8, "{calls:?}");
    for call in in_worktree {
        let git_dir = call["GIT_DIR"].as_str().expect("GIT_DIR is set");
        assert!(same(git_dir, &worktree_git_dir(&fx)), "{call}");
        let work_tree = call["GIT_WORK_TREE"]
            .as_str()
            .expect("GIT_WORK_TREE is set");
        assert!(same(work_tree, &fx.worktree), "{call}");
    }
}

#[test] // spec: QA-095
fn unsafe_path_names_escalate() {
    // A `;` in a QML file name would split it into several CMake arguments; a space breaks
    // another rename's new name. Both escalate before any check.
    for (mode, path) in [
        ("badname", "apps/lil-ui-kit/qml/a;CLASS_NAME;X;b.qml"),
        ("rename", "apps/lil-ui-kit/qml/B b.qml"),
    ] {
        let fx = Fixture::new();
        let id = fx.note("Make the label bold.");
        let mut runner = fx.runner(mode).unwrap();
        run_one(&mut runner, &id);
        let state = fx.state(&id);
        assert_eq!(state.state, State::Escalated, "{mode}");
        let detail = state.detail.unwrap();
        assert!(detail.contains(path), "{mode}: {detail}");
        assert!(fx.commands().is_empty(), "{mode}");
    }

    use lil_notes::limits::{DiffStat, FileStat, check_small};
    let one = |path: &str| DiffStat {
        files: vec![FileStat {
            path: path.into(),
            added: Some(1),
            deleted: Some(0),
        }],
    };
    for bad in [
        "apps/lil-ui-kit/qml/a;CLASS_NAME;X;b.qml",
        "apps/lil-ui-kit/qml/A B.qml",
        "-apps/lil-ui-kit/qml/A.qml",
        "apps/lil-ui-kit/../qml/A.qml",
        "apps/lil-ui-kit/qml/..",
        "apps/lil-ui-kit/qml/ä.qml",
        "apps/lil-ui-kit/qml/a$b.qml",
    ] {
        let err = check_small(&one(bad)).unwrap_err();
        assert!(err.to_string().contains(bad), "{bad}: {err}");
        assert!(err.to_string().contains("name"), "{bad}: {err}");
    }
    for good in [
        "apps/lil-ui-kit/qml/A.qml",
        "apps/lil-ui-kit/qml/a-b_c.2.js",
        "apps/lil-ui-kit/tests/tst_a.qml",
    ] {
        assert_eq!(check_small(&one(good)), Ok(()), "{good}");
    }
    // A rename seen as git sees it with --no-renames: a fine old name, a bad new one.
    let rename = DiffStat {
        files: vec![
            FileStat {
                path: "apps/lil-ui-kit/qml/B b.qml".into(),
                added: Some(1),
                deleted: Some(0),
            },
            FileStat {
                path: "apps/lil-ui-kit/qml/B.qml".into(),
                added: Some(0),
                deleted: Some(1),
            },
        ],
    };
    assert!(
        check_small(&rename)
            .unwrap_err()
            .to_string()
            .contains("B b.qml")
    );
}

#[test] // spec: QA-095
fn writes_outside_the_worktree_escalate_before_any_git_or_check() {
    // Belt and braces: whatever the model's file tools reach outside the worktree, the
    // run escalates, no hook runs and no check runs.
    for (mode, named) in [
        ("reach_hooks", "post-commit"),
        ("reach_gitconfig", "gitconfig"),
        ("reach_landing", "landing.json"),
        ("reach_build", "build"),
        ("reach_extra", "notes.txt"),
        ("reach_devshell", "dev-shell.ps1"),
        ("reach_claudehelp", "claude-help.txt"),
    ] {
        let fx = Fixture::new();
        let id = fx.note("Make the label bold.");
        let next = fx.note("Make the icon larger.");
        let mut runner = fx.runner(&format!("{mode},small")).unwrap();
        run_one(&mut runner, &id);
        let state = fx.state(&id);
        assert_eq!(state.state, State::Escalated, "{mode}");
        let detail = state.detail.unwrap();
        assert!(detail.contains(named), "{mode}: {detail}");
        assert!(fx.commands().is_empty(), "{mode}: {:?}", fx.commands());
        assert!(!fx.marker.exists(), "{mode}: a hook ran");
        // Nothing of the run stays in the worktree.
        assert_eq!(
            git(&fx.worktree, &["status", "--porcelain", "--", "apps"]),
            "",
            "{mode}"
        );
        let own = fx.store.dir().join("runner");
        // The runner's hooks folder is empty again and its config is its own.
        assert_eq!(
            std::fs::read_dir(own.join("hooks")).unwrap().count(),
            0,
            "{mode}"
        );
        assert_eq!(std::fs::read(own.join("gitconfig")).unwrap(), b"", "{mode}");
        // The recorded help is the owner's again.
        if mode == "reach_claudehelp" {
            let recorded = std::fs::read_to_string(own.join("claude-help.txt")).unwrap();
            assert!(recorded.contains("working directories"), "{recorded}");
        }
        // A build folder the run changed is never used again: the next run configures afresh.
        if mode == "reach_build" {
            assert!(!own.join("build").exists());
        }
        // A checkout file the run changed stays changed: no run starts until it is restored.
        if mode == "reach_devshell" {
            let err = runner.run_next().unwrap_err();
            assert_eq!(err.code(), Some("notes.checkout_changed"), "{err}");
            assert_eq!(fx.state(&next).state, State::Queued);
        }
        // The next note runs with the runner's own hooks and config: no hook runs.
        if !["reach_landing", "reach_extra", "reach_devshell"].contains(&mode) {
            run_one(&mut runner, &next);
            assert_eq!(fx.state(&next).state, State::Proposed, "{mode}");
            assert!(!fx.marker.exists(), "{mode}: a hook ran");
        }
    }
}

#[test] // spec: QA-095
fn land_refuses_while_a_rebase_is_in_progress() {
    use lil_notes::cli::landing_line;
    let fx = Fixture::new();
    let b = fx.note("Make the label bold.");
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &b);
    approve(&fx, &b);
    drop(runner);
    let land = || land_note(&fx, &b, Some("plan-4e"));
    for state in ["rebase-merge", "rebase-apply"] {
        let dir = worktree_git_dir(&fx).join(state);
        std::fs::create_dir_all(&dir).unwrap();
        let err = land().unwrap_err();
        assert!(err.contains("rebase is in progress"), "{state}: {err}");
        assert!(
            err.contains("rebase --continue") && err.contains("rebase --abort"),
            "{state}: {err}"
        );
        // The pinned git, as land prints it; the worker can't restore a rebase.
        assert!(err.contains("core.hooksPath="), "{state}: {err}");
        assert!(!err.contains("restores it"), "{state}: {err}");
        // Refused after writing the marker: the marker went with it.
        assert_eq!(landing_line(&fx.store), None, "{state}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
    land().unwrap();
}

#[test] // spec: QA-095
fn a_refused_land_removes_the_marker_it_wrote() {
    use lil_notes::cli::landing_line;
    let fx = Fixture::new();
    let b = fx.note("Make the label bold.");
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &b);
    approve(&fx, &b);
    let c = fx.note("Make the icon larger.");
    // check_for_land refuses after the marker is written: a hook in the runner's hooks folder.
    let hook = fx.store.dir().join("runner/hooks/pre-commit");
    std::fs::write(&hook, "#!/bin/sh\n").unwrap();
    let err = land_note(&fx, &b, Some("plan-4e")).unwrap_err();
    assert!(err.contains("hooks"), "{err}");
    assert_eq!(landing_line(&fx.store), None);
    // The worker isn't held: the next note runs.
    std::fs::remove_file(&hook).unwrap();
    run_one(&mut runner, &c);
    assert_eq!(fx.state(&c).state, State::Proposed);
}

#[test] // spec: QA-095
fn a_changed_checkout_file_refuses_every_run() {
    // The checks run tools/dev-shell.ps1 from the checkout: it must be HEAD's blob, an
    // uncommitted edit included, or no run starts.
    let fx = Fixture::new();
    let id = fx.note("Make the label bold.");
    let shell = fx.checkout.join("tools").join("dev-shell.ps1");
    let mut text = std::fs::read_to_string(&shell).unwrap();
    text.push_str("Write-Host edited\n");
    std::fs::write(&shell, text).unwrap();
    let mut runner = fx.runner("small").unwrap();
    for _ in 0..2 {
        let err = runner.run_next().unwrap_err();
        assert_eq!(err.code(), Some("notes.checkout_changed"), "{err}");
        let message = err.to_string();
        assert!(message.contains("tools/dev-shell.ps1"), "{message}");
        assert!(message.contains("uncommitted"), "{message}");
        assert_eq!(fx.state(&id).state, State::Queued);
        assert_eq!(fx.runs(), 0);
    }
    // A missing file is a change too.
    std::fs::remove_file(&shell).unwrap();
    let err = runner.run_next().unwrap_err();
    assert_eq!(err.code(), Some("notes.checkout_changed"), "{err}");
    // Restored, the note runs.
    git(&fx.checkout, &["checkout", "--", "tools/dev-shell.ps1"]);
    run_one(&mut runner, &id);
    assert_eq!(fx.state(&id).state, State::Proposed);
}

#[test] // spec: QA-095
fn the_runners_temp_files_are_its_own() {
    let fx = Fixture::new();
    let own = fx.store.dir().join("runner");
    std::fs::create_dir_all(&own).unwrap();
    let temp = own.join(".landing.json.tmp");
    // A land that stopped between its write and its rename left one: the runner removes it
    // once it has work, before the run.
    std::fs::write(&temp, b"{").unwrap();
    let mut runner = fx.runner("small").unwrap();
    assert_eq!(runner.run_next().unwrap(), None);
    assert!(temp.exists(), "an idle runner changed nothing");
    let id = fx.note("Make the label bold.");
    run_one(&mut runner, &id);
    assert!(!temp.exists());
    let state = fx.state(&id);
    assert_eq!(state.state, State::Proposed, "{:?}", state.detail);
    // One that turns up later is a name the runner writes, so the run goes on.
    let next = fx.note("Make the icon larger.");
    std::fs::write(&temp, b"{").unwrap();
    run_one(&mut runner, &next);
    let state = fx.state(&next);
    assert_eq!(state.state, State::Proposed, "{:?}", state.detail);
}

#[test] // spec: QA-095
fn the_git_dirs_changed_by_a_run_escalate_and_hold_later_runs() {
    // A clean filter and diff.external in the checkout's .git/config with
    // info/attributes naming the filter, or the same in the runner worktree's config.worktree.
    // Every git the runner starts reads them, so after the model's run no git runs at all.
    for (mode, named) in [
        ("reach_gitdir", "config"),
        ("reach_wtconfig", "config.worktree"),
    ] {
        let mut fx = Fixture::new();
        // A recording git first on PATH, for the runner's children only.
        let shim = fx.checkout.parent().unwrap().join("shim");
        std::fs::create_dir_all(&shim).unwrap();
        std::fs::copy(FAKE, shim.join("git.exe")).unwrap();
        let real_git = lil_platform::process::find_on_path("git").expect("git is on PATH");
        let log = fx.fake.join("git.jsonl");
        let mut path = OsString::from(shim.as_os_str());
        path.push(";");
        path.push(std::env::var_os("PATH").unwrap());
        fx.env = vec![
            ("PATH".into(), path),
            ("FAKE_GIT_LOG".into(), log.clone().into()),
            ("FAKE_GIT_REAL".into(), real_git.into()),
        ];
        let calls = || -> Vec<Vec<String>> {
            std::fs::read_to_string(&log)
                .unwrap()
                .lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect()
        };
        let first = fx.note("Make the icon larger.");
        let id = fx.note("Make the label bold.");
        let next = fx.note("Make the frame thinner.");
        let mut runner = fx.runner(&format!("small,{mode},small")).unwrap();
        // A clean run first, so the worktree's git dir is there for reach_wtconfig.
        run_one(&mut runner, &first);
        let checks = fx.commands().len();
        run_one(&mut runner, &id);
        let state = fx.state(&id);
        assert_eq!(state.state, State::Escalated, "{mode}");
        let detail = state.detail.unwrap();
        assert!(detail.contains(named), "{mode}: {detail}");
        assert_eq!(fx.commands().len(), checks, "{mode}: a check ran");
        assert!(!fx.marker.exists(), "{mode}: the model's filter ran");
        // No git ran after the model's run.
        let after = calls();
        let ran = after.iter().rposition(|c| c[0] == "(claude run)").unwrap();
        assert_eq!(after.len(), ran + 1, "{mode}: {:?}", &after[ran..]);
        // Later runs are refused until the file is as it was at the last clean run.
        for _ in 0..2 {
            let err = runner.run_next().unwrap_err();
            assert_eq!(err.code(), Some("notes.checkout_changed"), "{mode}: {err}");
            assert!(err.to_string().contains(named), "{mode}: {err}");
            assert_eq!(fx.state(&next).state, State::Queued, "{mode}");
        }
        assert!(!fx.marker.exists(), "{mode}: the model's filter ran");
        // Refusing takes only rev-parse, to find the git files; no git reads the work tree.
        for call in &calls()[ran + 1..] {
            assert_eq!(call[0], "rev-parse", "{mode}: {call:?}");
        }
    }
}

#[test] // spec: QA-095
fn another_note_changed_by_a_run_escalates_and_is_put_back() {
    // The model moved another note to approved by editing its state.json.
    let fx = Fixture::new();
    let b = fx.note("Make the label bold.");
    let a = fx.note("Make the icon larger.");
    let mut runner = fx.runner("small,reach_store").unwrap();
    run_one(&mut runner, &b);
    assert_eq!(fx.state(&b).state, State::Proposed);
    // B's state.json read-only, as an owner's tool might leave it: it is put back read-only.
    let b_state = fx.store.note_dir(&b).join("state.json");
    lil_platform::fs::set_readonly(&b_state, true).unwrap();
    let checks = fx.commands().len();
    run_one(&mut runner, &a);
    let state = fx.state(&a);
    assert_eq!(state.state, State::Escalated);
    let detail = state.detail.unwrap();
    assert!(detail.contains(b.as_str()), "{detail}");
    assert!(detail.contains("Approve"), "{detail}");
    assert_eq!(fx.commands().len(), checks, "a check ran");
    // B is as it was before the run, and land refuses it, naming who approves.
    assert_eq!(fx.state(&b).state, State::Proposed);
    assert!(
        std::fs::metadata(&b_state)
            .unwrap()
            .permissions()
            .readonly()
    );
    let err = land_note(&fx, &b, Some("plan-4e")).unwrap_err();
    assert!(err.contains("approved") && err.contains("Approve"), "{err}");
    // Round 7: the run's log names the restored note once, and `list` shows it on A.
    let log = std::fs::read_to_string(fx.store.note_dir(&a).join("run").join("log.jsonl")).unwrap();
    let restored: Vec<serde_json::Value> = log
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter(|v| v["type"] == "notes.note_restored")
        .collect();
    assert_eq!(restored.len(), 1, "{log}");
    assert_eq!(restored[0]["id"], b.as_str());
    let listed = fx.store.list();
    let on_a = listed.iter().find(|n| n.id == a).unwrap();
    assert_eq!(on_a.restored, vec![b.clone()]);
    assert!(
        listed
            .iter()
            .find(|n| n.id == b)
            .unwrap()
            .restored
            .is_empty()
    );
    let json = serde_json::to_value(on_a).unwrap();
    assert_eq!(json["restored"], serde_json::json!([b.as_str()]));
}

#[test] // spec: QA-095
fn land_refuses_while_the_checkout_git_files_changed() {
    // Round 7: land makes the run's check of the git files before the marker or any line.
    use lil_notes::cli::landing_line;
    let fx = Fixture::new();
    let b = fx.note("Make the label bold.");
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &b);
    approve(&fx, &b);
    drop(runner);
    let config = fx.checkout.join(".git").join("config");
    let clean = std::fs::read(&config).unwrap();
    let mut tampered = clean.clone();
    tampered.extend_from_slice(b"[diff]\n\texternal = echo reached\n");
    std::fs::write(&config, &tampered).unwrap();
    let err = land_note(&fx, &b, Some("plan-4e")).unwrap_err();
    assert!(err.contains("notes.checkout_changed"), "{err}");
    assert!(err.contains("config"), "{err}");
    assert!(!err.contains("rebase"), "{err}");
    assert_eq!(landing_line(&fx.store), None);
    std::fs::write(&config, &clean).unwrap();
    land_note(&fx, &b, Some("plan-4e")).unwrap();
}

#[test] // spec: QA-095
fn the_git_file_hold_shows_a_masked_diff_and_only_accept_releases_it() {
    use lil_notes::cli::{accept_checkout_git, land_done};
    let fx = Fixture::new();
    let b = fx.note("Make the label bold.");
    let c = fx.note("Make the icon larger.");
    let d = fx.note("Make the frame thinner.");
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &b);
    // The owner's checkout gains a remote with a token in its URL, and a token key.
    let config = fx.checkout.join(".git").join("config");
    let mut text = std::fs::read_to_string(&config).unwrap();
    text.push_str(
        "[remote \"x\"]\n\turl = https://user:tok123@host.invalid/r\n\ttoken = s3cr3tvalue\n",
    );
    std::fs::write(&config, text).unwrap();
    let message = runner.run_next().unwrap_err().to_string();
    assert!(message.starts_with("notes.checkout_changed"), "{message}");
    assert!(
        message.contains("+\tremote.x.url = https://<masked>@host.invalid/r\n"),
        "{message}"
    );
    assert!(
        message.contains("+\tremote.x.token = <masked>"),
        "{message}"
    );
    assert!(
        !message.contains("tok123") && !message.contains("s3cr3tvalue"),
        "{message}"
    );
    // The message names the command, not a delete.
    assert!(
        message.contains("lil dev notes accept-checkout-git"),
        "{message}"
    );
    assert!(!message.contains("delete"), "{message}");
    assert_eq!(fx.state(&c).state, State::Queued);

    // Refused while a land is in progress, or a note runs.
    lil_notes::runner::begin_landing(&fx.store, &b, "2026-12-14T00:00:00Z").unwrap();
    let err = accept_checkout_git(&fx.store, &fx.checkout, &fx.worktree).unwrap_err();
    assert!(err.contains("landed"), "{err}");
    land_done(&fx.store, &b, &fx.checkout, &fx.worktree).unwrap();
    fx.store
        .set_state(&d, State::Running, "worker", None)
        .unwrap();
    let err = accept_checkout_git(&fx.store, &fx.checkout, &fx.worktree).unwrap_err();
    assert!(err.contains("running") && err.contains(d.as_str()), "{err}");
    fx.store
        .set_state(&d, State::Interrupted, "worker", None)
        .unwrap();
    assert!(runner.run_next().is_err(), "refusals release nothing");

    // Accepting shows the same masked diff, then the runs go on.
    let shown = accept_checkout_git(&fx.store, &fx.checkout, &fx.worktree).unwrap();
    assert!(
        shown.contains("+\tremote.x.url = https://<masked>@host.invalid/r\n"),
        "{shown}"
    );
    assert!(
        !shown.contains("tok123") && !shown.contains("s3cr3tvalue"),
        "{shown}"
    );
    run_one(&mut runner, &c);
    assert_eq!(fx.state(&c).state, State::Proposed);
}

#[test] // spec: QA-095
fn land_takes_the_proposed_commit_and_the_worktree_commondir_must_be_the_checkouts() {
    // The note's commit is recorded when it becomes proposed; land takes only it, and a
    // worktree `commondir` pointing anywhere else holds runs and land, even once accepted.
    use lil_notes::cli::{accept_checkout_git, landing_line};
    let fx = Fixture::new();
    let b = fx.note("Make the label bold.");
    let c = fx.note("Make the icon larger.");
    let d = fx.note("Make the frame thinner.");
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &b);
    let tip = git(&fx.checkout, &["rev-parse", &format!("note/{b}")]);
    assert_eq!(fx.store.commit(&b).as_deref(), Some(tip.as_str()));
    approve(&fx, &b);
    let landed = land_note(&fx, &b, Some("plan-4e")).unwrap();
    // The recorded commit, rebased: its tree, on plan-4e, and the push names the commit.
    let tree = |rev: &str| git(&fx.checkout, &["rev-parse", &format!("{rev}^{{tree}}")]);
    assert_eq!(tree(&landed.commit), tree(&tip));
    assert_eq!(
        git(&fx.checkout, &["rev-parse", &format!("{}^", landed.commit)]),
        fx.commit
    );
    assert!(!landed.push.contains("note/"), "{}", landed.push);
    // The rebase left the worktree's HEAD detached at it, and land took that as its copy.
    assert_eq!(
        std::fs::read_to_string(worktree_git_dir(&fx).join("HEAD")).unwrap(),
        format!("{}\n", landed.commit)
    );
    run_one(&mut runner, &c);
    assert_eq!(fx.state(&c).state, State::Proposed);

    // note/<id> moved to another commit: land refuses before the marker.
    let branch = format!("refs/heads/note/{b}");
    git(&fx.checkout, &["update-ref", &branch, &fx.commit]);
    let err = land_note(&fx, &b, Some("plan-4e")).unwrap_err();
    assert!(
        err.contains(&format!("note/{b}")) && err.contains(&tip),
        "{err}"
    );
    assert_eq!(landing_line(&fx.store), None);
    git(&fx.checkout, &["update-ref", &branch, &tip]);

    // The worktree's commondir points elsewhere: refused, and still refused once accepted.
    let commondir = worktree_git_dir(&fx).join("commondir");
    let elsewhere = fx.fake.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(&commondir, format!("{}\n", bash(&elsewhere))).unwrap();
    let err = runner.run_next().unwrap_err().to_string();
    assert!(
        err.starts_with("notes.checkout_changed") && err.contains("commondir"),
        "{err}"
    );
    accept_checkout_git(&fx.store, &fx.checkout, &fx.worktree).unwrap();
    let err = runner.run_next().unwrap_err().to_string();
    assert!(
        err.starts_with("notes.checkout_changed") && err.contains("commondir"),
        "{err}"
    );
    let err = land_note(&fx, &b, Some("plan-4e")).unwrap_err();
    assert!(err.contains("commondir"), "{err}");
    assert_eq!(fx.state(&d).state, State::Queued);
    std::fs::write(&commondir, "../..\n").unwrap();
    accept_checkout_git(&fx.store, &fx.checkout, &fx.worktree).unwrap();
    run_one(&mut runner, &d);
    assert_eq!(fx.state(&d).state, State::Proposed);
}

#[test] // spec: QA-095
fn a_note_added_by_a_run_is_moved_out_of_the_store() {
    // The model added an approved note, with a branch at another note's commit.
    let fx = Fixture::new();
    let b = fx.note("Make the label bold.");
    let a = fx.note("Make the icon larger.");
    let mut runner = fx.runner("small,reach_newnote").unwrap();
    run_one(&mut runner, &b);
    let checks = fx.commands().len();
    run_one(&mut runner, &a);
    let added = NoteId::parse("dn_aaaaaaaaaaaa").unwrap();
    let state = fx.state(&a);
    assert_eq!(state.state, State::Escalated);
    let detail = state.detail.unwrap();
    assert!(
        detail.contains(added.as_str()) && detail.contains("quarantine"),
        "{detail}"
    );
    assert_eq!(fx.commands().len(), checks, "a check ran");
    assert!(!fx.store.note_dir(&added).exists());
    assert!(fx.store.list().iter().all(|n| n.id != added));
    assert!(land_note(&fx, &added, Some("plan-4e")).is_err());
    let quarantine = fx.store.dir().join("runner").join("quarantine");
    let moved: Vec<_> = std::fs::read_dir(&quarantine)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    assert_eq!(moved.len(), 1, "{moved:?}");
    let name = moved[0].file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("dn_aaaaaaaaaaaa-"), "{name}");
    assert!(moved[0].join("state.json").is_file());
    // B is as it was, and the runner's folder holds nothing it doesn't know.
    assert_eq!(fx.state(&b).state, State::Proposed);
    let b2 = fx.note("Make the frame thinner.");
    let mut later = {
        drop(runner);
        fx.runner("small").unwrap()
    };
    run_one(&mut later, &b2);
    assert_eq!(fx.state(&b2).state, State::Proposed);
}

#[test] // spec: QA-095
fn the_checkouts_hooks_folder_must_match_head_before_a_run_and_in_land() {
    // `land`'s checkout lines run the checkout's own hooks, so they must be HEAD's.
    use lil_notes::cli::{accept_checkout_git, landing_line};
    let fx = Fixture::new();
    let b = fx.note("Make the label bold.");
    let c = fx.note("Make the icon larger.");
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &b);
    approve(&fx, &b);
    let hooks = fx.checkout.join("tools").join("git-hooks");
    let tracked = hooks.join("reference-transaction");
    let clean = std::fs::read(&tracked).unwrap();
    let refused = |runner: &mut Runner, what: &str| {
        let err = runner.run_next().unwrap_err().to_string();
        assert!(err.starts_with("notes.checkout_changed"), "{what}: {err}");
        let land = land_note(&fx, &b, Some("plan-4e")).unwrap_err();
        assert!(land.contains("notes.checkout_changed"), "{what}: {land}");
        assert_eq!(landing_line(&fx.store), None, "{what}");
        assert_eq!(fx.state(&c).state, State::Queued, "{what}");
        (err, land)
    };
    // A changed hook, then a new one.
    std::fs::write(&tracked, b"#!/bin/sh\necho changed\n").unwrap();
    let (err, land) = refused(&mut runner, "changed");
    assert!(
        err.contains("tools/git-hooks") && land.contains("tools/git-hooks"),
        "{err}"
    );
    std::fs::write(&tracked, &clean).unwrap();
    std::fs::write(hooks.join("pre-push"), b"#!/bin/sh\necho added\n").unwrap();
    refused(&mut runner, "added");
    std::fs::remove_file(hooks.join("pre-push")).unwrap();
    // With no core.hooksPath, .git/hooks may hold only samples.
    git(&fx.checkout, &["config", "--unset", "core.hooksPath"]);
    accept_checkout_git(&fx.store, &fx.checkout, &fx.worktree).unwrap();
    let own = fx.checkout.join(".git").join("hooks");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(own.join("pre-push.sample"), b"#!/bin/sh\n").unwrap();
    std::fs::write(own.join("pre-push"), b"#!/bin/sh\necho added\n").unwrap();
    let (err, _) = refused(&mut runner, "git hooks");
    assert!(err.contains("hooks"), "{err}");
    std::fs::remove_file(own.join("pre-push")).unwrap();
    run_one(&mut runner, &c);
    assert_eq!(fx.state(&c).state, State::Proposed);
}

#[test] // spec: QA-095
fn the_runner_starts_only_with_the_restricted_text_the_owner_accepted() {
    // Round 8: the checks after a run rely on `--restricted`; its help text is the one the
    // owner accepted after the last canary, or no note's run starts.
    use lil_notes::runner::accept_claude_help;
    let fx = Fixture::new();
    let fake = Path::new(FAKE);
    // A runner with `mode`'s `claude`, and a note queued for it to run.
    let start = |mode: &str| {
        fx.note("Make the label bold.");
        Runner::with_options(
            fx.store.clone(),
            fx.checkout.clone(),
            fx.worktree.clone(),
            Some(fake.into()),
            fx.options(mode),
        )?
        .run_next()
    };
    let err = start("small").unwrap_err();
    assert_eq!(err.code(), Some("notes.claude_unsupported"), "{err}");
    let text = err.to_string();
    assert!(
        text.contains("accept-claude-help") && text.contains("canary"),
        "{text}"
    );
    let shown = accept_claude_help(&fx.store, fake, &fx.options("small").env).unwrap();
    assert_eq!(
        shown.trim(),
        "--restricted                       File tools in the working directories"
    );
    assert!(start("small").unwrap().is_some());
    // A Claude Code whose paragraph changed: refused until the owner accepts it again.
    let err = start("restrictedchanged").unwrap_err();
    assert_eq!(err.code(), Some("notes.claude_unsupported"), "{err}");
    assert!(err.to_string().contains("canary"), "{err}");
    let shown = accept_claude_help(&fx.store, fake, &fx.options("restrictedchanged").env).unwrap();
    assert!(shown.contains("now the folders they name"), "{shown}");
    assert!(!shown.contains("--mcp-config"), "{shown}");
    assert!(start("restrictedchanged").unwrap().is_some());
    assert!(start("small").is_err());
    // A help with no `--restricted` has nothing to accept.
    assert!(accept_claude_help(&fx.store, fake, &fx.options("norestricted").env).is_err());
}

#[test] // spec: QA-095
fn a_run_that_rewrote_the_runners_copies_escalates_and_they_are_put_back() {
    // Writing the copies is no way to accept a git file.
    let fx = Fixture::new();
    let b = fx.note("Make the label bold.");
    let a = fx.note("Make the icon larger.");
    let c = fx.note("Make the frame thinner.");
    let mut runner = fx.runner("small,reach_copies,small").unwrap();
    run_one(&mut runner, &b);
    let copy = fx
        .store
        .dir()
        .join("runner")
        .join("checkout-git")
        .join("config");
    let recorded = std::fs::read(&copy).unwrap();
    run_one(&mut runner, &a);
    let state = fx.state(&a);
    assert_eq!(state.state, State::Escalated);
    assert!(state.detail.unwrap().contains("checkout-git"));
    assert_eq!(std::fs::read(&copy).unwrap(), recorded);
    run_one(&mut runner, &c);
    assert_eq!(fx.state(&c).state, State::Proposed);
}

#[test] // spec: QA-095
fn land_refuses_while_no_copies_are_recorded() {
    use lil_notes::cli::landing_line;
    let fx = Fixture::new();
    let b = fx.note("Make the label bold.");
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &b);
    approve(&fx, &b);
    std::fs::remove_dir_all(fx.store.dir().join("runner").join("checkout-git")).unwrap();
    let err = land_note(&fx, &b, Some("plan-4e")).unwrap_err();
    assert!(err.contains("accept-checkout-git"), "{err}");
    assert!(!err.contains("rebase"), "{err}");
    assert_eq!(landing_line(&fx.store), None);
}

#[test] // spec: QA-095
fn accept_checkout_git_waits_for_the_landing_lock() {
    // A land or the worker holding the lock is never cut across.
    use lil_notes::cli::accept_checkout_git;
    let fx = Fixture::new();
    let b = fx.note("Make the label bold.");
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &b);
    drop(runner);
    let lock = lil_notes::runner::RunnerPaths::of(fx.store.dir()).landing_lock;
    let held = lil_platform::fs::try_lock_exclusive(&lock)
        .unwrap()
        .unwrap();
    let (store, checkout, worktree) = (fx.store.clone(), fx.checkout.clone(), fx.worktree.clone());
    let accept = std::thread::spawn(move || accept_checkout_git(&store, &checkout, &worktree));
    std::thread::sleep(Duration::from_millis(600));
    assert!(!accept.is_finished(), "accept didn't wait for the lock");
    drop(held);
    accept.join().unwrap().unwrap();
}

#[test] // spec: QA-095
fn a_tainted_run_holds_only_until_the_files_are_back() {
    // In a long-lived runner, the run after the owner put the git
    // files back restores its worktree as any run does.
    let fx = Fixture::new();
    let b = fx.note("Make the label bold.");
    let c = fx.note("Make the icon larger.");
    let d = fx.note("Make the frame thinner.");
    let mut runner = fx.runner("small,reach_gitdir,refuse").unwrap();
    run_one(&mut runner, &b);
    run_one(&mut runner, &c);
    let left = "the worktree was left as the run left it";
    assert!(fx.state(&c).detail.unwrap().contains(left));
    // The owner puts the git files back as the runner's copies have them.
    let copies = fx.store.dir().join("runner").join("checkout-git");
    let git_dir = fx.checkout.join(".git");
    std::fs::copy(copies.join("config"), git_dir.join("config")).unwrap();
    let attributes = git_dir.join("info").join("attributes");
    match std::fs::read(copies.join("info-attributes")) {
        Ok(bytes) => std::fs::write(&attributes, bytes).unwrap(),
        Err(_) => std::fs::remove_file(&attributes).unwrap(),
    }
    run_one(&mut runner, &d);
    let state = fx.state(&d);
    assert_eq!(state.state, State::Refused);
    assert!(!state.detail.unwrap_or_default().contains(left));
    assert_eq!(
        git(&fx.worktree, &["status", "--porcelain", "--", "apps"]),
        ""
    );
    assert!(!fx.marker.exists(), "a filter ran");
}

#[test] // spec: QA-095
fn the_runners_own_git_runs_no_external_diff_from_the_checkout() {
    // A diff.external already in the checkout's config never runs in the runner's diff.
    let fx = Fixture::new();
    let ran = fx.fake.join("extdiff-ran");
    git(
        &fx.checkout,
        &[
            "config",
            "diff.external",
            &format!("echo extdiff >> '{}'", bash(&ran)),
        ],
    );
    let b = fx.note("Make the label bold.");
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &b);
    assert!(!ran.exists(), "the checkout's diff.external ran");
    assert_eq!(fx.state(&b).state, State::Proposed);
    assert!(
        std::fs::read(fx.store.note_dir(&b).join("run").join("diff.patch"))
            .is_ok_and(|p| !p.is_empty())
    );
}

#[test] // spec: QA-095
fn the_restricted_paragraph_runs_to_its_end_in_the_real_wrapping() {
    // A wrapped line of the real help starts with `--strict-mcp-config`.
    let fx = Fixture::new();
    let shown = lil_notes::runner::accept_claude_help(
        &fx.store,
        Path::new(FAKE),
        &fx.options("realwrap").env,
    )
    .unwrap();
    let words = shown.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        words.contains("confines the file tools to the working directories"),
        "{shown}"
    );
    assert!(
        words.ends_with("settings, git and tool-configuration files."),
        "{shown}"
    );
    assert!(!shown.contains("--resume"), "{shown}");
}

#[test] // spec: QA-095
fn another_notes_commit_changed_by_a_run_is_put_back() {
    // Land takes the commit in commit.json, so a run's change to it is undone.
    let fx = Fixture::new();
    let b = fx.note("Make the label bold.");
    let a = fx.note("Make the icon larger.");
    let mut runner = fx.runner("small,reach_commit").unwrap();
    run_one(&mut runner, &b);
    let recorded = fx.store.commit(&b).unwrap();
    run_one(&mut runner, &a);
    let state = fx.state(&a);
    assert_eq!(state.state, State::Escalated);
    assert!(state.detail.unwrap().contains("commit.json"));
    assert_eq!(fx.store.commit(&b), Some(recorded));
}

impl Fixture {
    /// A runner whose waits between two reads of another note's file call `on_wait` with their
    /// number, from 1: whether to read again.
    fn runner_waiting(&self, on_wait: impl Fn(usize) -> bool + 'static) -> Runner {
        let waits = std::cell::Cell::new(0);
        self.runner_with(Options {
            replace_wait: Box::new(move |_: Instant| {
                waits.set(waits.get() + 1);
                on_wait(waits.get())
            }),
            ..self.options("small")
        })
        .unwrap()
    }
}

#[test] // spec: QA-095
fn another_notes_file_being_replaced_as_a_run_starts_stays() {
    // The name is missing at the first read: it was taken for a file the run added, and removed.
    let fx = Fixture::new();
    let a = fx.note("Make the icon larger.");
    let b = fx.note("Make the label bold.");
    let state = fx.store.note_dir(&b).join("state.json");
    let aside = fx.fake.join("aside");
    let was = std::fs::read(&state).unwrap();
    std::fs::rename(&state, &aside).unwrap();
    let mut runner = fx.runner_waiting({
        let state = state.clone();
        move |wait| {
            if wait == 1 {
                std::fs::rename(&aside, &state).unwrap();
            }
            wait == 1
        }
    });
    run_one(&mut runner, &a);
    assert_eq!(std::fs::read(&state).ok(), Some(was));
    assert_eq!(fx.state(&a).state, State::Proposed);
}

#[test] // spec: QA-095
fn another_notes_file_being_replaced_as_a_run_ends_is_no_change() {
    // The name is missing at the first read after the run: it was taken for a file the run
    // removed, so the run was thrown away.
    let fx = Fixture::new();
    let a = fx.note("Make the icon larger.");
    let b = fx.note("Make the label bold.");
    let state = fx.store.note_dir(&b).join("state.json");
    let aside = fx.fake.join("aside");
    let mut runner = fx.runner_waiting(move |wait| {
        match wait {
            // The run's start: the file has been read.
            1 => std::fs::rename(&state, &aside).unwrap(),
            2 => std::fs::rename(&aside, &state).unwrap(),
            _ => {}
        }
        wait == 2
    });
    run_one(&mut runner, &a);
    let ended = fx.state(&a);
    assert_eq!(ended.state, State::Proposed, "{:?}", ended.detail);
    assert_eq!(fx.state(&b).state, State::Queued);
}

/// Opens `path` so that no other handle can read it until this one is closed.
fn hold(path: &Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt as _;
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .open(path)
        .unwrap()
}

#[test] // spec: QA-095
fn another_notes_file_that_cant_be_read_is_never_removed() {
    // Unreadable as the run starts: what it holds isn't known, so no run could be checked for
    // changing it, and none starts.
    let fx = Fixture::new();
    let a = fx.note("Make the icon larger.");
    let b = fx.note("Make the label bold.");
    let state = fx.store.note_dir(&b).join("state.json");
    let was = std::fs::read(&state).unwrap();
    let held = std::cell::Cell::new(Some(hold(&state)));
    let mut runner = fx.runner_waiting(move |_| {
        drop(held.take());
        false
    });
    run_one(&mut runner, &a);
    assert_eq!(std::fs::read(&state).ok(), Some(was));
    let ended = fx.state(&a);
    assert_eq!(ended.state, State::Failed);
    let detail = ended.detail.unwrap();
    assert!(detail.contains("state.json"), "{detail}");
    assert_eq!(fx.runs(), 0, "claude ran");
    drop(runner);

    // Absent as the run starts, there but unreadable when it ends: the run escalates, and the
    // file stays.
    let commit = fx.store.note_dir(&a).join("commit.json");
    let held = std::rc::Rc::new(std::cell::Cell::new(None));
    let mut runner = fx.runner_waiting({
        let (commit, held) = (commit.clone(), held.clone());
        move |wait| {
            if wait == 1 {
                held.set(Some(hold(&commit)));
            }
            false
        }
    });
    run_one(&mut runner, &b);
    let ended = fx.state(&b);
    assert_eq!(ended.state, State::Escalated);
    let detail = ended.detail.unwrap();
    assert!(detail.contains("commit.json"), "{detail}");
    drop(held.take());
    assert!(commit.is_file());
}
