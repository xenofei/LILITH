//! The shell's QML against a real test-channel core, through the UI's own paths: runs
//! `apps/lil-ui-kit/tests/tst_real_core.qml` in the QML test runner, which CMake builds. CTest
//! runs it as `tst_real_core` (label `qml`):
//! `cargo test --locked -p lil_qt --test qml_real_core -- --ignored`, with `LIL_QML_RUNNER` naming
//! the runner, `LIL_QML_REAL_CORE_TEST` the QML file and the Qt pair's `bin` on `PATH`. Without
//! them there is nothing to run, so the test is ignored by default.
//!
//! A real core grants `ui:image` only to `lil-image.exe` in the folder of its own executable
//! (ARCH-045, ARCH-046). So the launcher copies the test binaries' `lil-core.exe` and `lil.exe`
//! and the runner, named `lil-image.exe`, into a fresh folder, registers two workspaces on a fresh
//! test channel (the first the default), and runs the copy there with `LIL_QML_REAL_CORE=1`: its
//! `Core` connects as lil-image's does and starts that folder's core. Afterwards the channel's core
//! is stopped and the folder removed.
//!
//! `LIL_QML_REAL_CORE_BACKUPS_TEST` names a second file, `tst_real_core_backups.qml`, run the same
//! way on a channel of its own: the real Backups panel adds a drive and its recovery sheet is
//! acknowledged to the real core (Appendix L "The recovery sheet"). That channel's core sees a
//! folder of the test's as its only volume (`LIL_TEST_FAKE_VOLUMES`), runs the stand-in
//! `lil-test-restic` as restic (`LIL_TEST_RESTIC_EXE`, scripted by `LIL_TEST_RESTIC_SCRIPT`) and
//! keeps the password in a test channel's in-memory store: nothing reaches a real drive, restic,
//! Credential Manager, Task Scheduler or a real `suite.toml` (OPS-090).
//!
//! `LIL_QML_REAL_CORE_GENERATE_TEST` names a third, `tst_real_core_generate.qml`, again on a
//! channel of its own: the real Generate panel asks for pictures. That channel's ComfyUI is
//! lil-testkit's stand-in, in this process on a port the system picked (`qml_real_core/pictures.rs`).

#[path = "qml_real_core/pictures.rs"]
mod pictures;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use lil_testkit::{TestEnv, ensure_built};
use pictures::Pictures;
use serde_json::json;

fn var(name: &str) -> PathBuf {
    PathBuf::from(
        std::env::var_os(name)
            .unwrap_or_else(|| panic!("{name} isn't set (CTest's tst_real_core sets it)")),
    )
}

#[test] // spec: APP-006, ARCH-030, ARCH-090, ARCH-100, APP-034
#[ignore = "CTest's tst_real_core runs it: it needs the QML test runner that CMake builds"]
fn the_shell_s_workspace_paths_against_a_real_core() {
    let env = TestEnv::new();
    let a = env.make_workspace("a");
    let b = env.make_workspace("b");
    env.register_workspace(&a, true);
    env.register_workspace(&b, false);
    // Canonical, as the core lists them: TEMP can be an 8.3 short path (GitHub's runners), and the
    // QML compares the paths as text.
    run_real_core(
        "LIL_QML_REAL_CORE_TEST",
        &env,
        &[
            (
                "LIL_QML_WS_A".into(),
                std::fs::canonicalize(&a).expect("canonical a").into(),
            ),
            (
                "LIL_QML_WS_B".into(),
                std::fs::canonicalize(&b).expect("canonical b").into(),
            ),
        ],
        || {},
    );
}

/// The real Backups panel against a real test-channel core: it adds a folder of the test's as a
/// backup drive, approved through the app's own `app/confirmation.answer`, and once its recovery
/// sheet is drawn the core hears `backup/sheet_shown` and lists the drive; not drawn (the panel
/// hidden), the drive isn't listed (`tst_real_core_backups.qml`). The core's log then says the
/// drive was added and its sheet heard, and never that its sheet went unacknowledged.
#[test] // spec: OPS-050
#[ignore = "CTest's tst_real_core runs it: it needs the QML test runner that CMake builds"]
fn the_backups_panel_acknowledges_its_sheet_to_a_real_core() {
    let env = TestEnv::new();
    let ws = env.make_workspace("w");
    env.register_workspace(&ws, true);
    let drive = env.root().join("drives").join("BLUE");
    std::fs::create_dir_all(&drive).expect("the drive's folder");
    let volumes = env.root().join("volumes.json");
    let volume = json!([{"guid": "{aaaaaaaa-0000-0000-0000-000000000001}", "label": "BLUE",
                         "root": drive, "kind": "removable", "disk": 11}]);
    std::fs::write(&volumes, volume.to_string()).expect("volumes.json");
    let script = env.root().join("restic-script.json");
    let row = |args: &[&str], stdout: &[String]| json!({"args_contain": args, "stdout": stdout, "exit": 0});
    let init = json!({"message_type": "initialized", "id": "5f1e00aa", "repository": "x"});
    let rows = json!([
        row(&["init"], &[init.to_string()]),
        row(&["unlock"], &[]),
        row(&["snapshots"], &["[]".to_string()]),
    ]);
    std::fs::write(&script, rows.to_string()).expect("restic-script.json");
    let path = |p: &Path| OsString::from(p);
    run_real_core(
        "LIL_QML_REAL_CORE_BACKUPS_TEST",
        &env,
        &[
            ("LIL_TEST_FAKE_VOLUMES".into(), path(&volumes)),
            (
                "LIL_TEST_RESTIC_EXE".into(),
                path(&ensure_built().test_restic),
            ),
            ("LIL_TEST_RESTIC_SCRIPT".into(), path(&script)),
            (
                "LIL_TEST_RESTIC_LOG".into(),
                path(&env.root().join("restic-calls.jsonl")),
            ),
        ],
        || {},
    );
    // The core's own account, from its log files.
    let mut log = String::new();
    for entry in std::fs::read_dir(env.env.logs_dir()).expect("the core's logs") {
        let entry = entry.expect("a log file");
        log.push_str(&std::fs::read_to_string(entry.path()).unwrap_or_default());
    }
    assert!(
        log.contains("a backup drive was added"),
        "the core added the drive:\n{log}"
    );
    assert!(
        log.contains("a new backup drive's recovery sheet is on screen: the add stands"),
        "the core heard backup/sheet_shown:\n{log}"
    );
    for never in [
        "recovery sheet was never acknowledged",
        "recovery sheet never reached",
        "recovery sheet would never be seen",
        "backup/sheet_shown refused",
        "acknowledged too late",
    ] {
        assert!(!log.contains(never), "{never}:\n{log}");
    }
}

/// The real Generate panel against a real test-channel core and the stand-in for ComfyUI: requests
/// that end, a new round, a cancel, a missing model file and a finish, and the core's answers beside the
/// shapes the kit's other tests use (`tst_real_core_generate.qml`).
#[test] // spec: IMG-142, IMG-099
#[ignore = "CTest's tst_real_core runs it: it needs the QML test runner that CMake builds"]
fn the_generate_panel_draws_with_a_real_core() {
    let env = TestEnv::new();
    let ws = env.make_workspace("w");
    let pictures = Pictures::new(&env, &ws);
    env.register_workspace(&ws, true);
    run_real_core(
        "LIL_QML_REAL_CORE_GENERATE_TEST",
        &env,
        &[
            ("LIL_QML_COMFY".into(), pictures.root().into()),
            ("LIL_QML_COMFY_ASK".into(), pictures.asked().into()),
        ],
        || pictures.answer(),
    );
    assert_eq!(pictures.prompts().len(), 7, "one prompt for each request");
}

/// Runs the QML file `qml_var` names in the runner, copied as `lil-image.exe` beside the test
/// binaries' `lil-core.exe` and `lil.exe`, on `env`'s channel with `vars` besides, calling
/// `meanwhile` again and again till it ends; then stops the channel's core. Fails unless the runner
/// ends well with 0 failed.
fn run_real_core(
    qml_var: &str,
    env: &TestEnv,
    vars: &[(OsString, OsString)],
    meanwhile: impl Fn(),
) {
    let runner = var("LIL_QML_RUNNER");
    let qml = var(qml_var);
    let folder = tempfile::Builder::new()
        .prefix("lil-qml-real-core-")
        .tempdir()
        .expect("a folder for the copies");
    let bins = ensure_built();
    std::fs::copy(&bins.lil_core, folder.path().join("lil-core.exe")).expect("copy lil-core.exe");
    std::fs::copy(&bins.lil, folder.path().join("lil.exe")).expect("copy lil.exe");
    let app = folder.path().join("lil-image.exe");
    std::fs::copy(&runner, &app).expect("copy the runner as lil-image.exe");
    // The offscreen platform's 1280 x 800 screen, read from the working folder.
    let screen = qml.with_file_name("offscreen-screen.json");
    std::fs::copy(&screen, folder.path().join("offscreen-screen.json"))
        .expect("copy offscreen-screen.json");
    // The runner's own folder (KDDockWidgets' DLL and the shim's) goes first on PATH.
    let runner_dir = runner.parent().expect("the runner's folder").to_path_buf();
    let mut path =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect::<Vec<_>>();
    path.insert(0, runner_dir);
    let path = std::env::join_paths(path).expect("PATH");

    let out = folder.path().join("runner.out");
    let mut cmd = Command::new(&app);
    cmd.arg("-input")
        .arg(&qml)
        .current_dir(folder.path())
        .envs(env.child_env())
        .env("PATH", path)
        .env("LIL_QML_REAL_CORE", "1")
        .env("LIL_QML_LIL", folder.path().join("lil.exe"))
        .envs(vars.iter().cloned())
        .env(
            "QT_QPA_PLATFORM",
            "offscreen:configfile=offscreen-screen.json",
        )
        .env("QT_FORCE_STDERR_LOGGING", "1")
        .stdin(Stdio::null())
        .stdout(std::fs::File::create(&out).expect("runner.out"))
        .stderr(std::fs::File::create(folder.path().join("runner.err")).expect("runner.err"));
    let mut child = cmd.spawn().expect("start the runner");
    let deadline = Instant::now() + Duration::from_secs(400);
    let status = loop {
        if let Some(status) = child.try_wait().expect("the runner's status") {
            break Some(status);
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            break None;
        }
        meanwhile();
        std::thread::sleep(Duration::from_millis(100));
    };
    let read = |name: &str| std::fs::read_to_string(folder.path().join(name)).unwrap_or_default();
    let (stdout, stderr) = (read("runner.out"), read("runner.err"));
    println!("--- the runner's stdout\n{stdout}\n--- its stderr\n{stderr}");

    // The channel's core, started by the app's session: stopped through the channel's own `lil`.
    let stop = Command::new(folder.path().join("lil.exe"))
        .args(["--no-start", "core", "stop"])
        .current_dir(env.root())
        .envs(env.child_env())
        .output();
    if let Ok(stop) = &stop {
        println!("lil --no-start core stop: {:?}", stop.status.code());
    }
    std::thread::sleep(Duration::from_millis(500));

    assert!(
        status.is_some_and(|s| s.success()),
        "{} ended {status:?} (see its output above)",
        qml.display()
    );
    assert!(
        stdout.contains("Totals: ") && stdout.contains(" 0 failed"),
        "{}'s totals (see its output above)",
        qml.display()
    );
    // A scanner may still hold a copy for a moment.
    for _ in 0..50 {
        if std::fs::remove_dir_all(folder.path()).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
