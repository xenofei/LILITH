//! The cxx-qt bridge (feature `qt`): the `Lilith.Core` QML module ([`core_object`], on the
//! background [`runtime`], with the list models of [`json_list_model`], the live-preview feed
//! of [`preview_feed`], and [`layout`], the shell's layout file and shortcut map), and the calls
//! `apps/lil-image/main.cpp` makes: the boot plan and the single instance before Qt starts
//! ([`boot`]), the app's log (ARCH-117, ARCH-119), the Qt log lines, the start times, the
//! core session, the stall watchdog's frozen-interface report (`report_ui_frozen`), and the
//! reports unsent at close (`save_unsent_reports`).

use std::path::PathBuf;
use std::sync::{LazyLock, Mutex, OnceLock, PoisonError};

use lil_client::ClientConfig;
use lil_platform::SystemClock;
use lil_protocol::CallerKind;
use lil_protocol::codes::{APP_STATE_UNUSABLE, APP_WORKER_FAILED};
use serde_json::json;

use crate::diagnostics::{self, At};
use crate::session_run;

pub mod asset_detail;
pub mod asset_list_model;
pub mod boot;
pub mod bundle_reader;
pub mod confirm_input;
pub mod core_object;
pub mod csv_export;
pub mod exports_bridge;
pub mod hardware;
pub mod inbox_count;
pub mod job_text;
pub mod json_list_model;
pub mod layout;
pub mod live_jobs_model;
pub mod money_text;
pub mod notes_bridge;
pub mod preview_feed;
pub mod runtime;
pub mod setup_bridge;
pub mod thumb_client;

#[cxx_qt::bridge]
pub mod ffi {
    #[namespace = "lil_qt"]
    extern "Rust" {
        /// The process environment's names that `qt_env_to_clear` would still clear: empty once
        /// `main.cpp` has cleared them (logged at start, checked by the deploy check).
        fn env_left() -> Vec<String>;

        /// Starts the app's log, `<logs dir>\lil-image.<date>.log`, with the panic hook
        /// (ARCH-117, ARCH-119). Empty, or why it didn't start (the app goes on without it).
        fn init_logs() -> String;

        /// One line of the Qt log bridge (`lilshim::logEvent`, a Qt message among them) into
        /// the app's log: a Qt message with its `qt_category`. A Qt message of warning level or
        /// above, a QML warning among them, is also reported (QA-118): `ui.qt_warning` at the
        /// file and line it names, else at its category (`diagnostics::log_qt_message`).
        fn log_line(line: &str);

        /// The event loop has ended: waits for the exports and the setup under way, at most
        /// `csv::CLOSE_WAIT`, then tells them to stop (`csv::Writes::wait`), and logs what became
        /// of them. No panel's destruction can do this: the shell's docks outlive the event loop.
        fn wait_for_exports();

        /// The exported copy behind a Copy's or a drag's token (`exports::export_file`), made
        /// now if it wasn't yet; "" on a failure. The shim's export sink calls it where Qt asks
        /// for the file URL (`lilshim::setExportSink`).
        fn export_file(token: &str) -> String;

        /// `main.cpp` measured `first_frame` or `interactive` (APP-136): `Core.startTimes`.
        fn note_start_time(what: &str, ms: f64);

        /// The app's `Core` connects to the core of this process's channel as `ui:image`,
        /// starting one if none runs (ARCH-018), in `suite.toml`'s default workspace (ARCH-030).
        /// Call it before the QML engine makes `Core`. Empty, or why it can't (then `Core` is
        /// `unavailable`).
        fn serve_core() -> String;

        /// The stall watchdog's reporter (`lilshim::setStallReporter`; Appendix M "App
        /// reports"): the GUI thread hasn't answered for `stalled_ms` ms. Called on the
        /// watcher's thread, it queues `ui.frozen` on the app's reporting path and returns at
        /// once (`runtime::queue_report`); with no session the report waits in the offline
        /// queue.
        fn report_ui_frozen(stalled_ms: u64);

        /// The stall watchdog's heartbeat (`lilshim::setStallHeartbeat`; Appendix M "App
        /// reports"): queues `{heartbeat: "frozen_interface"}` as `report_ui_frozen` does.
        fn report_frozen_heartbeat();

        /// The app is closing, after `wait_for_exports`, with its core session ended: the
        /// reports still unsent go to the app's local data (`diagnostics::save_unsent`), which
        /// the next start sends first and then removes. The session ends before the exports
        /// are waited for, so an agent's `open_in` never goes to a window that's gone; it is
        /// given a short flush of the reports first (`runtime::CLOSE_FLUSH`). With `clean`, the
        /// event loop ended as it should: this session goes too, when you used it
        /// (`session_run`; Appendix M "App sessions").
        fn save_unsent_reports(clean: bool);

        /// The shell's window showed its first frame (`session_run`).
        fn note_window_shown();

        /// The app took its first key press or click (`lilshim::watchFirstInput`).
        fn note_first_input();

        /// The QML engine loads the file at `url`, QML or JavaScript (`lilshim::watchQmlFiles`);
        /// from any thread.
        fn note_qml_file(url: &str);
    }
}

/// Where this run keeps the reports unsent at close: `<app state dir>\unsent-reports.json`,
/// known once [`serve_core`] has found the app's folders.
static UNSENT: OnceLock<PathBuf> = OnceLock::new();

/// How this process's `Core` reaches the core: none until [`serve`] (the QML tests have none).
static SETUP: Mutex<Option<ClientConfig>> = Mutex::new(None);

/// The `Core` objects made from now on connect with `cfg` (each its own session). lil-image
/// calls it through `serve_core`; the e2e tests call it with the test channel's `ui:test`.
pub fn serve(cfg: ClientConfig) {
    *SETUP.lock().unwrap_or_else(PoisonError::into_inner) = Some(cfg);
}

fn setup() -> Option<ClientConfig> {
    SETUP.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

fn serve_core() -> String {
    let env = match lil_platform::Env::from_process() {
        Ok(env) => env,
        Err(e) => return format!("Can't tell which LILITH folders to use: {e}"),
    };
    let caller: CallerKind = match format!("ui:{}", crate::APP).parse() {
        Ok(caller) => caller,
        Err(e) => return format!("ui:{} isn't a caller kind: {e}", crate::APP),
    };
    // The reports the last run couldn't send go first (Appendix M "App reports").
    let unsent =
        UNSENT.get_or_init(|| env.app_state_dir(crate::APP).join(diagnostics::UNSENT_FILE));
    diagnostics::load_unsent(unsent);
    session_run::run().began();
    let mut cfg = match ClientConfig::for_env(env, caller) {
        Ok(cfg) => cfg,
        Err(e) => return format!("Can't find this program's folder: {e}"),
    };
    // An app opens suite.toml's default workspace (ARCH-030: the session's choice, which
    // starts there), never a workspace file found above its data folder.
    let at = At::process("workspace.open_default");
    match lil_client::resolve_default_workspace(&cfg.env) {
        Ok(ws) => {
            cfg.workspace = ws.id;
            diagnostics::passed(&APP_STATE_UNUSABLE, &at);
        }
        // suite.toml itself can't be read or isn't valid: the core reports the file
        // (`store.file_unusable`), so the app doesn't report it again.
        Err(e) if !names_a_default_workspace(&cfg.env) => tracing::info!(
            error = %e,
            "suite.toml can't be used, which the core reports: the app starts without a workspace"
        ),
        Err(e) => {
            tracing::warn!(error = %e, "the default workspace can't be opened: the app starts without one");
            diagnostics::report(
                &APP_STATE_UNUSABLE,
                &at,
                "The default workspace can't be opened, so the app starts without one.",
                json!({}),
            );
        }
    }
    serve(cfg);
    String::new()
}

/// Whether `suite.toml` reads, is valid and names a default workspace: then a default workspace
/// that can't be resolved is one whose folder can't be opened.
fn names_a_default_workspace(env: &lil_platform::Env) -> bool {
    env.read_suite_toml()
        .ok()
        .and_then(|text| lil_schema::SuiteToml::parse(&text).ok())
        .and_then(|suite| suite.default_workspace)
        .is_some_and(|default| !default.is_empty())
}

/// The clock of how long the window was shown ([`session_run`]).
static CLOCK: LazyLock<SystemClock> = LazyLock::new(SystemClock::new);

fn note_window_shown() {
    session_run::run().window_shown(&*CLOCK);
}

fn note_first_input() {
    session_run::run().input();
}

fn note_qml_file(url: &str) {
    session_run::run().qml_file(url);
}

fn save_unsent_reports(clean: bool) {
    let Some(path) = UNSENT.get() else {
        return;
    };
    let session = clean
        .then(|| session_run::run().finished(&*CLOCK))
        .flatten();
    match diagnostics::save_unsent(path, session) {
        Ok(0) => {}
        Ok(n) => tracing::info!(
            reports = n,
            "reports unsent at close are kept for the next start"
        ),
        // As the reports dropped for want of a connection are (runtime::unlink_reports): with
        // no link left, the log is all there is.
        Err(e) => tracing::info!(
            error = %e,
            "the reports unsent at close couldn't be kept for the next start; they are lost"
        ),
    }
}

/// The app's log lasts for the process.
static LOG: OnceLock<lil_platform::logs::LogGuard> = OnceLock::new();

fn init_logs() -> String {
    let env = match lil_platform::Env::from_process() {
        Ok(env) => env,
        Err(e) => return format!("Can't tell which LILITH folders to use: {e}"),
    };
    match lil_platform::logs::init(&env, crate::QT_ARGV0) {
        Ok(guard) => {
            let _ = LOG.set(guard);
            String::new()
        }
        Err(e) => e.to_string(),
    }
}

fn log_line(line: &str) {
    let Ok(serde_json::Value::Object(mut fields)) = serde_json::from_str(line) else {
        tracing::info!(target: "qt", line, "log line");
        return;
    };
    let text = |fields: &serde_json::Map<String, serde_json::Value>, key: &str| {
        fields
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let event = text(&fields, "event");
    if event == "qt_msg" {
        diagnostics::log_qt_message(&fields);
        return;
    }
    fields.remove("event");
    let fields = serde_json::Value::Object(fields).to_string();
    tracing::info!(target: "app", event, fields, "app event");
}

/// `firstFrameMs` and `interactiveMs`, once noted.
static START_TIMES: Mutex<Vec<(&'static str, f64)>> = Mutex::new(Vec::new());

fn wait_for_exports() {
    let ended = crate::csv::WRITES.wait(crate::csv::CLOSE_WAIT, crate::csv::CLOSE_GRACE);
    let at = At::process("close.wait_for_writes");
    if !ended.stopped && ended.running == 0 {
        diagnostics::passed(&APP_WORKER_FAILED, &at);
    }
    if ended.stopped {
        diagnostics::report(
            &APP_WORKER_FAILED,
            &at,
            "Closing had to stop a write that took too long.",
            json!({"still_running": ended.running}),
        );
        tracing::warn!(
            still_running = ended.running,
            "closing told a write that took too long to stop: an export still writing leaves the \
             file you picked as it was and one past its last chunk replaces it, and a notification \
             setup goes on to the end of the step it is in"
        );
    }
    if ended.running > 0 {
        diagnostics::report(
            &APP_WORKER_FAILED,
            &at,
            "A write didn't stop as the app closed.",
            json!({"still_running": ended.running}),
        );
        tracing::error!(
            still_running = ended.running,
            "a write didn't stop as the app closed: an export may leave a .lil-tmp file beside the \
             file you picked, and a notification setup may be left part-way, which Set up or lil \
             doctor writes again"
        );
    }
}

fn export_file(token: &str) -> String {
    crate::exports::export_file(token)
}

fn report_ui_frozen(stalled_ms: u64) {
    runtime::queue_report(runtime::frozen_report(stalled_ms));
}

fn report_frozen_heartbeat() {
    runtime::queue_report(runtime::frozen_heartbeat());
}

fn note_start_time(what: &str, ms: f64) {
    let key = match what {
        "first_frame" => "firstFrameMs",
        "interactive" => "interactiveMs",
        _ => return,
    };
    {
        let mut times = START_TIMES.lock().unwrap_or_else(PoisonError::into_inner);
        times.retain(|(k, _)| *k != key);
        times.push((key, ms));
    }
    core_object::start_time_noted();
}

/// `Core.startTimes` as JSON.
fn start_times_json() -> String {
    let times = START_TIMES.lock().unwrap_or_else(PoisonError::into_inner);
    let map: serde_json::Map<String, serde_json::Value> = times
        .iter()
        .map(|(k, ms)| ((*k).to_string(), serde_json::Value::from(*ms)))
        .collect();
    serde_json::Value::Object(map).to_string()
}

fn env_left() -> Vec<String> {
    let names: Vec<String> = std::env::vars_os()
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .collect();
    crate::qt_env_to_clear(names.iter().map(String::as_str))
}
