//! `lil doctor` against the real `lil` and `lil-core` (CORE-004, CORE-040, ARCH-085, QA-060;
//! owner decision 5): a damaged suite `state.db` set aside only after `y`, never with
//! `--non-interactive`; `core.autocrlf` set for the repository only after `y`; a stale default
//! reported without stopping the doctor; no default workspace, no core.
//!
//! The prompts are answered through stdin. Every test runs on its own `TestEnv` channel with
//! isolated git (QA-038); any core `lil` starts is drained when the env drops (QA-041). Since
//! plan 4a the doctor also asks to set up the notification shortcut and handlers (Task 13), so
//! a run that should leave no problem answers [`YES`].

use std::path::{Path, PathBuf};

/// `y` to every question: the one a test is about, the LFS baseline block's and the
/// pre-commit hook's (ARCH-086), then the notification setup's.
const YES: &str = "y\ny\ny\ny\ny\ny\n";

use lil_testkit::{LilOutput, TestEnv, sha256_file};

/// The non-empty stdout lines.
fn printed(out: &LilOutput) -> Vec<&str> {
    out.stdout
        .lines()
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| !l.trim().is_empty())
        .collect()
}

/// A damaged suite `state.db`; its path and SHA-256.
fn damaged_state_db(env: &TestEnv) -> (PathBuf, String) {
    let db = env.env.suite_state_db();
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    std::fs::write(&db, vec![0xAB_u8; 4096]).unwrap();
    let sha = sha256_file(&db);
    (db, sha)
}

/// The `state.db.damaged-*` files beside `db`.
fn set_aside_files(db: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(db.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("state.db.damaged-"))
        })
        .collect();
    found.sort();
    found
}

/// A git repository workspace registered as the default, whose own config sets `autocrlf`.
fn autocrlf_workspace(env: &TestEnv) -> PathBuf {
    let ws = env.make_workspace("Ünïcödé autocrlf");
    env.register_workspace(&ws, true);
    env.git_init(&ws);
    env.git(&ws, &["config", "--local", "core.autocrlf", "true"]);
    ws
}

#[test] // spec: CORE-004
fn doctor_answers_n_keeps_the_file() {
    let env = TestEnv::with_label("Ünïcödé space");
    let (db, before) = damaged_state_db(&env);

    let out = env.lil_with_stdin(&["doctor"], "n\n");
    assert_eq!(out.code, 1, "{out:?}");
    let lines = printed(&out);
    assert!(
        lines.contains(&"problem: workspace checks skipped — the core can't start"),
        "{out:?}"
    );
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("problem: the suite state database") && l.contains("damaged")),
        "{out:?}"
    );
    assert!(
        out.stderr.contains("[y/N]"),
        "the question is asked: {out:?}"
    );
    assert_eq!(sha256_file(&db), before, "answering n changed the database");
    assert!(set_aside_files(&db).is_empty(), "{out:?}");
}

#[test] // spec: CORE-004
fn doctor_answers_y_sets_it_aside_and_the_core_starts() {
    let env = TestEnv::with_label("Ünïcödé space");
    let (db, before) = damaged_state_db(&env);

    let out = env.lil_with_stdin(&["doctor"], YES);
    assert_eq!(out.code, 0, "{out:?}");
    let lines = printed(&out);
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("fixed:") && l.contains("set aside as state.db.damaged-")),
        "{out:?}"
    );
    assert!(
        lines.contains(&"ok: no default workspace; workspace checks skipped"),
        "{out:?}"
    );
    let aside = set_aside_files(&db);
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(sha256_file(&aside[0]), before, "the damaged bytes are kept");

    let status = env.lil(&["status"]);
    assert_eq!(
        status.code, 0,
        "the core starts with a fresh database: {status:?}"
    );
}

#[test] // spec: CORE-004
fn non_interactive_doctor_never_moves_it() {
    let env = TestEnv::with_label("Ünïcödé space");
    let (db, before) = damaged_state_db(&env);

    // A `y` waiting on stdin is never read.
    let out = env.lil_with_stdin(&["--non-interactive", "doctor"], "y\n");
    assert_eq!(out.code, 1, "{out:?}");
    assert!(!out.stderr.contains("[y/N]"), "nothing is asked: {out:?}");
    assert!(
        out.stdout.contains("run lil doctor interactively"),
        "{out:?}"
    );
    assert_eq!(sha256_file(&db), before);
    assert!(set_aside_files(&db).is_empty(), "{out:?}");
}

#[test] // spec: CORE-040, QA-060
fn doctor_sets_autocrlf_only_after_yes() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = autocrlf_workspace(&env);

    let no = env.lil_with_stdin(&["doctor"], "n\n");
    assert_eq!(no.code, 1, "{no:?}");
    assert!(
        printed(&no)
            .iter()
            .any(|l| l.starts_with("problem: core.autocrlf is true")),
        "{no:?}"
    );
    assert!(
        no.stderr
            .contains("Set core.autocrlf=false for this repository only? [y/N]"),
        "{no:?}"
    );
    assert_eq!(
        env.git(&ws, &["config", "--local", "core.autocrlf"]).trim(),
        "true",
        "answering n changed core.autocrlf"
    );

    let yes = env.lil_with_stdin(&["doctor"], YES);
    assert_eq!(yes.code, 0, "{yes:?}");
    assert!(
        printed(&yes).contains(&"fixed: core.autocrlf set to false for this repository only"),
        "{yes:?}"
    );
    assert_eq!(
        env.git(&ws, &["config", "--local", "core.autocrlf"]).trim(),
        "false"
    );

    let again = env.lil(&["doctor"]);
    assert_eq!(again.code, 0, "{again:?}");
    let lines = printed(&again);
    assert!(!lines.is_empty(), "{again:?}");
    // Only ok lines, but for the backup warnings of a PC with no backup drive yet.
    let no_backups = [
        "warning: backups: no backup drive yet; add one in the Backups panel",
        "warning: last backup: none yet",
    ];
    assert!(
        lines
            .iter()
            .all(|l| l.starts_with("ok:") || no_backups.contains(l)),
        "a second run prints only ok lines: {again:?}"
    );
}

#[test] // spec: CORE-040
fn non_interactive_doctor_never_sets_autocrlf() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = autocrlf_workspace(&env);
    // The settings the doctor itself fixes are in place, so only autocrlf could change it.
    env.git(&ws, &["config", "--local", "core.longpaths", "true"]);
    env.git(
        &ws,
        &["config", "--local", "lfs.setlockablereadonly", "false"],
    );
    let config = ws.join(".git").join("config");
    let before = sha256_file(&config);

    let out = env.lil_with_stdin(&["--non-interactive", "doctor"], "y\n");
    assert_eq!(out.code, 1, "{out:?}");
    assert!(!out.stderr.contains("[y/N]"), "nothing is asked: {out:?}");
    assert!(
        printed(&out)
            .iter()
            .any(|l| l.starts_with("problem: core.autocrlf is true")),
        "{out:?}"
    );
    assert_eq!(sha256_file(&config), before, ".git\\config changed");
}

#[test] // spec: ARCH-090, CORE-007
fn doctor_with_a_stale_default_reports_it_and_still_runs() {
    let env = TestEnv::with_label("Ünïcödé space");
    let gone = env.root().join("ws-Ünïcödé gone");
    env.register_workspace(&gone, true);

    let out = env.lil(&["doctor"]);
    assert_eq!(out.code, 1, "it ran and a problem remains: {out:?}");
    let lines = printed(&out);
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("problem: the default workspace")
                && l.contains(&gone.display().to_string())
                && l.contains("connect the drive")
                && l.contains("lil workspace use \"")),
        "{out:?}"
    );
    assert!(
        lines.contains(&"ok: no suite state database yet; the core creates one when it starts"),
        "{out:?}"
    );
}

/// A workspace folder that is there but can't be listed is one `problem`, and no check that
/// could look at nothing runs.
#[test] // spec: CORE-040, QA-108
fn doctor_reports_a_workspace_folder_it_cannot_list() {
    let env = TestEnv::new();
    let ws = env.make_workspace("shut");
    env.register_workspace(&ws, true);
    let icacls = |args: [&str; 2]| {
        let done = std::process::Command::new("icacls")
            .arg(&ws)
            .args(args)
            .output()
            .expect("icacls");
        assert!(done.status.success(), "{done:?}");
    };
    icacls(["/deny", "*S-1-1-0:(RD)"]);
    let out = env.lil(&["doctor"]);
    icacls(["/remove:d", "*S-1-1-0"]);

    assert_eq!(out.code, 1, "{out:?}");
    let shown = ws.display().to_string();
    let lines = printed(&out);
    let named: Vec<_> = lines
        .iter()
        .filter(|l| l.starts_with("problem:") && l.contains(&shown))
        .collect();
    assert_eq!(named.len(), 1, "{out:?}");
    assert!(named[0].contains("can't be read"), "{out:?}");
    assert!(!out.stdout.contains("skipped: "), "{out:?}");
}

#[test] // spec: CORE-004, ARCH-018
fn doctor_without_a_default_workspace_skips_the_workspace_checks() {
    let env = TestEnv::with_label("Ünïcödé space");
    let skipped = "ok: no default workspace; workspace checks skipped";

    let out = env.lil_with_stdin(&["doctor"], YES);
    assert_eq!(out.code, 0, "{out:?}");
    assert!(printed(&out).contains(&skipped), "{out:?}");
    let probe = env.lil(&["--no-start", "status"]);
    assert_eq!(probe.code, 3, "no core was started: {probe:?}");

    let ws = env.make_workspace("Ünïcödé not default");
    env.register_workspace(&ws, false);
    let out = env.lil(&["doctor"]);
    assert_eq!(out.code, 0, "{out:?}");
    assert!(printed(&out).contains(&skipped), "{out:?}");
    let probe = env.lil(&["--no-start", "status"]);
    assert_eq!(probe.code, 3, "no core was started: {probe:?}");
}

#[test] // spec: ARCH-063
fn doctor_reports_pass_env_entries_the_scrub_refuses() {
    let env = TestEnv::new();
    env.suite_toml_set(
        "[engines.comfyui]\npass_env = ['HF_TOKEN', 'ANTHROPIC_API_KEY', 'LIL_ENGINE', 'HF_*']\n",
    );
    let out = env.lil(&["doctor"]);
    assert_eq!(out.code, 1, "a refused entry is a problem: {out:?}");
    let lines = printed(&out);
    // The refused and malformed entries are each reported, by name.
    for entry in ["\"ANTHROPIC_API_KEY\"", "\"LIL_ENGINE\"", "\"HF_*\""] {
        assert!(
            lines.iter().any(
                |l| l.starts_with("problem: [engines.comfyui] pass_env entry") && l.contains(entry)
            ),
            "{entry} not reported: {out:?}"
        );
    }
    // The allowed hub token is not reported.
    assert!(
        !lines.iter().any(|l| l.contains("\"HF_TOKEN\"")),
        "HF_TOKEN should pass: {out:?}"
    );
}

#[test] // spec: ARCH-063
fn doctor_names_pass_env_entries_that_are_not_strings() {
    // M3: an entry that isn't a string, and a pass_env that isn't a list, are named too.
    for (toml, entry, why) in [
        (
            "[engines.comfyui]\npass_env = ['HF_TOKEN', 1]\n",
            "\"1\"",
            "not a string",
        ),
        (
            "[engines.comfyui]\npass_env = 'HF_TOKEN'\n",
            "\"HF_TOKEN\"",
            "pass_env is not a list",
        ),
    ] {
        let env = TestEnv::new();
        env.suite_toml_set(toml);
        let out = env.lil(&["doctor"]);
        assert_eq!(
            out.code, 1,
            "{toml}: a rejected entry is a problem: {out:?}"
        );
        assert!(
            printed(&out).iter().any(|l| l
                .starts_with("problem: [engines.comfyui] pass_env entry")
                && l.contains(entry)
                && l.contains(why)),
            "{toml}: {entry} not reported: {out:?}"
        );
    }
}

#[test] // spec: ARCH-063
fn doctor_refuses_named_provider_keys_and_warns_on_other_key_like_names() {
    // Ruling P3-R31b: a named provider key is a problem, another key-like name a warning, and
    // a hub token says nothing.
    let env = TestEnv::new();
    env.suite_toml_set(
        "[engines.comfyui]\npass_env = ['HF_TOKEN', 'GROQ_API_KEY', 'MY_TOOL_API_KEY']\n",
    );
    let out = env.lil(&["doctor"]);
    assert_eq!(out.code, 1, "a refused entry is a problem: {out:?}");
    let lines = printed(&out);
    assert!(
        lines.iter().any(
            |l| l.starts_with("problem: [engines.comfyui] pass_env entry")
                && l.contains("\"GROQ_API_KEY\"")
        ),
        "GROQ_API_KEY not refused: {out:?}"
    );
    assert!(
        lines.iter().any(
            |l| l.starts_with("warning: [engines.comfyui] pass_env entry")
                && l.contains("\"MY_TOOL_API_KEY\"")
        ),
        "MY_TOOL_API_KEY not warned: {out:?}"
    );
    assert!(
        !lines.iter().any(|l| l.contains("\"HF_TOKEN\"")),
        "HF_TOKEN should stay silent: {out:?}"
    );
    // A warning alone is not a problem.
    let env = TestEnv::new();
    env.suite_toml_set("[engines.comfyui]\npass_env = ['HF_TOKEN', 'MY_TOOL_API_KEY']\n");
    let out = env.lil(&["doctor"]);
    let lines = printed(&out);
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("warning: ") && l.contains("\"MY_TOOL_API_KEY\"")),
        "{out:?}"
    );
    assert!(
        !lines
            .iter()
            .any(|l| l.starts_with("problem: ") && l.contains("pass_env")),
        "a warned entry is not a problem: {out:?}"
    );
}

/// `path` with `suffix` added to its file name.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

/// The files beside `db` whose name starts with `prefix`.
fn named(db: &Path, prefix: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(db.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(prefix))
        })
        .collect();
    found.sort();
    found
}

#[test] // spec: CORE-004 (ruling Q26, M1)
fn doctor_sets_leftover_side_files_aside_only_after_yes() {
    let env = TestEnv::with_label("Ünïcödé space");
    let db = env.env.suite_state_db();
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    let wal = beside(&db, "-wal");
    std::fs::write(&wal, b"an old write-ahead log").unwrap();

    let no = env.lil_with_stdin(&["doctor"], "n\n");
    assert_eq!(no.code, 1, "{no:?}");
    let lines = printed(&no);
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("problem: the suite state database")
                && l.contains("state.db-wal")),
        "{no:?}"
    );
    assert!(
        lines.contains(
            &"problem: workspace checks skipped — the leftover files must be set aside before the core starts"
        ),
        "{no:?}"
    );
    assert_eq!(std::fs::read(&wal).unwrap(), b"an old write-ahead log");
    assert!(!db.exists(), "no database was created");
    assert!(
        no.stderr
            .contains("Set them aside as state.db-wal.damaged-"),
        "the question names the real files: {no:?}"
    );
    assert!(!no.stderr.contains("<name>"), "{no:?}");
    assert!(no.stdout.contains("answer y to set them aside"), "{no:?}");

    let yes = env.lil_with_stdin(&["doctor"], YES);
    assert_eq!(yes.code, 0, "{yes:?}");
    assert!(!wal.exists(), "{yes:?}");
    let aside = named(&db, "state.db-wal.damaged-");
    assert_eq!(aside.len(), 1, "{aside:?}");
    assert_eq!(std::fs::read(&aside[0]).unwrap(), b"an old write-ahead log");
}

#[test] // spec: CORE-004 (ruling Q26, M3)
fn doctor_offers_nothing_while_a_core_runs() {
    let env = TestEnv::with_label("Ünïcödé space");
    // Ready: the core has opened the live database before the journal is put beside it.
    let _core = lil_testkit::CoreFixture::start_ready(&env);
    let db = env.env.suite_state_db();
    // A hot journal beside the live database: the doctor must not open it read-write, nor
    // move anything, while the core holds the files.
    let journal = beside(&db, "-journal");
    std::fs::write(
        &journal,
        [0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7, 0, 0],
    )
    .unwrap();
    let (db_before, journal_before) = (sha256_file(&db), sha256_file(&journal));

    let out = env.lil_with_stdin(&["doctor"], "y\ny\n");
    assert_eq!(out.code, 1, "{out:?}");
    assert!(
        out.stdout.contains("stop it first (lil core stop)"),
        "{out:?}"
    );
    assert!(!out.stderr.contains("[y/N]"), "nothing is offered: {out:?}");
    assert_eq!(sha256_file(&db), db_before);
    assert_eq!(sha256_file(&journal), journal_before);
    assert!(named(&db, "state.db.damaged-").is_empty());
}

#[test] // spec: CORE-004 (ruling Q26, M4)
fn hot_journal_recovery_then_set_aside_when_still_unusable() {
    let env = TestEnv::with_label("Ünïcödé space");
    let db = env.env.suite_state_db();
    // After SQLite rolls the journal back the database is still from a newer version.
    env.write_hot_journal_db(&db, 999);

    let out = env.lil_with_stdin(&["doctor"], YES);
    assert_eq!(out.code, 0, "{out:?}");
    let recover = out
        .stderr
        .find("Let SQLite finish its recovery? [y/N]")
        .unwrap_or_else(|| panic!("{out:?}"));
    let still = out
        .stderr
        .find("still can't be used")
        .unwrap_or_else(|| panic!("{out:?}"));
    let aside = out
        .stderr
        .find("Set it aside as state.db.damaged-")
        .unwrap_or_else(|| panic!("{out:?}"));
    assert!(recover < still && still < aside, "{out:?}");
    assert!(
        printed(&out).iter().any(|l| l.starts_with("fixed:")
            && l.contains("newer version")
            && l.contains("set aside as state.db.damaged-")),
        "{out:?}"
    );
    assert!(!db.exists(), "{out:?}");
    assert_eq!(named(&db, "state.db.damaged-").len(), 1);

    let status = env.lil(&["status"]);
    assert_eq!(status.code, 0, "{status:?}");
}

/// The two `warning:` lines after the suite database is set aside while `suite.toml` lists a
/// backup drive (Appendix L "`lil doctor`'s backup checks"), in this order.
const BACKUP_TIMES_SET_ASIDE: &str = "warning: LILITH no longer knows when it last backed up, so \
    it says there are no backups yet until your next one — any backups on your drives are still \
    there.";
const MARKS_SET_ASIDE: &str = "warning: a backup drive may be listed whose recovery sheet you \
    never got — if you have the recovery sheet for your backup drives, there is nothing to do. \
    If you don't, remove every backup drive in the Backups panel, then add them again: the \
    first one you add shows a new sheet. If LILITH says a drive already holds backups, add it \
    anyway. Backups made before that can't be opened without the old sheet, so back up again \
    afterwards.";

/// A backup drive's record appended to `suite.toml`. No volume holds it.
fn with_a_backup_drive(env: &TestEnv) {
    let file = env.env.suite_toml();
    let mut text = std::fs::read_to_string(&file).unwrap_or_default();
    text.push_str(
        "\n[backup.destinations.dst_0a1b2c3d]\nkind = \"drive\"\nlabel = \"BLUE\"\n\
         created = \"2026-12-01T10:00:00Z\"\nrepo_id = \"5f1e00aa\"\n\
         volume_guid = \"{aaaaaaaa-0000-0000-0000-000000000002}\"\nmarker = \"dst_0a1b2c3d\"\n\
         path = 'LILITH-Backups\\5f1e00aa'\n",
    );
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, text).unwrap();
}

/// The suite database set aside with a backup drive listed: the marks of drives whose sheet
/// wasn't known to be seen went with it, so the doctor says what to check, as a warning that
/// fails nothing. Not with no backup drive, not when the answer is no.
#[test] // spec: OPS-103, CORE-004
fn a_suite_set_aside_with_a_backup_drive_says_what_to_check() {
    // Set aside, a drive listed: the line, and the doctor still exits 0.
    let env = TestEnv::with_label("Ünïcödé space");
    with_a_backup_drive(&env);
    damaged_state_db(&env);
    let out = env.lil_with_stdin(&["doctor"], YES);
    assert_eq!(out.code, 0, "{out:?}");
    let lines = printed(&out);
    let fixed = lines
        .iter()
        .position(|l| l.starts_with("fixed:") && l.contains("set aside as state.db.damaged-"))
        .unwrap_or_else(|| panic!("{out:?}"));
    assert_eq!(
        lines.get(fixed + 1),
        Some(&BACKUP_TIMES_SET_ASIDE),
        "{out:?}"
    );
    assert_eq!(lines.get(fixed + 2), Some(&MARKS_SET_ASIDE), "{out:?}");

    // No backup drive: no line.
    let env = TestEnv::with_label("Ünïcödé space");
    damaged_state_db(&env);
    let out = env.lil_with_stdin(&["doctor"], YES);
    assert_eq!(out.code, 0, "{out:?}");
    assert!(!out.stdout.contains("recovery sheet"), "{out:?}");
    assert!(!out.stdout.contains("last backed up"), "{out:?}");

    // Answered no: nothing set aside, no line.
    let env = TestEnv::with_label("Ünïcödé space");
    with_a_backup_drive(&env);
    damaged_state_db(&env);
    let out = env.lil_with_stdin(&["doctor"], "n\n");
    assert_eq!(out.code, 1, "{out:?}");
    assert!(!out.stdout.contains("recovery sheet"), "{out:?}");
    assert!(!out.stdout.contains("last backed up"), "{out:?}");
}

/// A workspace database set aside, a backup drive listed: no line, since the marks are in the
/// suite database.
#[test] // spec: OPS-103, CORE-004
fn a_workspace_set_aside_says_nothing_of_backup_drives() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = env.make_workspace("Ünïcödé ws");
    env.register_workspace(&ws, true);
    with_a_backup_drive(&env);
    let db = env
        .env
        .workspace_local_dir(&ws)
        .expect("the workspace's local folder")
        .join("state.db");
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    std::fs::write(&db, vec![0xAB_u8; 4096]).unwrap();
    let out = env.lil_with_stdin(&["doctor"], YES);
    assert!(
        printed(&out)
            .iter()
            .any(|l| l.starts_with("fixed: the workspace state database")
                && l.contains("set aside as state.db.damaged-")),
        "{out:?}"
    );
    assert!(
        !out.stdout.contains("recovery sheet you never got"),
        "{out:?}"
    );
    assert!(!out.stdout.contains("last backed up"), "{out:?}");
}

/// A core started on `env` that waits at its start gate (its pipe claimed, its suite
/// `state.db` not yet opened) until [`release`] makes the gate's file; returned once it waits.
fn held_core(env: &TestEnv) -> (lil_testkit::KillOnDrop, PathBuf) {
    let gate = env.root().join("start-gate");
    let core = lil_testkit::CoreFixture::spawn_raw_with_env(
        env,
        &[("LIL_TEST_START_GATE", &gate.display().to_string())],
    );
    let reached = beside(&gate, ".reached");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !reached.exists() {
        assert!(
            std::time::Instant::now() < until,
            "the core never reached its start gate"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    (core, gate)
}

/// Lets a [`held_core`] go on starting, or a [`held_open`] go on opening.
fn release(gate: &Path) {
    std::fs::write(gate, b"").unwrap();
}

/// The first bytes of a rollback journal, as SQLite writes them while it creates a database.
const JOURNAL_START: [u8; 8] = [0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7];

/// A registered default workspace on `env` and the path of its `state.db` (its folder made).
fn default_workspace_db(env: &TestEnv) -> PathBuf {
    let ws = env.make_workspace("Ünïcödé ws");
    env.register_workspace(&ws, true);
    let db = env
        .env
        .workspace_local_dir(&ws)
        .expect("the workspace's local folder")
        .join("state.db");
    std::fs::create_dir_all(db.parent().unwrap()).unwrap();
    db
}

/// Waits until `path` exists; `what` names it in the failure.
fn wait_for_file(path: &Path, what: &str) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !path.exists() {
        assert!(std::time::Instant::now() < until, "{what}");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// A core started on `env` whose opens of a workspace wait at the open gate (the workspace's
/// locks held, its `state.db` not yet opened) until [`release`] makes the gate's file;
/// returned once the core's own open of the default workspace waits there.
fn held_open(env: &TestEnv) -> (lil_testkit::KillOnDrop, PathBuf) {
    let gate = env.root().join("open-gate");
    let core = lil_testkit::CoreFixture::spawn_raw_with_env(
        env,
        &[("LIL_TEST_OPEN_GATE", &gate.display().to_string())],
    );
    wait_for_file(
        &beside(&gate, ".reached"),
        "the core never reached its open gate",
    );
    (core, gate)
}

/// The stdout lines of `doctor` to its end.
fn all_lines(doctor: &mut lil_testkit::LilChild) -> Vec<String> {
    doctor
        .stdout_lines()
        .map(|l| l.trim_end_matches('\r').to_string())
        .collect()
}

/// A core that is still starting (here held before it opens the suite `state.db`, a first
/// start's rollback journal beside it) is waited for: `lil doctor` checks the database only
/// once the core has finished starting, and reports no crash.
#[test] // spec: CORE-004
fn doctor_waits_for_a_starting_core_before_it_checks_the_database() {
    let env = TestEnv::with_label("Ünïcödé space");
    let db = env.env.suite_state_db();
    let (_core, gate) = held_core(&env);
    // As SQLite leaves them while a first start creates the database.
    std::fs::write(&db, b"").unwrap();
    std::fs::write(beside(&db, "-journal"), JOURNAL_START).unwrap();
    let mut doctor = env.lil_spawn(&["--non-interactive", "doctor"]);
    // The core finishes its start: its journal goes as its database is made.
    std::fs::remove_file(beside(&db, "-journal")).unwrap();
    release(&gate);
    let first = doctor.stdout_lines().next().expect("a first line");
    assert_eq!(
        first,
        "ok: the suite state database is healthy",
        "{}",
        doctor.stderr_so_far()
    );
    drop(doctor);
}

/// A core that stops on a real leftover journal (it refuses a hot journal) leaves the doctor
/// to report the crash exactly as with no core.
#[test] // spec: CORE-004
fn doctor_reports_a_leftover_journal_a_starting_core_stopped_on() {
    let env = TestEnv::with_label("Ünïcödé space");
    let db = env.env.suite_state_db();
    env.write_hot_journal_db(&db, 1);
    let (core, gate) = held_core(&env);
    let mut doctor = env.lil_spawn(&["--non-interactive", "doctor"]);
    release(&gate);
    assert!(
        core.wait_exit(std::time::Duration::from_secs(60)).is_some(),
        "the core stops on the journal"
    );
    let first = doctor.stdout_lines().next().expect("a first line");
    assert_eq!(
        first,
        format!(
            "problem: the suite state database at {} was left mid-write by a crash — run lil \
             doctor interactively to let SQLite finish its recovery",
            db.display()
        ),
        "{}",
        doctor.stderr_so_far()
    );
    drop(doctor);
}

/// A core that starts while the set-aside question is on screen: after the `y`, nothing is set
/// aside, and the doctor says to stop the core first.
#[test] // spec: CORE-004
fn a_core_that_starts_while_the_question_is_asked_keeps_the_database() {
    let env = TestEnv::with_label("Ünïcödé space");
    let (db, before) = damaged_state_db(&env);
    let mut doctor = env.lil_spawn_answering(&["doctor"]);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !doctor
        .stderr_so_far()
        .contains("Set it aside as state.db.damaged-")
    {
        assert!(
            std::time::Instant::now() < until,
            "never asked: {}",
            doctor.stderr_so_far()
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let (_core, _gate) = held_core(&env);
    doctor.answer("y");
    let first = doctor.stdout_lines().next().expect("a first line");
    assert!(
        first.starts_with("problem: the suite state database")
            && first.ends_with("stop it first (lil core stop), then run lil doctor again"),
        "{first}"
    );
    assert_eq!(sha256_file(&db), before, "nothing was changed");
    assert!(set_aside_files(&db).is_empty());
    drop(doctor);
}

/// A core that never finishes starting doesn't hang the doctor: it ends with the client's words
/// for a core that doesn't answer, and says nothing about the database, the rollback journal
/// beside it included.
#[test] // spec: CORE-004
fn a_core_that_never_finishes_starting_ends_the_doctor() {
    let env = TestEnv::with_label("Ünïcödé space");
    let db = env.env.suite_state_db();
    let (_core, _gate) = held_core(&env);
    std::fs::write(&db, b"").unwrap();
    std::fs::write(beside(&db, "-journal"), JOURNAL_START).unwrap();
    let out = env.lil(&["--non-interactive", "doctor"]);
    assert_eq!(out.code, 2, "{out:?}");
    assert_eq!(
        out.stderr.trim_end(),
        "The LILITH core did not answer in time.",
        "{out:?}"
    );
    assert!(!out.stdout.contains("state database"), "{out:?}");
}

/// A workspace open still running (here held before it opens the workspace's `state.db`, a
/// first open's rollback journal beside it) is waited for: the doctor's read in the workspace
/// joins the open, and the database is checked again once the open is over: no crash.
#[test] // spec: CORE-004
fn doctor_waits_for_a_workspace_open_before_it_reports_a_crash() {
    let env = TestEnv::with_label("Ünïcödé space");
    let db = default_workspace_db(&env);
    std::fs::write(&db, b"").unwrap();
    std::fs::write(beside(&db, "-journal"), JOURNAL_START).unwrap();
    let (_core, gate) = held_open(&env);
    let mut doctor = env.lil_spawn(&["--non-interactive", "doctor"]);
    // The doctor's call has joined the held open, or the doctor ended without one.
    let joined = beside(&gate, ".joined");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !joined.exists() && doctor.wait(std::time::Duration::ZERO).is_none() {
        assert!(
            std::time::Instant::now() < until,
            "{}",
            doctor.stderr_so_far()
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // The open finishes: its journal goes as its database is made.
    std::fs::remove_file(beside(&db, "-journal")).unwrap();
    release(&gate);
    let lines = all_lines(&mut doctor);
    assert!(
        lines
            .iter()
            .any(|l| l == "ok: the workspace state database is healthy"),
        "{lines:?}\n{}",
        doctor.stderr_so_far()
    );
    assert!(!lines.iter().any(|l| l.contains("mid-write")), "{lines:?}");
}

/// A real leftover journal the core refuses when it opens the workspace: the doctor's read
/// gets the core's error, and the database, checked again, is reported as with no core.
#[test] // spec: CORE-004
fn doctor_reports_a_leftover_workspace_journal_the_core_refuses() {
    let env = TestEnv::with_label("Ünïcödé space");
    let db = default_workspace_db(&env);
    env.write_hot_journal_db(&db, 1);
    let (before, journal_before) = (sha256_file(&db), sha256_file(&beside(&db, "-journal")));
    let (_core, gate) = held_open(&env);
    release(&gate);
    let out = env.lil(&["--non-interactive", "doctor"]);
    assert_eq!(out.code, 1, "{out:?}");
    assert!(
        printed(&out).contains(
            &format!(
                "problem: the workspace state database at {} was left mid-write by a crash — \
                 run lil doctor interactively to let SQLite finish its recovery",
                db.display()
            )
            .as_str()
        ),
        "{out:?}"
    );
    assert_eq!(sha256_file(&db), before, "nothing was changed");
    assert_eq!(sha256_file(&beside(&db, "-journal")), journal_before);
}

/// A core that starts while the set-aside question of the workspace database is on screen:
/// after the `y`, nothing is set aside, and the doctor says to stop the core first.
#[test] // spec: CORE-004
fn a_core_that_starts_while_the_workspace_question_is_asked_keeps_its_database() {
    let env = TestEnv::with_label("Ünïcödé space");
    let db = default_workspace_db(&env);
    std::fs::write(&db, vec![0xAB_u8; 4096]).unwrap();
    let before = sha256_file(&db);
    let mut doctor = env.lil_spawn_answering(&["doctor"]);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !doctor
        .stderr_so_far()
        .contains("Set it aside as state.db.damaged-")
    {
        assert!(
            std::time::Instant::now() < until,
            "never asked: {}",
            doctor.stderr_so_far()
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let (_core, _gate) = held_core(&env);
    doctor.answer("y");
    let lines = all_lines(&mut doctor);
    assert!(
        lines
            .iter()
            .any(|l| l.starts_with("problem: the workspace state database")
                && l.ends_with("stop it first (lil core stop), then run lil doctor again")),
        "{lines:?}"
    );
    assert_eq!(sha256_file(&db), before, "nothing was changed");
    assert!(set_aside_files(&db).is_empty());
}

/// Waits until `doctor` has said `line` on stderr; its next look is due after 15 s.
fn said(doctor: &mut lil_testkit::LilChild, line: &str) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while !doctor.stderr_so_far().lines().any(|l| l == line) {
        let ended = doctor.wait(std::time::Duration::ZERO).is_some();
        assert!(
            !ended && std::time::Instant::now() < until,
            "never said {line:?} (ended: {ended}): {}",
            doctor.stderr_so_far()
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// A slow first open is waited for past the client's start limit (10 s), as long as the core
/// answers: the doctor says that it waits, says so again after 15 s, and goes on once the open is
/// over.
#[test] // spec: CORE-004, CORE-040
fn a_slow_workspace_open_is_waited_for() {
    let env = TestEnv::with_label("Ünïcödé space");
    let db = default_workspace_db(&env);
    std::fs::write(&db, b"").unwrap();
    std::fs::write(beside(&db, "-journal"), JOURNAL_START).unwrap();
    let (_core, gate) = held_open(&env);
    let mut doctor = env.lil_spawn(&["--non-interactive", "doctor"]);
    said(
        &mut doctor,
        "Still waiting for LILITH to open the workspace\u{2026}",
    );
    assert!(
        doctor
            .stderr_so_far()
            .starts_with("Waiting for LILITH to open the workspace\u{2026}"),
        "{}",
        doctor.stderr_so_far()
    );
    std::fs::remove_file(beside(&db, "-journal")).unwrap();
    release(&gate);
    let lines = all_lines(&mut doctor);
    assert!(
        lines
            .iter()
            .any(|l| l == "ok: the workspace state database is healthy"),
        "{lines:?}\n{}",
        doctor.stderr_so_far()
    );
}

/// A check held in the core (here by the open of its workspace) is waited for the same way,
/// alone and with every other.
#[test] // spec: CORE-040, QA-108
fn a_slow_check_is_waited_for() {
    let env = TestEnv::with_label("Ünïcödé space");
    default_workspace_db(&env);
    let (_core, gate) = held_open(&env);
    let mut whole = env.lil_spawn(&["--non-interactive", "doctor"]);
    let mut one = env.lil_spawn(&["doctor", "--check", "git.repository"]);
    for (doctor, first) in [
        (&mut whole, "Checking the workspace\u{2026}"),
        (&mut one, "Checking\u{2026}"),
    ] {
        said(doctor, "Still checking\u{2026}");
        let said = doctor.stderr_so_far();
        assert!(said.starts_with(first), "{said}");
    }
    release(&gate);
    let is_git = "ok: not a git repository; git checks skipped";
    let lines = all_lines(&mut whole);
    assert!(lines.iter().any(|l| l == is_git), "{lines:?}");
    assert_eq!(all_lines(&mut one), [is_git]);
}

/// A core that starts while the recovery question is on screen: after the `y`, SQLite's
/// recovery doesn't run (the database and its journal are byte for byte the same), and the
/// doctor says to stop the core first.
#[test] // spec: CORE-004
fn a_core_that_starts_while_the_recovery_question_is_asked_recovers_nothing() {
    let env = TestEnv::with_label("Ünïcödé space");
    let db = env.env.suite_state_db();
    env.write_hot_journal_db(&db, 1);
    let journal = beside(&db, "-journal");
    let (before, journal_before) = (sha256_file(&db), sha256_file(&journal));
    let mut doctor = env.lil_spawn_answering(&["doctor"]);
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !doctor
        .stderr_so_far()
        .contains("Let SQLite finish its recovery? [y/N]")
    {
        assert!(
            std::time::Instant::now() < until,
            "never asked: {}",
            doctor.stderr_so_far()
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let (_core, _gate) = held_core(&env);
    doctor.answer("y");
    let first = doctor.stdout_lines().next().expect("a first line");
    assert_eq!(
        first,
        format!(
            "problem: the suite state database at {} was left mid-write by a crash — a LILITH \
             core is running and holds it open; stop it first (lil core stop), then run lil \
             doctor again",
            db.display()
        ),
        "{}",
        doctor.stderr_so_far()
    );
    drop(doctor);
    assert_eq!(sha256_file(&db), before, "nothing was recovered");
    assert_eq!(sha256_file(&journal), journal_before);
}

/// A workspace database a running core's open holds locked reads as damaged; the doctor's
/// read in the workspace waits for that open, and the database, read again once it is over,
/// is healthy.
#[test] // spec: CORE-004
fn doctor_reads_a_workspace_database_locked_by_its_open_again_once_it_is_over() {
    let env = TestEnv::with_label("Ünïcödé space");
    let db = default_workspace_db(&env);
    std::fs::write(&db, b"").unwrap();
    let lock = env.lock_db(&db);
    let (_core, gate) = held_open(&env);
    let mut doctor = env.lil_spawn(&["--non-interactive", "doctor"]);
    // The doctor's call has joined the held open, or the doctor ended without one.
    let joined = beside(&gate, ".joined");
    let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while !joined.exists() && doctor.wait(std::time::Duration::ZERO).is_none() {
        assert!(
            std::time::Instant::now() < until,
            "{}",
            doctor.stderr_so_far()
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    // The open finishes: its lock goes.
    drop(lock);
    release(&gate);
    let lines = all_lines(&mut doctor);
    assert!(
        lines
            .iter()
            .any(|l| l == "ok: the workspace state database is healthy"),
        "{lines:?}\n{}",
        doctor.stderr_so_far()
    );
    assert!(!lines.iter().any(|l| l.contains("damaged")), "{lines:?}");
}

/// A program on the pipe that is not a trusted core doesn't end the doctor: once the wait for
/// a core has run out, it counts as running, and every later step runs as with no program
/// there (here with no default workspace, so with the same lines).
#[test] // spec: CORE-004, ARCH-027
fn an_untrusted_program_on_the_pipe_leaves_the_later_checks_running() {
    let env = TestEnv::with_label("Ünïcödé space");
    let without = env.lil(&["--non-interactive", "doctor"]);
    let pipe = lil_testkit::UntrustedPipe::hold(&env);
    let with = env.lil(&["--non-interactive", "doctor"]);
    drop(pipe);
    assert_eq!(with.code, without.code, "{with:?}\n{without:?}");
    assert_eq!(printed(&with), printed(&without), "{with:?}");
    assert!(
        printed(&with).contains(&"ok: no default workspace; workspace checks skipped"),
        "{with:?}"
    );
}

/// Asserts that the client, never starting a core, can't open `env`'s core pipe: access
/// denied ([`lil_client::ClientError::Io`]).
fn assert_access_denied(env: &TestEnv) {
    let mut cfg = lil_client::ClientConfig::for_env(env.env.clone(), lil_protocol::CallerKind::Cli)
        .expect("a client configuration");
    cfg.start = lil_client::StartPolicy::NoStart;
    match lil_client::blocking::BlockingClient::connect(&cfg) {
        Err(lil_client::ClientError::Io(e)) => assert_eq!(e.raw_os_error(), Some(5), "{e}"),
        other => panic!("expected access denied, got {:?}", other.map(drop)),
    }
}

/// A pipe that is there but can't be opened (access denied) doesn't end the doctor: once the
/// wait for a core has run out, it counts as running, and every later step runs as with no
/// pipe there (here with no default workspace, so with the same lines).
#[test] // spec: CORE-004
fn a_pipe_that_cannot_be_opened_leaves_the_later_checks_running() {
    let env = TestEnv::with_label("Ünïcödé space");
    let without = env.lil(&["--non-interactive", "doctor"]);
    let pipe = lil_testkit::DeniedPipe::hold(&env);
    assert_access_denied(&env);
    let with = env.lil(&["--non-interactive", "doctor"]);
    drop(pipe);
    assert_eq!(with.code, without.code, "{with:?}\n{without:?}");
    assert_eq!(printed(&with), printed(&without), "{with:?}");
}

/// With a default workspace, the same pipe ends the doctor at step 3, whose connect says what is
/// wrong in the client's own words, never that the core didn't answer in time.
#[test] // spec: CORE-004
fn a_pipe_that_cannot_be_opened_ends_the_workspace_step_with_its_own_words() {
    let env = TestEnv::with_label("Ünïcödé space");
    let ws = env.make_workspace("Ünïcödé ws");
    env.register_workspace(&ws, true);
    let pipe = lil_testkit::DeniedPipe::hold(&env);
    let out = env.lil(&["--non-interactive", "doctor"]);
    drop(pipe);
    assert_eq!(out.code, 2, "{out:?}");
    assert_eq!(
        out.stderr.trim_end(),
        std::io::Error::from_raw_os_error(5).to_string(),
        "{out:?}"
    );
    assert!(
        printed(&out)
            .iter()
            .any(|l| l.starts_with("ok: default workspace: ")),
        "the steps before 3 ran: {out:?}"
    );
}
