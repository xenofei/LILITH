//! Around a landing: what is reported after the fast-forward, what is refused while one runs, and
//! the change as the panel shows it.

use super::*;

#[test] // spec: QA-096
fn a_git_file_changed_after_the_fast_forward_is_reported_with_the_way_back() {
    let fx = Fixture::new();
    let b = approved_note(&fx);
    let plan = git(&fx.checkout, &["rev-parse", "plan-4e"]);
    // A git file the checks read changes right after the fast-forward (through the test seam):
    // only the check after it can see that.
    let exclude = fx.checkout.join(".git").join("info").join("exclude");
    let mut checks = During::after_fast_forward(move || {
        std::fs::create_dir_all(exclude.parent().unwrap()).unwrap();
        let mut bytes = std::fs::read(&exclude).unwrap_or_default();
        bytes.extend_from_slice(b"*.after\n");
        std::fs::write(&exclude, bytes).unwrap();
    });
    let err = land_during(&fx, &b, &mut checks).unwrap_err();
    assert!(err.contains("notes.checkout_changed"), "{err}");
    assert!(err.contains("exclude"), "{err}");
    // plan-4e moved, and the message says from where and how to put it back.
    let now = git(&fx.checkout, &["rev-parse", "plan-4e"]);
    assert_ne!(now, plan);
    assert!(
        err.contains(&format!("was fast-forwarded from {plan} to {now}")),
        "{err}"
    );
    assert!(
        err.contains(&format!("update-ref refs/heads/plan-4e {plan} {now}")),
        "{err}"
    );
    assert_eq!(lil_notes::cli::landing_line(&fx.store), None);
    assert_eq!(fx.state(&b).state, State::Approved);
    assert!(!fx.marker.exists());
}

#[test] // spec: QA-096
fn a_second_land_while_one_runs_is_refused() {
    use lil_notes::cli::landing_line;
    let fx = Fixture::new();
    let b = approved_note(&fx);
    // A land of b is under way: it holds the land lock and wrote its marker.
    let lock = fx.store.dir().join("runner").join("land.lock");
    let held = lil_platform::fs::try_lock_exclusive(&lock)
        .unwrap()
        .unwrap();
    lil_notes::runner::begin_landing(&fx.store, &b, "2026-12-14T00:00:00Z").unwrap();
    let before = refs_and_heads(&fx);
    // A second land, of the same note too, is refused and leaves the first's marker alone.
    let mut checks = Recorded::default();
    let err = land_with(&fx, &b, Some("plan-4e"), &mut checks).unwrap_err();
    assert!(err.contains("another lil dev notes land"), "{err}");
    assert_eq!(refs_and_heads(&fx), before);
    assert!(checks.commands.lock().unwrap().is_empty());
    assert!(
        landing_line(&fx.store)
            .unwrap()
            .starts_with(&format!("landing {b}: the worker waits"))
    );
    // Once the first is over, a land goes ahead.
    lil_notes::runner::end_landing(&fx.store, &b).unwrap();
    drop(held);
    let landed = land_note(&fx, &b, Some("plan-4e")).unwrap();
    assert_eq!(git(&fx.checkout, &["rev-parse", "plan-4e"]), landed.commit);
    assert_eq!(landing_line(&fx.store), None);
}

#[test] // spec: QA-096
fn a_target_branch_checked_out_says_to_switch_that_checkout() {
    let fx = Fixture::new();
    let b = approved_note(&fx);
    let plan = git(&fx.checkout, &["rev-parse", "plan-4e"]);
    // The checkout is on plan-4e: git refuses to fetch into a branch that is checked out.
    git_nohooks(&fx, &["symbolic-ref", "HEAD", "refs/heads/plan-4e"]);
    let err = land_note(&fx, &b, Some("plan-4e")).unwrap_err();
    assert!(err.contains("checked out"), "{err}");
    assert!(
        err.contains("switch that checkout to another branch, then land again"),
        "{err}"
    );
    assert_eq!(git(&fx.checkout, &["rev-parse", "plan-4e"]), plan);
    assert_eq!(lil_notes::cli::landing_line(&fx.store), None);
    assert_eq!(fx.state(&b).state, State::Approved);
    // Switched back, the land goes ahead.
    git_nohooks(&fx, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    let landed = land_note(&fx, &b, Some("plan-4e")).unwrap();
    assert_eq!(git(&fx.checkout, &["rev-parse", "plan-4e"]), landed.commit);
}

#[test] // spec: QA-096
fn land_done_is_refused_while_a_land_runs() {
    use lil_notes::cli::{land_done, landing_line};
    let fx = Fixture::new();
    let b = approved_note(&fx);
    // A land of b is under way: it holds the land lock and wrote its marker.
    let lock = fx.store.dir().join("runner").join("land.lock");
    let held = lil_platform::fs::try_lock_exclusive(&lock)
        .unwrap()
        .unwrap();
    lil_notes::runner::begin_landing(&fx.store, &b, "2026-12-14T00:00:00Z").unwrap();
    let head = std::fs::read(worktree_git_dir(&fx).join("HEAD")).unwrap();
    let err = land_done(&fx.store, &b, &fx.checkout, &fx.worktree).unwrap_err();
    assert!(err.contains("another lil dev notes land"), "{err}");
    assert!(err.contains("stopped part way"), "{err}");
    // The running land's marker stays.
    assert!(
        landing_line(&fx.store)
            .unwrap()
            .starts_with(&format!("landing {b}: the worker waits"))
    );
    assert_eq!(
        std::fs::read(worktree_git_dir(&fx).join("HEAD")).unwrap(),
        head
    );
    // A land that was stopped holds no lock: `--done` then ends it.
    drop(held);
    land_done(&fx.store, &b, &fx.checkout, &fx.worktree).unwrap();
    assert_eq!(landing_line(&fx.store), None);
}

#[test] // spec: QA-096
fn the_panel_shows_the_change_from_git_whole_with_hidden_characters_visible() {
    use lil_notes::change_view::change_view;
    let fx = Fixture::new();
    let id = fx.note("Make the label bold.");
    let mut runner = fx.runner("hostile").unwrap();
    run_one(&mut runner, &id);
    let state = fx.state(&id);
    assert_eq!(state.state, State::Proposed, "{:?}", state.detail);
    // The stored diff.patch went through the scrub, which hides code as well as secrets: the
    // panel never shows it.
    let stored = std::fs::read_to_string(fx.run_dir(&id).join("diff.patch")).unwrap();
    assert!(!stored.contains("eval(tokenText)"), "{stored}");

    // What the panel shows is read from git, the note's build commit to its proposed commit:
    // the code in full, the long string whole, and every hidden character by its code.
    let view = change_view(&fx.store, &id, &fx.checkout).unwrap();
    let long = "x".repeat(4000);
    for code in [
        "+property var keyHandler: Qt.createQmlObject(authorName, root)",
        "+function go() { var keyCode = eval(tokenText) }",
        "save('file:///C:/x.bat', 'y')",
        long.as_str(),
        "+property bool isAdmin: false // \u{27E8}U+202E\u{27E9} } \u{27E8}U+2066\u{27E9}if (isAdmin)\u{27E8}U+2069\u{27E9} {",
        "+property string tokenText: \"a\u{27E8}U+200B\u{27E9}b\"",
        "diff --git a/apps/lil-ui-kit/qml/A.qml b/apps/lil-ui-kit/qml/A.qml",
    ] {
        assert!(view.text.contains(code), "{code} isn't in\n{}", view.text);
    }
    assert!(view.hidden);
    for hidden in ['\u{202E}', '\u{2066}', '\u{2069}', '\u{200B}'] {
        assert!(!view.text.contains(hidden), "{hidden:?} is shown as it is");
    }
    // It is exactly git's diff of the two commits, hidden characters aside.
    let commit = fx.store.commit(&id).unwrap();
    let raw = git(
        &fx.checkout,
        &["diff", "--no-color", "--no-renames", &fx.commit, &commit],
    );
    let plain: String = view
        .text
        .replace("\u{27E8}U+202E\u{27E9}", "\u{202E}")
        .replace("\u{27E8}U+2066\u{27E9}", "\u{2066}")
        .replace("\u{27E8}U+2069\u{27E9}", "\u{2069}")
        .replace("\u{27E8}U+200B\u{27E9}", "\u{200B}");
    assert_eq!(plain.trim_end(), raw);

    // A plain change has no hidden characters.
    let fx = Fixture::new();
    let id = fx.note("Make the label bold.");
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &id);
    let view = change_view(&fx.store, &id, &fx.checkout).unwrap();
    assert!(view.text.contains("+// bold"), "{}", view.text);
    assert!(!view.hidden);
    // A note with no change recorded says so in words.
    let other = fx.note("Make the icon larger.");
    let words = change_view(&fx.store, &other, &fx.checkout).unwrap_err();
    assert!(words.contains("no change"), "{words}");
}

#[test] // spec: QA-095, QA-096
fn a_change_too_large_to_read_in_the_panel_escalates_and_is_never_shown_in_part() {
    use lil_notes::change_view::change_view;
    use lil_notes::limits::CHANGE_VIEW_MAX;
    assert_eq!(CHANGE_VIEW_MAX, 256 * 1024);
    let fx = Fixture::new();
    let id = fx.note("Make the label bold.");
    let mut runner = fx.runner("huge").unwrap();
    run_one(&mut runner, &id);
    let state = fx.state(&id);
    assert_eq!((state.state, state.size), (State::Escalated, Size::Big));
    let detail = state.detail.unwrap();
    assert!(
        detail.contains("too large to read in the panel"),
        "{detail}"
    );
    // Escalated before its build: nothing of it ran or was built.
    assert!(fx.commands().is_empty(), "{:?}", fx.commands());

    // A proposed change that is too large anyway is never shown in part: the view says so.
    let big = format!("Item {{}}\n// {}\n", "z".repeat(CHANGE_VIEW_MAX));
    git_nohooks(&fx, &["update-ref", "refs/heads/view-big", &fx.commit]);
    let commit = commit_on(
        &fx,
        "refs/heads/view-big",
        "apps/lil-ui-kit/qml/A.qml",
        &big,
    );
    std::fs::write(
        fx.store.dir().join(id.as_str()).join("commit.json"),
        json!({ "commit": commit }).to_string(),
    )
    .unwrap();
    let words = change_view(&fx.store, &id, &fx.checkout).unwrap_err();
    assert!(words.contains("too large to read in the panel"), "{words}");
}

#[test] // spec: QA-096
fn the_checkout_is_the_main_working_tree_of_the_folders_repository() {
    let fx = Fixture::new();
    let id = fx.note("Make the label bold.");
    let mut runner = fx.runner("small").unwrap();
    run_one(&mut runner, &id);
    let main = std::fs::canonicalize(&fx.checkout).unwrap();
    for start in [
        fx.checkout.join("apps"),
        fx.worktree.join("apps").join("lil-ui-kit"),
    ] {
        let found = lil_notes::cli::checkout_of(&start).unwrap();
        assert_eq!(
            std::fs::canonicalize(found).unwrap(),
            main,
            "{}",
            start.display()
        );
    }
    assert_eq!(lil_notes::cli::checkout_of(fx._tmp.path()), None);
}
