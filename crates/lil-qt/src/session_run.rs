//! What this run of the app did, for the finished session it tells the core of at its next start
//! (Appendix M "App sessions"; QA-114): a good run toward the claimed findings of the three codes
//! an app reports with no operation (`ui.frozen`, `ui.qt_warning`, `core.not_answering`).
//!
//! - **Only a session you used** is one ([`Run::finished`]): the shell's window was shown for
//!   [`USED_FOR`], the PC's sleep not counted, and took a key press or a click. Opening the app
//!   and closing it is none.
//! - **Only a clean end** tells of it: the app writes it at close, behind the reports still
//!   unsent ([`crate::diagnostics::save_unsent`]), so it reaches the core after every report of
//!   its own session. An app that crashed or was killed, frozen or not, writes none, and another
//!   build drops it with the rest of the file.
//! - **What it ran:** the QML and JavaScript files it loaded, named as a warning's place names
//!   them, and
//!   whether the core answered: its calls did get answers, from one core of this build only, and
//!   no silence was noticed.
//! - **What it met:** each place where it reported one of the three codes, whether or not the
//!   report got through.

use std::collections::BTreeSet;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lil_platform::Clock;
use lil_protocol::app::{AppMet, AppSession, AppSessionRun};
use lil_protocol::session::BUILD_ID;
use serde_json::Value;

/// How long the shell's window is shown in a session that counts (Appendix M "Values").
pub const USED_FOR: Duration = Duration::from_secs(5 * 60);

static RUN: Mutex<Run> = Mutex::new(Run::new());

/// This process's run.
pub fn run() -> MutexGuard<'static, Run> {
    RUN.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One run of the app (module docs).
#[derive(Debug, Default)]
pub struct Run {
    began_ms: Option<i64>,
    /// When the window was first shown, by the monotonic clock, and how long the PC had slept by
    /// then.
    shown: Option<(Duration, Duration)>,
    input: bool,
    /// The URLs of the QML and JavaScript files loaded.
    files: BTreeSet<String>,
    met: BTreeSet<(String, String)>,
    /// The `instance_id` of the core that serves it.
    core: Option<String>,
    core_answered: bool,
    /// Another core or build served it too, or the core stopped answering.
    core_failed: bool,
}

impl Run {
    const fn new() -> Run {
        Run {
            began_ms: None,
            shown: None,
            input: false,
            files: BTreeSet::new(),
            met: BTreeSet::new(),
            core: None,
            core_answered: false,
            core_failed: false,
        }
    }

    /// The session begins: the app is about to connect to its core.
    pub fn began(&mut self) {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        self.began_ms = now.ok().and_then(|d| i64::try_from(d.as_millis()).ok());
    }

    /// The shell's window showed its first frame now.
    pub fn window_shown(&mut self, clock: &dyn Clock) {
        if self.shown.is_none() {
            self.shown = clock.slept().map(|slept| (clock.monotonic(), slept));
        }
    }

    /// The window took a key press or a click.
    pub fn input(&mut self) {
        self.input = true;
    }

    /// The QML engine loads the file at `url`, QML or JavaScript.
    pub fn qml_file(&mut self, url: &str) {
        self.files.insert(url.to_string());
    }

    /// The app reports `code` at `place`.
    pub fn met(&mut self, code: &str, place: &str) {
        self.met.insert((code.to_string(), place.to_string()));
    }

    /// The core of `instance`, of the build `build`, serves the app from now on.
    pub fn core_ready(&mut self, instance: &str, build: &str) {
        let core = self.core.get_or_insert_with(|| instance.to_string());
        if core != instance || build != BUILD_ID {
            self.core_failed = true;
        }
    }

    /// The core answered a call of the app's.
    pub fn core_answered(&mut self) {
        self.core_answered = true;
    }

    /// The core stopped answering. Its report comes only if it answers again.
    pub fn core_silent(&mut self) {
        self.core_failed = true;
    }

    /// The session as `app/diagnostics.report` takes it, when the app ends cleanly now;
    /// `None` for one you didn't use (module docs), or when the time asleep can't be read.
    pub fn finished(&self, clock: &dyn Clock) -> Option<Value> {
        let (since, slept) = self.shown?;
        let asleep = clock.slept()?.saturating_sub(slept);
        let shown = clock
            .monotonic()
            .saturating_sub(since)
            .saturating_sub(asleep);
        if shown < USED_FOR || !self.input {
            return None;
        }
        let files: BTreeSet<String> = self
            .files
            .iter()
            .map(|url| crate::diagnostics::qml_file(url))
            .collect();
        let met = self.met.iter().map(|(code, place)| AppMet {
            code: code.clone(),
            place: place.clone(),
        });
        let session = AppSessionRun {
            build: BUILD_ID.to_string(),
            began_ms: self.began_ms?,
            core_answered: self.core_answered && !self.core_failed,
            files: files.into_iter().collect(),
            met: met.collect(),
        };
        serde_json::to_value(AppSession { session }).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lil_testkit::FakeClock;
    use serde_json::json;

    /// A run whose window was shown for `shown` by now, with input.
    fn used(clock: &FakeClock, shown: Duration) -> Run {
        let mut run = Run::new();
        run.began();
        run.window_shown(clock);
        run.input();
        clock.advance(shown);
        run
    }

    /// Opening the app and closing it tells of no session, nor does leaving it open unused.
    #[test] // spec: QA-114
    fn only_a_session_you_used_counts() {
        let clock = &*FakeClock::new();
        assert!(used(clock, USED_FOR).finished(clock).is_some());
        let short = USED_FOR.checked_sub(Duration::from_secs(1)).unwrap();
        assert_eq!(used(clock, short).finished(clock), None, "closed again");
        let mut idle = used(clock, USED_FOR);
        idle.input = false;
        assert_eq!(idle.finished(clock), None, "no input");
        let mut hidden = used(clock, USED_FOR);
        hidden.shown = None;
        assert_eq!(hidden.finished(clock), None, "no window");
    }

    /// The PC's sleep is no use of the app, nor does an earlier one take anything off.
    #[test] // spec: QA-114
    fn time_asleep_is_not_use() {
        let clock = &*FakeClock::new();
        let hour = Duration::from_secs(3600);
        clock.sleep(hour);
        let short = USED_FOR.checked_sub(Duration::from_secs(1)).unwrap();
        let run = used(clock, short);
        clock.sleep(hour);
        assert_eq!(run.finished(clock), None, "asleep for most of it");
        clock.advance(Duration::from_secs(1));
        assert!(run.finished(clock).is_some());
        clock.set_slept_unreadable(true);
        assert_eq!(run.finished(clock), None, "it may have slept");
    }

    /// The session names the files it loaded, QML and JavaScript, as a warning's place names them,
    /// and what it met.
    #[test] // spec: QA-114, QA-118
    fn a_session_says_what_it_ran_and_met() {
        let clock = &*FakeClock::new();
        let mut run = used(clock, USED_FOR);
        let url = "qrc:/qt/qml/Lilith/UiKit/qml/shell/TopBar.qml";
        let helper = "qrc:/qt/qml/Lilith/UiKit/qml/core/CoreCall.js";
        run.qml_file(url);
        run.qml_file(helper);
        run.met("ui.qt_warning", "qml:apps/lil-ui-kit/qml/Main.qml:3");
        let session = run.finished(clock).unwrap()["session"].clone();
        let at = |url| crate::diagnostics::At::qt_message("qml", url, 7, "");
        let places: Vec<String> = [helper, url]
            .map(|url| at(url).place().to_string())
            .to_vec();
        let files = session["files"].as_array().unwrap().iter();
        let named: Vec<String> = files
            .map(|f| format!("qml:{}:7 (qml)", f.as_str().unwrap()))
            .collect();
        assert_eq!(named, places);
        assert_eq!(
            session["met"],
            json!([{"code": "ui.qt_warning", "place": "qml:apps/lil-ui-kit/qml/Main.qml:3"}])
        );
        assert_eq!(session["build"], BUILD_ID);
    }

    /// The core answered only when the app's calls were, by one core of this build throughout.
    #[test] // spec: QA-114, APP-034
    fn a_core_answered_only_as_one_throughout() {
        let clock = &*FakeClock::new();
        let answered = |act: &dyn Fn(&mut Run)| {
            let mut run = used(clock, USED_FOR);
            act(&mut run);
            run.finished(clock).unwrap()["session"]["core_answered"] == true
        };
        let good = |run: &mut Run| {
            run.core_ready("i_1", BUILD_ID);
            run.core_answered();
            run.core_ready("i_1", BUILD_ID);
        };
        assert!(answered(&good));
        assert!(!answered(&|run| run.core_ready("i_1", BUILD_ID)), "no call");
        assert!(!answered(&|run| {
            good(run);
            run.core_ready("i_2", BUILD_ID);
        }));
        assert!(!answered(&|run| {
            run.core_ready("i_1", "0.0.1+another");
            run.core_answered();
        }));
        assert!(!answered(&|run| {
            good(run);
            run.core_silent();
        }));
    }
}
