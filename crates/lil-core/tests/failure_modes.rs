//! Build check 3, the failure-mode table (QA-122, QA-055; PDF-R2; Appendix M "The build checks"):
//! every fault `failure_modes.toml` lists, forced in a real test-channel core, opens exactly one
//! finding, with its code at its place, and a healthy run opens none.
//!
//! Every background code (`codes_meta`'s `background`, QA-106) has a row, or is let through by
//! the `failure-mode` row of the allow list (`dev/diagnostics-allow.toml`, PDF-R3), whose count
//! and reason name exactly the background codes without one.
//!
//! Every detector of the core's registry (`diagnostics::detectors::registry`) has a row naming it,
//! with its code (`every_detector_has_a_mode`). Each run turns the detectors on
//! (`LIL_TEST_DETECTORS_EVERY_MS`), and the findings are read only once every detector has run
//! after the fixture's calls (its heartbeat in `diagnostics.db`), so a healthy run proves each
//! detector found nothing too.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::{Duration, Instant};

use lil_core::config::{
    ENV_TEST_DETECTORS_EVERY_MS, ENV_TEST_GIT_RUNNING, ENV_TEST_JOB_HELD_SECS, ENV_TEST_VOLUME_FREE,
};
use lil_core::diagnostics::STORE_FILE;
use lil_core::diagnostics::detectors::registry;
use lil_core::store::failpoints::{self, FailPoints};
use lil_core::store::fsops;
use lil_protocol::{codes, codes_meta};
use lil_testkit::diagnostics_allow;
use lil_testkit::files::write_file;
use lil_testkit::gitops::GitOps;
use lil_testkit::test_app::TestApp;
use lil_testkit::{CoreFixture, RawPipe, TestEnv};
use serde_json::{Value, json};

/// The table, relative to the workspace root (the allow list's `file`).
const TABLE: &str = "crates/lil-core/tests/failure_modes.toml";
/// The allow list's check for background codes without a row.
const CHECK: &str = "failure-mode";

/// The spec, whose Appendix M names the codes that never become a finding.
const SPEC: &str = "docs/superpowers/specs/2026-10-12-lilith-design.md";

/// The components a place may have (Appendix M, "Places and finding ids").
const COMPONENTS: &[&str] = &[
    "engine",
    "volume",
    "workspace",
    "process",
    "qml",
    "qt",
    "check",
    "cap",
    "hardware",
    "file",
];

/// The place token for the run's workspace id (`env.workspace_id(&ws)`), as
/// `workspace:{workspace}`.
const WORKSPACE_TOKEN: &str = "{workspace}";

/// The place token for the GUID of the run's workspace's volume
/// (`lil_platform::volume::volume_guid`), as `volume:{volume}`.
const VOLUME_TOKEN: &str = "{volume}";

/// How often the detectors run in each run's core.
const DETECTORS_EVERY_MS: &str = "200";

/// One row of the table: a fault and the finding it opens.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mode {
    code: String,
    /// The finding's place, before [`expand_place`].
    place: String,
    fault: Fault,
    /// The detector that raises the code, when one does.
    detector: Option<String>,
    /// A fragment of the finding's first occurrence message, when the row means one site of
    /// several that report the code at that place.
    message: Option<String>,
}

/// How a row forces its fault.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Fault {
    /// One fail point, `<name>=<action>`, armed through `LIL_TEST_FAILPOINTS`.
    FailPoint(String),
    /// One of [`FIXTURES`], by name.
    Fixture(String),
}

/// A fault no fail point makes. The rows that need one add it (plan DF Tasks 10 and 15).
struct Fixture {
    name: &'static str,
    /// Runs after the workspace (the second argument) is copied and registered, before the
    /// core starts: it plants the fault.
    before_start: fn(&TestEnv, &Path),
    /// Runs after the watcher fence, on the core's pipe, before the findings are read: the
    /// calls that make the core meet the fault (a `thumbs.request`, a pick).
    after_fence: Option<fn(&TestEnv, &Path, &mut RawPipe)>,
    /// One fail point, `<name>=<action>`, armed for the core's start, for a fault that needs a
    /// fail point and calls after the fence both (a table row has one or the other).
    fail_point: Option<&'static str>,
    /// Test-channel variables the core starts with (a detector's test override).
    knobs: &'static [(&'static str, &'static str)],
}

/// The fixtures a row may name.
const FIXTURES: &[Fixture] = &[
    Fixture {
        name: "malformed_workspace_id",
        before_start: malformed_workspace_id,
        after_fence: None,
        fail_point: None,
        knobs: &[],
    },
    Fixture {
        name: "pick_log_blocked",
        before_start: pick_log_blocked,
        after_fence: Some(mark_a_take),
        fail_point: None,
        knobs: &[],
    },
    Fixture {
        name: "sealed_file_changed",
        before_start: sealed_file_changed,
        after_fence: Some(trash_and_restore_the_asset),
        fail_point: None,
        knobs: &[],
    },
    Fixture {
        name: "sealed_file_changed_and_checked",
        before_start: sealed_file_changed,
        after_fence: Some(run_the_integrity_pass),
        fail_point: None,
        knobs: &[],
    },
    Fixture {
        name: "keep_awake_refused",
        before_start: nothing_before_start,
        after_fence: Some(run_a_job_with_keep_awake_refused),
        fail_point: None,
        knobs: &[],
    },
    Fixture {
        name: "index_damaged",
        before_start: index_damaged,
        after_fence: None,
        fail_point: None,
        knobs: &[],
    },
    Fixture {
        name: "rescan_after_git_fails",
        before_start: nothing_before_start,
        after_fence: Some(git_takes_and_drops_its_lock),
        fail_point: Some("watch.before_rescan=io"),
        knobs: &[],
    },
    Fixture {
        name: "inbox_output_is_a_file",
        before_start: comfyui_output_is_a_file,
        after_fence: Some(start_comfyui),
        fail_point: None,
        knobs: &[],
    },
    Fixture {
        name: "call_pending_at_a_crash",
        before_start: call_pending_at_a_crash,
        after_fence: None,
        fail_point: None,
        knobs: &[],
    },
    Fixture {
        name: "thumbs_cache_blocked",
        before_start: thumbs_cache_blocked,
        after_fence: Some(request_a_preview),
        fail_point: None,
        knobs: &[],
    },
    Fixture {
        name: "usage_log_blocked",
        before_start: usage_log_blocked,
        after_fence: Some(meter_a_paid_call),
        fail_point: None,
        knobs: &[],
    },
    Fixture {
        name: "volume_nearly_full",
        before_start: nothing_before_start,
        after_fence: Some(wait_for_a_detector),
        fail_point: None,
        knobs: &[(ENV_TEST_VOLUME_FREE, "1000")],
    },
    Fixture {
        name: "job_held_by_a_pause",
        before_start: nothing_before_start,
        after_fence: Some(hold_a_job),
        fail_point: None,
        knobs: &[(ENV_TEST_JOB_HELD_SECS, "0")],
    },
    Fixture {
        name: "owned_engine_exits",
        before_start: comfyui_that_exits,
        after_fence: Some(start_comfyui),
        fail_point: None,
        knobs: &[],
    },
    Fixture {
        name: "extra_model_paths_broken",
        before_start: comfyui_with_a_broken_paths_file,
        after_fence: Some(start_comfyui),
        fail_point: None,
        knobs: &[],
    },
    Fixture {
        name: "telemetry_db_held",
        before_start: telemetry_db_held,
        after_fence: Some(let_telemetry_db_go),
        fail_point: None,
        knobs: &[],
    },
    Fixture {
        name: "log_capped_today",
        before_start: log_capped_today,
        after_fence: Some(wait_for_a_detector),
        fail_point: None,
        knobs: &[],
    },
    Fixture {
        name: "app_state_unreadable",
        before_start: nothing_before_start,
        after_fence: Some(app_state_unreadable),
        fail_point: None,
        knobs: &[],
    },
    Fixture {
        name: "app_set_aside_copy_stuck",
        before_start: nothing_before_start,
        after_fence: Some(app_set_aside_copy_stuck),
        fail_point: None,
        knobs: &[],
    },
    Fixture {
        name: "app_thread_unstarted",
        before_start: nothing_before_start,
        after_fence: Some(app_thread_unstarted),
        fail_point: None,
        knobs: &[],
    },
    Fixture {
        name: "app_subscribe_refused",
        before_start: nothing_before_start,
        after_fence: Some(app_subscribe_refused),
        fail_point: None,
        knobs: &[],
    },
    Fixture {
        name: "app_launch_lost",
        before_start: nothing_before_start,
        after_fence: Some(app_launch_lost),
        fail_point: None,
        knobs: &[],
    },
    Fixture {
        name: "stale_git_lock",
        before_start: nothing_before_start,
        after_fence: Some(git_left_its_lock),
        fail_point: None,
        knobs: &[(ENV_TEST_GIT_RUNNING, "0")],
    },
];

/// How long a fixture waits for the core to meet its fault.
const FAULT_WAIT: Duration = Duration::from_secs(60);

/// Waits until the core on `pipe` holds a finding; `what` names the fault in the panic.
fn until_a_finding(pipe: &mut RawPipe, what: &str) {
    let deadline = Instant::now() + FAULT_WAIT;
    while findings(pipe).is_empty() {
        assert!(Instant::now() < deadline, "never reported: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// `index.db` holds bytes that aren't a database: the open removes it and rebuilds the index.
fn index_damaged(env: &TestEnv, ws: &Path) {
    write_file(
        &env.workspace_local_dir(ws).join("index.db"),
        b"not a database, only bytes\n",
    );
}

/// Git takes `index.lock` and drops it: the watcher's rescan after git runs (and meets the
/// armed `watch.before_rescan`).
fn git_takes_and_drops_its_lock(_env: &TestEnv, ws: &Path, pipe: &mut RawPipe) {
    let ops = GitOps::begin(ws);
    pipe.fence(ws);
    ops.finish();
    until_a_finding(pipe, "the rescan after git");
}

/// A git that crashed left `index.lock` behind 2 minutes ago, after the fence (a lock there at
/// the open would hold the open's writes back); no process holds it, and with no git running
/// (the knob, so a git another program runs doesn't sway the run), the next `git_lock` run
/// reports it. A fake lock in the run's copy of the workspace, never a real repository's.
#[allow(clippy::disallowed_methods)] // it only sets the fake lock's time
fn git_left_its_lock(_env: &TestEnv, ws: &Path, pipe: &mut RawPipe) {
    let lock = ws.join(".git").join("index.lock");
    write_file(&lock, b"");
    std::fs::OpenOptions::new()
        .write(true)
        .open(&lock)
        .and_then(|f| f.set_modified(std::time::SystemTime::now() - Duration::from_secs(120)))
        .unwrap_or_else(|e| panic!("{}'s time can't be set: {e}", lock.display()));
    until_a_finding(pipe, "the stale git lock");
}

/// The owned ComfyUI's folder.
fn comfy_root(env: &TestEnv) -> std::path::PathBuf {
    env.root().join("comfy-owned")
}

/// An owned ComfyUI (the kit's fake) whose output folder (`--output-directory`) is a file, so
/// the inbox can't watch it once the engine is ready.
fn comfyui_output_is_a_file(env: &TestEnv, _ws: &Path) {
    let root = comfy_root(env);
    write_file(&root.join("main.py"), b"");
    write_file(&root.join("not-a-folder"), b"a file\n");
    let text = |p: &Path| p.to_str().expect("a UTF-8 test path").to_string();
    env.suite_toml_set(&format!(
        "[engines.comfyui]\nroot = '{}'\npython = '{}'\nport = {}\nautostart = false\n\
         extra_args = ['--output-directory', 'not-a-folder']\n",
        text(&root),
        text(&lil_testkit::ensure_built().fake_comfyui),
        lil_testkit::free_loopback_port()
    ));
}

/// Starts the owned ComfyUI and waits for a report: the inbox's, the exit's or the inventory's.
fn start_comfyui(_env: &TestEnv, _ws: &Path, pipe: &mut RawPipe) {
    pipe.tool_ok(
        "engines.start",
        json!({"engine": "comfyui"}),
        Some("failure-mode-engine"),
    );
    until_a_finding(pipe, "the owned ComfyUI's fault");
}

/// An owned ComfyUI (the kit's fake) that exits by itself once it has answered a few requests
/// (`fake-exit`), with lines on its error output.
fn comfyui_that_exits(env: &TestEnv, _ws: &Path) {
    let root = comfy_root(env);
    write_file(&root.join("main.py"), b"");
    write_file(&root.join("fake-exit"), b"");
    let text = |p: &Path| p.to_str().expect("a UTF-8 test path").to_string();
    env.suite_toml_set(&format!(
        "[engines.comfyui]\nroot = '{}'\npython = '{}'\nport = {}\nautostart = false\n",
        text(&root),
        text(&lil_testkit::ensure_built().fake_comfyui),
        lil_testkit::free_loopback_port()
    ));
}

/// An owned ComfyUI (the kit's fake) whose extra model paths file isn't one.
fn comfyui_with_a_broken_paths_file(env: &TestEnv, _ws: &Path) {
    let root = comfy_root(env);
    write_file(&root.join("main.py"), b"");
    write_file(&root.join("extra_model_paths.yaml"), b"- a list\n");
    let text = |p: &Path| p.to_str().expect("a UTF-8 test path").to_string();
    env.suite_toml_set(&format!(
        "[engines.comfyui]\nroot = '{}'\npython = '{}'\nport = {}\nautostart = false\n",
        text(&root),
        text(&lil_testkit::ensure_built().fake_comfyui),
        lil_testkit::free_loopback_port()
    ));
}

/// Waits for a detector's report.
fn wait_for_a_detector(_env: &TestEnv, _ws: &Path, pipe: &mut RawPipe) {
    until_a_finding(pipe, "a detector's report");
}

/// An app pauses the `cpu` lane and a gated `cpu` job is queued behind the pause; with the
/// held time at 0, the next `job_held` run reports it.
fn hold_a_job(env: &TestEnv, ws: &Path, pipe: &mut RawPipe) {
    let mut app = TestApp::start_with_capabilities(env, Some(ws), &[], lil_protocol::CAPABILITIES);
    let paused = app.call("app/queue.pause", json!({"lane": "cpu"}));
    assert_eq!(paused["result"]["paused"], true, "{paused}");
    pipe.tool_ok(
        "test.job",
        json!({"lane": "cpu", "gated": true}),
        Some("failure-mode-held-job"),
    );
    until_a_finding(pipe, "a job held by a paused queue");
}

/// The handles that keep `telemetry.db` from every other opener while its fixture runs.
static HELD: std::sync::Mutex<Vec<std::fs::File>> = std::sync::Mutex::new(Vec::new());

/// `telemetry.db` exists and is held open with no sharing, so the core can neither open it nor
/// set it aside: its telemetry is kept in memory only.
#[allow(clippy::disallowed_methods)] // it only opens the file, to hold it against the core
fn telemetry_db_held(env: &TestEnv, _ws: &Path) {
    use std::os::windows::fs::OpenOptionsExt as _;
    let path = env.env.local_dir().join("telemetry.db");
    write_file(&path, b"");
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .unwrap_or_else(|e| panic!("{} can't be held: {e}", path.display()));
    HELD.lock().unwrap().push(held);
}

/// Waits for the detector's report, then lets `telemetry.db` go.
fn let_telemetry_db_go(_env: &TestEnv, _ws: &Path, pipe: &mut RawPipe) {
    until_a_finding(pipe, "the telemetry kept in memory only");
    HELD.lock().unwrap().clear();
}

/// An app's log that ends with its `log_capped` line, as the shared log setup writes it at the
/// day's cap, for today (UTC) and tomorrow: whichever date the detector reads, before or after
/// a midnight in between, has it (one finding, at one place, either way).
fn log_capped_today(env: &TestEnv, _ws: &Path) {
    let now = std::time::SystemTime::now();
    for at in [now, now + Duration::from_secs(24 * 60 * 60)] {
        let date = lil_platform::logs::utc_date(at);
        write_file(
            &env.env.logs_dir().join(format!("lil-image.{date}.log")),
            b"{\"timestamp\":\"2026-01-01T00:00:00.000000Z\",\"level\":\"INFO\",\"fields\":{\"message\":\"logging started\"}}\n\
              {\"timestamp\":\"2026-01-01T00:00:01.000000Z\",\"level\":\"WARN\",\"fields\":{\"message\":\"log_capped\",\"cap_bytes\":67108864},\"target\":\"lil_platform::logs\"}\n",
        );
    }
}

/// A core that ends right after a paid call's write-ahead row committed (the fail point
/// `meter.after_pending=abort`), leaving the row pending for the next start's recovery.
fn call_pending_at_a_crash(env: &TestEnv, _ws: &Path) {
    // The crashing core has no default workspace, so it opens none: its start-up work in the
    // run's workspace could still be writing that workspace's state.db at the abort, and the
    // hot rollback journal it left would make the next core refuse the workspace (by design).
    let suite_toml = env.env.suite_toml();
    let registered = std::fs::read_to_string(&suite_toml).expect("the run's suite.toml");
    let mut table: toml::Table = registered.parse().expect("suite.toml is TOML");
    table.remove("default_workspace");
    write_file(&suite_toml, toml::to_string(&table).unwrap().as_bytes());
    let spec = lil_testkit::failpoints::spec(&[("meter.after_pending", "abort")]);
    let core = CoreFixture::spawn_raw_with_env(env, &[(failpoints::ENV_FAILPOINTS, &spec)]);
    let mut pipe = RawPipe::connect(env);
    let hello = pipe.hello(json!({}));
    assert_eq!(hello["result"]["status"], "ok", "{hello}");
    let call = json!({"jsonrpc": "2.0", "id": 9_200_001, "method": "tools/call",
        "params": {"name": "test.meter_external",
                   "arguments": {"provider": "fakeprov", "amount": "0.5"},
                   "idempotency_key": "failure-mode-pending"}});
    pipe.send_line(&call.to_string());
    assert_eq!(
        core.wait_exit(FAULT_WAIT),
        Some(failpoints::ABORT_EXIT_CODE),
        "the core did not end after the pending row"
    );
    write_file(&suite_toml, registered.as_bytes());
}

/// A file where the thumbnail cache's folder goes, so no preview can be saved.
fn thumbs_cache_blocked(env: &TestEnv, ws: &Path) {
    write_file(&env.workspace_local_dir(ws).join("thumbs"), b"");
}

/// An app asks for a preview of one of the fixture's images and waits for the report.
fn request_a_preview(env: &TestEnv, ws: &Path, pipe: &mut RawPipe) {
    let mut app = TestApp::start_with_capabilities(env, Some(ws), &[], lil_protocol::CAPABILITIES);
    let asked = app.call(
        "app/thumbs.request",
        json!({"items": [{"path": "projects/sketchbook/assets/prop_signal_lamp/v1.0.0/prop_signal_lamp.png"}],
               "tier": 96}),
    );
    assert!(asked.get("error").is_none(), "{asked}");
    until_a_finding(pipe, "a preview that can't be saved");
}

/// Each app background failure's report, and the pass of its operation, as `lil_qt` makes
/// them (Appendix M "App reports"), by the fixture's name: `lil_qt`'s test of each code reads
/// the same file and compares its code, place and operation, so a rename on either side fails.
const APP_REPORTS: &str = include_str!("../../lil-protocol/tests/fixtures/app_reports.json");

/// The report and pass of [`APP_REPORTS`] named `fixture`, as the test app sends them: it stands
/// in for the image app, whose reports they are, and an app's `process:` place is its own
/// process, so the image app's `process:lil-image` is the test app's `process:lil-test`.
fn app_report(fixture: &str) -> (Value, Value) {
    let all: Value = serde_json::from_str(APP_REPORTS).expect("app_reports.json is JSON");
    let entry = &all[fixture];
    assert!(entry.is_object(), "app_reports.json has no {fixture}");
    let by_the_test_app = |mut sent: Value| {
        if sent["place"] == "process:lil-image" {
            sent["place"] = json!("process:lil-test");
        }
        sent
    };
    (
        by_the_test_app(entry["report"].clone()),
        by_the_test_app(entry["pass"].clone()),
    )
}

/// An app's background failure (Appendix M "App reports"): the core's half of it. The core
/// can't run an app's own code, so the fixture sends, as a verified app (`ui:test`, sharing
/// `diagnostics.v1`), the very report `lil_qt` makes when it meets the failure
/// ([`APP_REPORTS`]); `lil_qt`'s own test of each code forces the failure there and checks it
/// makes that report.
fn an_app_reports(env: &TestEnv, ws: &Path, pipe: &mut RawPipe, fixture: &str) {
    let (report, _) = app_report(fixture);
    let mut app = TestApp::start_with_capabilities(env, Some(ws), &[], lil_protocol::CAPABILITIES);
    let answer = app.call("app/diagnostics.report", report);
    assert_eq!(answer["result"], json!({"status": "ok"}), "{answer}");
    until_a_finding(pipe, "an app's report");
}

/// The app's `state.json` can't be read (`lil_qt::app_state`'s load).
fn app_state_unreadable(env: &TestEnv, ws: &Path, pipe: &mut RawPipe) {
    an_app_reports(env, ws, pipe, "app_state_unreadable");
}

/// An old set-aside copy of the app's `layout.json` can't be removed
/// (`lil_qt::layout_file`'s pruning).
fn app_set_aside_copy_stuck(env: &TestEnv, ws: &Path, pipe: &mut RawPipe) {
    an_app_reports(env, ws, pipe, "app_set_aside_copy_stuck");
}

/// The app can't tell who it runs as, so its pipe for second starts isn't claimed
/// (`lil_qt::single_instance`).
fn app_thread_unstarted(env: &TestEnv, ws: &Path, pipe: &mut RawPipe) {
    an_app_reports(env, ws, pipe, "app_thread_unstarted");
}

/// The core refused a panel's subscribe (`lil_qt`'s runtime).
fn app_subscribe_refused(env: &TestEnv, ws: &Path, pipe: &mut RawPipe) {
    an_app_reports(env, ws, pipe, "app_subscribe_refused");
}

/// A launch the window never took couldn't start again (`lil_qt::single_instance`).
fn app_launch_lost(env: &TestEnv, ws: &Path, pipe: &mut RawPipe) {
    an_app_reports(env, ws, pipe, "app_launch_lost");
}

/// A folder where the suite's usage log without a workspace goes, so no line can be added.
fn usage_log_blocked(env: &TestEnv, _ws: &Path) {
    write_file(
        &env.env
            .local_dir()
            .join("usage-loose.jsonl")
            .join("not-the-log"),
        b"",
    );
}

/// A paid call outside any workspace, whose usage line can't be written.
fn meter_a_paid_call(env: &TestEnv, _ws: &Path, _pipe: &mut RawPipe) {
    let mut pipe = RawPipe::connect(env);
    let hello = pipe.hello(json!({}));
    assert_eq!(hello["result"]["status"], "ok", "{hello}");
    let _ = pipe.tool(
        "test.meter_external",
        json!({"provider": "fakeprov", "amount": "0.5"}),
        Some("failure-mode-meter"),
    );
    until_a_finding(&mut pipe, "a usage line that can't be written");
}

/// The fixture's asset whose sealed version folder `sealed_file_changed` changes.
const SEALED_ASSET: &str = "projects/sketchbook/assets/prop_signal_lamp";

/// A fixture that plants nothing before the start.
fn nothing_before_start(_env: &TestEnv, _ws: &Path) {}

/// A file of a sealed version folder whose bytes no longer match the hash its manifest
/// records (the file is made writable first, as an outside edit would).
fn sealed_file_changed(_env: &TestEnv, ws: &Path) {
    let file = ws.join(SEALED_ASSET).join("v1.0.0").join("notes.txt");
    fsops::set_readonly(&file, false)
        .unwrap_or_else(|e| panic!("{} can't be made writable: {e}", file.display()));
    write_file(&file, b"changed after the seal\n");
}

/// The asset goes to the trash and comes back: the restore re-seals its version folder and
/// meets the changed file.
fn trash_and_restore_the_asset(_env: &TestEnv, ws: &Path, pipe: &mut RawPipe) {
    until_the_edit_is_recorded(ws);
    let trashed = pipe.tool_ok(
        "test.trash",
        json!({"path": SEALED_ASSET}),
        Some("failure-mode-trash"),
    );
    let entry_id = trashed["entry_id"]
        .as_str()
        .unwrap_or_else(|| panic!("test.trash without an entry_id: {trashed}"))
        .to_string();
    pipe.tool_ok(
        "trash.restore",
        json!({"entry_id": entry_id}),
        Some("failure-mode-restore"),
    );
}

/// The integrity pass checks the workspace and meets the changed file.
fn run_the_integrity_pass(_env: &TestEnv, ws: &Path, pipe: &mut RawPipe) {
    until_the_edit_is_recorded(ws);
    pipe.tool_ok("integrity.run", json!({}), Some("failure-mode-integrity"));
    until_a_finding(pipe, "a sealed file that doesn't match");
}

/// Waits until the watcher has written the edit it found at the open into the asset's manifest,
/// which it does after the fence. A check that met the manifest being replaced couldn't read it
/// and would skip the asset; an asset that went to the trash meanwhile would leave the edit
/// unrecorded, a finding of its own.
fn until_the_edit_is_recorded(ws: &Path) {
    let manifest = ws.join(SEALED_ASSET).join("prop_signal_lamp.manifest.json");
    let deadline = Instant::now() + FAULT_WAIT;
    while !std::fs::read_to_string(&manifest).is_ok_and(|text| text.contains("human_edits")) {
        assert!(Instant::now() < deadline, "the edit was never recorded");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The fake PC refuses the power request while it says it is available, and a gated
/// `gpu-heavy` job runs, so keep-awake asks for it; waits until a finding is open.
fn run_a_job_with_keep_awake_refused(_env: &TestEnv, _ws: &Path, pipe: &mut RawPipe) {
    pipe.tool_ok(
        "test.desktop",
        json!({"power_refused": true}),
        Some("failure-mode-desktop"),
    );
    pipe.tool_ok(
        "test.job",
        json!({"lane": "gpu-heavy", "gated": true}),
        Some("failure-mode-job"),
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while findings(pipe).is_empty() {
        assert!(
            std::time::Instant::now() < deadline,
            "keep-awake never reported the refused request"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// `lilith.yaml`'s `id` isn't a workspace id: the open reads it, lets the folder's path hash
/// stand in and leaves the file as it is.
fn malformed_workspace_id(_env: &TestEnv, ws: &Path) {
    let file = ws.join("lilith.yaml");
    let text = std::fs::read_to_string(&file)
        .unwrap_or_else(|e| panic!("{} can't be read: {e}", file.display()));
    write_file(&file, format!("id: not-a-workspace-id\n{text}").as_bytes());
}

/// A folder where the pick log's file goes (made by writing a file into it), so no line can
/// be added to it.
fn pick_log_blocked(env: &TestEnv, ws: &Path) {
    let log = env.workspace_local_dir(ws).join("picks.jsonl");
    write_file(&log.join("not-the-log"), b"");
}

/// An app marks take 1 of the fixture's open run a pick, which the pick log records.
fn mark_a_take(env: &TestEnv, ws: &Path, _pipe: &mut RawPipe) {
    let mut app = TestApp::start(env, Some(ws), &[]);
    let marked = app.tool(
        "asset.mark",
        json!({"project": "sketchbook", "asset_id": "chr_paper_crane",
               "run_id": "r_20261003_1400", "take": 1, "flag": "pick",
               "review_view": "loupe"}),
        Some("failure-mode-mark"),
    );
    assert_eq!(marked["status"], "ok", "the mark stands: {marked}");
}

/// The codes Appendix M's "What raises each plan-DF code" calls a call's outcome, never a
/// finding of its own: a row for one could never pass. Read from the spec, not written here,
/// because the error catalogue counts a quoted code in a test as a test that makes it.
fn never_findings() -> BTreeSet<String> {
    let spec = std::fs::read_to_string(diagnostics_allow::workspace_root().join(SPEC))
        .unwrap_or_else(|e| panic!("{SPEC} can't be read: {e}"));
    let line = spec
        .lines()
        .skip_while(|l| !l.starts_with("## Appendix M. "))
        .skip(1)
        .take_while(|l| !l.starts_with("## "))
        .map(str::trim)
        .find(|l| l.starts_with('|') && l.contains("never a finding of its own"))
        .unwrap_or_else(|| {
            panic!("{SPEC}: Appendix M has no row of codes \"never a finding of its own\"")
        });
    let first_cell = line.trim_matches('|').split(" | ").next().unwrap_or("");
    let codes: BTreeSet<String> = first_cell
        .split('`')
        .skip(1)
        .step_by(2)
        .map(str::to_string)
        .collect();
    assert!(!codes.is_empty(), "{SPEC}: {line} names no code");
    codes
}

/// The rows of the table's text.
///
/// # Errors
/// Text that isn't TOML, a top-level key other than `mode`, a row with a key other than
/// `code`, `place`, `fail_point`, `fixture`, `detector` and `message`, a code not in `codes::ALL` or one
/// that never becomes a finding ([`never_findings`]), a place that isn't
/// `<component>:<subject>` with a component of [`COMPONENTS`] or that holds a `{…}` other than
/// [`WORKSPACE_TOKEN`], a row with both or neither of `fail_point` and `fixture`, a fail point
/// that isn't one `<name>=<action>` of the core's closed list or whose action is `abort`, a
/// fixture not in [`FIXTURES`], an empty detector, or a row equal to an earlier one in code,
/// place and fault.
fn modes(text: &str) -> Result<Vec<Mode>, String> {
    let table: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
    if let Some(key) = table.keys().find(|k| *k != "mode") {
        return Err(format!("unknown top-level key {key:?}"));
    }
    let Some(rows) = table.get("mode") else {
        return Ok(Vec::new());
    };
    let rows = rows.as_array().ok_or("`mode` is not an array of tables")?;
    let never = never_findings();
    let mut out: Vec<Mode> = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let row = row.as_table().ok_or(format!("row {i} is not a table"))?;
        if let Some(key) = row.keys().find(|k| {
            ![
                "code",
                "place",
                "fail_point",
                "fixture",
                "detector",
                "message",
            ]
            .contains(&k.as_str())
        }) {
            return Err(format!("row {i}: unknown key {key:?}"));
        }
        let text = |key: &str| -> Result<Option<String>, String> {
            match row.get(key) {
                None => Ok(None),
                Some(v) => v
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .map(|s| Some(s.to_string()))
                    .ok_or(format!("row {i}: `{key}` must be a non-empty string")),
            }
        };
        let code = text("code")?.ok_or(format!("row {i}: no `code`"))?;
        if !codes::ALL.iter().any(|s| s.code == code) {
            return Err(format!("row {i}: {code:?} is not a code of codes::ALL"));
        }
        if never.contains(&code) {
            return Err(format!(
                "row {i}: {code:?} is a call's outcome, never a finding (Appendix M)"
            ));
        }
        let place = text("place")?.ok_or(format!("row {i}: no `place`"))?;
        check_place(&place).map_err(|e| format!("row {i}: {e}"))?;
        let fault = match (text("fail_point")?, text("fixture")?) {
            (Some(_), Some(_)) => {
                return Err(format!(
                    "row {i}: both `fail_point` and `fixture`; a row forces one fault"
                ));
            }
            (None, None) => {
                return Err(format!("row {i}: neither `fail_point` nor `fixture`"));
            }
            (Some(spec), None) => {
                if spec.contains(',') || !spec.contains('=') {
                    return Err(format!(
                        "row {i}: fail point {spec:?} is not one `<name>=<action>`"
                    ));
                }
                FailPoints::parse(&spec).map_err(|e| format!("row {i}: {e}"))?;
                // `abort` ends the core, and the harness has no step that starts it again to
                // read what the next start reports.
                if spec
                    .split_once('=')
                    .is_some_and(|(_, a)| a.trim() == "abort")
                {
                    return Err(format!(
                        "row {i}: fail point {spec:?}: `abort` needs a restart step the \
                         harness doesn't have"
                    ));
                }
                Fault::FailPoint(spec)
            }
            (None, Some(name)) => {
                if !FIXTURES.iter().any(|f| f.name == name) {
                    return Err(format!("row {i}: {name:?} is not a fixture of FIXTURES"));
                }
                Fault::Fixture(name)
            }
        };
        let mode = Mode {
            code,
            place,
            fault,
            detector: text("detector")?,
            message: text("message")?,
        };
        if out
            .iter()
            .any(|m| (&m.code, &m.place, &m.fault) == (&mode.code, &mode.place, &mode.fault))
        {
            return Err(format!(
                "row {i}: the same code, place and fault as an earlier row"
            ));
        }
        out.push(mode);
    }
    Ok(out)
}

/// A place as a row writes it: `<component>:<subject>`, its component one of [`COMPONENTS`],
/// and no `{…}` but [`WORKSPACE_TOKEN`] and [`VOLUME_TOKEN`].
fn check_place(place: &str) -> Result<(), String> {
    let Some((component, subject)) = place.split_once(':') else {
        return Err(format!("place {place:?} is not `<component>:<subject>`"));
    };
    if subject.is_empty() {
        return Err(format!("place {place:?} is not `<component>:<subject>`"));
    }
    if !COMPONENTS.contains(&component) {
        return Err(format!(
            "place {place:?}: {component:?} is not a component of Appendix M ({COMPONENTS:?})"
        ));
    }
    let mut rest = place;
    while let Some(open) = rest.find('{') {
        let Some(len) = rest[open..].find('}') else {
            return Err(format!("place {place:?}: a `{{` with no `}}`"));
        };
        let token = &rest[open..=open + len];
        if token != WORKSPACE_TOKEN && token != VOLUME_TOKEN {
            return Err(format!(
                "place {place:?}: {token} is not a place token; they are {WORKSPACE_TOKEN} and \
                 {VOLUME_TOKEN}"
            ));
        }
        rest = &rest[open + len + 1..];
    }
    if rest.contains('}') {
        return Err(format!("place {place:?}: a `}}` with no `{{`"));
    }
    Ok(())
}

/// A row's place with its tokens filled in for one run: [`WORKSPACE_TOKEN`] is the run's
/// workspace id, [`VOLUME_TOKEN`] its workspace's volume GUID.
fn expand_place(place: &str, workspace_id: &str, volume: &str) -> String {
    place
        .replace(WORKSPACE_TOKEN, workspace_id)
        .replace(VOLUME_TOKEN, volume)
}

/// The workspace's table. Panics when it can't be read or parsed.
fn table() -> Vec<Mode> {
    let path = diagnostics_allow::workspace_root().join(TABLE);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{} can't be read: {e}", path.display()));
    modes(&text).unwrap_or_else(|e| panic!("{TABLE}: {e}"))
}

/// A finding as `diagnostics.findings` lists it (Appendix M, "A finding"): the fields this
/// check reads.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Finding {
    id: String,
    code: String,
    place: String,
    /// Its first occurrence's message (`diagnostics.finding`).
    message: String,
}

impl Finding {
    /// A `diagnostics.findings` row. Panics, naming the row, when a field is missing.
    fn from_json(row: &Value) -> Finding {
        let field = |key: &str| {
            row[key]
                .as_str()
                .unwrap_or_else(|| panic!("a finding without a string `{key}`: {row}"))
                .to_string()
        };
        Finding {
            id: field("id"),
            code: field("code"),
            place: field("place"),
            message: String::new(),
        }
    }
}

/// The findings the core on `pipe` holds: `diagnostics.findings`' whole list, every state.
fn findings(pipe: &mut RawPipe) -> Vec<Finding> {
    let listed = pipe.tool_ok("diagnostics.findings", json!({}), None);
    assert!(
        listed.get("left_out").is_none(),
        "the list left findings out: {listed}"
    );
    listed["findings"]
        .as_array()
        .unwrap_or_else(|| panic!("diagnostics.findings without a `findings` list: {listed}"))
        .iter()
        .map(Finding::from_json)
        .collect()
}

/// [`findings`], each with its first occurrence's message. `diagnostics.finding` lists its
/// newest occurrences oldest first, so the first is the first of a list that left none out.
fn findings_with_messages(pipe: &mut RawPipe) -> Vec<Finding> {
    let mut found = findings(pipe);
    for f in &mut found {
        let detail = pipe.tool_ok("diagnostics.finding", json!({"id": f.id}), None);
        assert!(
            detail.get("left_out").is_none_or(|n| n == 0),
            "the occurrences left the first out: {detail}"
        );
        f.message = detail["occurrences"]
            .as_array()
            .and_then(|o| o.first())
            .and_then(|o| o["message"].as_str())
            .unwrap_or_else(|| panic!("a finding without an occurrence message: {detail}"))
            .to_string();
    }
    found
}

/// What one run of a core read.
#[derive(Debug)]
struct Run {
    /// The id of the run's workspace, for [`expand_place`].
    workspace_id: String,
    /// The GUID of the run's workspace's volume, for [`expand_place`].
    volume: String,
    findings: Vec<Finding>,
}

/// How long the read waits for the detectors' heartbeats.
const HEARTBEAT_WAIT: Duration = Duration::from_secs(30);

/// Waits until every detector of the core's registry has written a heartbeat later than
/// `after_ms` (Unix ms) to the run's `diagnostics.db`, read only.
fn until_every_detector_ran(env: &TestEnv, after_ms: i64) {
    let path = env.env.local_dir().join(STORE_FILE);
    let ids: BTreeSet<&str> = registry().iter().map(|d| d.id).collect();
    let deadline = Instant::now() + HEARTBEAT_WAIT;
    loop {
        let ran: BTreeSet<String> = rusqlite::Connection::open_with_flags(
            &path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .and_then(|conn| {
            let mut stmt = conn.prepare("SELECT id FROM heartbeats WHERE last_run > ?1")?;
            stmt.query_map([after_ms], |r| r.get::<_, String>(0))?
                .collect()
        })
        .unwrap_or_default();
        if ids.iter().all(|id| ran.contains(*id)) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "the detectors {ids:?} never all ran after the fixture's calls; ran: {ran:?}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Now, in Unix ms.
fn now_ms() -> i64 {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("a clock after 1970");
    i64::try_from(since.as_millis()).expect("ms fit")
}

/// Copies and registers a workspace, runs `fixture`'s `before_start` on it, starts a
/// test-channel core with the detectors on, `extra` variables and the fixture's knobs, opens the
/// workspace and waits for its first reconcile (the watcher fence), runs `fixture`'s
/// `after_fence`, waits until every detector has run after it, then reads the findings.
fn run(env: &TestEnv, extra: &[(&str, &str)], fixture: Option<&Fixture>) -> Run {
    let ws = env.copy_fixture_workspace("failure-modes");
    env.register_workspace(&ws, true);
    if let Some(fixture) = fixture {
        (fixture.before_start)(env, &ws);
    }
    let mut vars = vec![(ENV_TEST_DETECTORS_EVERY_MS, DETECTORS_EVERY_MS)];
    vars.extend_from_slice(extra);
    vars.extend_from_slice(fixture.map_or(&[], |f| f.knobs));
    let _core = CoreFixture::start_with_env(env, &vars);
    let mut pipe = session(env, &ws);
    pipe.fence(&ws);
    if let Some(after_fence) = fixture.and_then(|f| f.after_fence) {
        after_fence(env, &ws, &mut pipe);
    }
    until_every_detector_ran(env, now_ms());
    Run {
        workspace_id: env.workspace_id(&ws),
        volume: lil_platform::volume::volume_guid(&ws)
            .unwrap_or_else(|e| panic!("the workspace's volume has no GUID: {e}")),
        findings: findings_with_messages(&mut pipe),
    }
}

/// A connection whose hello names `ws`, checked to be granted.
fn session(env: &TestEnv, ws: &Path) -> RawPipe {
    let mut pipe = RawPipe::connect(env);
    let hello = pipe.hello(json!({ "workspace": env.workspace_id(ws) }));
    assert_eq!(hello["result"]["status"], "ok", "{hello}");
    pipe
}

/// A core with `mode`'s fault forced: its fail point armed, or its fixture's hooks run.
fn force(mode: &Mode) -> Run {
    let env = TestEnv::new();
    match &mode.fault {
        Fault::FailPoint(spec) => run(&env, &[(failpoints::ENV_FAILPOINTS, spec)], None),
        Fault::Fixture(name) => {
            let fixture = FIXTURES
                .iter()
                .find(|f| f.name == name)
                .unwrap_or_else(|| panic!("{name:?} is not a fixture"));
            match fixture.fail_point {
                Some(spec) => run(&env, &[(failpoints::ENV_FAILPOINTS, spec)], Some(fixture)),
                None => run(&env, &[], Some(fixture)),
            }
        }
    }
}

/// A core with no fault.
fn healthy_run() -> Vec<Finding> {
    run(&TestEnv::new(), &[], None).findings
}

#[test] // spec: QA-122, QA-055
fn each_mode_opens_exactly_one_finding_with_its_code() {
    let mut wrong = Vec::new();
    for mode in table() {
        let Run {
            workspace_id,
            volume,
            findings: found,
        } = force(&mode);
        let place = expand_place(&mode.place, &workspace_id, &volume);
        let as_wanted = found.len() == 1
            && found[0].code == mode.code
            && found[0].place == place
            && mode
                .message
                .as_ref()
                .is_none_or(|m| found[0].message.contains(m.as_str()));
        if !as_wanted {
            wrong.push(format!(
                "{} at {place} ({:?}): opened {found:?}",
                mode.code, mode.fault
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "each forced fault opens exactly one finding with its code at its place:\n{}",
        wrong.join("\n")
    );
}

/// Appendix M "App reports": each app report of [`APP_REPORTS`] is a row's fault, at the row's
/// code and place, and its pass names the same code, place and operation; so the report the
/// core is sent, the one `lil_qt` makes and the table can't drift apart.
#[test] // spec: QA-122, QA-106
fn each_app_report_is_a_row_and_passes_where_it_reports() {
    let all: Value = serde_json::from_str(APP_REPORTS).expect("app_reports.json is JSON");
    let rows = table();
    let all = all.as_object().expect("app_reports.json is an object");
    assert!(!all.is_empty());
    for (fixture, entry) in all {
        let (report, pass) = app_report(fixture);
        assert!(
            rows.iter()
                .any(|m| m.fault == Fault::Fixture(fixture.clone())
                    && m.code == report["code"]
                    && m.place == report["place"]),
            "no row of {TABLE} forces {fixture} at {report}"
        );
        assert_eq!(
            (&pass["pass"], &pass["place"], &pass["op"]),
            (&report["code"], &report["place"], &report["op"]),
            "{fixture}: {entry}"
        );
    }
}

#[test] // spec: QA-122
fn a_healthy_run_opens_none() {
    let found = healthy_run();
    assert!(found.is_empty(), "a healthy run opened {found:?}");
}

#[test] // spec: QA-122, QA-106
fn every_background_code_has_a_mode() {
    let with_mode: BTreeSet<String> = table().into_iter().map(|m| m.code).collect();
    let without: BTreeSet<String> = codes::ALL
        .iter()
        .map(|s| s.code)
        .filter(|c| codes_meta::meta(c).is_some_and(|m| m.background))
        .filter(|c| !with_mode.contains(*c))
        .map(str::to_string)
        .collect();
    let rows = diagnostics_allow::read();
    let found = BTreeMap::from([(TABLE.to_string(), without.len())]);
    let problems = diagnostics_allow::mismatches(&rows, CHECK, &found);
    assert!(
        problems.is_empty(),
        "background codes without a row in {TABLE}: {without:?}\n{}",
        problems.join("\n")
    );

    // The row's reason names exactly the codes it lets through, so a task that adds a code's
    // row lowers the count and takes the code out of the reason.
    if let Some(row) = rows.iter().find(|r| r.check == CHECK && r.file == TABLE) {
        let named = codes_named(&row.reason);
        let all: BTreeSet<String> = codes::ALL.iter().map(|s| s.code.to_string()).collect();
        let not_codes: Vec<&String> = named.difference(&all).collect();
        let extra: Vec<&String> = named
            .intersection(&all)
            .filter(|c| !without.contains(*c))
            .collect();
        let missing: Vec<&String> = without.difference(&named).collect();
        assert!(
            not_codes.is_empty() && extra.is_empty() && missing.is_empty(),
            "{TABLE}: its {CHECK} row's reason in {} must name exactly the background codes \
             without a row; names no code: {not_codes:?}; has a row now or is no background \
             code (take it out): {extra:?}; not named (write it in): {missing:?}",
            diagnostics_allow::PATH
        );
    }
}

/// The dotted names in a reason (`watch.lost`), each a would-be code. The same reading as the
/// error catalogue's test (`lil-protocol/tests/error_catalogue.rs`), which can't share it: the
/// test kit depends on `lil-protocol`.
fn codes_named(reason: &str) -> BTreeSet<String> {
    reason
        .split(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.'))
        .map(|w| w.trim_matches('.'))
        .filter(|w| w.contains('.'))
        .map(str::to_string)
        .collect()
}

/// Every detector of the core's registry has a row naming it, with its code (QA-122, QA-109):
/// its fault forced, it opens exactly one finding (above).
#[test] // spec: QA-122, QA-109
fn every_detector_has_a_mode() {
    let table = table();
    let missing: Vec<String> = registry()
        .iter()
        .filter(|d| {
            !table
                .iter()
                .any(|m| m.detector.as_deref() == Some(d.id) && m.code == d.code.code)
        })
        .map(|d| format!("{} ({})", d.id, d.code.code))
        .collect();
    assert!(
        missing.is_empty(),
        "detectors without a row naming them and their code in {TABLE}: {missing:?}"
    );
    // A row's detector is one the registry has.
    let ids: BTreeSet<&str> = registry().iter().map(|d| d.id).collect();
    let unknown: Vec<&String> = table
        .iter()
        .filter_map(|m| m.detector.as_ref())
        .filter(|d| !ids.contains(d.as_str()))
        .collect();
    assert!(
        unknown.is_empty(),
        "rows naming no registered detector: {unknown:?}"
    );
}

#[test] // spec: QA-122, QA-055
fn the_table_is_read_strictly() {
    let row =
        |extra: &str| format!("[[mode]]\ncode = \"store.busy\"\nplace = \"workspace:w\"\n{extra}");
    let good = modes(&row("fail_point = \"watch.start=io\"\ndetector = \"d\"\n")).unwrap();
    assert_eq!(
        good,
        [Mode {
            code: "store.busy".into(),
            place: "workspace:w".into(),
            fault: Fault::FailPoint("watch.start=io".into()),
            detector: Some("d".into()),
            message: None,
        }]
    );
    assert_eq!(modes("").unwrap(), []);
    // The same finding from two faults is two rows; a place may name the run's workspace.
    let two = format!(
        "{}{}",
        row("fail_point = \"watch.start=io\"\n"),
        row("fail_point = \"watch.start=disk_full\"\n")
    );
    assert_eq!(modes(&two).unwrap().len(), 2);
    let tokened = "[[mode]]\ncode = \"store.busy\"\nplace = \"workspace:{workspace}\"\n\
                   fail_point = \"watch.start=io\"\n";
    assert_eq!(modes(tokened).unwrap()[0].place, "workspace:{workspace}");
    let on_a_volume = "[[mode]]\ncode = \"store.busy\"\nplace = \"volume:{volume}\"\n\
                       fail_point = \"watch.start=io\"\n";
    assert_eq!(modes(on_a_volume).unwrap()[0].place, "volume:{volume}");
    // A code Appendix M calls a call's outcome only; not written here (the error catalogue
    // would count a quoted code as made by this test).
    let never = never_findings().into_iter().next().unwrap();
    let refused = [
        (
            "[[mode]]\ncode = \"no.such_code\"\nplace = \"a:b\"\nfail_point = \"watch.start=io\"\n"
                .to_string(),
            "is not a code",
        ),
        (row(""), "neither `fail_point` nor `fixture`"),
        (
            row("fail_point = \"watch.start=io\"\nfixture = \"x\"\n"),
            "both `fail_point` and `fixture`",
        ),
        (row("fail_point = \"watch.strat=io\"\n"), "is not a fail point"),
        (row("fail_point = \"watch.start=crash\"\n"), "not a fail point action"),
        (row("fail_point = \"watch.start\"\n"), "is not one `<name>=<action>`"),
        (
            row("fail_point = \"watch.start=io,store.replace=io\"\n"),
            "is not one `<name>=<action>`",
        ),
        (row("fixture = \"no_such_fixture\"\n"), "is not a fixture"),
        (
            row("fail_point = \"watch.start=io\"\ndetector = \"\"\n"),
            "`detector` must be a non-empty string",
        ),
        (row("fail_point = \"watch.start=io\"\nwhen = \"x\"\n"), "unknown key"),
        (
            "[[mode]]\ncode = \"store.busy\"\nplace = \"workspace\"\nfail_point = \"watch.start=io\"\n"
                .to_string(),
            "is not `<component>:<subject>`",
        ),
        (
            "[[mode]]\nplace = \"a:b\"\nfail_point = \"watch.start=io\"\n".to_string(),
            "no `code`",
        ),
        ("[[modes]]\ncode = \"store.busy\"\n".to_string(), "unknown top-level key"),
        (
            row("fail_point = \"watch.start=abort\"\n"),
            "`abort` needs a restart step",
        ),
        (
            format!("{}{}", row("fail_point = \"watch.start=io\"\n"), row("fail_point = \"watch.start=io\"\n")),
            "the same code, place and fault as an earlier row",
        ),
        (
            format!("[[mode]]\ncode = \"{never}\"\nplace = \"workspace:w\"\nfail_point = \"watch.start=io\"\n"),
            "never a finding",
        ),
        (
            "[[mode]]\ncode = \"store.busy\"\nplace = \"disk:c\"\nfail_point = \"watch.start=io\"\n"
                .to_string(),
            "is not a component of Appendix M",
        ),
        (
            "[[mode]]\ncode = \"store.busy\"\nplace = \"workspace:{id}\"\nfail_point = \"watch.start=io\"\n"
                .to_string(),
            "is not a place token",
        ),
        (
            "[[mode]]\ncode = \"store.busy\"\nplace = \"workspace:{workspace\"\nfail_point = \"watch.start=io\"\n"
                .to_string(),
            "with no `}`",
        ),
    ];
    for (text, why) in refused {
        let err = modes(&text).expect_err(&text);
        assert!(err.contains(why), "{text}: {err} (wanted {why:?})");
    }
    // The workspace's own table reads.
    table();
}

#[test]
fn a_finding_reads_from_its_row() {
    let row =
        json!({"id": "F-0a1b2c", "code": "store.busy", "place": "workspace:w", "state": "new"});
    assert_eq!(
        Finding::from_json(&row),
        Finding {
            id: "F-0a1b2c".into(),
            code: "store.busy".into(),
            place: "workspace:w".into(),
            message: String::new(),
        }
    );
}

#[test]
fn a_place_takes_the_runs_workspace() {
    assert_eq!(
        expand_place("workspace:{workspace}", "w-1", "v-1"),
        "workspace:w-1"
    );
    assert_eq!(expand_place("volume:{volume}", "w-1", "v-1"), "volume:v-1");
    assert_eq!(
        expand_place("engine:comfyui", "w-1", "v-1"),
        "engine:comfyui"
    );
    // Appendix M's call outcomes read as codes.
    let never = never_findings();
    assert!(
        never.iter().all(|c| codes::ALL.iter().any(|s| s.code == c)),
        "{never:?}"
    );
}

#[test]
fn a_reason_names_its_codes() {
    assert_eq!(
        codes_named("plan DF Task 10: a.b, c.d_e;\nTask 15: f2.g."),
        BTreeSet::from(["a.b".to_string(), "c.d_e".to_string(), "f2.g".to_string()])
    );
}
