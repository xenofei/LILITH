//! `lil dev notes work` as the app starts it (P4e-R9): `--exit-when-idle 60`, on the app's
//! channel. A second worker on a channel whose worker lock is held stops at once with
//! `notes.busy`, so a start from each sent note costs nothing (QA-095). The real `lil`, on a test
//! channel under a temporary root, with the fake `claude` first on `PATH`; the held lock stops
//! it before it runs that `claude`.

use lil_testkit::TestEnv;

#[test] // spec: QA-095
fn a_second_worker_stops_at_once_while_one_holds_the_lock() {
    let env = TestEnv::new();
    let notes = env.env.dev_notes_dir();
    std::fs::create_dir_all(&notes).expect("the notes folder can't be made");
    // The lock a running worker holds (`lil_notes::runner`'s `worker.lock`).
    let _held = lil_platform::fs::try_lock_exclusive(&notes.join("worker.lock"))
        .expect("the worker lock can't be opened")
        .expect("the worker lock is free before the test takes it");

    let out = env.lil_in_with(
        env.root(),
        &["dev", "notes", "work", "--exit-when-idle", "60"],
        &[("PATH", env.path_with_testbins())],
        None,
    );
    // Not the idle exit (0, after 60 s): stopped at the lock, before anything ran.
    assert_eq!(out.code, 1, "{out:?}");
    assert!(out.stderr.contains("notes.busy"), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    let made: Vec<_> = std::fs::read_dir(&notes)
        .expect("the notes folder can't be read")
        .map(|e| e.expect("an entry can't be read").file_name())
        .collect();
    assert_eq!(made, ["worker.lock"], "a stopped worker made nothing");
}

#[test] // spec: QA-095
fn an_idle_worker_exits_without_checking_claude() {
    // The test kit's `claude` is first on `PATH`, and the runner couldn't use it (its `--help`
    // fails): with nothing queued, the worker never asks it and exits once idle.
    let env = TestEnv::new();
    let out = env.lil_in_with(
        env.root(),
        &["dev", "notes", "work", "--exit-when-idle", "1"],
        &[("PATH", env.path_with_testbins())],
        None,
    );
    assert_eq!(out.code, 0, "an idle worker exits with 0: {out:?}");
    assert!(!out.stderr.contains("notes.claude_unsupported"), "{out:?}");
    // An idle worker makes nothing on disk but the lock it held: no `runner\` folder.
    let made: Vec<_> = std::fs::read_dir(env.env.dev_notes_dir())
        .expect("the notes folder can't be read")
        .map(|e| e.expect("an entry can't be read").file_name())
        .collect();
    assert_eq!(made, ["worker.lock"], "an idle worker made {made:?}");
}
