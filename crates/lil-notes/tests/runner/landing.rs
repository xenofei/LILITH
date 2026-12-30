//! Landing (Task 11): `land` rebases, reruns the suites and fast-forwards, and never pushes.

use super::*;

/// The pins every git that `land` prints carries, as the runner's own git has them.
const CHECKOUT_PINS: &str = "-c core.fsmonitor=false -c core.untrackedCache=false \
                             -c commit.gpgSign=false -c core.attributesFile= -c diff.external= \
                             -c rebase.updateRefs=false -c rebase.autoStash=false";

#[test] // spec: QA-096, QA-097
fn land_rebases_tests_and_fast_forwards_without_pushing() {
    let fx = Fixture::new();
    let remote = add_origin(&fx);
    let b = fx.note("Make the label bold.");
    let c = fx.note("Make the icon larger.");
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &b);
    approve(&fx, &b);
    let proposed = fx.store.commit(&b).unwrap();
    // plan-4e moved on since the note's build.
    let moved = commit_on(&fx, "refs/heads/plan-4e", "README.md", "moved on\n");
    let pushed_before = git(&remote, &["for-each-ref"]);

    // By default onto the note's plan branch, plan-4e.
    let mut checks = Recorded::default();
    let landed = land_with(&fx, &b, None, &mut checks).unwrap();
    assert_eq!(landed.branch, "plan-4e");
    assert_eq!(landed.before, moved);
    // 1. Rebased onto plan-4e, with TZ=UTC and the author date reset.
    assert_ne!(landed.commit, proposed);
    assert_eq!(
        git(&fx.checkout, &["rev-parse", &format!("{}^", landed.commit)]),
        moved
    );
    let changed = git(
        &fx.checkout,
        &["diff", "--name-only", &moved, &landed.commit],
    );
    assert_eq!(
        changed,
        "apps/lil-ui-kit/qml/A.qml\napps/lil-ui-kit/tests/tst_a.qml"
    );
    let dates = git(
        &fx.checkout,
        &["log", "-1", "--format=%ai|%ci", &landed.commit],
    );
    let (author, committer) = dates.split_once('|').unwrap();
    assert!(
        author.ends_with("+0000") && committer.ends_with("+0000"),
        "{dates}"
    );
    assert_eq!(author, committer, "the author date is reset");
    // 2. The suites the report named ran on the rebased tree: the build first, then ctest.
    let commands = checks.commands.lock().unwrap().clone();
    let worktree = bash(&fx.worktree);
    let build = bash(&fx.store.dir().join("runner").join("build"));
    let line = |c: &Vec<String>| bash(Path::new(&c.join(" ")));
    assert_eq!(commands.len(), 3, "{commands:?}");
    assert!(line(&commands[0]).contains(&format!("cmake --preset dev -S {worktree} -B {build}")));
    assert!(line(&commands[1]).contains(&format!("cmake --build {build} --target all deploy")));
    assert!(line(&commands[2]).contains(&format!("ctest --test-dir {build} -L ^qml$ -R ^tst_a$")));
    // 3. The local plan-4e is fast-forwarded to it.
    assert_eq!(git(&fx.checkout, &["rev-parse", "plan-4e"]), landed.commit);
    // 4. Nothing was pushed: the push command is only printed, by the commit, with the pins.
    assert_eq!(git(&remote, &["for-each-ref"]), pushed_before);
    assert_eq!(
        landed.push,
        format!(
            "git -C \"{}\" {CHECKOUT_PINS} push origin {}:refs/heads/plan-4e",
            bash(&fx.checkout),
            landed.commit
        )
    );
    // 5. The note stays approved, its branch where the run left it; the landing is over.
    assert_eq!(fx.state(&b).state, State::Approved);
    assert_eq!(
        git(&fx.checkout, &["rev-parse", &format!("note/{b}")]),
        proposed
    );
    assert_eq!(lil_notes::cli::landing_line(&fx.store), None);
    // No hook of the checkout ran, and main never moved.
    assert!(!fx.marker.exists());
    assert_eq!(git(&fx.checkout, &["rev-parse", "main"]), fx.commit);
    // The worker goes on: land's own move of the worktree's HEAD is the runner's copy.
    run_one(&mut runner, &c);
    assert_eq!(fx.state(&c).state, State::Proposed);
    // The orchestrator marks it landed after pushing.
    lil_notes::cli::mark_move(&fx.store, &b, State::Landed, None, None).unwrap();
}

#[test] // spec: QA-095
fn r1_land_after_a_poisoned_run() {
    let fx = Fixture::new();
    let b = fx.note("Make the label bold.");
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &b);
    approve(&fx, &b);
    let land = || land_note(&fx, &b, Some("plan-4e"));
    land().unwrap();
    // A worker killed mid-run never restored the worktree: the model's hidden hooks are there.
    let hooks = fx.worktree.join("tools").join("git-hooks");
    std::fs::write(hooks.join(".gitignore"), "*\n").unwrap();
    std::fs::write(hooks.join("post-checkout"), "#!/bin/sh\necho hi\n").unwrap();
    let err = land().unwrap_err();
    assert!(err.contains("tools/git-hooks/post-checkout"), "{err}");
    std::fs::remove_file(hooks.join(".gitignore")).unwrap();
    std::fs::remove_file(hooks.join("post-checkout")).unwrap();
    land().unwrap();

    // A .git that isn't the runner's.
    let gitfile = fx.worktree.join(".git");
    let ours = std::fs::read_to_string(&gitfile).unwrap();
    std::fs::write(
        &gitfile,
        format!("gitdir: {}\n", bash(&fx.checkout.join(".git"))),
    )
    .unwrap();
    let err = land().unwrap_err();
    assert!(err.contains(".git"), "{err}");
    std::fs::write(&gitfile, &ours).unwrap();
    land().unwrap();

    // Hooks or fsmonitor added to the worktree's own git config, or hooks in its git dir.
    let git_dir = worktree_git_dir(&fx);
    for (file, text) in [
        ("config.worktree", "[core]\n\thooksPath = elsewhere\n"),
        ("config.worktree", "[core]\n\tfsmonitor = true\n"),
        ("hooks/post-checkout", "#!/bin/sh\n"),
    ] {
        let path = git_dir.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        let err = land().unwrap_err();
        assert!(
            err.contains(file.split('/').next().unwrap()),
            "{file}: {err}"
        );
        std::fs::remove_file(&path).unwrap();
    }
    land().unwrap();
    // Something in the runner's own hooks folder.
    std::fs::write(
        fx.store.dir().join("runner/hooks/pre-commit"),
        "#!/bin/sh\n",
    )
    .unwrap();
    assert!(land().unwrap_err().contains("hooks"));
}

#[test] // spec: QA-095
fn land_is_refused_while_a_note_runs() {
    use lil_notes::cli::landing_line;
    let fx = Fixture::new();
    let b = fx.note("Make the label bold.");
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &b);
    approve(&fx, &b);
    drop(runner);
    let c = fx.note("Make the icon larger.");
    fx.store
        .set_state(&c, State::Running, "worker", None)
        .unwrap();
    let err = land_note(&fx, &b, Some("plan-4e")).unwrap_err();
    assert!(err.contains("running") && err.contains(c.as_str()), "{err}");
    // Refused: no marker is left.
    assert_eq!(landing_line(&fx.store), None);
}

#[test] // spec: QA-095
fn a_second_land_waits_for_the_first() {
    use lil_notes::cli::{land_done, landing_line};
    let fx = Fixture::new();
    let b = fx.note("Make the label bold.");
    let d = fx.note("Make the icon larger.");
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &b);
    run_one(&mut runner, &d);
    approve(&fx, &b);
    approve(&fx, &d);
    let land = |id: &NoteId| land_note(&fx, id, Some("plan-4e"));
    // B's land is under way (its marker is there).
    lil_notes::runner::begin_landing(&fx.store, &b, "2026-12-14T00:00:00Z").unwrap();
    let plan = git(&fx.checkout, &["rev-parse", "plan-4e"]);
    let err = land(&d).unwrap_err();
    assert!(err.contains(b.as_str()), "{err}");
    assert_eq!(git(&fx.checkout, &["rev-parse", "plan-4e"]), plan);
    assert!(land_done(&fx.store, &d, &fx.checkout, &fx.worktree).is_err());
    assert!(
        landing_line(&fx.store)
            .unwrap()
            .starts_with(&format!("landing {b}: the worker waits"))
    );
    land_done(&fx.store, &b, &fx.checkout, &fx.worktree).unwrap();
    let landed = land(&d).unwrap();
    assert_eq!(git(&fx.checkout, &["rev-parse", "plan-4e"]), landed.commit);
    assert_eq!(landing_line(&fx.store), None);
}

/// `land` refused `id` with a message holding `want`, and moved nothing: no ref, no `HEAD`, no
/// check ran, no marker is left and the note is still approved.
fn refused_before_any_git(
    fx: &Fixture,
    id: &NoteId,
    before: &(String, String, Option<Vec<u8>>),
    want: &str,
) {
    let mut checks = Recorded::default();
    let err = land_with(fx, id, Some("plan-4e"), &mut checks).unwrap_err();
    assert!(err.contains(want), "{want}: {err}");
    assert_eq!(&refs_and_heads(fx), before, "{want}: {err}");
    assert!(checks.commands.lock().unwrap().is_empty(), "{want}");
    assert_eq!(lil_notes::cli::landing_line(&fx.store), None, "{want}");
    assert_eq!(fx.state(id).state, State::Approved, "{want}");
    assert!(!fx.marker.exists(), "{want}");
}

#[test] // spec: QA-096, QA-097
fn land_defaults_to_the_plan_branch_then_notes() {
    let fx = Fixture::new();
    // origin/main, ahead of the local main: a missing `notes` branch is made from it.
    let origin_main = {
        git_nohooks(&fx, &["update-ref", "refs/remotes/origin/main", &fx.commit]);
        commit_on(&fx, "refs/remotes/origin/main", "README.md", "upstream\n")
    };
    let on_plan = fx.note("Make the label bold.");
    let no_plan = fx.note_on("Make the icon larger.", "Save", None);
    let later = fx.note_on("Make the frame thinner.", "Save", None);
    let elsewhere = fx.note("Make the title shorter.");
    let mut runner = fx.runner("small").unwrap();
    for id in [&on_plan, &no_plan, &later, &elsewhere] {
        run_one(&mut runner, id);
        approve(&fx, id);
    }
    drop(runner);
    let config = std::fs::read(fx.checkout.join(".git").join("config")).unwrap();

    // The note's plan branch.
    let landed = land_note(&fx, &on_plan, None).unwrap();
    assert_eq!(landed.branch, "plan-4e");
    assert_eq!(git(&fx.checkout, &["rev-parse", "plan-4e"]), landed.commit);

    // No plan branch: `notes`, made from origin/main, tracking nothing and never pushed.
    assert!(git_nohooks(&fx, &["branch", "--list", "notes"]).is_empty());
    let landed = land_note(&fx, &no_plan, None).unwrap();
    assert_eq!(landed.branch, "notes");
    assert_eq!(landed.before, origin_main);
    assert_eq!(git(&fx.checkout, &["rev-parse", "notes"]), landed.commit);
    assert_eq!(
        git(&fx.checkout, &["rev-parse", &format!("{}^", landed.commit)]),
        origin_main
    );
    assert!(
        landed
            .push
            .ends_with(&format!(" push origin {}:refs/heads/notes", landed.commit)),
        "{}",
        landed.push
    );
    assert_eq!(
        std::fs::read(fx.checkout.join(".git").join("config")).unwrap(),
        config,
        "the new branch tracks nothing"
    );
    // A `notes` branch that exists is taken as it is.
    let landed = land_note(&fx, &later, None).unwrap();
    assert_eq!(landed.branch, "notes");
    assert_ne!(landed.before, origin_main);
    assert_eq!(git(&fx.checkout, &["rev-parse", "notes"]), landed.commit);

    // `--onto` comes first; a plan branch that doesn't exist is refused, never made.
    let before = refs_and_heads(&fx);
    let err = land_note(&fx, &elsewhere, Some("plan-9z")).unwrap_err();
    assert!(err.contains("plan-9z"), "{err}");
    assert_eq!(refs_and_heads(&fx), before);
    git_nohooks(&fx, &["branch", "plan-9z", &fx.commit]);
    let landed = land_note(&fx, &elsewhere, Some("plan-9z")).unwrap();
    assert_eq!(landed.branch, "plan-9z");
    assert_eq!(git(&fx.checkout, &["rev-parse", "plan-9z"]), landed.commit);
    assert!(!fx.marker.exists());
}

#[test] // spec: QA-096, QA-097
fn land_never_targets_main() {
    let fx = Fixture::new();
    let b = approved_note(&fx);
    let main_note = fx.note_on("Make the menu wider.", "Save", Some("main"));
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &main_note);
    approve(&fx, &main_note);
    drop(runner);
    let before = refs_and_heads(&fx);
    // main by name, in every spelling, and as a ref path or a remote's: refused before anything
    // else, naming main.
    for onto in [
        "main",
        "MAIN",
        "refs/heads/main",
        "heads/main",
        "origin/main",
        "refs/remotes/origin/main",
    ] {
        let err = land_note(&fx, &b, Some(onto)).unwrap_err();
        assert!(err.contains("main"), "{onto}: {err}");
        assert_eq!(refs_and_heads(&fx), before, "{onto}");
        assert_eq!(lil_notes::cli::landing_line(&fx.store), None, "{onto}");
    }
    // A note built on main lands nowhere by default.
    let err = land_note(&fx, &main_note, None).unwrap_err();
    assert!(err.contains("main"), "{err}");
    assert_eq!(refs_and_heads(&fx), before);
    // A plan branch that is only another name for main (a symbolic ref) is refused too.
    git_nohooks(
        &fx,
        &["symbolic-ref", "refs/heads/plan-alias", "refs/heads/main"],
    );
    let before = refs_and_heads(&fx);
    let err = land_note(&fx, &b, Some("plan-alias")).unwrap_err();
    assert!(err.contains("main"), "{err}");
    assert_eq!(refs_and_heads(&fx), before);
    assert_eq!(git(&fx.checkout, &["rev-parse", "main"]), fx.commit);
    assert_eq!(fx.state(&b).state, State::Approved);
    assert_eq!(lil_notes::cli::landing_line(&fx.store), None);
    assert!(!fx.marker.exists());
}

#[test] // spec: QA-096
fn a_failed_suite_or_rebase_leaves_the_branch_and_the_note() {
    let fx = Fixture::new();
    let b = fx.note("Make the label bold.");
    let c = fx.note("Make the icon larger.");
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &b);
    approve(&fx, &b);
    let plan = git(&fx.checkout, &["rev-parse", "plan-4e"]);

    // The suite fails on the rebased tree: plan-4e stays, the note stays approved.
    let mut checks = Recorded {
        fail: vec!["ctest".into()],
        ..Recorded::default()
    };
    let err = land_with(&fx, &b, None, &mut checks).unwrap_err();
    assert!(err.contains("tst_a") && err.contains("plan-4e"), "{err}");
    assert_eq!(git(&fx.checkout, &["rev-parse", "plan-4e"]), plan);
    assert_eq!(fx.state(&b).state, State::Approved);
    assert_eq!(lil_notes::cli::landing_line(&fx.store), None);

    // plan-4e changed the same line meanwhile: the rebase conflicts, and is dropped.
    let moved = commit_on(
        &fx,
        "refs/heads/plan-4e",
        "apps/lil-ui-kit/qml/A.qml",
        "Item {}\n// italic\n",
    );
    let mut checks = Recorded::default();
    let err = land_with(&fx, &b, None, &mut checks).unwrap_err();
    assert!(err.contains("rebase") && err.contains("plan-4e"), "{err}");
    assert_eq!(git(&fx.checkout, &["rev-parse", "plan-4e"]), moved);
    assert!(checks.commands.lock().unwrap().is_empty(), "no suite ran");
    for state in ["rebase-merge", "rebase-apply"] {
        assert!(!worktree_git_dir(&fx).join(state).exists(), "{state}");
    }
    assert_eq!(fx.state(&b).state, State::Approved);
    assert_eq!(lil_notes::cli::landing_line(&fx.store), None);
    assert!(!fx.marker.exists());
    // The orchestrator can't land it, and says so; the worker goes on meanwhile.
    run_one(&mut runner, &c);
    assert_eq!(fx.state(&c).state, State::Proposed);
    lil_notes::cli::mark_move(
        &fx.store,
        &b,
        State::Escalated,
        Some("the rebase onto plan-4e conflicts"),
        None,
    )
    .unwrap();
}

#[test] // spec: QA-096
fn land_refuses_a_changed_checkout_hooks_folder_before_any_git() {
    let fx = Fixture::new();
    let b = approved_note(&fx);
    let before = refs_and_heads(&fx);
    let added = fx.checkout.join("tools").join("git-hooks").join("pre-push");
    std::fs::write(&added, b"#!/bin/sh\necho added\n").unwrap();
    refused_before_any_git(&fx, &b, &before, "notes.checkout_changed");
    refused_before_any_git(&fx, &b, &before, "tools/git-hooks");
    std::fs::remove_file(&added).unwrap();
    land_note(&fx, &b, Some("plan-4e")).unwrap();
}

#[test] // spec: QA-096
fn land_refuses_changed_worktree_git_files_before_any_git() {
    let fx = Fixture::new();
    let b = approved_note(&fx);
    let before = refs_and_heads(&fx);
    // The worktree's commondir, gitdir and HEAD, each as the runner recorded them.
    for name in ["commondir", "gitdir", "HEAD"] {
        let path = worktree_git_dir(&fx).join(name);
        let clean = std::fs::read(&path).unwrap();
        let changed = if name == "HEAD" {
            format!("{}\n", fx.commit).into_bytes()
        } else {
            [clean.as_slice(), b"\n"].concat()
        };
        std::fs::write(&path, &changed).unwrap();
        let now = refs_and_heads(&fx);
        refused_before_any_git(&fx, &b, &now, "notes.checkout_changed");
        refused_before_any_git(&fx, &b, &now, name);
        std::fs::write(&path, &clean).unwrap();
        assert_eq!(refs_and_heads(&fx), before, "{name}");
    }
    land_note(&fx, &b, Some("plan-4e")).unwrap();
}

#[test] // spec: QA-096
fn land_refuses_changed_checkout_git_files_before_any_git() {
    let fx = Fixture::new();
    let b = approved_note(&fx);
    let before = refs_and_heads(&fx);
    let git_dir = fx.checkout.join(".git");
    // The four git files the runner's git reads: config, info/attributes, info/exclude and the
    // worktree's config.worktree.
    for (path, add) in [
        (
            git_dir.join("config"),
            "[diff]\n\texternal = echo reached\n",
        ),
        (git_dir.join("info").join("attributes"), "*.qml diff=x\n"),
        (git_dir.join("info").join("exclude"), "apps/\n"),
        (
            worktree_git_dir(&fx).join("config.worktree"),
            "[core]\n\tsparseCheckout = true\n",
        ),
    ] {
        let clean = std::fs::read(&path).ok();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let mut changed = clean.clone().unwrap_or_default();
        changed.extend_from_slice(add.as_bytes());
        std::fs::write(&path, &changed).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        refused_before_any_git(&fx, &b, &before, "notes.checkout_changed");
        refused_before_any_git(&fx, &b, &before, &name);
        match clean {
            Some(bytes) => std::fs::write(&path, bytes).unwrap(),
            None => std::fs::remove_file(&path).unwrap(),
        }
    }
    land_note(&fx, &b, Some("plan-4e")).unwrap();
}

#[test] // spec: QA-096
fn land_refuses_a_moved_note_branch_before_any_git() {
    let fx = Fixture::new();
    let b = approved_note(&fx);
    let tip = fx.store.commit(&b).unwrap();
    let branch = format!("refs/heads/note/{b}");
    git_nohooks(&fx, &["update-ref", &branch, &fx.commit]);
    let before = refs_and_heads(&fx);
    refused_before_any_git(&fx, &b, &before, &format!("note/{b}"));
    refused_before_any_git(&fx, &b, &before, &tip);
    git_nohooks(&fx, &["update-ref", &branch, &tip]);
    land_note(&fx, &b, Some("plan-4e")).unwrap();
}

#[test] // spec: QA-096
fn land_rebases_only_the_notes_own_commit() {
    let fx = Fixture::new();
    // The note's build was made on a side commit plan-4e doesn't hold, which changes a crate.
    git_nohooks(&fx, &["update-ref", "refs/heads/side", &fx.commit]);
    let side = commit_on(
        &fx,
        "refs/heads/side",
        "crates/foo/src/lib.rs",
        "pub fn moved() {}\n",
    );
    let b = fx.note_built_on("Make the label bold.", "Save", Some("plan-4e"), &side);
    let c = fx.note_built_on("Make the icon larger.", "Save", Some("plan-4e"), &side);
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &b);
    approve(&fx, &b);
    let plan = git(&fx.checkout, &["rev-parse", "plan-4e"]);

    // Only the note's own commit lands: one commit on plan-4e, holding only the note's files.
    let landed = land_note(&fx, &b, None).unwrap();
    assert_eq!(
        git(
            &fx.checkout,
            &["rev-list", "--count", &format!("{plan}..{}", landed.commit)]
        ),
        "1"
    );
    assert_eq!(
        git(&fx.checkout, &["rev-parse", &format!("{}^", landed.commit)]),
        plan
    );
    assert_eq!(
        git(
            &fx.checkout,
            &["diff", "--name-only", &plan, &landed.commit]
        ),
        "apps/lil-ui-kit/qml/A.qml\napps/lil-ui-kit/tests/tst_a.qml"
    );

    // A note whose commit isn't one commit on its build is refused, and nothing moves.
    run_one(&mut runner, &c);
    approve(&fx, &c);
    drop(runner);
    rewrite_note(&fx, &c, |note| note["build"]["commit"] = json!(fx.commit));
    let before = refs_and_heads(&fx);
    let mut checks = Recorded::default();
    let err = land_with(&fx, &c, None, &mut checks).unwrap_err();
    assert!(err.contains(&side) && err.contains(&fx.commit), "{err}");
    assert_eq!(refs_and_heads(&fx), before);
    assert!(checks.commands.lock().unwrap().is_empty());
    assert_eq!(lil_notes::cli::landing_line(&fx.store), None);
    assert_eq!(fx.state(&c).state, State::Approved);
    assert!(!fx.marker.exists());
}

#[test] // spec: QA-096
fn git_files_changed_during_the_suites_refuse_land_before_the_fast_forward() {
    let fx = Fixture::new();
    let b = approved_note(&fx);
    let plan = git(&fx.checkout, &["rev-parse", "plan-4e"]);
    let git_dir = fx.checkout.join(".git");
    let mut checks = During::new(move || {
        for (path, add) in [
            (git_dir.join("config"), "[lilith]\n\tduring = suites\n"),
            (git_dir.join("info").join("attributes"), "*.qml -diff\n"),
        ] {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let mut bytes = std::fs::read(&path).unwrap_or_default();
            bytes.extend_from_slice(add.as_bytes());
            std::fs::write(&path, bytes).unwrap();
        }
    });
    let err = land_during(&fx, &b, &mut checks).unwrap_err();
    assert!(err.contains("notes.checkout_changed"), "{err}");
    assert!(
        err.contains("config") && err.contains("attributes"),
        "{err}"
    );
    // Refused before the fast-forward: plan-4e never moved.
    assert!(!err.contains("was fast-forwarded"), "{err}");
    assert!(
        checks
            .commands
            .lock()
            .unwrap()
            .iter()
            .any(|c| c.contains(&"ctest".to_string()))
    );
    assert_eq!(git(&fx.checkout, &["rev-parse", "plan-4e"]), plan);
    assert_eq!(lil_notes::cli::landing_line(&fx.store), None);
    assert_eq!(fx.state(&b).state, State::Approved);
    assert!(!fx.marker.exists());
}

#[test] // spec: QA-096
fn a_branch_moved_during_the_suites_is_never_forced() {
    let fx = Fixture::new();
    let b = approved_note(&fx);
    let plan = git(&fx.checkout, &["rev-parse", "plan-4e"]);
    // A commit off the line land rebases onto: plan-4e is moved to it while the suites run.
    let off = commit_on(&fx, "refs/heads/plan-4e", "README.md", "elsewhere\n");
    git_nohooks(&fx, &["update-ref", "refs/heads/plan-4e", &plan]);
    let none = fx._tmp.path().join("no-hooks");
    let checkout = fx.checkout.clone();
    let moved_to = off.clone();
    let mut checks = During::new(move || {
        let hooks = format!("core.hooksPath={}", bash(&none));
        let to = ["-c", &hooks, "update-ref", "refs/heads/plan-4e", &moved_to];
        git(&checkout, &to);
    });
    let err = land_during(&fx, &b, &mut checks).unwrap_err();
    assert!(err.contains("plan-4e is where it was"), "{err}");
    // The fast-forward refused: plan-4e keeps the commit it was moved to.
    assert_eq!(git(&fx.checkout, &["rev-parse", "plan-4e"]), off);
    assert_eq!(lil_notes::cli::landing_line(&fx.store), None);
    assert_eq!(fx.state(&b).state, State::Approved);
    assert!(!fx.marker.exists());
}

#[test] // spec: QA-096
fn a_hook_put_in_the_runners_hooks_folder_during_the_suites_never_runs() {
    let fx = Fixture::new();
    let b = approved_note(&fx);
    let plan = git(&fx.checkout, &["rev-parse", "plan-4e"]);
    // While the suites run, hooks appear in the runner's hooks folder, the one its git is
    // pinned to: each would leave a file behind if any git ran it.
    let hooks = fx.store.dir().join("runner").join("hooks");
    let ran = fx._tmp.path().join("runner-hook-ran");
    let sentinel = bash(&ran);
    let mut checks = During::new(move || {
        for name in [
            "reference-transaction",
            "post-checkout",
            "post-index-change",
        ] {
            let script = format!("#!/bin/sh\necho {name} >> \"{sentinel}\"\n");
            std::fs::write(hooks.join(name), script).unwrap();
        }
    });
    let err = land_during(&fx, &b, &mut checks).unwrap_err();
    assert!(err.contains("hooks folder"), "{err}");
    // Refused before any git ran after the suites: no hook ran and plan-4e never moved.
    assert!(
        !ran.exists(),
        "{}",
        std::fs::read_to_string(&ran).unwrap_or_default()
    );
    assert!(!err.contains("was fast-forwarded"), "{err}");
    assert_eq!(git(&fx.checkout, &["rev-parse", "plan-4e"]), plan);
    assert_eq!(lil_notes::cli::landing_line(&fx.store), None);
    assert_eq!(fx.state(&b).state, State::Approved);
    assert!(!fx.marker.exists());
}
