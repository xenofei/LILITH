//! "Try this build" (QA-096; P4e-R10; Appendix K, "In the app"), Qt-free: the runner's own build
//! of the image app, started on this app's channel once the owner has agreed to close the running
//! app. The bridge's `NotesBridge.tryBuild` serves it to QML, which quits right after it.
//!
//! The runner's build is in the runner worktree, `<checkout parent>\lilith-notes-runner\`
//! (P4e-R6), in its `build/dev` deploy folder ([`runner_exe`]). The checkout is the one this app
//! was built from (`build.rs`'s `LIL_SOURCE_ROOT`, which never reaches QML or a note).
//!
//! The start is a parameter ([`try_build`]), so a test checks what would start without starting
//! anything; [`start_detached`] is the real one: detached, with no console, `LIL_CHANNEL` set to
//! this app's channel. A start that finds no build starts nothing and says why.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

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

/// Starts the runner's app `exe` on `channel` with `start`; why not, in words, when there is no
/// such build or the start failed. Nothing is started without a build.
pub fn try_build(
    exe: Option<&Path>,
    channel: &str,
    start: &mut dyn FnMut(&SpawnRequest) -> io::Result<()>,
) -> Result<(), String> {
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
    start(&request(exe, channel)).map_err(|e| format!("The runner's build didn't start: {e}"))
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
    fn try_build_starts_the_runners_app_on_this_channel_only_when_it_exists() {
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("lil-image.exe");
        let started: RefCell<Vec<SpawnRequest>> = RefCell::new(Vec::new());
        let mut start = |req: &SpawnRequest| {
            started.borrow_mut().push(req.clone());
            Ok(())
        };
        // No checkout, then no build yet: nothing starts.
        let none = try_build(None, "dev", &mut start).unwrap_err();
        assert!(none.contains("checkout"), "{none}");
        let missing = try_build(Some(&exe), "dev", &mut start).unwrap_err();
        assert!(missing.contains("no runner build"), "{missing}");
        assert!(started.borrow().is_empty());

        std::fs::write(&exe, b"").unwrap();
        try_build(Some(&exe), "test-ab12", &mut start).unwrap();
        let started = started.borrow();
        assert_eq!(*started, vec![request(&exe, "test-ab12")]);
        assert_eq!(
            started[0].extra_env,
            vec![(OsString::from("LIL_CHANNEL"), OsString::from("test-ab12"))]
        );
        assert!(started[0].args.is_empty());

        let failed =
            try_build(Some(&exe), "dev", &mut |_| Err(io::Error::other("refused"))).unwrap_err();
        assert!(failed.contains("refused"), "{failed}");
    }
}
