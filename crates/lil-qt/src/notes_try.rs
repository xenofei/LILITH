//! "Try this build" (QA-096; P4e-R10; Appendix K, "In the app"), Qt-free: the runner's own build
//! of the image app, started on this app's channel once the owner has agreed to close the running
//! app. The bridge's `NotesBridge.tryBuild` serves it to QML, which quits right after it.
//!
//! The runner's build is in the runner worktree, `<checkout parent>\lilith-notes-runner\`
//! (P4e-R6), in its `build/dev` deploy folder ([`runner_exe`]). The checkout is the one this app
//! was built from (`build.rs`'s `LIL_SOURCE_ROOT`, which never reaches QML or a note).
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
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use lil_platform::process::{SpawnRequest, spawn_detached};
use lil_platform::process_env::ENV_CHANNEL;

/// The runner worktree's folder name, beside the checkout (P4e-R6).
pub const RUNNER_WORKTREE: &str = "lilith-notes-runner";

/// The runner's image app in its worktree: the `dev` preset's deploy folder.
const RUNNER_EXE: [&str; 4] = ["build", "dev", "deploy", "lil-image.exe"];

/// The runner's image app for the checkout at `source_root`: `<its parent>\lilith-notes-runner\
/// build\dev\deploy\lil-image.exe`; `None` when there is no checkout (an empty root, or one with
/// no parent).
pub fn runner_exe(source_root: &str) -> Option<PathBuf> {
    if source_root.is_empty() {
        return None;
    }
    let parent = Path::new(source_root).parent()?;
    let mut exe = parent.join(RUNNER_WORKTREE);
    exe.extend(RUNNER_EXE);
    Some(exe)
}

/// This build's runner app ([`runner_exe`] of `LIL_SOURCE_ROOT`).
pub fn this_runner_exe() -> Option<PathBuf> {
    runner_exe(env!("LIL_SOURCE_ROOT"))
}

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
    pub fn record(&self, exe: Option<&Path>, channel: &str) -> Result<(), String> {
        let Some(exe) = exe else {
            return Err(
                "This build doesn't know its checkout, so it can't find the runner's build.".into(),
            );
        };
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
    fn the_runners_build_is_beside_the_checkout() {
        let exe = runner_exe(r"C:\Users\Fake\src\LILITH").unwrap();
        assert_eq!(
            exe,
            Path::new(r"C:\Users\Fake\src\lilith-notes-runner\build\dev\deploy\lil-image.exe")
        );
        assert_eq!(runner_exe(""), None);
        assert_eq!(runner_exe(r"C:\"), None);
    }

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

        // No checkout, then no build yet: nothing is recorded, and nothing starts at the end.
        let none = tried.record(None, "dev").unwrap_err();
        assert!(none.contains("checkout"), "{none}");
        let missing = tried.record(Some(&exe), "dev").unwrap_err();
        assert!(missing.contains("no runner build"), "{missing}");
        assert_eq!(tried.recorded(), None);
        assert!(!tried.end_then_start(|| order.borrow_mut().push("end".into()), &mut start));
        assert_eq!(*order.borrow(), ["end"]);
        order.borrow_mut().clear();

        // A build: recorded on this channel, and nothing starts while the app runs.
        std::fs::write(&exe, b"").unwrap();
        tried.record(Some(&exe), "test-ab12").unwrap();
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
        tried.record(Some(&exe), "dev").unwrap();
        assert!(!tried.end_then_start(|| {}, &mut |_| Err(io::Error::other("refused"))));
        assert_eq!(tried.recorded(), None);
    }
}
