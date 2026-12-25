//! The app's one reporting path (Appendix M "App reports"; QA-106, QA-118): every problem the app
//! meets in itself goes to Diagnostics through [`report`], and every good run of a background
//! operation through [`passed`] (or [`settled`], for an operation that runs once for good).
//!
//! - **A report** is `app/diagnostics.report {code, place, op?, message, data}`: `code` one the
//!   core lets an app report (`codes_meta`'s `app`), its place and operation an [`At`]
//!   (`file:<file name>` for a file the app keeps, `qml:<file>:<line> (<category>)` or
//!   `qt:<category>` for a Qt message, else `process:<the app's process name>`), and a
//!   `message` that names no path: [`enqueue`] leaves each path in it out, by the rule the core leaves them out of an
//!   engine's lines by ([`lil_platform::path_text::without_paths`]), so a Qt or QML warning's
//!   text, which can name any path, keeps none. [`report`] returns at once from any thread: the
//!   report joins the offline queue and the link's runtime sends it, in order, when it can.
//! - **Qt and QML warnings** (QA-118): each Qt message of warning level or above the app's log
//!   bridge receives ([`log_qt_message`]) is `ui.qt_warning` at [`At::qt_message`], with its
//!   category in `data`. It names no operation: it isn't a background failure.
//! - **The offline queue:** with no core link (no session, or one that isn't ready or doesn't
//!   share `diagnostics.v1`), reports wait, at most [`OFFLINE_REPORTS`] of them; past that the
//!   oldest is dropped and counted ([`Offline`]), and the next report sent carries how many in
//!   its `data` as `offline_dropped`. The link's runtime takes them once it is ready again.
//! - **A pass** is `{pass, place, op, settled?}`: the operation ran without failing (`settled`:
//!   it runs once for good on its subject, and this success settles it). At most one per code,
//!   place, operation and `settled` goes a second ([`PASS_EVERY`]). One made with no ready link
//!   is kept ([`OFFLINE_PASSES`] of them, one per code, place, operation and `settled`, the
//!   newest kept) and goes once the link is ready, after the queued reports: the app's state
//!   loads and its instance claim run before its session is ready.
//! - **At close** the link's runtime gives the queue a short flush before the session ends;
//!   what is still unsent is written to [`UNSENT_FILE`] in the app's local data
//!   ([`save_unsent`]) with the app's build id, each report with the time it was made
//!   (`data.made_at_ms`, which [`enqueue`] adds). The next start loads it first
//!   ([`load_unsent`]) and removes it once its reports are sent; a fix is judged per build, so
//!   it drops and counts the reports of another build. Behind them goes this session, when you
//!   used it and it ends cleanly ([`crate::session_run`]).
//!
//! The Qt bridge's runtime installs the link ([`install`]); without it (the Qt-free tests, an app
//! that hasn't started its runtime yet) reports and passes wait.

use std::collections::{HashMap, VecDeque};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use lil_platform::path_text::{self, Profile};
use lil_protocol::CodeSpec;
use serde_json::{Map, Value, json};

use crate::session_run;

/// The most reports kept while the app has no core link (Appendix M "Values").
pub const OFFLINE_REPORTS: usize = 256;
/// The least time between two passes of one code, place and operation.
pub const PASS_EVERY: Duration = Duration::from_secs(1);
/// The most code, place and operation triples whose last pass is kept, to hold [`PASS_EVERY`].
const PASSES_KEPT: usize = 256;
/// The most passes kept while the app has no ready core link (Appendix M "App reports").
pub const OFFLINE_PASSES: usize = 64;
/// The file in the app's local data that keeps the reports unsent at close for the next start.
pub const UNSENT_FILE: &str = "unsent-reports.json";
/// The largest [`UNSENT_FILE`] a start reads: a larger one is corrupt.
const UNSENT_MAX_BYTES: u64 = 1 << 20;

/// Where a report or pass is: its place and the app's operation that met it or ran (none for a
/// code that isn't a background failure, such as a Qt message's).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct At {
    place: String,
    op: Option<&'static str>,
}

impl At {
    /// The file at `path`, one the app keeps, in its operation `op`: `file:<file name>`, the
    /// file name alone, so no folder (the user's own among them) is ever sent. The core's live
    /// store keeps it, so different files are never one finding; the shareable bundle numbers
    /// it.
    pub fn file(op: &'static str, path: &Path) -> At {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| "unnamed".to_string());
        At {
            place: format!("file:{name}"),
            op: Some(op),
        }
    }

    /// The app's process, in its operation `op`: `process:<the app's process name>`
    /// (`process:lil-image`).
    pub fn process(op: &'static str) -> At {
        At {
            place: format!("process:{}", crate::QT_ARGV0),
            op: Some(op),
        }
    }

    /// A Qt message's place (Appendix M "App reports", QA-118), with no operation:
    /// `qml:<file>:<line> (<category>)` when it names a file, else `qt:<category>` (`default`
    /// for no category), so that two categories at one line are two findings.
    /// The file and line are the message's context's (`file`, a QML warning's URL, and `line`);
    /// with no file there, those `message` starts with (`<url>:<line>[:<column>]: `, as the QML
    /// engine writes a warning, [`message_location`]). `<file>` is repo-relative as Appendix K's
    /// source paths make it ([`lil_notes::repo_path`]), else the file name alone, so no folder
    /// of this PC is sent, and different files are never one finding; a
    /// `line` below 1 (none recorded) leaves `:<line>` out.
    pub fn qt_message(category: &str, file: &str, line: i64, message: &str) -> At {
        let category = match category.trim() {
            "" => "default",
            c => c,
        };
        let (file, line) = match file.trim() {
            "" => message_location(message).unwrap_or(("", 0)),
            file => (file, line),
        };
        let file = qml_file(file);
        let place = match (file.trim(), line) {
            ("", _) => format!("qt:{category}"),
            (file, line) if line > 0 => format!("qml:{file}:{line} ({category})"),
            (file, _) => format!("qml:{file} ({category})"),
        };
        At { place, op: None }
    }

    /// `<component>:<subject>`.
    pub fn place(&self) -> &str {
        &self.place
    }

    /// The operation's id, such as `app_state.load`; none for a code that isn't a background
    /// failure.
    pub fn op(&self) -> Option<&'static str> {
        self.op
    }
}

/// The QML file at `url` as a Qt message's place names it ([`At::qt_message`]).
pub fn qml_file(url: &str) -> String {
    let loc = lil_notes::repo_path(url.trim());
    if loc.unmapped {
        let name = loc.file.rsplit(['/', '\\']).next();
        return name.unwrap_or_default().to_string();
    }
    loc.file
}

/// The file and line a Qt message's text starts with, as the QML engine writes a warning:
/// `<url>:<line>: ` or `<url>:<line>:<column>: ` (or the text's end after the line), the URL
/// naming a file (a `/` or `\` in it, a `.` in its last name, no white space at its start and
/// no `: ` in it); `None` for any other text.
pub fn message_location(message: &str) -> Option<(&str, i64)> {
    let b = message.as_bytes();
    let digits = |from: usize| b[from..].iter().take_while(|c| c.is_ascii_digit()).count();
    for (i, _) in message.match_indices(':') {
        let n = digits(i + 1);
        if n == 0 {
            continue;
        }
        let mut end = i + 1 + n;
        if b.get(end) == Some(&b':') && digits(end + 1) > 0 {
            end += 1 + digits(end + 1);
        }
        let ends = end == b.len()
            || (b.get(end) == Some(&b':') && matches!(b.get(end + 1), None | Some(b' ')));
        let file = &message[..i];
        let name = file.rsplit(['/', '\\']).next().unwrap_or_default();
        if ends
            && file.contains(['/', '\\'])
            && name.contains('.')
            && !file.starts_with(char::is_whitespace)
            && !file.contains(": ")
        {
            let line = message[i + 1..i + 1 + n].parse().unwrap_or(0);
            return Some((file, line));
        }
    }
    None
}

/// One Qt message of the app's log bridge (its `qt_msg` line's fields: `type`, `category`,
/// `msg`, and `file` and `line` when its context names them) into the app's log; one of warning
/// level or above, a QML warning among them, is also reported (QA-118): `ui.qt_warning` at
/// [`At::qt_message`], its category in `data`, its message with its paths left out ([`enqueue`]).
pub fn log_qt_message(fields: &Map<String, Value>) {
    let text = |key: &str| fields.get(key).and_then(Value::as_str).unwrap_or_default();
    let (qt_category, msg) = (text("category"), text("msg"));
    let at = || {
        let line = fields.get("line").and_then(Value::as_i64).unwrap_or(0);
        At::qt_message(qt_category, text("file"), line, msg)
    };
    let data = || json!({"category": qt_category});
    match text("type") {
        "debug" => tracing::debug!(target: "qt", qt_category, "{msg}"),
        "info" => tracing::info!(target: "qt", qt_category, "{msg}"),
        "warning" => {
            tracing::warn!(target: "qt", qt_category, "{msg}");
            crate::diagnostics::report(&lil_protocol::codes::UI_QT_WARNING, &at(), msg, data());
        }
        _ => {
            tracing::error!(target: "qt", qt_category, "{msg}");
            crate::diagnostics::report(&lil_protocol::codes::UI_QT_WARNING, &at(), msg, data());
        }
    }
}

/// A report's `data` for the I/O error `e`: its kind (and the OS's code, when it has one), never
/// its text, which may name a path.
pub fn io_data(e: &std::io::Error) -> Value {
    match e.raw_os_error() {
        Some(code) => json!({"error_kind": format!("{:?}", e.kind()), "os_error": code}),
        None => json!({"error_kind": format!("{:?}", e.kind())}),
    }
}

/// Reports `code` at `at` (module docs): `message` names no path (the app redacts it before),
/// `data` an object of what helps tell the cause (an error's kind, a count). Returns at once.
pub fn report(code: &'static CodeSpec, at: &At, message: &str, data: Value) {
    // A background code's report names its operation, and only one's does (the core refuses
    // either mistake as `params.invalid`).
    debug_assert_eq!(
        at.op.is_some(),
        lil_protocol::codes_meta::meta(code.code).is_some_and(|m| m.background),
        "{} at {}: an operation goes with a background code, and only with one",
        code.code,
        at.place
    );
    let data = match data {
        Value::Object(map) => Value::Object(map),
        Value::Null => json!({}),
        other => json!({ "value": other }),
    };
    let mut report = json!({
        "code": code.code,
        "place": at.place,
        "message": message,
        "data": data,
    });
    if let Some(op) = at.op {
        report["op"] = json!(op);
    }
    enqueue(report);
}

/// `code`'s operation ran without failing at `at` (module docs): a good run toward a claimed
/// finding there. At most once per [`PASS_EVERY`]; kept while there is no ready link.
pub fn passed(code: &'static CodeSpec, at: &At) {
    pass(code, at, false);
}

/// `code`'s operation, which runs once for good on its subject, succeeded at `at` and settled
/// it (module docs): it counts as all the good runs a claim there needs.
pub fn settled(code: &'static CodeSpec, at: &At) {
    pass(code, at, true);
}

fn pass(code: &'static CodeSpec, at: &At, settled: bool) {
    let mut params = json!({"pass": code.code, "place": at.place, "op": at.op});
    if settled {
        params["settled"] = json!(true);
    }
    #[cfg(test)]
    let Some(params) = test_route::route(params) else {
        return;
    };
    if !due(
        &format!(
            "{}\n{}\n{}\n{settled}",
            code.code,
            at.place,
            at.op.unwrap_or_default()
        ),
        Instant::now(),
    ) {
        return;
    }
    match LINK.get() {
        Some(link) => (link.pass)(params),
        None => keep_pass(params),
    }
}

/// Keeps a pass the link couldn't send (module docs): at most [`OFFLINE_PASSES`], one of each,
/// the newest kept.
pub fn keep_pass(params: Value) {
    keep(&mut lock(&KEPT_PASSES), params);
}

/// `params` joins `kept` as its newest, replacing the same pass kept before; past
/// [`OFFLINE_PASSES`] the oldest goes.
fn keep(kept: &mut VecDeque<Value>, params: Value) {
    kept.retain(|p| *p != params);
    kept.push_back(params);
    while kept.len() > OFFLINE_PASSES {
        kept.pop_front();
    }
}

/// The passes kept for the link, oldest first; none is kept any more.
pub fn kept_passes() -> Vec<Value> {
    lock(&KEPT_PASSES).drain(..).collect()
}

/// Whether passes are kept for the link.
pub fn passes_kept() -> bool {
    !lock(&KEPT_PASSES).is_empty()
}

/// An `app/diagnostics.report` report (a code's, never a heartbeat), into the offline queue
/// with each path in its `message` left out ([`path_text::without_paths`], this user's
/// profile folder in its long and 8.3 forms) and the time it was made in its `data` as
/// `made_at_ms` (milliseconds since the Unix epoch), and the link told there is one to send.
/// Returns at once.
pub fn enqueue(report: Value) {
    static PROFILE: OnceLock<Profile> = OnceLock::new();
    let mut report = report;
    if let Some(message) = report.get_mut("message")
        && let Some(text) = message.as_str()
    {
        let profile =
            PROFILE.get_or_init(|| Profile::of(std::env::var("USERPROFILE").ok().as_deref()));
        let cut = path_text::without_paths(text, profile);
        *message = Value::String(cut);
    }
    #[cfg(test)]
    let Some(mut report) = test_route::route(report) else {
        return;
    };
    // A code with no operation has no pass: the session that met it is no good run of it.
    if let (None, Some(code), Some(place)) = (
        report.get("op"),
        report["code"].as_str(),
        report["place"].as_str(),
    ) {
        session_run::run().met(code, place);
    }
    let made_at_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    if let Some(data) = report.get_mut("data").and_then(Value::as_object_mut) {
        data.entry("made_at_ms").or_insert(json!(made_at_ms));
    }
    lock(&OFFLINE).push(report);
    wake();
}

/// What the Qt bridge's runtime gives the reporting path.
pub struct Link {
    /// A report waits: send what the queue holds if the link is ready ([`next`]).
    pub wake: fn(),
    /// A pass to send now if the link is ready, else to keep ([`keep_pass`]).
    pub pass: fn(Value),
}

static LINK: OnceLock<Link> = OnceLock::new();

/// Installs the runtime's link, once a process; a second install changes nothing.
pub fn install(link: Link) {
    let _ = LINK.set(link);
}

/// Tells the link a report waits.
fn wake() {
    if let Some(link) = LINK.get() {
        (link.wake)();
    }
}

/// The offline queue's next report, carrying in `data.offline_dropped` the reports dropped
/// since the last one sent; `None` when it is empty. The report is in flight until [`sent`] or
/// [`put_back`].
pub fn next() -> Option<Value> {
    lock(&OFFLINE).pop()
}

/// The report [`next`] gave reached the core, or was refused there.
pub fn sent() {
    lock(&OFFLINE).in_flight = None;
}

/// A report [`next`] gave that couldn't be sent (the connection was lost): first again.
pub fn put_back(report: Value) {
    lock(&OFFLINE).put_back(report);
}

/// Whether reports wait, or one is on its way.
pub fn waiting() -> bool {
    let offline = lock(&OFFLINE);
    !offline.reports.is_empty() || offline.in_flight.is_some()
}

/// At start: the reports the app's last run kept in `path` ([`save_unsent`]) go first in the
/// queue, before any this run made, when that run was this build; another build's are dropped
/// and counted. `path` is removed once the queue is next empty, so it lasts until they are sent.
/// A file that can't be read, or is corrupt, is removed and logged: it holds reports only.
pub fn load_unsent(path: &Path) {
    lock(&OFFLINE).load(path, lil_protocol::session::BUILD_ID);
}

/// At close, after the link's last flush: the reports still unsent (the one in flight among
/// them), then `session`, this session when it counts ([`crate::session_run`]), and the count of
/// those dropped, written to `path` with this build's id for the next start; `path` is removed
/// when nothing is left. Returns how many reports were written.
pub fn save_unsent(path: &Path, session: Option<Value>) -> std::io::Result<usize> {
    let mut offline = lock(&OFFLINE);
    if let Some(session) = session {
        offline.push(session);
    }
    offline.save(path, lil_protocol::session::BUILD_ID)
}

/// The report [`next`] gave may not have reached the core (its call failed other than by a
/// lost connection), so it isn't sent again: it is counted as dropped, and the next report sent
/// carries it in `offline_dropped`.
pub fn lost() {
    lock(&OFFLINE).lose_in_flight();
}

/// Counts a heartbeat dropped for want of a connection that takes it (the offline queue counts
/// its reports).
pub fn count_dropped() {
    DROPPED.fetch_add(1, Ordering::Relaxed);
}

/// How many reports and heartbeats were dropped since the app started.
pub fn dropped() -> u64 {
    DROPPED.load(Ordering::Relaxed)
}

static OFFLINE: Mutex<Offline> = Mutex::new(Offline::new());
static KEPT_PASSES: Mutex<VecDeque<Value>> = Mutex::new(VecDeque::new());
static DROPPED: AtomicU64 = AtomicU64::new(0);
static PASSES: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

/// Whether the pass of `key` goes at `now`: none of it within [`PASS_EVERY`]. Keeps at most
/// [`PASSES_KEPT`] keys; when full, those older than [`PASS_EVERY`] go, and a new key beyond
/// that goes without being kept.
fn due(key: &str, now: Instant) -> bool {
    let mut passes = lock(&PASSES);
    let passes = passes.get_or_insert_with(HashMap::new);
    if passes
        .get(key)
        .is_some_and(|last| now.duration_since(*last) < PASS_EVERY)
    {
        return false;
    }
    if passes.len() >= PASSES_KEPT && !passes.contains_key(key) {
        passes.retain(|_, last| now.duration_since(*last) < PASS_EVERY);
    }
    if passes.len() < PASSES_KEPT || passes.contains_key(key) {
        passes.insert(key.to_string(), now);
    }
    true
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The offline queue (module docs): at most [`OFFLINE_REPORTS`] reports, oldest first, how many
/// were dropped since one was last taken out, the one taken out and not yet sent, and the file
/// of the last run's unsent reports while they wait.
#[derive(Debug, Default)]
pub struct Offline {
    reports: VecDeque<Value>,
    dropped: u64,
    in_flight: Option<Value>,
    loaded_from: Option<PathBuf>,
}

impl Offline {
    pub const fn new() -> Offline {
        Offline {
            reports: VecDeque::new(),
            dropped: 0,
            in_flight: None,
            loaded_from: None,
        }
    }

    /// `report` joins the end; when the queue is full, the oldest is dropped and counted.
    pub fn push(&mut self, report: Value) {
        if self.reports.len() >= OFFLINE_REPORTS
            && let Some(oldest) = self.reports.pop_front()
        {
            self.drop_one(&oldest);
        }
        self.reports.push_back(report);
    }

    /// The oldest report, carrying in `data.offline_dropped` (added to what it carries already)
    /// how many were dropped since one was last taken; the count starts again. It is in flight
    /// until sent or put back. When the queue is empty, the last run's file, if one was loaded,
    /// is removed: its reports went.
    pub fn pop(&mut self) -> Option<Value> {
        let Some(mut report) = self.reports.pop_front() else {
            if let Some(path) = self.loaded_from.take()
                && let Err(e) = std::fs::remove_file(&path)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                tracing::info!(error = %e, "the last run's unsent reports were sent, but their file couldn't be removed");
            }
            return None;
        };
        if self.dropped > 0 {
            let total = carried(&report) + self.dropped;
            // A session has no data: the next report carries the count.
            if let Some(data) = report.get_mut("data").and_then(Value::as_object_mut) {
                data.insert("offline_dropped".into(), json!(total));
                self.dropped = 0;
            }
        }
        self.in_flight = Some(report.clone());
        Some(report)
    }

    /// `report`, taken by [`Offline::pop`] and not sent, is first again; when the queue is
    /// full it is the oldest, so it is the one dropped.
    pub fn put_back(&mut self, report: Value) {
        self.in_flight = None;
        if self.reports.len() >= OFFLINE_REPORTS {
            self.drop_one(&report);
        } else {
            self.reports.push_front(report);
        }
    }

    /// How many reports wait.
    pub fn len(&self) -> usize {
        self.reports.len()
    }

    /// Whether none waits.
    pub fn is_empty(&self) -> bool {
        self.reports.is_empty()
    }

    /// The reports of `path` ([`Offline::save`]) go first, then those queued already; past
    /// [`OFFLINE_REPORTS`] the oldest are dropped and counted, with the count the file kept.
    /// Reports another build than `build` kept are dropped and counted. `path` is removed at
    /// the next [`Offline::pop`] that finds the queue empty. A file larger than
    /// [`UNSENT_MAX_BYTES`], or one that isn't the reports [`Offline::save`] writes, is corrupt:
    /// it is removed at once.
    pub fn load(&mut self, path: &Path, build: &str) {
        let mut text = String::new();
        let read = std::fs::File::open(path)
            .and_then(|f| f.take(UNSENT_MAX_BYTES + 1).read_to_string(&mut text));
        match read {
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
            Err(e) => {
                let _ = std::fs::remove_file(path);
                tracing::info!(error = %e, "the last run's unsent reports can't be read; their file was removed");
                return;
            }
        }
        let Some(kept) = unsent_file(&text) else {
            let _ = std::fs::remove_file(path);
            tracing::info!("the last run's unsent reports are corrupt; their file was removed");
            return;
        };
        let now = std::mem::take(&mut self.reports);
        self.dropped += kept["offline_dropped"].as_u64().unwrap_or(0);
        let reports = kept["reports"].as_array().into_iter().flatten();
        if kept["build"] == build {
            for report in reports {
                self.push(report.clone());
            }
        } else {
            for report in reports {
                self.drop_one(report);
            }
        }
        for report in now {
            self.push(report);
        }
        self.loaded_from = Some(path.to_path_buf());
    }

    /// Writes the reports unsent, the one in flight first, the drop count and `build`, the
    /// app's build id, to `path` (through a temporary file beside it), or removes `path` when
    /// there are none; how many reports were written.
    pub fn save(&mut self, path: &Path, build: &str) -> std::io::Result<usize> {
        let reports: Vec<Value> = self
            .in_flight
            .take()
            .into_iter()
            .chain(self.reports.drain(..))
            .collect();
        let dropped = std::mem::take(&mut self.dropped);
        if reports.is_empty() && dropped == 0 {
            return match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(0),
            };
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let temp = path.with_extension("json.tmp");
        let text =
            json!({"build": build, "reports": reports, "offline_dropped": dropped}).to_string();
        std::fs::write(&temp, text)?;
        std::fs::rename(&temp, path)?;
        Ok(reports.len())
    }

    /// The report in flight is dropped and counted ([`lost`]).
    pub fn lose_in_flight(&mut self) {
        if let Some(report) = self.in_flight.take() {
            self.drop_one(&report);
        }
    }

    /// Drops `report`, with the drops it carried. A session is no report: it isn't counted.
    fn drop_one(&mut self, report: &Value) {
        if report.get("session").is_some() {
            return;
        }
        let n = 1 + carried(report);
        self.dropped += n;
        DROPPED.fetch_add(n, Ordering::Relaxed);
    }
}

/// `text`, an [`UNSENT_FILE`] read to one byte past [`UNSENT_MAX_BYTES`], when it is what
/// [`Offline::save`] writes: no larger than that, `{build, reports, offline_dropped}` with each
/// report `{code, place, op?, message, data}` or `{session}`.
fn unsent_file(text: &str) -> Option<Value> {
    if text.len() as u64 > UNSENT_MAX_BYTES {
        return None;
    }
    let kept: Value = serde_json::from_str(text).ok()?;
    let is_report = |r: &Value| {
        let report = ["code", "place", "message"]
            .iter()
            .all(|k| r[k].is_string())
            && (r["op"].is_null() || r["op"].is_string())
            && r["data"].is_object();
        report || r["session"].is_object()
    };
    let fits = kept["build"].is_string()
        && kept["offline_dropped"].is_u64()
        && kept["reports"].as_array()?.iter().all(is_report);
    fits.then_some(kept)
}

/// The `offline_dropped` a report carries already.
fn carried(report: &Value) -> u64 {
    report["data"]["offline_dropped"].as_u64().unwrap_or(0)
}

/// Where this thread's reports go in the unit tests: discarded unless the test asks, so the
/// many tests that force a failure in parallel never fill the process's one queue.
#[cfg(test)]
pub(crate) mod test_route {
    use std::cell::RefCell;

    use serde_json::Value;

    /// What a thread's reports and passes do in the unit tests.
    // `Global` is the Qt runtime's tests' (feature `qt`).
    #[cfg_attr(not(feature = "qt"), allow(dead_code))]
    enum Route {
        Discard,
        Capture(Vec<Value>),
        Global,
    }

    thread_local! {
        static ROUTE: RefCell<Route> = const { RefCell::new(Route::Discard) };
    }

    /// `params`, a report or a pass, when it goes on to the process's queue or link; `None`
    /// when this thread's route took it (captured, or discarded).
    pub(crate) fn route(params: Value) -> Option<Value> {
        ROUTE.with(|r| match &mut *r.borrow_mut() {
            Route::Discard => None,
            Route::Capture(seen) => {
                seen.push(params);
                None
            }
            Route::Global => Some(params),
        })
    }

    /// Runs `f`, capturing what this thread reports and passes, in order.
    pub fn capture<T>(f: impl FnOnce() -> T) -> (T, Vec<Value>) {
        let before = ROUTE.with(|r| r.replace(Route::Capture(Vec::new())));
        let out = f();
        let seen = ROUTE.with(|r| r.replace(before));
        match seen {
            Route::Capture(seen) => (out, seen),
            _ => unreachable!("the route was set above"),
        }
    }

    /// Each app background failure's report and pass, as lil-core's failure-mode table sends
    /// them (`crates/lil-protocol/tests/fixtures/app_reports.json`), by the table's fixture name.
    const APP_REPORTS: &str = include_str!("../../lil-protocol/tests/fixtures/app_reports.json");

    /// The report and pass of [`APP_REPORTS`] named `fixture`.
    pub fn app_report(fixture: &str) -> (Value, Value) {
        let all: Value = serde_json::from_str(APP_REPORTS).expect("app_reports.json is JSON");
        let entry = &all[fixture];
        assert!(entry.is_object(), "app_reports.json has no {fixture}");
        (entry["report"].clone(), entry["pass"].clone())
    }

    /// `seen`, a report this crate made, is `fixture`'s: the same code, place, operation and
    /// message (its data says what this run met).
    pub fn assert_is_report_of(seen: &Value, fixture: &str) {
        let (report, _) = app_report(fixture);
        for key in ["code", "place", "op", "message"] {
            assert_eq!(seen[key], report[key], "{key} of {seen}, against {fixture}");
        }
    }

    /// This thread's reports and passes go on to the process's queue and link, as an app's do.
    #[cfg_attr(not(feature = "qt"), allow(dead_code))]
    pub fn send_globally() {
        ROUTE.with(|r| *r.borrow_mut() = Route::Global);
    }
}

#[cfg(test)]
mod tests {
    use super::test_route::capture;
    use super::*;

    fn report_n(n: u64) -> Value {
        json!({"code": "app.worker_failed", "place": "process:lil-image", "op": "t.n",
               "message": "m", "data": {"n": n}})
    }

    /// Appendix M "App reports" (QA-118): reports made with no core link wait, in order, and go
    /// at reconnect; the first sent carries no drop count when none was dropped.
    #[test] // spec: QA-118
    fn offline_reports_wait_and_go_in_order() {
        let mut q = Offline::new();
        for n in 0..3 {
            q.push(report_n(n));
        }
        assert_eq!(q.len(), 3);
        let sent: Vec<u64> = std::iter::from_fn(|| q.pop())
            .map(|r| {
                assert!(r["data"].get("offline_dropped").is_none(), "{r}");
                r["data"]["n"].as_u64().unwrap()
            })
            .collect();
        assert_eq!(sent, [0, 1, 2]);
        assert!(q.is_empty());
    }

    /// Appendix M "App reports" (QA-118): past 256 the oldest is dropped; the next report sent
    /// carries how many in `data.offline_dropped`, and the count starts again. A report put back
    /// unsent keeps its count, and dropping it later counts it with what it carried.
    #[test] // spec: QA-118
    fn the_oldest_is_dropped_and_counted_on_the_next_sent() {
        let dropped_before = dropped();
        let mut q = Offline::new();
        for n in 0..(OFFLINE_REPORTS as u64 + 3) {
            q.push(report_n(n));
        }
        assert_eq!(q.len(), OFFLINE_REPORTS);
        let first = q.pop().unwrap();
        assert_eq!(first["data"]["n"], 3, "the three oldest went");
        assert_eq!(first["data"]["offline_dropped"], 3, "{first}");
        let second = q.pop().unwrap();
        assert!(second["data"].get("offline_dropped").is_none(), "{second}");
        assert!(dropped() >= dropped_before + 3);

        // The first one, not sent after all, is first again with its count.
        q.put_back(first);
        // Full again: the oldest, the one put back, is the one dropped, with the 3 it carried.
        q.push(report_n(1000));
        q.push(report_n(1001));
        assert_eq!(q.len(), OFFLINE_REPORTS);
        let next = q.pop().unwrap();
        assert_eq!(next["data"]["n"], 5, "{next}");
        assert_eq!(next["data"]["offline_dropped"], 4, "{next}");
    }

    /// A pass of one code, place and operation goes at most once a second; others are their
    /// own.
    #[test]
    fn passes_are_held_to_one_a_second_each() {
        let t0 = Instant::now();
        let key = |n: usize| format!("test.code\nprocess:t\nop.{n}");
        assert!(due(&key(0), t0));
        assert!(!due(&key(0), t0 + Duration::from_millis(500)));
        assert!(due(&key(1), t0 + Duration::from_millis(500)));
        assert!(due(&key(0), t0 + PASS_EVERY));
    }

    /// A file's place is its file name alone; the process's is the app's process name.
    #[test] // spec: QA-113
    fn a_place_names_the_file_alone_or_the_process() {
        let at = At::file("app_state.load", Path::new("C:/Users/<user>/x/state.json"));
        assert_eq!(at.place(), "file:state.json");
        assert_eq!(at.op(), Some("app_state.load"));
        assert_eq!(At::process("p.q").place(), "process:lil-image");
        // The live place keeps the file's name, so two files are two places.
        assert_eq!(
            At::file("x.op", Path::new(r"D:\Clients\Sample\notes.txt")).place(),
            "file:notes.txt"
        );
        assert_eq!(
            At::file("x.op", Path::new(r"D:\Clients\Sample\other.txt")).place(),
            "file:other.txt"
        );
    }

    /// QA-118: a Qt message's place is `qml:<file>:<line> (<category>)` when it names a file,
    /// repo-relative
    /// as Appendix K's source paths make it (a `qrc:` URL of a suite module, or a file inside
    /// the checkout), else its file name alone; `qt:<category>` when it names none. Its report
    /// names no operation.
    #[test] // spec: QA-118, QA-113
    fn a_qt_message_s_place_is_its_file_and_line_or_its_category() {
        let place = |category: &str, file: &str, line: i64| {
            At::qt_message(category, file, line, "").place().to_string()
        };
        let shell = "qrc:/qt/qml/Lilith/UiKit/qml/shell/ShellWindow.qml";
        assert_eq!(
            place("default", shell, 40),
            "qml:apps/lil-ui-kit/qml/shell/ShellWindow.qml:40 (default)"
        );
        assert_eq!(
            place(
                "js",
                "file:///C:/src/LILITH/apps/lil-ui-kit/qml/Theme.qml",
                3
            ),
            "qml:apps/lil-ui-kit/qml/Theme.qml:3 (js)"
        );
        // A module of Qt's own, a local file outside the checkout: the file name alone.
        assert_eq!(
            place(
                "default",
                "qrc:/qt-project.org/imports/QtQuick/Controls/Button.qml",
                12
            ),
            "qml:Button.qml:12 (default)"
        );
        assert_eq!(
            place("default", r"\\?\D:\Work\Client\x.qml", 5),
            "qml:x.qml:5 (default)"
        );
        // An unmapped file keeps its name, so two files at one line are two
        // places; the shareable bundle numbers them.
        assert_eq!(
            place("default", r"D:\Clients\Sample\x.txt", 5),
            "qml:x.txt:5 (default)"
        );
        assert_eq!(
            place("default", r"D:\Clients\Sample\y.cpp", 5),
            "qml:y.cpp:5 (default)"
        );
        // No line recorded; no file; no category.
        assert_eq!(
            place("default", shell, 0),
            "qml:apps/lil-ui-kit/qml/shell/ShellWindow.qml (default)"
        );
        assert_eq!(place("qt.qpa.fonts", "", 0), "qt:qt.qpa.fonts");
        assert_eq!(place(" ", "  ", 7), "qt:default");
        // Two categories at one line are two places.
        assert_ne!(
            place("default", shell, 40),
            place("qt.qml.binding", shell, 40)
        );
        assert_eq!(At::qt_message("default", shell, 40, "").op(), None);
    }

    /// QA-118: with no file in its context, a Qt message's place is the file and line its text
    /// starts with, as the QML engine writes a warning; a context's file comes first, and a
    /// text that starts with no file leaves the category.
    #[test] // spec: QA-118
    fn a_qml_warning_with_no_context_is_placed_by_its_text() {
        let shell = "qrc:/qt/qml/Lilith/UiKit/qml/shell/ShellWindow.qml";
        let at = |file: &str, line: i64, message: &str| {
            At::qt_message("default", file, line, message)
                .place()
                .to_string()
        };
        let warning = format!("{shell}:40:5: TypeError: Cannot read property 'width' of null");
        assert_eq!(
            at("", 0, &warning),
            "qml:apps/lil-ui-kit/qml/shell/ShellWindow.qml:40 (default)"
        );
        assert_eq!(
            at(
                "",
                0,
                &format!("{shell}:12: Unable to assign [undefined] to int")
            ),
            "qml:apps/lil-ui-kit/qml/shell/ShellWindow.qml:12 (default)"
        );
        assert_eq!(
            at("", 0, "file:///C:/Users/Fake User/Sketch/Main.qml:7"),
            "qml:Main.qml:7 (default)"
        );
        // The context's file and line, when there are any, over the text's.
        assert_eq!(
            at(shell, 41, &warning),
            "qml:apps/lil-ui-kit/qml/shell/ShellWindow.qml:41 (default)"
        );
        // Neither: the category.
        for text in [
            "QFile::open: No file name specified",
            "Unable to open default EUDC font: \"C:\\Windows\\Fonts\\EUDC.TTE\"",
            "Error: see qml/shell/ShellWindow.qml:40: x",
            "QQmlApplicationEngine failed to load component",
            "Retrying in 1:30: please wait",
            "",
        ] {
            assert_eq!(at("", 0, text), "qt:default", "{text}");
        }
    }

    /// The Qt and QML warnings of `crates/lil-protocol/tests/fixtures/qt_warnings.json`, each the
    /// log bridge's line and the report the app makes of it (none below warning level), which
    /// lil-core's `app_reports` sends to a core.
    const QT_WARNINGS: &str = include_str!("../../lil-protocol/tests/fixtures/qt_warnings.json");

    /// QA-118: each Qt message of warning level or above the log bridge hands the app's log is
    /// reported, `ui.qt_warning` at its file and line (its context's, else its text's) or its
    /// category, with its category in `data` and its paths left out; a debug or info message
    /// isn't.
    #[test] // spec: QA-118
    fn a_qt_warning_line_is_reported_as_the_fixture_says() {
        let all: Value = serde_json::from_str(QT_WARNINGS).expect("qt_warnings.json is JSON");
        let all = all.as_array().expect("an array");
        assert!(all.len() >= 2);
        for case in all {
            let fields = case["line"].as_object().expect("a line is an object");
            let ((), seen) = capture(|| log_qt_message(fields));
            let wanted: Vec<Value> = case["report"]
                .as_object()
                .map(|_| case["report"].clone())
                .into_iter()
                .collect();
            assert_eq!(seen, wanted, "{}", case["line"]);
        }
    }

    /// Every report's message goes out with its local paths left out ([`enqueue`]), by the
    /// core's rule.
    #[test] // spec: QA-118
    fn a_report_s_message_names_no_path() {
        let ((), seen) = capture(|| {
            report(
                &lil_protocol::codes::UI_QT_WARNING,
                &At::qt_message("default", "", 0, ""),
                r"QFile::open: cannot open D:\Work\Client Files\notes.txt (denied)",
                json!({"category": "default"}),
            )
        });
        assert_eq!(seen[0]["message"], "QFile::open: cannot open <path>");
    }

    /// A background code's report names its operation, and only a background code's does.
    #[test]
    #[cfg(debug_assertions)]
    #[should_panic(expected = "an operation goes with a background code")]
    fn a_qt_warning_with_an_operation_is_a_mistake() {
        report(
            &lil_protocol::codes::UI_QT_WARNING,
            &At::process("p.q"),
            "m",
            json!({}),
        );
    }

    /// A report is the wire's `{code, place, op, message, data}`.
    #[test] // spec: QA-118
    fn a_report_has_its_code_place_operation_and_data() {
        let ((), seen) = capture(|| {
            report(
                &lil_protocol::codes::APP_WORKER_FAILED,
                &At::process("setup.check"),
                "The setup check didn't start.",
                json!({"error_kind": "Other"}),
            )
        });
        assert_eq!(
            seen,
            [json!({
                "code": "app.worker_failed",
                "place": "process:lil-image",
                "op": "setup.check",
                "message": "The setup check didn't start.",
                "data": {"error_kind": "Other"},
            })]
        );
    }

    /// Appendix M "App reports": passes made with no ready link are kept, one of each code,
    /// place, operation and `settled`, the newest kept past 64.
    #[test] // spec: QA-114, QA-118
    fn passes_are_kept_one_of_each_the_newest() {
        let p = |n: usize, settled: bool| {
            json!({"pass": "app.worker_failed", "place": "process:lil-image",
                   "op": format!("t.{n}"), "settled": settled})
        };
        let mut kept = VecDeque::new();
        keep(&mut kept, p(0, false));
        keep(&mut kept, p(1, false));
        keep(&mut kept, p(0, true));
        keep(&mut kept, p(0, false));
        assert_eq!(kept, [p(1, false), p(0, true), p(0, false)]);
        for n in 0..OFFLINE_PASSES + 5 {
            keep(&mut kept, p(n + 100, false));
        }
        assert_eq!(kept.len(), OFFLINE_PASSES);
        assert_eq!(kept.front(), Some(&p(105, false)));
        assert_eq!(kept.back(), Some(&p(OFFLINE_PASSES + 104, false)));
    }

    /// Appendix M "App reports": the reports unsent at close, the one in flight first, are
    /// written with the drop count and the build; the next start of that build sends them
    /// before its own, in order, the first carrying the count, and removes the file once they
    /// are sent. Nothing unsent leaves no file.
    #[test] // spec: QA-106, QA-118
    fn unsent_reports_go_at_the_next_start() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(UNSENT_FILE);
        let mut closing = Offline::new();
        for n in 0..3 {
            closing.push(report_n(n));
        }
        closing.dropped = 2;
        let in_flight = closing.pop().unwrap();
        assert_eq!(in_flight["data"]["offline_dropped"], 2);
        assert_eq!(closing.save(&path, "1.0.0+a").unwrap(), 3);
        assert!(closing.is_empty());
        let kept: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(kept["build"], "1.0.0+a", "{kept}");

        let mut next = Offline::new();
        next.push(report_n(10));
        next.load(&path, "1.0.0+a");
        assert_eq!(next.len(), 4);
        let sent: Vec<Value> = std::iter::from_fn(|| {
            let r = next.pop();
            next.in_flight = None;
            r
        })
        .collect();
        let ns: Vec<u64> = sent
            .iter()
            .map(|r| r["data"]["n"].as_u64().unwrap())
            .collect();
        assert_eq!(ns, [0, 1, 2, 10], "the last run's first, in order");
        assert_eq!(sent[0]["data"]["offline_dropped"], 2, "{}", sent[0]);
        assert!(sent[1]["data"].get("offline_dropped").is_none());
        assert!(!path.exists(), "removed once its reports went");

        // A start that finds no file, and a close with nothing unsent, leave none.
        let mut empty = Offline::new();
        empty.load(&path, "1.0.0+a");
        assert!(empty.is_empty());
        assert_eq!(empty.save(&path, "1.0.0+a").unwrap(), 0);
        assert!(!path.exists());
    }

    /// Appendix M "App sessions": the session goes behind its own reports and before the next
    /// run's; it carries no count of drops, and isn't one when another build finds it.
    #[test] // spec: QA-106, QA-114
    fn a_session_goes_after_its_own_reports() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(UNSENT_FILE);
        let session = json!({"session": {"began_ms": 1}});
        let close = |reports: u64| {
            let mut closing = Offline::new();
            (0..reports).for_each(|n| closing.push(report_n(n)));
            closing.push(session.clone());
            closing.save(&path, "1.0.0+a").unwrap();
        };
        close(1);
        let mut next = Offline::new();
        next.load(&path, "1.0.0+a");
        next.push(report_n(10));
        assert_eq!(next.pop(), Some(report_n(0)));
        next.dropped = 3;
        assert_eq!(next.pop(), Some(session.clone()));
        next.lose_in_flight();
        assert_eq!(next.pop().unwrap()["data"]["offline_dropped"], 3);

        close(0);
        let mut other = Offline::new();
        other.load(&path, "1.0.1+b");
        assert!(other.is_empty());
        assert_eq!(other.dropped, 0);
    }

    /// Appendix M "App reports": a fix is judged per build, so the reports another build kept
    /// are not sent by this one: they are dropped and counted, with the count the file kept,
    /// and the next report sent carries it. The file goes as if they were sent.
    #[test] // spec: QA-106, QA-118
    fn another_build_s_unsent_reports_are_dropped_and_counted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(UNSENT_FILE);
        let mut closing = Offline::new();
        for n in 0..3 {
            closing.push(report_n(n));
        }
        closing.dropped = 2;
        assert_eq!(closing.save(&path, "1.0.0+a").unwrap(), 3);

        let mut next = Offline::new();
        next.load(&path, "1.0.1+b");
        assert!(next.is_empty(), "none of the old build's goes");
        next.push(report_n(10));
        let sent = next.pop().unwrap();
        assert_eq!(sent["data"]["n"], 10);
        assert_eq!(
            sent["data"]["offline_dropped"], 5,
            "three reports and two drops: {sent}"
        );
        next.in_flight = None;
        assert!(next.pop().is_none());
        assert!(!path.exists(), "removed as if its reports went");
    }

    /// Appendix M "App reports": an unsent-reports file larger than 1 MiB, or one that isn't
    /// the reports a close writes, is corrupt: the next start removes it and sends none of it.
    #[test] // spec: QA-106
    fn a_corrupt_unsent_file_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(UNSENT_FILE);
        let report = report_n(0);
        let file = |reports: Value| json!({"build": "b", "reports": reports, "offline_dropped": 0});
        let mut not_a_report = report.clone();
        not_a_report["data"] = json!("text");
        let mut no_code = report.clone();
        no_code.as_object_mut().unwrap().remove("code");
        let large = json!({"build": "b", "offline_dropped": 0,
                           "reports": [report.clone()], "pad": "x".repeat(1 << 20)});
        for corrupt in [
            "not JSON".to_string(),
            json!([report.clone()]).to_string(),
            json!({"reports": [report.clone()], "offline_dropped": 0}).to_string(),
            file(json!([report.clone(), not_a_report])).to_string(),
            file(json!([no_code])).to_string(),
            file(json!([report.clone(), 7])).to_string(),
            large.to_string(),
        ] {
            std::fs::write(&path, &corrupt).unwrap();
            let mut next = Offline::new();
            next.load(&path, "b");
            assert!(next.is_empty(), "{}", &corrupt[..corrupt.len().min(200)]);
            assert!(!path.exists(), "{}", &corrupt[..corrupt.len().min(200)]);
        }
        // The same report in a file of the right shape and size goes.
        std::fs::write(&path, file(json!([report.clone()])).to_string()).unwrap();
        let mut next = Offline::new();
        next.load(&path, "b");
        assert_eq!(next.pop(), Some(report));
    }

    /// Appendix M "App reports": a report whose call failed other than by a lost connection is
    /// not sent again; it is counted as dropped, with what it carried, and the next report sent
    /// carries the count.
    #[test] // spec: QA-118
    fn a_lost_report_is_carried_by_the_next() {
        let mut q = Offline::new();
        q.push(report_n(0));
        q.push(report_n(1));
        q.dropped = 1;
        let first = q.pop().unwrap();
        assert_eq!(first["data"]["offline_dropped"], 1);
        q.lose_in_flight();
        assert!(q.in_flight.is_none());
        let second = q.pop().unwrap();
        assert_eq!(second["data"]["n"], 1);
        assert_eq!(second["data"]["offline_dropped"], 2, "{second}");
    }
}
