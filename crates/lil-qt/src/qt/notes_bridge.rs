//! `NotesBridge` (module `Lilith.Core`; plan 4e, Task 8): Point and note for QML. What a capture
//! holds, and every rule of how a pick becomes a note, is [`crate::notes_capture`]'s; this is the
//! Qt wrapper. The shell makes one (`ShellWindow.notes`).
//!
//! - **Properties:** `core` (the `Core` singleton, or any object with its API: the build stamp's
//!   `sourceCommit`, `sourceDirty` and `planBranch`, and `diagnostics.recent`), `eventLog` (the
//!   shell's `EventLogModel`), `shim` (`LilShim`, which takes the pictures), `dir` (the note
//!   store's folder; empty: this channel's `Env::dev_notes_dir()`), `repo` (the checkout the note
//!   runner works on, where a note's change is read; empty: the checkout that holds this app's
//!   folder, as for the `lil.exe` beside it, `lil_notes::cli::checkout_of`), `logDir` (the app log's
//!   folder; empty: this channel's logs folder), `profileLabels` and `profileFolders` (the
//!   Claude Code profile labels and `config_dir` folders the app knows, which every captured
//!   string is scrubbed of, ARCH-121; empty while the app reads none), `polling` (P4e-R8,
//!   below) and, read-only, `error` (the last call's failure in words;
//!   empty after one that worked), `stamped` (whether the build has a source stamp, the same
//!   check `capture` and `save` make: without one every note is big, QA-097) and `workerProblem`
//!   (below).
//! - **`capture(picksJson, contextJson, kind)`**: `describeItem`'s maps (or the picker's
//!   `picks`) and `ShellWindow.noteContext()`, as JSON, and the kind (`change`, `broken` or
//!   `idea`): the draft's id. The draft is saved with its pictures at once; `diagnostics.recent`
//!   is asked for then, and its rows are added to the draft when the answer comes (unless the
//!   note was sent by then). Empty only for an unknown kind. A note's lock held by another
//!   program can block the GUI thread for up to about 10 s on a capture (it waits for the lock
//!   twice).
//! - **`save(id, text, kind, size)`**, **`send(id)`**, **`reply(id, text)`**, **`approve(id)`**,
//!   **`reject(id)`**, **`makeBig(id)`** and **`resendMasked(id)`**: the owner's moves (Appendix K,
//!   "Who makes each move"), each true when it was made. The owner's text is written as it is.
//!   `resendMasked` writes the `.masked.png` copies through the shim first. A move that isn't the
//!   owner's (the worker's or the orchestrator's) is refused and the note left as it was. A
//!   `send`, `reply` or `resendMasked` that leaves a small note `queued` starts the note runner
//!   ([`crate::notes_worker`], P4e-R9).
//! - **`noteJson(id)`**: `{note, state}`, `note.json` and `state.json` as JSON text; empty when
//!   there is no such note.
//! - **The Point and note panel's reads** (Task 9, QA-096), each through `lil-notes`
//!   ([`lil_notes::run_files`]): `suggestedSize(id, kind)` (`{size, reason}` for the draft's
//!   pointed parts and `kind`, big in an unstamped build); `fileUrl(id, name)` (a `file:` URL of a
//!   file of the note's folder or its `run/`, once checked to be inside it; empty, with `error`
//!   set, otherwise); `runPictures(id)` (`[{n, before, after}]`, each a checked URL or empty);
//!   `runReport(id)` (`run/report.json`, substituted as a capture is, ARCH-121; empty without
//!   one); `changeDiff(id)` (`{text, hidden, why}`, the change the owner reads before anything of
//!   it runs: read whole from git each time, never `run/diff.patch` and never substituted, every
//!   hidden character shown by its code, [`crate::notes_worker::change_diff`], P4e-R13);
//!   `progress(id, last)` (the last lines of `run/log.jsonl` in words, substituted, as a JSON
//!   array).
//! - **`tryBuild(id)`**: "Try this build" (P4e-R10): asks to start the runner's image app
//!   (`lil_notes::RunnerPaths::exe` of the store's folder, `lil_notes::runner_exe`'s) beside this
//!   app, on the note's own test channel with an empty test root ([`crate::notes_try`]), and
//!   true; false with `error` set when the runner has no build or it isn't the note's (checked
//!   again at the call, `Store::build_holds`). The roots and the start are made on a thread of
//!   their own, and `tried(ok)` then says how it went, with `error` set when the build isn't
//!   there or didn't start. Nothing of this app or its core is stopped. `buildHolds(id)` says
//!   whether the build is the note's, for the button, and `hasBuild()` whether the runner has a
//!   build at all; `lastTried()` is the last start asked for, as `{exe, channel, root, args}` JSON
//!   (empty for none), and a test runner that called `lil_qt::record_tried_starts` only records
//!   starts and keeps tried roots in its own temporary folder.
//! - **`runChecks(id)`**: "Run checks" (QA-096, P4e-R13), the owner's once they have read a
//!   proposed small note's change: asks for its checks and starts the note runner, which runs
//!   them; true when asked for, false with `error` in words for any other note. The start sets
//!   `workerProblem` as below. **`checksStatus(id)`**: `{state, words, files, grabsLeftOut}`
//!   ([`crate::notes_worker::checks_status`]), the panel's status line and which changed parts
//!   have pictures.
//! - **`startWorker()`**: at the app's start, starts the note runner when a small note waits for
//!   it (`queued` or `waiting_quota`) or a proposed one's checks were asked for. Each start of the runner sets `workerProblem`: empty when
//!   it started, else in words why not and what to do (its `lil.exe` isn't beside the app, or it
//!   didn't start); the note stays `queued` either way. A test runner that called
//!   `lil_qt::record_tried_starts` starts no runner.
//! - **`appMayMove(size, from, to)`**: lil-notes' `app_may_move`, the owner's moves the panel's
//!   buttons mirror (`qml/notes/NoteStates.js`); a test holds the mirror to it.
//! - **The list model** (the notes of the store, oldest first): roles `noteId`, `app`, `kind`,
//!   `size` (the size now), `state` and `createdUtc`; `get(row)` gives the row as a map, and
//!   `refresh()` reads the store again. While `polling` is true it rereads every
//!   [`POLL_MS`] ms the notes whose `state.json` changed (P4e-R8).
//!
//! Notes are read and written through `lil-notes` only: no QFile touches a note's `note.json` or
//! `state.json` (a reader without delete sharing blocks the store's atomic replace).

use core::pin::Pin;
use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QModelIndex, QString, QVariant};
use lil_notes::runner::RunnerPaths;
use lil_notes::{BuildStamp, Kind, Note, NoteId, Scrubber, Size, State, Store, Summary, Terms};
use serde_json::{Value, json};

use super::core_object::qobject::json_variant;
use super::json_list_model::qobject::{core_call, new_core_link};
use crate::notes_capture::{self, Grabbed, Grabber, WindowAsk};
use crate::notes_worker;

/// How often a polling bridge looks at the notes' `state.json` times (P4e-R8).
pub const POLL_MS: u32 = 2000;

const USER_ROLE: i32 = 0x0100;
const ROLES: [&str; 6] = ["noteId", "app", "kind", "size", "state", "createdUtc"];

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QAbstractListModel>);
        type QAbstractListModel;

        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        type QStringList = cxx_qt_lib::QStringList;
        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qmodelindex.h");
        type QModelIndex = cxx_qt_lib::QModelIndex;
        include!("cxx-qt-lib/qhash.h");
        type QHash_i32_QByteArray = cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray>;
    }

    #[auto_cxx_name]
    unsafe extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        #[qproperty(QVariant, core)]
        #[qproperty(QVariant, event_log)]
        #[qproperty(QVariant, shim)]
        #[qproperty(QString, dir)]
        #[qproperty(QString, repo)]
        #[qproperty(QString, log_dir)]
        #[qproperty(QStringList, profile_labels)]
        #[qproperty(QStringList, profile_folders)]
        #[qproperty(bool, polling)]
        #[qproperty(QString, error, READ, NOTIFY)]
        #[qproperty(bool, stamped, READ, NOTIFY)]
        #[qproperty(QString, worker_problem, READ, NOTIFY)]
        type NotesBridge = super::NotesBridgeRust;

        /// A finished pick as a saved draft: its id (module docs).
        #[qinvokable]
        fn capture(
            self: Pin<&mut NotesBridge>,
            picks_json: &QString,
            context_json: &QString,
            kind: &QString,
        ) -> QString;
        /// "Save for later": the owner's text, kind and size into the draft.
        #[qinvokable]
        fn save(
            self: Pin<&mut NotesBridge>,
            id: &QString,
            text: &QString,
            kind: &QString,
            size: &QString,
        ) -> bool;
        #[qinvokable]
        fn send(self: Pin<&mut NotesBridge>, id: &QString) -> bool;
        #[qinvokable]
        fn reply(self: Pin<&mut NotesBridge>, id: &QString, text: &QString) -> bool;
        #[qinvokable]
        fn approve(self: Pin<&mut NotesBridge>, id: &QString) -> bool;
        #[qinvokable]
        fn reject(self: Pin<&mut NotesBridge>, id: &QString) -> bool;
        #[qinvokable]
        fn make_big(self: Pin<&mut NotesBridge>, id: &QString) -> bool;
        #[qinvokable]
        fn resend_masked(self: Pin<&mut NotesBridge>, id: &QString) -> bool;
        /// `{note, state}` as JSON text; empty for no such note.
        #[qinvokable]
        fn note_json(self: &NotesBridge, id: &QString) -> QString;
        /// `{size, reason}` the draft `id` would suggest as `kind`, as JSON text.
        #[qinvokable]
        fn suggested_size(self: &NotesBridge, id: &QString, kind: &QString) -> QString;
        /// A checked `file:` URL of the note's file `name`; empty when refused.
        #[qinvokable]
        fn file_url(self: Pin<&mut NotesBridge>, id: &QString, name: &QString) -> QString;
        /// `[{n, before, after}]` as JSON text.
        #[qinvokable]
        fn run_pictures(self: &NotesBridge, id: &QString) -> QString;
        #[qinvokable]
        fn run_report(self: &NotesBridge, id: &QString) -> QString;
        #[qinvokable]
        fn change_diff(self: &NotesBridge, id: &QString) -> QString;
        /// The last `last` lines of the run's log in words, as a JSON array.
        #[qinvokable]
        fn progress(self: &NotesBridge, id: &QString, last: i32) -> QString;
        /// "Run checks" for the note `id` (QA-096, P4e-R13): true when they were asked for.
        #[qinvokable]
        fn run_checks(self: Pin<&mut NotesBridge>, id: &QString) -> bool;
        /// `{state, words, files, grabsLeftOut}` of the note's checks, as JSON text.
        #[qinvokable]
        fn checks_status(self: &NotesBridge, id: &QString) -> QString;
        /// "Try this build" for the note `id` (P4e-R10).
        #[qinvokable]
        fn try_build(self: Pin<&mut NotesBridge>, id: &QString) -> bool;
        /// How a "Try this build" asked for went, once its thread is done; `error` says why not.
        #[qsignal]
        fn tried(self: Pin<&mut NotesBridge>, ok: bool);
        /// Whether the runner's build folder holds its build of the note `id`
        /// (`Store::build_holds`).
        #[qinvokable]
        fn build_holds(self: &NotesBridge, id: &QString) -> bool;
        /// Whether the runner has a build at all (its `build.json` is there), of any note.
        #[qinvokable]
        fn has_build(self: &NotesBridge) -> bool;
        /// The last start "Try this build" asked for, as JSON; empty for none.
        #[qinvokable]
        fn last_tried(self: &NotesBridge) -> QString;
        /// At the app's start: the note runner, when a small note waits for it (P4e-R9).
        #[qinvokable]
        fn start_worker(self: Pin<&mut NotesBridge>);
        /// Whether the app may move a note of `size` from `from` to `to` (lil-notes'
        /// `app_may_move`): the table QML's buttons mirror, for a test to hold them to.
        #[qinvokable]
        fn app_may_move(self: &NotesBridge, size: &QString, from: &QString, to: &QString) -> bool;
        /// Reads the store again.
        #[qinvokable]
        fn refresh(self: Pin<&mut NotesBridge>);
        /// Row `row` as a map; null past the end.
        #[qinvokable]
        fn get(self: &NotesBridge, row: i32) -> QVariant;

        /// `core`'s signals (`src/qt/core_link.h`), not for QML.
        #[qinvokable]
        fn core_call_finished(self: Pin<&mut NotesBridge>, id: &QString, result_json: &QString);
        #[qinvokable]
        fn core_call_failed(self: Pin<&mut NotesBridge>, id: &QString, error_json: &QString);
        /// The polling timer (`src/qt/notes_link.h`), not for QML.
        #[qinvokable]
        fn poll_due(self: Pin<&mut NotesBridge>, generation: u64);

        #[cxx_override]
        fn data(self: &NotesBridge, index: &QModelIndex, role: i32) -> QVariant;
        #[cxx_override]
        fn row_count(self: &NotesBridge, parent: &QModelIndex) -> i32;
        #[cxx_override]
        fn role_names(self: &NotesBridge) -> QHash_i32_QByteArray;

        #[inherit]
        unsafe fn begin_reset_model(self: Pin<&mut NotesBridge>);
        #[inherit]
        unsafe fn end_reset_model(self: Pin<&mut NotesBridge>);
    }

    impl cxx_qt::Initialize for NotesBridge {}
    impl cxx_qt::Threading for NotesBridge {}

    #[namespace = "lil_qt"]
    unsafe extern "C++" {
        include!("lil_qt/src/qt/core_link.h");
        // The list models' link (`json_list_model`), whose helpers are called from there: a
        // second declaration would define their shims twice.
        type CoreLink = crate::qt::json_list_model::qobject::CoreLink;
        include!("lil_qt/src/qt/notes_link.h");

        #[cxx_name = "bindNotesBridge"]
        fn bind_notes_bridge(link: &CoreLink, bridge: &NotesBridge, core: &QVariant) -> bool;
        #[cxx_name = "notesProperty"]
        fn notes_property(object: &QVariant, name: &QString) -> QString;
        #[cxx_name = "notesGrab"]
        fn notes_grab(
            shim: &QVariant,
            window_id: i64,
            folder: &QString,
            n: i32,
            crops_json: &QString,
        ) -> QString;
        #[cxx_name = "notesMask"]
        fn notes_mask(
            shim: &QVariant,
            folder: &QString,
            src: &QString,
            dst: &QString,
            rects_json: &QString,
        ) -> bool;
        #[cxx_name = "notesModelRows"]
        fn notes_model_rows(model: &QVariant, count: i32) -> QString;
        #[cxx_name = "notesPollLater"]
        fn notes_poll_later(bridge: &NotesBridge, ms: u32, generation: u64);
    }
}

pub use qobject::NotesBridge;

/// `NotesBridge`'s Rust side.
pub struct NotesBridgeRust {
    core: QVariant,
    event_log: QVariant,
    shim: QVariant,
    dir: QString,
    repo: QString,
    log_dir: QString,
    profile_labels: cxx_qt_lib::QStringList,
    profile_folders: cxx_qt_lib::QStringList,
    polling: bool,
    error: QString,
    stamped: bool,
    worker_problem: QString,
    rows: Vec<Summary>,
    /// Each `state.json`'s time when the rows were read (P4e-R8).
    stamps: Vec<(NoteId, Option<SystemTime>)>,
    poll_generation: u64,
    /// This session's drafts as captured, so a save after a store error still has the note.
    drafts: HashMap<String, Note>,
    /// `diagnostics.recent` asked for, by request id: the draft it is for.
    diagnostics: HashMap<String, String>,
    link: cxx::UniquePtr<qobject::CoreLink>,
}

impl Default for NotesBridgeRust {
    fn default() -> Self {
        Self {
            core: QVariant::default(),
            event_log: QVariant::default(),
            shim: QVariant::default(),
            dir: QString::default(),
            repo: QString::default(),
            log_dir: QString::default(),
            profile_labels: cxx_qt_lib::QStringList::default(),
            profile_folders: cxx_qt_lib::QStringList::default(),
            polling: false,
            error: QString::default(),
            stamped: false,
            worker_problem: QString::default(),
            rows: Vec::new(),
            stamps: Vec::new(),
            poll_generation: 0,
            drafts: HashMap::new(),
            diagnostics: HashMap::new(),
            link: new_core_link(),
        }
    }
}

impl cxx_qt::Initialize for NotesBridge {
    fn initialize(mut self: Pin<&mut Self>) {
        self.as_mut()
            .on_core_changed(|mut this| {
                qobject::bind_notes_bridge(&this.link, &this, &this.core);
                let stamped = this.build().commit.is_some();
                if this.stamped != stamped {
                    this.as_mut().rust_mut().stamped = stamped;
                    this.as_mut().stamped_changed();
                }
            })
            .release();
        self.as_mut().on_dir_changed(NotesBridge::refresh).release();
        self.as_mut()
            .on_polling_changed(NotesBridge::follow_polling)
            .release();
    }
}

/// The pictures, through the shim's `grabWindow`.
struct ShimGrabber<'a> {
    shim: &'a QVariant,
}

impl Grabber for ShimGrabber<'_> {
    fn grab(&mut self, folder: &std::path::Path, ask: &WindowAsk) -> Result<Grabbed, String> {
        let crops: Vec<Value> = ask
            .crops
            .iter()
            .map(|(n, r)| json!({"n": n, "rect": r}))
            .collect();
        let answer = qobject::notes_grab(
            self.shim,
            ask.window_id,
            &QString::from(folder.to_string_lossy().as_ref()),
            i32::try_from(ask.n).unwrap_or(i32::MAX),
            &QString::from(Value::Array(crops).to_string().as_str()),
        )
        .to_string();
        let v: Value = serde_json::from_str(&answer).map_err(|e| e.to_string())?;
        if let Some(why) = v["error"].as_str() {
            return Err(why.to_string());
        }
        let rects = |v: &Value| serde_json::from_value(v.clone()).unwrap_or_default();
        Ok(Grabbed {
            file: v["file"].as_str().unwrap_or_default().to_string(),
            crops: v["crops"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| {
                    let n = u32::try_from(c["n"].as_u64()?).ok()?;
                    Some((n, c["file"].as_str()?.to_string()))
                })
                .collect(),
            picture_rects: rects(&v["pictureRects"]),
        })
    }
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

fn kind_of(s: &QString) -> Option<Kind> {
    serde_json::from_value(Value::String(s.to_string())).ok()
}

fn size_of(s: &QString) -> Option<Size> {
    serde_json::from_value(Value::String(s.to_string())).ok()
}

fn state_of(s: &QString) -> Option<State> {
    serde_json::from_value(Value::String(s.to_string())).ok()
}

fn env() -> Option<lil_platform::Env> {
    lil_platform::Env::from_process().ok()
}

/// The longest `run/report.json` the panel reads.
const RUN_TEXT_MAX: u64 = 256 * 1024;

/// `path` as a `file:` URL, the characters a URL reads apart escaped.
fn file_url(path: &std::path::Path) -> String {
    let mut url = String::from("file:///");
    for c in path.to_string_lossy().chars() {
        match c {
            '\\' => url.push('/'),
            '%' => url.push_str("%25"),
            '#' => url.push_str("%23"),
            '?' => url.push_str("%3F"),
            ' ' => url.push_str("%20"),
            c => url.push(c),
        }
    }
    url
}

/// This process's channel, as `build` records it.
fn channel() -> String {
    env().map_or_else(
        || lil_platform::process_env::BUILD_CHANNEL.to_string(),
        |e| e.channel().to_string(),
    )
}

impl qobject::NotesBridge {
    fn store(&self) -> Option<Store> {
        if !self.dir.is_empty() {
            return Some(Store::open(self.dir.to_string().into()));
        }
        env().map(|env| Store::open(env.dev_notes_dir()))
    }

    /// ARCH-121's substitution on this PC, with the Claude Code profile labels and folders the
    /// app gave (`profileLabels`, `profileFolders`).
    fn scrubber(&self) -> Scrubber {
        let list = |l: &cxx_qt_lib::QStringList| -> Vec<String> {
            let list: cxx_qt_lib::QList<QString> = l.into();
            list.iter().map(|s| s.to_string()).collect()
        };
        let (labels, folders) = (list(&self.profile_labels), list(&self.profile_folders));
        match env() {
            Some(env) => Scrubber::for_env(&env, &labels, &folders),
            None => {
                let var = |name: &str| std::env::var(name).ok().filter(|v| !v.is_empty());
                let terms = Terms {
                    labels,
                    profile_dir: var("USERPROFILE"),
                    machine: var("COMPUTERNAME"),
                    machine_names: Vec::new(),
                    names: folders,
                };
                Scrubber::on_this_pc(&terms)
            }
        }
    }

    fn set_failure(mut self: Pin<&mut Self>, why: Option<String>) -> bool {
        let text = QString::from(why.as_deref().unwrap_or_default());
        let ok = why.is_none();
        if self.error != text {
            self.as_mut().rust_mut().error = text;
            self.as_mut().error_changed();
        }
        ok
    }

    /// The build stamp from `core` (Task 4's `sourceCommit`, `sourceDirty`, `planBranch`), on
    /// this process's channel.
    fn build(&self) -> BuildStamp {
        let prop =
            |name: &str| qobject::notes_property(&self.core, &QString::from(name)).to_string();
        let commit = prop("sourceCommit");
        let branch = prop("planBranch");
        BuildStamp {
            commit: (!commit.is_empty()).then_some(commit),
            dirty: prop("sourceDirty") == "true",
            channel: channel(),
            plan_branch: (!branch.is_empty()).then_some(branch),
        }
    }

    /// Today's app log's last lines, substituted later by the capture.
    fn log_lines(&self) -> Option<Vec<String>> {
        let dir = if self.log_dir.is_empty() {
            env()?.logs_dir()
        } else {
            self.log_dir.to_string().into()
        };
        let path = notes_capture::app_log_path(&dir, crate::QT_ARGV0, now_secs());
        notes_capture::log_tail(&path, notes_capture::LOG_LINES)
    }

    pub fn capture(
        mut self: Pin<&mut Self>,
        picks_json: &QString,
        context_json: &QString,
        kind: &QString,
    ) -> QString {
        let Some(kind) = kind_of(kind) else {
            self.set_failure(Some(format!("{kind} isn't a kind of note.")));
            return QString::default();
        };
        let Some(store) = self.store() else {
            self.set_failure(Some("Can't tell which LILITH folders to use.".into()));
            return QString::default();
        };
        let picks: Value = serde_json::from_str(&picks_json.to_string()).unwrap_or(Value::Null);
        let context: Value =
            serde_json::from_str(&context_json.to_string()).unwrap_or_else(|_| json!({}));
        let keep = if kind == Kind::Broken {
            notes_capture::EVENTS_BROKEN
        } else {
            notes_capture::EVENTS
        };
        let rows = qobject::notes_model_rows(&self.event_log, i32::try_from(keep).unwrap_or(0));
        let events: Vec<Value> = serde_json::from_str(&rows.to_string()).unwrap_or_default();
        let log = (kind == Kind::Broken).then(|| self.log_lines()).flatten();
        let scrub = self.scrubber();
        let input = notes_capture::Input {
            picks: &picks,
            context: &context,
            kind,
            events: &events,
            log,
            build: self.build(),
            app: crate::QT_ARGV0,
            now_utc: lil_schema::time::rfc3339(now_secs()),
        };
        let mut grabber = ShimGrabber { shim: &self.shim };
        let note = notes_capture::capture(&store, NoteId::new(), input, &scrub, &mut grabber);
        let id = note.id.to_string();
        let failed = note.capture_failed;
        self.as_mut().rust_mut().drafts.insert(id.clone(), note);
        let asked = core_call(
            &self.link,
            &QString::from("diagnostics.recent"),
            &QString::from(
                json!({"limit": notes_capture::DIAGNOSTICS})
                    .to_string()
                    .as_str(),
            ),
        );
        if !asked.is_empty() {
            self.as_mut()
                .rust_mut()
                .diagnostics
                .insert(asked.to_string(), id.clone());
        }
        self.as_mut().set_failure(
            failed.then(|| "Part of the note couldn't be captured. Its text is kept.".into()),
        );
        self.as_mut().refresh();
        QString::from(id.as_str())
    }

    /// The draft `id`: this session's copy, else the store's.
    fn draft(&self, store: &Store, id: &str) -> Option<Note> {
        if let Some(note) = self.drafts.get(id) {
            return Some(note.clone());
        }
        let id = NoteId::parse(id).ok()?;
        store.get(&id).ok().map(|(note, _)| note)
    }

    pub fn save(
        mut self: Pin<&mut Self>,
        id: &QString,
        text: &QString,
        kind: &QString,
        size: &QString,
    ) -> bool {
        let (Some(kind), Some(size)) = (kind_of(kind), size_of(size)) else {
            return self.set_failure(Some("That isn't a kind and size of note.".into()));
        };
        let Some(store) = self.store() else {
            return self.set_failure(Some("Can't tell which LILITH folders to use.".into()));
        };
        let id = id.to_string();
        let Some(mut note) = self.draft(&store, &id) else {
            return self.set_failure(Some(format!("There is no note {id}.")));
        };
        if kind == Kind::Broken && note.recent.log.is_none() {
            let scrub = self.scrubber();
            note.recent.log = Some(
                self.log_lines()
                    .unwrap_or_default()
                    .iter()
                    .map(|l| scrub.text(l))
                    .collect(),
            );
        }
        let saved = notes_capture::save(&store, &mut note, &text.to_string(), kind, size);
        self.as_mut().rust_mut().drafts.insert(id, note);
        let ok = self
            .as_mut()
            .set_failure(saved.err().map(|e| e.to_string()));
        self.refresh();
        ok
    }

    /// Runs `step` on the store and the note `id`, then reads the list again.
    fn act(
        mut self: Pin<&mut Self>,
        id: &QString,
        step: impl FnOnce(&Store, &NoteId) -> lil_notes::Result<()>,
    ) -> bool {
        let Some(store) = self.store() else {
            return self.set_failure(Some("Can't tell which LILITH folders to use.".into()));
        };
        let result = NoteId::parse(&id.to_string()).and_then(|id| step(&store, &id));
        let ok = self
            .as_mut()
            .set_failure(result.err().map(|e| e.to_string()));
        self.refresh();
        ok
    }

    pub fn send(mut self: Pin<&mut Self>, id: &QString) -> bool {
        let sent = self.as_mut().act(id, |store, id| store.send(id));
        if sent {
            self.as_mut().rust_mut().drafts.remove(&id.to_string());
            self.as_mut().start_worker_for(id);
        }
        sent
    }

    pub fn reply(mut self: Pin<&mut Self>, id: &QString, text: &QString) -> bool {
        let text = text.to_string();
        let replied = self.as_mut().act(id, |store, id| store.reply(id, &text));
        if replied {
            self.start_worker_for(id);
        }
        replied
    }

    pub fn approve(self: Pin<&mut Self>, id: &QString) -> bool {
        self.act(id, |store, id| store.set_state_as_app(id, State::Approved))
    }

    pub fn reject(self: Pin<&mut Self>, id: &QString) -> bool {
        self.act(id, |store, id| store.set_state_as_app(id, State::Rejected))
    }

    pub fn make_big(self: Pin<&mut Self>, id: &QString) -> bool {
        self.act(id, |store, id| store.set_state_as_app(id, State::Escalated))
    }

    pub fn resend_masked(mut self: Pin<&mut Self>, id: &QString) -> bool {
        let shim = self.shim.clone();
        let resent = self.as_mut().act(id, |store, id| {
            let (note, record) = store.get(id)?;
            if record.state != State::Refused {
                // The store names the move it refuses.
                return store.resend_masked(id);
            }
            let folder = store.dir().join(id.as_str());
            let folder = QString::from(folder.to_string_lossy().as_ref());
            for job in notes_capture::mask_plan(&note) {
                let rects = serde_json::to_string(&job.rects).unwrap_or_default();
                let written = qobject::notes_mask(
                    &shim,
                    &folder,
                    &QString::from(job.src.as_str()),
                    &QString::from(job.dst.as_str()),
                    &QString::from(rects.as_str()),
                );
                if !written {
                    return Err(lil_notes::NoteError::Io(
                        job.dst.into(),
                        std::io::Error::other("the masked picture couldn't be written"),
                    ));
                }
            }
            store.resend_masked(id)
        });
        if resent {
            self.start_worker_for(id);
        }
        resent
    }

    /// The note runner, when the note `id` is now a queued small note (P4e-R9).
    fn start_worker_for(self: Pin<&mut Self>, id: &QString) {
        let went = match (
            self.store(),
            NoteId::parse(&id.to_string()),
            notes_worker::app_dir(),
        ) {
            (Some(store), Ok(id), Some(dir)) => {
                notes_worker::after_move(&store, &id, &dir, &notes_worker::start)
            }
            _ => None,
        };
        self.worker_went(went);
    }

    pub fn start_worker(self: Pin<&mut Self>) {
        let went = match (self.store(), notes_worker::app_dir()) {
            (Some(store), Some(dir)) => notes_worker::at_start(&store, &dir, &notes_worker::start),
            _ => None,
        };
        self.worker_went(went);
    }

    /// `workerProblem` after a start of the note runner: empty when it started, else its
    /// words. Unchanged when nothing was started.
    fn worker_went(mut self: Pin<&mut Self>, went: Option<Result<(), String>>) {
        let Some(went) = went else {
            return;
        };
        let text = QString::from(went.err().as_deref().unwrap_or_default());
        if self.worker_problem != text {
            self.as_mut().rust_mut().worker_problem = text;
            self.as_mut().worker_problem_changed();
        }
    }

    pub fn note_json(&self, id: &QString) -> QString {
        let (Some(store), Ok(id)) = (self.store(), NoteId::parse(&id.to_string())) else {
            return QString::default();
        };
        match store.get(&id) {
            Ok((note, state)) => {
                QString::from(json!({"note": note, "state": state}).to_string().as_str())
            }
            Err(_) => QString::default(),
        }
    }

    pub fn suggested_size(&self, id: &QString, kind: &QString) -> QString {
        let (Some(store), Some(kind)) = (self.store(), kind_of(kind)) else {
            return QString::default();
        };
        let picks = self
            .draft(&store, &id.to_string())
            .map_or(0, |note| note.picks.len());
        let (size, reason) = notes_capture::sized(picks, kind, &self.build());
        QString::from(
            json!({"size": size.to_string(), "reason": reason})
                .to_string()
                .as_str(),
        )
    }

    pub fn file_url(self: Pin<&mut Self>, id: &QString, name: &QString) -> QString {
        let found = self.store().map_or_else(
            || Err("Can't tell which LILITH folders to use.".to_string()),
            |store| {
                NoteId::parse(&id.to_string())
                    .and_then(|id| store.note_file(&id, &name.to_string()))
                    .map_err(|e| e.to_string())
            },
        );
        match found {
            Ok(path) => {
                self.set_failure(None);
                QString::from(file_url(&path).as_str())
            }
            Err(why) => {
                self.set_failure(Some(why));
                QString::default()
            }
        }
    }

    pub fn run_pictures(&self, id: &QString) -> QString {
        let (Some(store), Ok(id)) = (self.store(), NoteId::parse(&id.to_string())) else {
            return QString::from("[]");
        };
        let url = |p: &Option<std::path::PathBuf>| p.as_deref().map(file_url).unwrap_or_default();
        let pictures: Vec<Value> = store
            .run_pictures(&id)
            .unwrap_or_default()
            .iter()
            .map(|p| json!({"n": p.n, "before": url(&p.before), "after": url(&p.after)}))
            .collect();
        QString::from(Value::Array(pictures).to_string().as_str())
    }

    /// `run/<name>`'s text, substituted; `None` without one.
    fn run_text(&self, id: &QString, name: &str) -> Option<String> {
        let store = self.store()?;
        let id = NoteId::parse(&id.to_string()).ok()?;
        let text = store.run_text(&id, name, RUN_TEXT_MAX).ok()??;
        Some(self.scrubber().text(&text))
    }

    pub fn run_report(&self, id: &QString) -> QString {
        let Some(text) = self.run_text(id, "report.json") else {
            return QString::default();
        };
        // Substituted value by value, so the JSON stays JSON.
        let Ok(mut report) = serde_json::from_str::<Value>(&text) else {
            return QString::default();
        };
        self.scrubber().value(&mut report);
        QString::from(report.to_string().as_str())
    }

    pub fn change_diff(&self, id: &QString) -> QString {
        let (Some(store), Ok(id)) = (self.store(), NoteId::parse(&id.to_string())) else {
            return QString::default();
        };
        let checkout = if self.repo.is_empty() {
            notes_worker::app_dir().and_then(|dir| lil_notes::cli::checkout_of(&dir))
        } else {
            Some(std::path::PathBuf::from(self.repo.to_string()))
        };
        let change = notes_worker::change_diff(&store, &id, checkout.as_deref());
        QString::from(change.to_string().as_str())
    }

    pub fn progress(&self, id: &QString, last: i32) -> QString {
        let (Some(store), Ok(id)) = (self.store(), NoteId::parse(&id.to_string())) else {
            return QString::from("[]");
        };
        let last = usize::try_from(last).unwrap_or(0);
        let words = lil_notes::run_log_words(&store, &id, last, &self.scrubber());
        QString::from(json!(words).to_string().as_str())
    }

    pub fn run_checks(mut self: Pin<&mut Self>, id: &QString) -> bool {
        let Some(dir) = notes_worker::app_dir() else {
            return self.set_failure(Some("Can't tell which folder this app runs from.".into()));
        };
        let mut went = None;
        let asked = self.as_mut().act(id, |store, id| {
            match notes_worker::run_checks(store, id, &dir, &notes_worker::start) {
                Ok(started) => {
                    went = Some(started);
                    Ok(())
                }
                Err(words) => Err(lil_notes::NoteError::Run(words)),
            }
        });
        self.worker_went(went);
        asked
    }

    pub fn checks_status(&self, id: &QString) -> QString {
        let (Some(store), Ok(id)) = (self.store(), NoteId::parse(&id.to_string())) else {
            return QString::default();
        };
        let mut status = notes_worker::checks_status(&store, &id);
        // Substituted value by value, as a capture is (ARCH-121): the words carry the worker's.
        self.scrubber().value(&mut status);
        QString::from(status.to_string().as_str())
    }

    pub fn try_build(self: Pin<&mut Self>, id: &QString) -> bool {
        let (Some(store), Ok(id)) = (self.store(), NoteId::parse(&id.to_string())) else {
            return self.set_failure(Some("There is no such note.".into()));
        };
        // Checked again now: the runner may have built another note since the button showed.
        if !RunnerPaths::of(store.dir()).build_record.is_file() {
            return self.set_failure(Some("No build of this note yet.".into()));
        }
        if !store.build_holds(&id) {
            return self.set_failure(Some(
                "The runner's build has changed since: it is of another note now, so this one \
                 can't be tried."
                    .into(),
            ));
        }
        let exe = RunnerPaths::of(store.dir()).exe();
        // The roots and the start on a thread of their own; `tried` says how it went.
        let thread = self.qt_thread();
        let asked = crate::notes_try::TRIES.try_later(
            exe,
            id,
            crate::notes_try::temp_base(),
            crate::notes_try::start,
            move |tried| {
                // A bridge that is gone hears nothing (the queue fails).
                let _ = thread.queue(move |mut bridge| {
                    let ok = bridge.as_mut().set_failure(tried.err());
                    bridge.tried(ok);
                });
            },
        );
        self.set_failure(
            asked
                .err()
                .map(|e| format!("The runner's build didn't start: {e}")),
        )
    }

    pub fn build_holds(&self, id: &QString) -> bool {
        match (self.store(), NoteId::parse(&id.to_string())) {
            (Some(store), Ok(id)) => store.build_holds(&id),
            _ => false,
        }
    }

    pub fn has_build(&self) -> bool {
        self.store()
            .is_some_and(|store| RunnerPaths::of(store.dir()).build_record.is_file())
    }

    pub fn app_may_move(&self, size: &QString, from: &QString, to: &QString) -> bool {
        match (size_of(size), state_of(from), state_of(to)) {
            (Some(size), Some(from), Some(to)) => lil_notes::app_may_move(size, from, to),
            _ => false,
        }
    }

    pub fn last_tried(&self) -> QString {
        let Some(req) = crate::notes_try::last_request() else {
            return QString::default();
        };
        let var = |name: &str| {
            req.extra_env
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, v)| v.to_string_lossy().into_owned())
        };
        QString::from(
            json!({
                "exe": req.exe.to_string_lossy(),
                "channel": var(lil_platform::process_env::ENV_CHANNEL),
                "root": var(lil_platform::process_env::ENV_TEST_ROOT),
                "args": req.args.iter().map(|a| a.to_string_lossy().into_owned()).collect::<Vec<_>>(),
            })
            .to_string()
            .as_str(),
        )
    }

    pub fn refresh(mut self: Pin<&mut Self>) {
        let (rows, stamps) = match self.store() {
            Some(store) => (store.list(), store.state_stamps()),
            None => (Vec::new(), Vec::new()),
        };
        // SAFETY: the reset brackets the only change to the rows.
        unsafe { self.as_mut().begin_reset_model() };
        self.as_mut().rust_mut().rows = rows;
        self.as_mut().rust_mut().stamps = stamps;
        unsafe { self.as_mut().end_reset_model() };
    }

    fn follow_polling(mut self: Pin<&mut Self>) {
        let generation = self.poll_generation + 1;
        self.as_mut().rust_mut().poll_generation = generation;
        if self.polling {
            self.as_mut().refresh();
            qobject::notes_poll_later(&self, POLL_MS, generation);
        }
    }

    pub fn poll_due(mut self: Pin<&mut Self>, generation: u64) {
        if !self.polling || generation != self.poll_generation {
            return;
        }
        let stamps = self.store().map(|s| s.state_stamps()).unwrap_or_default();
        if stamps != self.stamps {
            self.as_mut().refresh();
        }
        qobject::notes_poll_later(&self, POLL_MS, generation);
    }

    pub fn core_call_finished(mut self: Pin<&mut Self>, id: &QString, result_json: &QString) {
        let Some(note_id) = self.as_mut().rust_mut().diagnostics.remove(&id.to_string()) else {
            return;
        };
        let (Some(store), Some(mut note)) = (self.store(), self.drafts.get(&note_id).cloned())
        else {
            return;
        };
        let answer: Value = serde_json::from_str(&result_json.to_string()).unwrap_or_default();
        let scrub = self.scrubber();
        let at = crate::diagnostics::At::process("notes.add_diagnostics");
        if let Err(e) = notes_capture::add_diagnostics(&store, &mut note, &answer, &scrub) {
            tracing::warn!(error = %e, "a note's diagnostics couldn't be added");
            crate::diagnostics::report(
                &lil_protocol::codes::APP_WORKER_FAILED,
                &at,
                "The Diagnostics details of a note couldn't be added to it.",
                serde_json::json!({}),
            );
        } else {
            crate::diagnostics::passed(&lil_protocol::codes::APP_WORKER_FAILED, &at);
        }
        if let Some(held) = self.as_mut().rust_mut().drafts.get_mut(&note_id) {
            held.recent.diagnostics = note.recent.diagnostics;
        }
    }

    pub fn core_call_failed(mut self: Pin<&mut Self>, id: &QString, _error_json: &QString) {
        // The note keeps no diagnostics: the capture still stands.
        self.as_mut().rust_mut().diagnostics.remove(&id.to_string());
    }

    pub fn get(&self, row: i32) -> QVariant {
        let Some(summary) = usize::try_from(row).ok().and_then(|r| self.rows.get(r)) else {
            return QVariant::default();
        };
        json_variant(&row_json(summary).to_string())
    }

    pub fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let row = (!index.parent().is_valid())
            .then(|| usize::try_from(index.row()).ok())
            .flatten()
            .and_then(|r| self.rows.get(r));
        let name = usize::try_from(role - USER_ROLE)
            .ok()
            .and_then(|r| ROLES.get(r));
        let (Some(row), Some(name)) = (row, name) else {
            return QVariant::default();
        };
        match &row_json(row)[*name] {
            Value::String(s) => QVariant::from(&QString::from(s.as_str())),
            _ => QVariant::default(),
        }
    }

    pub fn row_count(&self, parent: &QModelIndex) -> i32 {
        if parent.is_valid() {
            0
        } else {
            i32::try_from(self.rows.len()).unwrap_or(i32::MAX)
        }
    }

    pub fn role_names(&self) -> cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray> {
        let mut hash = cxx_qt_lib::QHash::default();
        for (i, name) in ROLES.iter().enumerate() {
            hash.insert(
                USER_ROLE + i32::try_from(i).unwrap_or(0),
                QByteArray::from(*name),
            );
        }
        hash
    }
}

/// A row as the list model's roles name it.
fn row_json(s: &Summary) -> Value {
    let name = |v: Value| v.as_str().unwrap_or_default().to_string();
    json!({
        "noteId": s.id.as_str(),
        "app": s.app,
        "kind": name(serde_json::to_value(s.kind).unwrap_or_default()),
        "size": s.size.to_string(),
        "state": s.state.as_str(),
        "createdUtc": s.created_utc,
    })
}
