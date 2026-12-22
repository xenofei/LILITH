//! `lil backup` against the real `lil` and `lil-core` (OPS-050, OPS-078; Appendix L "`lil
//! backup`", "The password").
//!
//! `password-command` is run the way a script or an agent would run it, with stdout piped: with
//! no core it starts none, and with a core it is refused, since its parent is this test and not
//! a restic the core started. Either way it prints nothing, on either stream, and exits 2.
//!
//! `status`, `run` and `list` run end to end against a test core whose backup drives are fake
//! volumes, folders under the test's own folder (`LIL_TEST_FAKE_VOLUMES`), and whose restic is
//! the stand-in `lil-test-restic` (`LIL_TEST_RESTIC_EXE`) with a script per test. The drives
//! are added as the Backups panel adds them, by the `ui:test` app with its confirmation
//! approved, and the password is in the test core's in-memory store. No test reaches a real
//! drive, restic or Credential Manager (OPS-090). Only Ctrl+C, which a test can't send to `lil`
//! here, is left to the unit tests of `user::backup`, against a scripted core.

use std::path::{Path, PathBuf};

use lil_testkit::files::write_file;
use lil_testkit::{CoreFixture, LilOutput, TestApp, TestEnv, ensure_built};
use serde_json::{Value, json};

const DST: &str = "dst_0123abcd";

/// Raw records: the first destination in `suite.toml`'s order, though its id sorts after the
/// second's.
const BLUE: &str = "dst_bbbb0002";
const RED: &str = "dst_aaaa0001";

const NO_DESTINATION: &str = "There is no backup drive yet. Add one in the Backups panel.";
const UNKNOWN_ID: &str = "No backup drive here has that id.";

/// The phases' words (Appendix L "Words").
const PHASES: [&str; 5] = [
    "Getting ready",
    "Backing up files",
    "Catching files that changed",
    "Removing old backups",
    "Checking the backups",
];

/// A registered default workspace, and the two drive records BLUE then RED appended to
/// `suite.toml` as text, so the file's order is kept. No volume holds them.
fn with_two_records(env: &TestEnv) {
    let ws = env.make_workspace("w");
    env.register_workspace(&ws, true);
    let file = env.env.suite_toml();
    let mut text = std::fs::read_to_string(&file).unwrap();
    for (id, label, guid) in [
        (BLUE, "BLUE", "{aaaaaaaa-0000-0000-0000-000000000002}"),
        (RED, "RED", "{aaaaaaaa-0000-0000-0000-000000000001}"),
    ] {
        text.push_str(&format!(
            "\n[backup.destinations.{id}]\nkind = \"drive\"\nlabel = \"{label}\"\n\
             created = \"2026-12-01T10:00:00Z\"\nrepo_id = \"5f1e00aa\"\n\
             volume_guid = \"{guid}\"\nmarker = \"{id}\"\npath = 'LILITH-Backups\\5f1e00aa'\n"
        ));
    }
    write_file(&file, text.as_bytes());
}

/// Whether `line` is a phase line, `<label>: <a phase's words>`.
fn is_phase(line: &str) -> bool {
    line.split_once(": ")
        .is_some_and(|(_, phase)| PHASES.contains(&phase))
}

/// The lines of `stdout` that aren't a phase. (A phase may go unprinted: `lil` prints the phase
/// the job is in each time it hears of a change, and a short phase can pass between two.)
fn outcome_lines(stdout: &str) -> Vec<&str> {
    stdout.lines().filter(|l| !is_phase(l)).collect()
}

/// `stdout`'s phase lines are those of `drives`, in turn, each drive's ending with its outcome
/// line, and each drive's phases in [`PHASES`]' order: no phase after a later one. A phase may
/// be missing (see [`outcome_lines`]).
fn assert_phases_in_order(stdout: &str, drives: &[&str]) {
    let mut drives = drives.iter();
    let mut drive = drives.next().copied();
    let mut last = 0;
    for line in stdout.lines() {
        if !is_phase(line) {
            drive = drives.next().copied();
            last = 0;
            continue;
        }
        let (label, phase) = line.split_once(": ").unwrap();
        assert_eq!(Some(label), drive, "{stdout}");
        let at = PHASES.iter().position(|p| *p == phase).unwrap();
        assert!(at >= last, "{phase} after a later phase: {stdout}");
        last = at;
    }
}

// ---------------------------------------------------------------------------------------------
// Fake drives and the stand-in restic.
// ---------------------------------------------------------------------------------------------

fn row(args: &[&str], stdout: &[String], exit: i32) -> Value {
    json!({"args_contain": args, "stdout": stdout, "exit": exit})
}

fn summary(id: &str, added: u64) -> String {
    json!({"message_type": "summary", "snapshot_id": id, "data_added": added}).to_string()
}

/// `init` gives each drive its own repository id, once; then `front`; then every other call
/// succeeds, a run's two passes adding 512 bytes and 1 KiB: 1.5 KiB in all.
fn script(front: &[Value]) -> Value {
    let init = |id: &str| {
        let mut r = row(
            &["init"],
            &[json!({"message_type": "initialized", "id": id, "repository": "x"}).to_string()],
            0,
        );
        r["times"] = json!(1);
        r
    };
    let mut rows = vec![init("5f1e00aa"), init("5f1e00bb")];
    rows.extend_from_slice(front);
    rows.extend([
        row(&["backup", "--parent"], &[summary("2222bbbb", 1024)], 0),
        row(&["backup"], &[summary("1111aaaa", 512)], 0),
        row(&["forget"], &[], 0),
        row(&["prune"], &[], 0),
        row(&["check"], &[], 0),
        row(&["unlock"], &[], 0),
        row(&["snapshots"], &["[]".to_string()], 0),
    ]);
    Value::Array(rows)
}

/// The fake volumes file's entry of drive `n` (from 1), labelled `label`, mounted at `root`.
fn volume(n: usize, label: &str, root: &Path) -> Value {
    json!({"guid": guid(n), "label": label, "root": root, "kind": "removable", "disk": 10 + n})
}

fn guid(n: usize) -> String {
    format!("{{aaaaaaaa-0000-0000-0000-00000000000{n}}}")
}

/// A test core with fake drives plugged in and added as backup drives.
struct Drives {
    /// Dropped first: the core stops before its test's folder goes. `None` only between
    /// [`Drives::kill_core`] and [`Drives::start_core`].
    core: Option<CoreFixture>,
    env: TestEnv,
    ws: PathBuf,
    volumes: PathBuf,
    script: PathBuf,
    /// The destination ids, in the order of the labels.
    ids: Vec<String>,
}

impl Drives {
    /// Drives labelled `labels`, added in that order; the stand-in's script is `script(front)`.
    fn new(labels: &[&str], front: &[Value]) -> Drives {
        let mut d = Drives::plugged(labels, front, &[]);
        let mut app = d.app();
        d.ids = (1..=labels.len())
            .map(|n| {
                let added = approved(
                    &mut app,
                    "backup.destination_add",
                    json!({"kind": "drive", "volume_guid": guid(n)}),
                    &format!("add-{n}"),
                );
                assert_eq!(added["status"], "ok", "{added}");
                added["structured"]["destination"]["id"]
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect();
        d
    }

    /// A `ui:test` app that shares `backups.v1`, so it can acknowledge a recovery sheet.
    fn app(&self) -> TestApp {
        let mut caps = lil_testkit::TEST_APP_CAPABILITIES.to_vec();
        caps.push(lil_protocol::backup::BACKUPS_CAPABILITY);
        TestApp::start_with_capabilities(&self.env, Some(&self.ws), &[], &caps)
    }

    /// Drives labelled `labels`, connected and none added yet, on a core started with `extra`
    /// besides the stand-ins' variables.
    fn plugged(labels: &[&str], front: &[Value], extra: &[(&str, &str)]) -> Drives {
        let env = TestEnv::new();
        let ws = env.make_workspace("w");
        env.register_workspace(&ws, true);
        let (volumes, script_file, log) = (
            env.root().join("volumes.json"),
            env.root().join("restic-script.json"),
            env.root().join("restic-calls.jsonl"),
        );
        let rows: Vec<Value> = labels
            .iter()
            .enumerate()
            .map(|(i, label)| {
                let root = env.root().join("drives").join(label);
                std::fs::create_dir_all(&root).unwrap();
                volume(i + 1, label, &root)
            })
            .collect();
        write_file(&volumes, Value::Array(rows).to_string().as_bytes());
        write_file(&script_file, script(front).to_string().as_bytes());
        let (volumes_var, restic, script_var, log_var) = (
            volumes.display().to_string(),
            ensure_built().test_restic.display().to_string(),
            script_file.display().to_string(),
            log.display().to_string(),
        );
        let mut vars = vec![
            ("LIL_TEST_FAKE_VOLUMES", volumes_var.as_str()),
            ("LIL_TEST_RESTIC_EXE", restic.as_str()),
            ("LIL_TEST_RESTIC_SCRIPT", script_var.as_str()),
            ("LIL_TEST_RESTIC_LOG", log_var.as_str()),
        ];
        vars.extend_from_slice(extra);
        let core = CoreFixture::start_with_env(&env, &vars);
        Drives {
            core: Some(core),
            env,
            ws,
            volumes,
            script: script_file,
            ids: Vec::new(),
        }
    }

    /// The stand-in's script from now on: `script(front)`, the `init` rows used up already.
    fn script(&self, front: &[Value]) {
        write_file(&self.script, script(front).to_string().as_bytes());
    }

    /// Unplugs every drive.
    fn unplug_all(&self) {
        write_file(&self.volumes, b"[]");
    }

    /// Plugs the drives `labels` back in, as [`Drives::plugged`] connected them.
    fn plug_back(&self, labels: &[&str]) {
        let rows: Vec<Value> = labels
            .iter()
            .enumerate()
            .map(|(i, label)| volume(i + 1, label, &self.env.root().join("drives").join(label)))
            .collect();
        write_file(&self.volumes, Value::Array(rows).to_string().as_bytes());
    }

    /// Kills the core, as a crash would stop it: an add it holds is neither kept nor undone.
    fn kill_core(&mut self) {
        self.core.take().expect("a core runs").kill();
    }

    /// Starts a core again, with the stand-ins' variables alone.
    fn start_core(&mut self) {
        assert!(self.core.is_none());
        let log = self.env.root().join("restic-calls.jsonl");
        let (volumes, restic, script, log) = (
            self.volumes.display().to_string(),
            ensure_built().test_restic.display().to_string(),
            self.script.display().to_string(),
            log.display().to_string(),
        );
        self.core = Some(CoreFixture::start_with_env(
            &self.env,
            &[
                ("LIL_TEST_FAKE_VOLUMES", volumes.as_str()),
                ("LIL_TEST_RESTIC_EXE", restic.as_str()),
                ("LIL_TEST_RESTIC_SCRIPT", script.as_str()),
                ("LIL_TEST_RESTIC_LOG", log.as_str()),
            ],
        ));
    }
}

/// `name` called by `app` with `args` under `key`, its confirmation approved: the answer. An
/// add's recovery sheet is acknowledged (`backup/sheet_shown`), so the add stands.
fn approved(app: &mut TestApp, name: &str, args: Value, key: &str) -> Value {
    let first = app.tool(name, args.clone(), Some(key));
    assert_eq!(first["status"], "pending_confirmation", "{first}");
    approve(app, &first);
    let answer = app.tool(name, args, Some(key));
    if answer["structured"]["recovery_sheet"].is_object() {
        let shown = app.call(
            "backup/sheet_shown",
            json!({"destination": answer["structured"]["destination"]["id"]}),
        );
        assert_eq!(shown["result"]["status"], "ok", "{shown}");
    }
    answer
}

/// `app` approves the confirmation `pending` asks for.
fn approve(app: &mut TestApp, pending: &Value) {
    let id = pending["confirmation_id"].as_str().unwrap().to_string();
    let answered = app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
}

/// `lil call backup.destination_add` of drive 1 under `key`, its confirmation approved by an
/// app: what the second `lil call` printed, and the app.
fn cli_add(d: &Drives, key: &str) -> (LilOutput, TestApp) {
    let mut app = d.app();
    let args = json!({"kind": "drive", "volume_guid": guid(1)}).to_string();
    let call = || {
        d.env.lil(&[
            "call",
            "backup.destination_add",
            &args,
            "--idempotency-key",
            key,
        ])
    };
    let first = call();
    assert_eq!(first.code, 4, "pending: {first:?}");
    approve(&mut app, &serde_json::from_str(&first.stdout).unwrap());
    (call(), app)
}

/// The destinations `app` lists.
fn listed(app: &mut TestApp) -> Value {
    app.tool("backup.destinations", json!({}), None)["structured"]["destinations"].clone()
}

/// `lil call` prints the add's answer with its recovery sheet, then acknowledges it: the add
/// stands once `lil` has exited, its drive listed, and nothing on stderr.
#[test] // spec: OPS-050
fn lil_call_acknowledges_the_sheet_it_printed() {
    let d = Drives::plugged(&["BLUE"], &[], &[]);
    let (out, mut app) = cli_add(&d, "cli-add-1");
    assert_eq!(out.code, 0, "{out:?}");
    let lines: Vec<&str> = out.stderr.lines().collect();
    assert_eq!(
        lines,
        [
            "This sheet counts only once LILITH says below that BLUE was added.",
            "Added BLUE as a backup drive.",
        ],
        "{out:?}"
    );
    for line in lines {
        lil_testkit::owner_words::assert_owner_words("lil call's sheet lines", line);
    }
    let printed: Value = serde_json::from_str(&out.stdout).unwrap();
    assert!(
        printed["structured"]["recovery_sheet"].is_object(),
        "{printed}"
    );
    let id = printed["structured"]["destination"]["id"].clone();
    let now = listed(&mut app);
    assert_eq!(now[0]["id"], id, "listed at once: {now}");
    assert_ne!(now[0]["checking"], json!(true), "{now}");
}

/// When the core refuses `lil call`'s acknowledgement (here the fail point makes it count as
/// late), the drive wasn't added: `lil` says so on stderr, then to throw the sheet away, and
/// exits 1; the add is undone.
#[test] // spec: OPS-050
fn a_refused_acknowledgement_says_the_drive_wasnt_added() {
    let d = Drives::plugged(
        &["BLUE"],
        &[],
        &[("LIL_TEST_FAILPOINTS", "backup.sheet_late=io")],
    );
    let (out, mut app) = cli_add(&d, "cli-add-1");
    assert_eq!(out.code, 1, "{out:?}");
    let printed: Value = serde_json::from_str(&out.stdout).unwrap();
    assert!(
        printed["structured"]["recovery_sheet"].is_object(),
        "printed first: {printed}"
    );
    let lines: Vec<&str> = out.stderr.lines().collect();
    assert_eq!(
        lines,
        [
            "This sheet counts only once LILITH says below that BLUE was added.",
            "LILITH didn't hear back in time, so BLUE wasn't added. Add it again.",
            "Throw away the sheet above.",
        ],
        "{out:?}"
    );
    for line in lines {
        lil_testkit::owner_words::assert_owner_words("lil call's refused acknowledgement", line);
    }
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    while listed(&mut app) != json!([]) {
        assert!(std::time::Instant::now() < deadline, "the add is undone");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// When `lil call`'s acknowledgement gets no answer (here the core took it, then closed the
/// connection instead of answering), the core may have heard it: `lil` asks on a new
/// connection whether the add stood (`backup/add_state`), and it did: "Added", exit 0, and
/// never that the drive wasn't added, nor to throw the sheet away. The drive is listed.
#[test] // spec: OPS-050
fn an_unanswered_acknowledgement_that_was_heard_says_added() {
    let d = Drives::plugged(
        &["BLUE"],
        &[],
        &[("LIL_TEST_FAILPOINTS", "backup.sheet_answer_lost=io")],
    );
    let (out, mut app) = cli_add(&d, "cli-add-1");
    assert_eq!(out.code, 0, "{out:?}");
    let printed: Value = serde_json::from_str(&out.stdout).unwrap();
    assert!(
        printed["structured"]["recovery_sheet"].is_object(),
        "{printed}"
    );
    let lines: Vec<&str> = out.stderr.lines().collect();
    assert_eq!(
        lines,
        [
            "This sheet counts only once LILITH says below that BLUE was added.",
            "Added BLUE as a backup drive.",
        ],
        "{out:?}"
    );
    let id = printed["structured"]["destination"]["id"].clone();
    let now = listed(&mut app);
    assert_eq!(now[0]["id"], id, "the add stood: {now}");
    assert_ne!(now[0]["checking"], json!(true), "{now}");
}

/// When the acknowledgement is lost before the core weighs it (the connection closes
/// instead), the add's wait ends as for a caller that left and the add is undone: `lil` asks
/// on a new connection, reads `undone`, says the drive wasn't added and to throw the sheet
/// away, and exits 1. Nothing is listed.
#[test] // spec: OPS-050
fn an_unanswered_acknowledgement_that_was_lost_says_not_added() {
    let d = Drives::plugged(
        &["BLUE"],
        &[],
        &[("LIL_TEST_FAILPOINTS", "backup.sheet_request_lost=io")],
    );
    let (out, mut app) = cli_add(&d, "cli-add-1");
    assert_eq!(out.code, 1, "{out:?}");
    let lines: Vec<&str> = out.stderr.lines().collect();
    assert_eq!(
        lines,
        [
            "This sheet counts only once LILITH says below that BLUE was added.",
            "LILITH didn't hear back in time, so BLUE wasn't added. Add it again.",
            "Throw away the sheet above.",
        ],
        "{out:?}"
    );
    for line in lines {
        lil_testkit::owner_words::assert_owner_words("lil call's undone add", line);
    }
    assert_eq!(listed(&mut app), json!([]));
}

/// The lines of the test cores' logs that name a backup drive, for a failure's message.
fn core_log(env: &TestEnv) -> String {
    let mut out = String::new();
    for entry in std::fs::read_dir(env.env.logs_dir())
        .into_iter()
        .flatten()
        .flatten()
    {
        let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
        for line in text.lines().filter(|l| l.contains("backup")) {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// The core holds the add (`backup.before_delivery_wait`) and loses the acknowledgement before
/// it weighs it, so the add stays `waiting`: `lil` asks till its wait ends (shortened on this
/// test channel with `LIL_TEST_SETTLE_SECS`), says it couldn't confirm the add and to keep
/// the sheet, and exits 1, never that the drive wasn't added.
#[test] // spec: OPS-050
fn an_add_still_undecided_when_lil_stops_asking_says_unconfirmed() {
    let d = Drives::plugged(
        &["BLUE"],
        &[],
        &[(
            "LIL_TEST_FAILPOINTS",
            "backup.sheet_request_lost=io,backup.before_delivery_wait=io",
        )],
    );
    let mut app = d.app();
    let args = json!({"kind": "drive", "volume_guid": guid(1)}).to_string();
    let call = [
        "call",
        "backup.destination_add",
        &args,
        "--idempotency-key",
        "k1",
    ];
    let first = d.env.lil(&call);
    assert_eq!(first.code, 4, "pending: {first:?}");
    approve(&mut app, &serde_json::from_str(&first.stdout).unwrap());
    let root = d.env.root().to_path_buf();
    let out = d
        .env
        .lil_in_with(&root, &call, &[("LIL_TEST_SETTLE_SECS", "3".into())], None);
    assert_eq!(out.code, 1, "{out:?}");
    let lines: Vec<&str> = out.stderr.lines().collect();
    assert_eq!(
        lines,
        [
            "This sheet counts only once LILITH says below that BLUE was added.",
            "LILITH couldn't confirm that BLUE was added. Keep the sheet above until `lil backup \
             status` lists it.",
        ],
        "{out:?}"
    );
    for line in lines {
        lil_testkit::owner_words::assert_owner_words("lil call's unconfirmed add", line);
    }
    let printed: Value = serde_json::from_str(&out.stdout).unwrap();
    let id = printed["structured"]["destination"]["id"].clone();
    let read = app.call("backup/add_state", json!({"destination": id}));
    assert_eq!(read["result"]["state"], "waiting", "{read}");
}

/// The core stops (killed) while `lil` waits to hear whether its add stood, and the next core
/// finds the drive away: `lil` asks that core, prints the line for a drive away once while it
/// waits, and, the add still undecided when its wait ends, says it couldn't confirm it.
#[test] // spec: OPS-050
fn lil_says_to_plug_the_drive_back_in_while_it_waits() {
    let mut d = Drives::plugged(
        &["BLUE"],
        &[],
        &[(
            "LIL_TEST_FAILPOINTS",
            "backup.sheet_request_lost=io,backup.before_delivery_wait=io",
        )],
    );
    let mut app = d.app();
    let args = json!({"kind": "drive", "volume_guid": guid(1)}).to_string();
    let call = [
        "call",
        "backup.destination_add",
        &args,
        "--idempotency-key",
        "k1",
    ];
    let first = d.env.lil(&call);
    assert_eq!(first.code, 4, "pending: {first:?}");
    approve(&mut app, &serde_json::from_str(&first.stdout).unwrap());
    drop(app);
    let mut asking = ["--no-start"].to_vec();
    asking.extend_from_slice(&call);
    let mut lil = d
        .env
        .lil_spawn_with(&asking, &[("LIL_TEST_SETTLE_SECS", "45".into())]);
    // The answer is printed, so `lil` acknowledges it next; the core loses that, and holds
    // the add.
    let lines = lil.stdout_lines();
    let printed = loop {
        match lines.next() {
            Some(line) if line.contains("recovery_sheet") => break true,
            Some(_) => {}
            None => break false,
        }
    };
    assert!(printed, "{}", lil.stderr_so_far());
    d.kill_core();
    d.unplug_all();
    d.start_core();
    let away = "Plug BLUE back in so LILITH can tell whether it was added.";
    let until = std::time::Instant::now() + std::time::Duration::from_secs(40);
    while !lil.stderr_so_far().contains(away) {
        assert!(
            std::time::Instant::now() < until,
            "no line for a drive away:\n{}\ncore log:\n{}",
            lil.stderr_so_far(),
            core_log(&d.env)
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let code = lil.wait(std::time::Duration::from_secs(60));
    assert_eq!(code, Some(1), "{}", lil.stderr_so_far());
    let stderr = lil.stderr_so_far();
    let lines: Vec<&str> = stderr.lines().collect();
    assert_eq!(
        lines,
        [
            "This sheet counts only once LILITH says below that BLUE was added.",
            "Plug BLUE back in so LILITH can tell whether it was added. Keep this sheet until \
             then.",
            "LILITH couldn't confirm that BLUE was added. Keep the sheet above until `lil backup \
             status` lists it.",
        ],
        "{stderr}"
    );
    for line in lines {
        lil_testkit::owner_words::assert_owner_words("lil call's wait for a drive away", line);
    }
}

/// As above, but the drive is plugged back in while `lil` waits, with no restart: the
/// core decides the add (the drive holds no backup, so it is undone) and `lil` says so before
/// its wait ends.
#[test] // spec: OPS-050
fn lil_hears_the_add_decided_once_the_drive_is_back() {
    let mut d = Drives::plugged(
        &["BLUE"],
        &[],
        &[(
            "LIL_TEST_FAILPOINTS",
            "backup.sheet_request_lost=io,backup.before_delivery_wait=io",
        )],
    );
    let mut app = d.app();
    let args = json!({"kind": "drive", "volume_guid": guid(1)}).to_string();
    let call = [
        "call",
        "backup.destination_add",
        &args,
        "--idempotency-key",
        "k1",
    ];
    let first = d.env.lil(&call);
    assert_eq!(first.code, 4, "pending: {first:?}");
    approve(&mut app, &serde_json::from_str(&first.stdout).unwrap());
    drop(app);
    let mut asking = ["--no-start"].to_vec();
    asking.extend_from_slice(&call);
    let mut lil = d
        .env
        .lil_spawn_with(&asking, &[("LIL_TEST_SETTLE_SECS", "90".into())]);
    let lines = lil.stdout_lines();
    let printed = loop {
        match lines.next() {
            Some(line) if line.contains("recovery_sheet") => break true,
            Some(_) => {}
            None => break false,
        }
    };
    assert!(printed, "{}", lil.stderr_so_far());
    d.kill_core();
    d.unplug_all();
    d.start_core();
    let away = "Plug BLUE back in so LILITH can tell whether it was added.";
    let until = std::time::Instant::now() + std::time::Duration::from_secs(40);
    while !lil.stderr_so_far().contains(away) {
        assert!(
            std::time::Instant::now() < until,
            "no line for a drive away:\n{}\ncore log:\n{}",
            lil.stderr_so_far(),
            core_log(&d.env)
        );
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let back = std::time::Instant::now();
    d.plug_back(&["BLUE"]);
    let code = lil.wait(std::time::Duration::from_secs(60));
    assert_eq!(code, Some(1), "{}", lil.stderr_so_far());
    assert!(
        back.elapsed() < std::time::Duration::from_secs(30),
        "decided within the core's look for the drive: {:?}",
        back.elapsed()
    );
    let stderr = lil.stderr_so_far();
    let lines: Vec<&str> = stderr.lines().collect();
    assert_eq!(
        lines,
        [
            "This sheet counts only once LILITH says below that BLUE was added.",
            "Plug BLUE back in so LILITH can tell whether it was added. Keep this sheet until \
             then.",
            "LILITH didn't hear back in time, so BLUE wasn't added. Add it again.",
            "Throw away the sheet above.",
        ],
        "{stderr}"
    );
    for line in lines {
        lil_testkit::owner_words::assert_owner_words("lil call's wait for a drive back", line);
    }
}

// ---------------------------------------------------------------------------------------------
// password-command
// ---------------------------------------------------------------------------------------------

#[test] // spec: OPS-050
fn with_no_core_it_starts_none_and_prints_nothing() {
    let env = TestEnv::new();
    let out = env.lil(&["backup", "password-command", DST]);
    assert_eq!(out.code, 2, "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    let status = env.lil(&["status", "--no-start"]);
    assert_eq!(status.code, 3, "no core was started: {status:?}");
}

/// For a destination `suite.toml` holds, and for a well-formed id that no destination has: the
/// core refuses both alike, before it looks the destination up.
#[test] // spec: OPS-050
fn a_script_running_it_is_refused_and_it_prints_nothing() {
    let env = TestEnv::new();
    with_two_records(&env);
    let _core = CoreFixture::start(&env);
    for destination in [BLUE, "dst_ffff0000"] {
        let out = env.lil(&["backup", "password-command", destination]);
        assert_eq!(out.code, 2, "{destination}: {out:?}");
        assert!(out.stdout.is_empty(), "{destination}: {out:?}");
        assert!(out.stderr.is_empty(), "{destination}: {out:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// run, status and list
// ---------------------------------------------------------------------------------------------

/// `run` needs a running core and starts none: it says so and exits 2.
#[test] // spec: OPS-078
fn run_with_no_core_says_so_and_starts_none() {
    let env = TestEnv::new();
    with_two_records(&env);
    for args in [
        &["backup", "run"][..],
        &["backup", "run", "--destination", BLUE],
    ] {
        let out = env.lil(args);
        assert_eq!(out.code, 2, "{out:?}");
        printed_words("lil backup run", &out);
        assert!(out.stdout.is_empty(), "{out:?}");
        assert_eq!(
            out.stderr.trim_end(),
            "No LILITH core is running, and lil backup run starts none. Open LILITH, then run \
             it again.",
            "{out:?}"
        );
    }
    let status = env.lil(&["status", "--no-start"]);
    assert_eq!(status.code, 3, "no core was started: {status:?}");
}

/// No destination: the status line says so; `run` prints `backup.no_destination`'s message.
#[test] // spec: OPS-078, APP-134
fn with_no_destination_status_says_so_and_run_exits_1() {
    let env = TestEnv::new();
    let ws = env.make_workspace("w");
    env.register_workspace(&ws, true);
    let _core = CoreFixture::start(&env);

    let out = env.lil(&["backup", "status"]);
    assert_eq!(out.code, 0, "{out:?}");
    printed_words("lil backup status", &out);
    assert_eq!(
        out.stdout,
        "No backups yet: your work exists only on this disk\n"
    );

    let out = env.lil(&["backup", "status", "--json"]);
    assert_eq!(out.code, 0, "{out:?}");
    let answer: Value = serde_json::from_str(&out.stdout).unwrap();
    assert_eq!(answer["state"], "none", "{answer}");
    assert_eq!(answer["destinations"], json!([]), "{answer}");
    assert_eq!(answer["running"], Value::Null, "{answer}");

    let out = env.lil(&["backup", "run"]);
    assert_eq!(out.code, 1, "{out:?}");
    printed_words("lil backup run", &out);
    assert!(out.stdout.is_empty(), "{out:?}");
    assert_eq!(out.stderr.trim_end(), NO_DESTINATION, "{out:?}");
}

/// The one drive named, then every drive in turn, each with its phases and the size its backup
/// added; the status before and after, human and JSON, with the drives connected and then not;
/// and an id that isn't a destination is the core's refusal.
#[test] // spec: OPS-078, APP-134, OPS-084
fn run_backs_up_to_the_drive_named_or_every_drive_and_status_shows_it() {
    let d = Drives::new(&["BLUE", "RED"], &[]);

    let out = d.env.lil(&["backup", "status"]);
    assert_eq!(out.code, 0, "{out:?}");
    printed_words("lil backup status", &out);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(
        lines[1..],
        [
            "BLUE: No backups yet; connected",
            "RED: No backups yet; connected"
        ],
        "{out:?}"
    );

    let out = d.env.lil(&["backup", "run", "--destination", &d.ids[1]]);
    assert_eq!(out.code, 0, "{out:?}");
    printed_words("lil backup run", &out);
    assert_eq!(
        outcome_lines(&out.stdout),
        ["Backed up to RED: 1.5 KiB added."],
        "{out:?}"
    );
    assert!(out.stdout.starts_with("RED: "), "{out:?}");
    assert_phases_in_order(&out.stdout, &["RED"]);

    let out = d.env.lil(&["backup", "run"]);
    assert_eq!(out.code, 0, "{out:?}");
    printed_words("lil backup run", &out);
    assert!(out.stderr.is_empty(), "{out:?}");
    assert_eq!(
        outcome_lines(&out.stdout),
        [
            "Backed up to BLUE: 1.5 KiB added.",
            "Backed up to RED: 1.5 KiB added."
        ],
        "{out:?}"
    );
    // Each phase line names its drive, BLUE's before BLUE's outcome and RED's after it, and each
    // drive's phases come in Appendix L's order.
    assert_phases_in_order(&out.stdout, &["BLUE", "RED"]);
    assert!(out.stdout.starts_with("BLUE: "), "{out:?}");

    let out = d.env.lil(&["backup", "status"]);
    assert_eq!(out.code, 0, "{out:?}");
    printed_words("lil backup status", &out);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 3, "{out:?}");
    for (line, label) in lines[1..].iter().zip(["BLUE", "RED"]) {
        assert!(
            line.starts_with(&format!("{label}: Last backup: Backup of ")),
            "{out:?}"
        );
        assert!(
            line.ends_with(" ago); connected") || line.ends_with("(just now); connected"),
            "{out:?}"
        );
    }
    let out = d.env.lil(&["backup", "status", "--json"]);
    assert_eq!(out.code, 0, "{out:?}");
    let answer: Value = serde_json::from_str(&out.stdout).unwrap();
    assert_eq!(answer["line"], lines[0], "{answer}");
    let destinations = answer["destinations"].as_array().unwrap();
    let ids: Vec<&str> = destinations
        .iter()
        .map(|x| x["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, d.ids, "{answer}");
    for x in destinations {
        assert_eq!(x["seen"], true, "{answer}");
        assert_eq!(x["last_run"]["outcome"], "ok", "{answer}");
        assert!(x["last_ok"].is_string(), "{answer}");
    }

    d.unplug_all();
    let out = d.env.lil(&["backup", "status"]);
    assert_eq!(out.code, 0, "{out:?}");
    printed_words("lil backup status", &out);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 3, "{out:?}");
    assert!(
        lines[1..].iter().all(|l| l.ends_with("; not connected")),
        "{out:?}"
    );

    let out = d
        .env
        .lil(&["backup", "run", "--destination", "dst_ffff0000"]);
    assert_eq!(out.code, 1, "{out:?}");
    printed_words("lil backup run", &out);
    assert!(out.stdout.is_empty(), "{out:?}");
    assert_eq!(out.stderr.trim_end(), UNKNOWN_ID, "{out:?}");
}

/// A pass that couldn't read two files keeps a partial backup: the files follow, as paths under
/// the workspace's token, and the run exits 3.
#[test] // spec: OPS-076, OPS-078
fn a_partial_backup_lists_its_files_and_exits_3() {
    let d = Drives::new(&["BLUE"], &[]);
    // restic names a file it couldn't read by its full path; the core keeps it under the
    // workspace's token.
    let unread = [
        d.ws.join("notes").join("held.psd"),
        d.ws.join("Ünïcödé space.txt"),
    ];
    let errors: Vec<String> = unread
        .iter()
        .map(|p| {
            json!({"message_type": "error", "error": {"message": "the process cannot access the file"},
                   "during": "archival", "item": p.display().to_string()})
            .to_string()
        })
        .chain([summary("2222bbbb", 1024)])
        .collect();
    d.script(&[row(&["backup", "--parent"], &errors, 3)]);

    let out = d.env.lil(&["backup", "run"]);
    assert_eq!(out.code, 3, "{out:?}");
    printed_words("lil backup run", &out);
    assert_eq!(
        outcome_lines(&out.stdout),
        [
            "Partial backup to BLUE: 2 files could not be read:",
            "<workspace>/notes/held.psd",
            "<workspace>/Ünïcödé space.txt",
        ],
        "{out:?}"
    );
}

/// A drive whose backup fails says why, the line the status's last run holds (a plain
/// line, restic's text on the "Details: " line after it), and the next drive is still backed
/// up: exit 1.
#[test] // spec: OPS-078
fn a_failed_backup_says_why_and_the_next_drive_still_runs() {
    let mut failing = row(&["backup"], &[], 1);
    failing["stderr"] = json!(["Fatal: unable to save snapshot"]);
    failing["times"] = json!(1);
    let d = Drives::new(&["BLUE", "RED"], &[failing]);

    let out = d.env.lil(&["backup", "run"]);
    assert_eq!(out.code, 1, "{out:?}");
    printed_words("lil backup run", &out);
    let lines = outcome_lines(&out.stdout);
    assert_eq!(lines.len(), 3, "{out:?}");
    assert_eq!(lines[1], "Details: restic ended with code 1.", "{out:?}");
    assert_eq!(lines[2], "Backed up to RED: 1.5 KiB added.", "{out:?}");

    let out = d.env.lil(&["backup", "status", "--json"]);
    let answer: Value = serde_json::from_str(&out.stdout).unwrap();
    let blue = &answer["destinations"][0];
    assert_eq!(blue["last_run"]["outcome"], "failed", "{answer}");
    let message = blue["last_run"]["message"]
        .as_str()
        .unwrap_or_else(|| panic!("{answer}"));
    assert_eq!(
        message,
        "The backup tool couldn't finish its work on BLUE. Details below."
    );
    assert_eq!(lines[0], format!("BLUE: {message}"), "{answer}");
    assert_eq!(
        blue["last_run"]["detail"], "restic ended with code 1.",
        "{answer}"
    );
}

/// `list` prints a drive's backups newest first, one line each; an id that isn't a destination,
/// or a drive that isn't connected, is the core's refusal on stderr, exit 1.
#[test] // spec: OPS-078
fn list_prints_the_backups_newest_first_or_says_why_it_cant() {
    let ws_id = "0123456789abcdef";
    let snapshots = json!([
        {"id": "aaaa1111ffffffff", "time": "2025-06-14T12:00:00Z",
         "tags": ["manual", format!("ws-{ws_id}")]},
        {"id": "bbbb2222ffffffff", "time": "2025-06-15T12:00:00Z", "tags": ["manual"]}
    ]);
    let d = Drives::new(
        &["BLUE"],
        &[row(&["snapshots"], &[snapshots.to_string()], 0)],
    );

    let out = d.env.lil(&["backup", "list", &d.ids[0]]);
    assert_eq!(out.code, 0, "{out:?}");
    // In columns, as `list_line` lays them out.
    for line in out.stdout.lines() {
        lil_testkit::owner_words::assert_owner_columns(
            "lil backup list",
            "{short:<8}  {name}  {ws}",
            line,
        );
    }
    owner_words_in("lil backup list", &out.stderr);
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 2, "{out:?}");
    // Noon UTC falls on the same day in every time zone within 11 hours of it; the time shown
    // is local.
    assert!(
        lines[0].starts_with("bbbb2222  Backup of 15 June 2025, "),
        "{out:?}"
    );
    assert!(!lines[0].ends_with(ws_id), "no workspace tag: {out:?}");
    assert!(
        lines[1].starts_with("aaaa1111  Backup of 14 June 2025, ")
            && lines[1].ends_with(&format!("  {ws_id}")),
        "{out:?}"
    );

    let out = d.env.lil(&["backup", "list", "dst_ffff0000"]);
    assert_eq!(out.code, 1, "{out:?}");
    printed_words("lil backup list", &out);
    assert!(out.stdout.is_empty(), "{out:?}");
    assert_eq!(out.stderr.trim_end(), UNKNOWN_ID, "{out:?}");

    d.unplug_all();
    let out = d.env.lil(&["backup", "list", &d.ids[0]]);
    assert_eq!(out.code, 1, "{out:?}");
    printed_words("lil backup list", &out);
    assert!(out.stdout.is_empty(), "{out:?}");
    assert_eq!(
        out.stderr.trim_end(),
        "The backup drive BLUE isn't connected. Connect it, then back up again.",
        "{out:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// restore
// ---------------------------------------------------------------------------------------------

/// `path` as restic names it in a backup (`/C/a/b`).
fn in_backup(path: &Path) -> String {
    let text = path.display().to_string();
    let (drive, rest) = text
        .split_once(":\\")
        .expect("an absolute path with a drive");
    format!("/{drive}/{}", rest.replace('\\', "/"))
}

/// `restore --path` brings one file back into a new folder and prints the result's words: exit
/// 0. A folder that isn't empty is refused on stderr before restic restores anything: exit 1.
#[test] // spec: OPS-075, OPS-078
fn restore_brings_a_file_back_into_a_new_folder_or_says_why_it_cant() {
    let snap = "3c4f5e6d7a8b9c0d1e2f3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c4d";
    let env_rows = |d: &Drives| {
        let stage = d.env.env.local_dir().join("backup-stage");
        let snapshot = json!([{
            "id": snap,
            "time": "2026-12-19T10:00:00Z",
            "tags": ["manual", format!("ws-{}", d.env.workspace_id(&d.ws))],
            "paths": [d.ws.display().to_string(), stage.display().to_string()],
            "summary": {"total_files_processed": 1, "total_bytes_processed": 6},
        }]);
        let map = json!({
            "version": 1,
            "made": "2026-12-19T10:00:00Z",
            "roots": {
                "<workspace>": d.ws.display().to_string(),
                "<local>": d.env.env.local_dir().display().to_string(),
            },
            "items": [],
        });
        let notes = format!("{}/notes", in_backup(&d.ws));
        let node = json!({"message_type": "node", "type": "file",
                          "path": format!("{notes}/a.txt"), "size": 6});
        let mut restored = row(&["restore", &format!("{snap}:{notes}")], &[], 0);
        restored["files"] = json!({"a.txt": "a note"});
        vec![
            row(&["snapshots"], &[snapshot.to_string()], 0),
            row(
                &["dump", &format!("{}/stage-map.json", in_backup(&stage))],
                &[map.to_string()],
                0,
            ),
            row(&["ls"], &[node.to_string()], 0),
            restored,
        ]
    };
    let d = Drives::new(&["BLUE"], &[]);
    d.script(&env_rows(&d));
    let to = d.env.root().join("restored");
    let to_text = to.display().to_string();

    let out = d.env.lil(&[
        "backup",
        "restore",
        &d.ids[0],
        &snap[..8],
        "--path",
        r"notes\a.txt",
        "--to",
        &to_text,
    ]);
    assert_eq!(out.code, 0, "{out:?}");
    printed_words("lil backup restore", &out);
    let lines: Vec<&str> = out
        .stdout
        .lines()
        .filter(|l| !l.starts_with("Restoring: "))
        .collect();
    assert_eq!(
        lines,
        [
            format!("Restored 1 file (6 B) into {to_text}.").as_str(),
            "0 sealed files match their records.",
            "To bring something back, add it through the Inbox or Save to project.",
        ],
        "{out:?}"
    );
    assert_eq!(
        std::fs::read(to.join("workspace").join("notes").join("a.txt")).unwrap(),
        b"a note"
    );

    let out = d
        .env
        .lil(&["backup", "restore", &d.ids[0], &snap[..8], "--to", &to_text]);
    assert_eq!(out.code, 1, "{out:?}");
    printed_words("lil backup restore", &out);
    assert!(out.stdout.is_empty(), "{out:?}");
    assert_eq!(
        out.stderr.trim_end(),
        "That folder isn't empty. Pick an empty or new folder.",
        "{out:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// reconnect
// ---------------------------------------------------------------------------------------------

/// Without a terminal (`--non-interactive`) it asks for nothing: Appendix L's words, exit 2.
#[test] // spec: OPS-103
fn reconnect_needs_a_terminal() {
    let env = TestEnv::new();
    let out = env.lil_with_stdin(&["--non-interactive", "backup", "reconnect"], "PASSWORD\n");
    assert_eq!(out.code, 2, "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
    assert_eq!(
        out.stderr.trim_end(),
        "lil backup reconnect asks for your recovery sheet's password, so it needs a terminal.",
        "{out:?}"
    );
}

/// A drive another PC's LILITH backed up to: listed, the sheet's password typed (through the
/// test channel's pipe), and the drive is a backup drive here.
#[test] // spec: OPS-103, OPS-050
fn reconnect_adds_a_drive_from_the_recovery_sheet() {
    let env = TestEnv::new();
    let ws = env.make_workspace("w");
    env.register_workspace(&ws, true);
    let root = env.root().join("drives").join("GREEN");
    write_file(
        &root
            .join("LILITH-Backups")
            .join("5f1e00cc")
            .join(".lilith-destination.json"),
        json!({"id": "dst_9999eeee", "repo_id": "5f1e00cc", "created": "2026-12-01T10:00:00Z"})
            .to_string()
            .as_bytes(),
    );
    let (volumes, script_file, log) = (
        env.root().join("volumes.json"),
        env.root().join("restic-script.json"),
        env.root().join("restic-calls.jsonl"),
    );
    write_file(
        &volumes,
        json!([volume(1, "GREEN", &root)]).to_string().as_bytes(),
    );
    write_file(&script_file, script(&[]).to_string().as_bytes());
    let _core = CoreFixture::start_with_env(
        &env,
        &[
            ("LIL_TEST_FAKE_VOLUMES", &volumes.display().to_string()),
            ("LIL_TEST_RESTIC_SCRIPT", &script_file.display().to_string()),
            ("LIL_TEST_RESTIC_LOG", &log.display().to_string()),
        ],
    );
    let out = env.lil_with_stdin(
        &["backup", "reconnect"],
        "abcd efgh ijkl mnop qrst uvwx yz23 4567 abcd efgh ijkl mnop qrst\n",
    );
    assert_eq!(out.code, 0, "{out:?}");
    let lines: Vec<&str> = out.stdout.lines().collect();
    assert_eq!(lines.len(), 3, "{out:?}");
    assert_eq!(lines[0], "Backups found on:");
    assert!(
        lines[1].starts_with(&format!("1) GREEN ({}), made ", root.display())),
        "{out:?}"
    );
    assert_eq!(lines[2], "Reconnected GREEN as a backup drive.");
    assert_eq!(
        out.stderr, "Type the password from your recovery sheet (it isn't shown): ",
        "{out:?}"
    );
    assert!(!out.stdout.contains("abcd efgh") && !out.stdout.contains("ABCDEFGH"));

    let status = env.lil(&["backup", "status"]);
    assert_eq!(status.code, 0, "{status:?}");
    assert!(status.stdout.contains("GREEN: "), "{status:?}");

    // Now a destination here whose password opens it: nothing more to reconnect.
    let again = env.lil_with_stdin(
        &["backup", "reconnect"],
        "abcd efgh ijkl mnop qrst uvwx yz23 4567 abcd efgh ijkl mnop qrst\n",
    );
    assert_eq!(again.code, 1, "{again:?}");
    assert_eq!(
        again.stderr.trim_end(),
        "No LILITH backups were found on a connected drive. Connect the backup drive, then try \
         again.",
        "{again:?}"
    );
}

// ---------------------------------------------------------------------------------------------
// The words lil prints for the backups name nothing internal (OPS-103)
// ---------------------------------------------------------------------------------------------

/// Each of `text`'s lines names nothing internal (OPS-103).
fn owner_words_in(what: &str, text: &str) {
    for line in text.lines() {
        lil_testkit::owner_words::assert_owner_words(what, line);
    }
}

/// What `out` printed, on stdout and stderr, names nothing internal (OPS-103).
fn printed_words(what: &str, out: &LilOutput) {
    owner_words_in(what, &out.stdout);
    owner_words_in(what, &out.stderr);
}

/// Each refusal `lil backup reconnect` prints, and the prompts it prints, name nothing
/// internal: no terminal, a password without a recovery sheet's shape, a wrong password, and no
/// backups on any connected drive.
#[test] // spec: OPS-103
fn reconnects_refusals_name_nothing_internal() {
    let env = TestEnv::new();
    let ws = env.make_workspace("w");
    env.register_workspace(&ws, true);
    let root = env.root().join("drives").join("GREEN");
    write_file(
        &root
            .join("LILITH-Backups")
            .join("5f1e00cc")
            .join(".lilith-destination.json"),
        json!({"id": "dst_9999eeee", "repo_id": "5f1e00cc", "created": "2026-12-01T10:00:00Z"})
            .to_string()
            .as_bytes(),
    );
    let (volumes, script_file, log) = (
        env.root().join("volumes.json"),
        env.root().join("restic-script.json"),
        env.root().join("restic-calls.jsonl"),
    );
    write_file(
        &volumes,
        json!([volume(1, "GREEN", &root)]).to_string().as_bytes(),
    );
    write_file(
        &script_file,
        script(&[row(&["snapshots"], &[], 12)])
            .to_string()
            .as_bytes(),
    );
    let _core = CoreFixture::start_with_env(
        &env,
        &[
            ("LIL_TEST_FAKE_VOLUMES", &volumes.display().to_string()),
            ("LIL_TEST_RESTIC_SCRIPT", &script_file.display().to_string()),
            ("LIL_TEST_RESTIC_LOG", &log.display().to_string()),
        ],
    );
    let sheet = "abcd efgh ijkl mnop qrst uvwx yz23 4567 abcd efgh ijkl mnop qrst\n";
    for (args, typed, last) in [
        (
            &["--non-interactive", "backup", "reconnect"][..],
            sheet,
            "lil backup reconnect asks for your recovery sheet's password, so it needs a \
             terminal.",
        ),
        (
            &["backup", "reconnect"][..],
            "abcd efgh\n",
            "That isn't a recovery sheet's password, which has 52 letters and digits in groups \
             of four. Nothing was changed.",
        ),
        (
            &["backup", "reconnect"][..],
            sheet,
            "That password doesn't open these backups. Nothing was changed.",
        ),
    ] {
        let out = env.lil_with_stdin(args, typed);
        assert_ne!(out.code, 0, "{out:?}");
        assert!(out.stderr.trim_end().ends_with(last), "{out:?}");
        owner_words_in("lil backup reconnect", &out.stdout);
        owner_words_in("lil backup reconnect", &out.stderr);
    }
    write_file(&volumes, b"[]");
    let out = env.lil_with_stdin(&["backup", "reconnect"], sheet);
    assert_eq!(out.code, 1, "{out:?}");
    assert_eq!(
        out.stderr.trim_end(),
        "No LILITH backups were found on a connected drive. Connect the backup drive, then try \
         again.",
        "{out:?}"
    );
    owner_words_in("lil backup reconnect", &out.stderr);
}

/// `lil doctor`'s backup lines name nothing internal in each state a test core reaches: a
/// drive whose backups open, its password not opening them, its backups unreadable, and the
/// drive not connected; with the backup tool's line and the newest backup's.
#[test] // spec: OPS-103
fn lil_doctors_backup_lines_name_nothing_internal() {
    let drives = Drives::new(&["BLUE"], &[]);
    let failing = {
        let mut r = row(&["snapshots"], &[], 1);
        r["stderr"] = json!(["Fatal: it broke"]);
        r
    };
    let mut seen = Vec::new();
    for (front, plugged, want) in [
        (
            vec![],
            true,
            "backup drive BLUE: connected, and its backups open",
        ),
        (
            vec![row(&["snapshots"], &[], 12)],
            true,
            "backup drive BLUE: the password on this PC doesn't open its backups; run lil \
             backup reconnect",
        ),
        (
            vec![failing],
            true,
            "backup drive BLUE: its backups can't be read: ",
        ),
        (vec![], false, "backup drive BLUE: not connected"),
    ] {
        drives.script(&front);
        if !plugged {
            drives.unplug_all();
        }
        let out = drives.env.lil(&["--non-interactive", "doctor"]);
        let lines: Vec<&str> = out
            .stdout
            .lines()
            .chain(out.stderr.lines())
            .filter(|l| l.contains("backup"))
            .collect();
        assert!(lines.iter().any(|l| l.contains(want)), "{want}: {out:?}");
        for line in lines {
            lil_testkit::owner_words::assert_owner_words("lil doctor", line);
            seen.push(line.to_string());
        }
    }
    assert!(seen.iter().any(|l| l.contains("backup tool: ")), "{seen:?}");
    assert!(seen.iter().any(|l| l.contains("last backup: ")), "{seen:?}");
}

/// What `lil doctor` says before its backup checks, while it waits for them.
const CHECKING: &str = "Checking the backup drives\u{2026} (up to 6 minutes each)";

/// `lil --non-interactive doctor` in `env`, its stdout and stderr written to one file in the
/// order `lil` wrote them: the lines, and its exit code.
fn doctor_merged(env: &TestEnv) -> (Vec<String>, Option<i32>) {
    let file = env.root().join("doctor-output.txt");
    let out = std::fs::File::create(&file).unwrap();
    let status = std::process::Command::new(&ensure_built().lil)
        .args(["--non-interactive", "doctor"])
        .current_dir(env.root())
        .envs(env.child_env())
        .stdin(std::process::Stdio::null())
        .stdout(out.try_clone().unwrap())
        .stderr(out)
        .status()
        .unwrap();
    let text = std::fs::read_to_string(&file).unwrap();
    (text.lines().map(str::to_string).collect(), status.code())
}

/// With a backup drive listed, `lil doctor` says how long its backup checks may take before it
/// asks for them, so a wait there is explained: printed before every result, and already there
/// while a drive's probe is held; with none, it says nothing of the kind.
#[test] // spec: OPS-103
fn lil_doctor_says_the_backup_checks_may_take_a_while_before_they_run() {
    let drives = Drives::new(&["BLUE"], &[]);
    let (lines, _) = doctor_merged(&drives.env);
    let at = |what: &str| lines.iter().position(|l| l.contains(what));
    let checking = at(CHECKING).unwrap_or_else(|| panic!("{lines:#?}"));
    assert_eq!(
        lines.iter().filter(|l| l.contains(CHECKING)).count(),
        1,
        "{lines:#?}"
    );
    assert_eq!(lines[checking], CHECKING, "a line of its own: {lines:#?}");
    lil_testkit::owner_words::assert_owner_words("lil doctor", CHECKING);
    for result in [
        "backup tool: ",
        "backup drive BLUE: connected, and its backups open",
        "last backup: ",
    ] {
        let found = at(result).unwrap_or_else(|| panic!("{result}: {lines:#?}"));
        assert!(checking < found, "before {result}: {lines:#?}");
    }
    let out = drives.env.lil(&["--non-interactive", "doctor"]);
    assert!(out.stderr.contains(CHECKING), "on stderr: {out:?}");
    assert!(
        !out.stdout.contains(CHECKING),
        "not a check's line: {out:?}"
    );

    // The drive's probe held (the stand-in waits for a file): the line is out already.
    let (log, go) = (
        drives.env.root().join("restic-calls.jsonl"),
        drives.env.root().join("probe-go"),
    );
    let probes = || {
        std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .filter(|l| l.contains("snapshots"))
            .count()
    };
    let before = probes();
    let mut held = row(&["snapshots"], &[], 0);
    held["wait_for"] = json!(go.display().to_string());
    drives.script(&[held]);
    let mut doctor = drives.env.lil_spawn(&["--non-interactive", "doctor"]);
    let until = |what: &str, done: &dyn Fn() -> bool| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !done() {
            assert!(std::time::Instant::now() < deadline, "never: {what}");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    };
    until("the probe runs", &|| probes() > before);
    until("the line is out while the probe is held", &|| {
        doctor.stderr_so_far().contains(CHECKING)
    });
    write_file(&go, b"");
    assert!(
        doctor.wait(std::time::Duration::from_secs(60)).is_some(),
        "it ends once the probe goes on"
    );

    let none = Drives::plugged(&["BLUE"], &[], &[]);
    let (lines, _) = doctor_merged(&none.env);
    assert!(
        lines
            .iter()
            .any(|l| l.contains("backups: no backup drive yet")),
        "{lines:#?}"
    );
    assert!(!lines.iter().any(|l| l.contains("Checking")), "{lines:#?}");
}

/// Each `workspace.doctor` call runs the backup checks again, an offer's after a y included,
/// so `lil doctor` says so before each one. A `suite.toml` whose backup part can't be read
/// lists no drive to `lil`, so it says nothing of the kind, and the doctor goes on. The minutes
/// it states are a drive check's most restic calls times each call's limit.
#[test] // spec: OPS-103
fn lil_doctor_says_it_before_each_call_and_nothing_for_a_damaged_suite_toml() {
    use lil_protocol::backup::{PROBE_CALLS, PROBE_SECS};
    assert_eq!(
        CHECKING,
        format!(
            "Checking the backup drives\u{2026} (up to {} minutes each)",
            (PROBE_CALLS * PROBE_SECS).div_ceil(60)
        )
    );

    let drives = Drives::new(&["BLUE"], &[]);
    let question = "Add the LFS baseline block to .gitattributes? [y/N]";
    let no = drives.env.lil_with_stdin(&["doctor"], "n\nn\nn\nn\n");
    assert!(no.stderr.contains(question), "{no:?}");
    assert_eq!(no.stderr.matches(CHECKING).count(), 1, "{no:?}");
    let yes = drives.env.lil_with_stdin(&["doctor"], "y\nn\nn\nn\n");
    assert!(
        yes.stdout
            .contains("fixed: added the LILITH LFS baseline block to .gitattributes"),
        "{yes:?}"
    );
    assert_eq!(yes.stderr.matches(CHECKING).count(), 2, "{yes:?}");
    let asked = yes.stderr.find(question).expect("asked");
    assert!(
        yes.stderr.rfind(CHECKING).expect("said") > asked,
        "said again after the y: {yes:?}"
    );

    let damaged = Drives::plugged(&["BLUE"], &[], &[]);
    let file = damaged.env.env.suite_toml();
    let text = std::fs::read_to_string(&file).unwrap();
    write_file(&file, format!("backup = \"damaged\"\n{text}").as_bytes());
    let (lines, code) = doctor_merged(&damaged.env);
    assert!(code.is_some(), "it ends: {lines:#?}");
    assert!(!lines.iter().any(|l| l.contains("Checking")), "{lines:#?}");
    for still in ["backup tool: ", "problem: backups: "] {
        assert!(
            lines.iter().any(|l| l.contains(still)),
            "{still}: {lines:#?}"
        );
    }
}
