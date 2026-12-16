//! "Try this build" (QA-096; P4e-R10; Appendix K, "In the app"), Qt-free: the runner's own build
//! of the image app, started on this app's channel once the owner has agreed to close the running
//! app. The bridge's `NotesBridge.tryBuild` serves it to QML, which quits right after it.
//!
//! The runner's build is lil-notes' (`lil_notes::runner_exe`, `RunnerPaths::exe`), and it is
//! tried only while the runner's build folder holds the note's build (`Store::build_holds`,
//! which the bridge checks at the click); nothing here builds its path.
//!
//! P4e-R10 starts the build "only after the running app has closed": `tryBuild` only records it
//! ([`Tried::record`]; a request that finds no build records nothing and says why), QML quits, and
//! the app's exit path starts it ([`Tried::end_then_start`]) once the single instance has ended
//! and the window is hidden (`apps/lil-image/main.cpp`), so the tried app never meets this one's
//! pipe. The start is a parameter, so a test checks the order without starting anything;
//! [`start_detached`] is the real one: detached, with no console, `LIL_CHANNEL` set to this app's
//! channel.

use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use lil_platform::process::{SpawnRequest, spawn_detached};
use lil_platform::process_env::ENV_CHANNEL;

/// What starts the runner's app on `channel`: `exe`, no arguments, `LIL_CHANNEL` = `channel`.
pub fn request(exe: &Path, channel: &str) -> SpawnRequest {
    SpawnRequest {
        exe: exe.to_path_buf(),
        args: Vec::new(),
        extra_env: vec![(OsString::from(ENV_CHANNEL), OsString::from(channel))],
        remove_env: Vec::new(),
    }
}

/// The build "Try this build" asked for, started at the app's end (P4e-R10: "only after the
/// running app has closed"): [`Tried::record`] when the owner agrees, then
/// [`Tried::end_then_start`] on the app's exit path, which ends the instance first.
pub struct Tried(Mutex<Option<SpawnRequest>>);

/// The app's own ([`Tried`]): `NotesBridge.tryBuild` records into it, and the instance's end
/// (`boot::release_instance`) starts it.
pub static TRIED: Tried = Tried::new();

impl Tried {
    pub const fn new() -> Tried {
        Tried(Mutex::new(None))
    }

    fn lock(&self) -> MutexGuard<'_, Option<SpawnRequest>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records the runner's app `exe` on `channel`, to start at the app's end; why not, in words,
    /// when there is no such build. Nothing starts here.
    pub fn record(&self, exe: &Path, channel: &str) -> Result<(), String> {
        if !exe.is_file() {
            return Err(
                "There is no runner build to try yet: the runner builds it when it checks a note."
                    .into(),
            );
        }
        *self.lock() = Some(request(exe, channel));
        Ok(())
    }

    /// What is recorded, if anything.
    pub fn recorded(&self) -> Option<SpawnRequest> {
        self.lock().clone()
    }

    /// The app's end: `end` (the single instance's end: its pipe closed and dropped), then the
    /// recorded build, once, with `start`. Whether it started; a failed start is logged.
    pub fn end_then_start(
        &self,
        end: impl FnOnce(),
        start: &mut dyn FnMut(&SpawnRequest) -> io::Result<()>,
    ) -> bool {
        end();
        let Some(req) = self.lock().take() else {
            return false;
        };
        match start(&req) {
            Ok(()) => {
                tracing::info!("the runner's build starts, as \"Try this build\" asked");
                true
            }
            Err(e) => {
                tracing::error!(error = %e, "the runner's build didn't start");
                false
            }
        }
    }
}

impl Default for Tried {
    fn default() -> Tried {
        Tried::new()
    }
}

/// The real start: detached, with no console (`DETACHED_PROCESS`).
pub fn start_detached(req: &SpawnRequest) -> io::Result<()> {
    spawn_detached(req).map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test] // spec: QA-096
    fn the_tried_build_starts_only_after_the_instance_has_ended() {
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("lil-image.exe");
        let tried = Tried::new();
        let order: RefCell<Vec<String>> = RefCell::new(Vec::new());
        let mut start = |req: &SpawnRequest| {
            order
                .borrow_mut()
                .push(format!("start {}", req.exe.display()));
            Ok(())
        };

        // No build yet: nothing is recorded, and nothing starts at the end.
        let missing = tried.record(&exe, "dev").unwrap_err();
        assert!(missing.contains("no runner build"), "{missing}");
        assert_eq!(tried.recorded(), None);
        assert!(!tried.end_then_start(|| order.borrow_mut().push("end".into()), &mut start));
        assert_eq!(*order.borrow(), ["end"]);
        order.borrow_mut().clear();

        // A build: recorded on this channel, and nothing starts while the app runs.
        std::fs::write(&exe, b"").unwrap();
        tried.record(&exe, "test-ab12").unwrap();
        assert!(
            order.borrow().is_empty(),
            "nothing starts when it is asked for"
        );
        let recorded = tried.recorded().unwrap();
        assert_eq!(recorded, request(&exe, "test-ab12"));
        assert_eq!(
            recorded.extra_env,
            vec![(OsString::from("LIL_CHANNEL"), OsString::from("test-ab12"))]
        );
        assert!(recorded.args.is_empty());

        // The app's end: the instance first (its pipe gone), then the build, once.
        assert!(tried.end_then_start(|| order.borrow_mut().push("end".into()), &mut start));
        assert_eq!(
            *order.borrow(),
            ["end".to_string(), format!("start {}", exe.display())]
        );
        assert_eq!(tried.recorded(), None);
        assert!(!tried.end_then_start(|| {}, &mut start));
        assert_eq!(order.borrow().len(), 2);

        // A start that fails is said, not retried.
        tried.record(&exe, "dev").unwrap();
        assert!(!tried.end_then_start(|| {}, &mut |_| Err(io::Error::other("refused"))));
        assert_eq!(tried.recorded(), None);
    }
}
