//! Whether the write behind a temp or backup file may still run (Appendix E, recovery rules). The
//! one place that judges it: recovery, a scan that finds a name free (ARCH-079) and the clean-up of
//! a bundle's folder all ask here.
//!
//! The file's name holds its writer's process id and a number (`<pid>-<n>`). Windows gives the id
//! of a process that ended to another one, after a restart to this core itself too, so a process
//! that started clearly later than a temp file was last written isn't its writer. Nor is any other
//! when Windows itself started clearly later: that needs no look at the process, which can be one
//! of Windows' own that this user can't open. Whatever can't be told counts as the writer running,
//! which keeps the file.
//!
//! **When Windows started** ([`windows_started`]) is worked out from the clock as it is now.
//! - With Fast Startup, Windows goes on counting through a shutdown, so it can seem to have started
//!   earlier than it did. That only keeps a file longer.
//! - A clock set back does the same. One set forward moves the start forward with it, so a write
//!   that runs just then, its file last written before the change, can look ended. For this
//!   process's own writes no time is asked ([`RUNNING`]). Another core's are never judged by
//!   recovery, which runs only in the core that holds the workspace. A scan of a core that only
//!   reads could take the name of a file being replaced for free, so that its index lists the file
//!   as missing until it looks again. The clean-up of a bundle's folder also wants the temp to be a
//!   day old, so the clock would have to go forward by a day while another core saves a bundle
//!   there; that save then fails, and no other file is touched.

use std::collections::BTreeSet;
use std::io;
use std::os::windows::fs::MetadataExt as _;
use std::path::Path;
use std::sync::Mutex;

use lil_platform::clock::windows_started;
use lil_platform::fs::long_path;
use lil_platform::process::{self, ProcessInspector as _, SystemInspector};

use super::write::{LeftoverKind, lock};

/// A process, or Windows, that started more than this after a temp file was last written, in 100 ns
/// ticks (one minute), came after its writer. It leaves room for a clock that was set back a little.
const CLEARLY_LATER: u64 = 60 * 10_000_000;

/// The `n` of every write of this process that runs now: a temp or backup file with this pid and
/// another `n` is what a write that has ended left behind.
static RUNNING: Mutex<BTreeSet<u64>> = Mutex::new(BTreeSet::new());

/// One write's place in [`RUNNING`], which it leaves when it ends, however it ends.
#[derive(Debug)]
pub(crate) struct Running(u64);

impl Running {
    pub(super) fn start(n: u64) -> Running {
        lock(&RUNNING).insert(n);
        Running(n)
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        lock(&RUNNING).remove(&self.0);
    }
}

/// Whether the process that wrote `path`, a file of the kind `kind` named `<pid>-<n>`, may still
/// run.
pub(super) fn writer_runs(path: &Path, kind: LeftoverKind, pid: u32, n: u64) -> bool {
    writer_runs_since(windows_started(), path, kind, pid, n)
}

/// [`writer_runs`] on a Windows that started at `windows` (a `FILETIME`).
fn writer_runs_since(windows: u64, path: &Path, kind: LeftoverKind, pid: u32, n: u64) -> bool {
    let own = pid == std::process::id();
    if own && own_write_runs(n) {
        return true;
    }
    // A backup is the old file under another name, with that file's last write.
    let written = match kind {
        LeftoverKind::Temp => last_write(path),
        LeftoverKind::Backup => None,
    };
    if started_later(Some(windows), written) || !(own || process_runs(pid)) {
        return false;
    }
    !started_later(SystemInspector.started(pid).ok(), written)
}

/// Whether the write itself behind `path` still runs, as far as can be told. Unlike
/// [`writer_runs`], what a write of this process left when it ended is told from one that runs.
pub(super) fn write_runs(path: &Path, kind: LeftoverKind, pid: u32, n: u64) -> bool {
    if pid == std::process::id() {
        own_write_runs(n)
    } else {
        writer_runs(path, kind, pid, n)
    }
}

/// Whether this process's write `n` runs.
fn own_write_runs(n: u64) -> bool {
    // A write's second backup has the number after its own (`write::NEXT_N`).
    let running = lock(&RUNNING);
    running.contains(&n) || n.checked_sub(1).is_some_and(|n| running.contains(&n))
}

/// Whether a process `pid` runs. One that can't be opened for another reason than "not found"
/// counts as running.
fn process_runs(pid: u32) -> bool {
    match process::open(pid) {
        Ok(process) => !matches!(process.exit_code(), Ok(Some(_))),
        Err(e) => e.kind() != io::ErrorKind::NotFound,
    }
}

/// Whether what started at `started`, a process or Windows, came clearly after a file last written
/// at `written` (both `FILETIME`s); not when either isn't known.
fn started_later(started: Option<u64>, written: Option<u64>) -> bool {
    started
        .zip(written)
        .is_some_and(|(started, written)| started.saturating_sub(written) > CLEARLY_LATER)
}

/// When `path` was last written, as a `FILETIME`; a file system that doesn't know says 0.
fn last_write(path: &Path) -> Option<u64> {
    let meta = std::fs::symlink_metadata(long_path(path)).ok()?;
    Some(meta.last_write_time()).filter(|t| *t != 0)
}

#[cfg(test)]
mod tests {
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, SystemTime};

    use super::super::fsops;
    use super::super::write::{is_dead_zip_temp, swap_in_progress};
    use super::*;

    /// A process that runs until this is dropped.
    struct Other(Child);

    impl Other {
        fn start() -> Other {
            let cmd = std::env::var_os("ComSpec").expect("%ComSpec% is set");
            let child = Command::new(cmd)
                .args(["/d", "/c", "set /p x="])
                .stdin(Stdio::piped())
                .stdout(Stdio::null())
                .spawn();
            Other(child.expect("start cmd.exe"))
        }
    }

    impl Drop for Other {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test] // spec: ARCH-074
    fn only_a_start_clearly_later_than_the_last_write_tells_the_writer_ended() {
        const WRITTEN: u64 = 134_000_000_000_000_000;
        let started = |at: u64| started_later(Some(at), Some(WRITTEN));
        assert!(started(WRITTEN + CLEARLY_LATER + 1));
        assert!(
            !started(WRITTEN + CLEARLY_LATER),
            "a clock set back a little"
        );
        assert!(!started(WRITTEN - 1));
        assert!(!started_later(None, Some(WRITTEN)));
        assert!(!started_later(Some(WRITTEN), None));
        assert_eq!(
            last_write(Path::new(r"Z:\no such folder\no such file")),
            None
        );
    }

    /// A temp under the id of Windows' own process 4, which this user can't open: its writer ended
    /// when Windows started clearly after the last write. This process's own running write and a
    /// backup, whose time is the old file's, aren't judged by that.
    #[test] // spec: ARCH-074
    fn a_file_from_before_windows_started_has_no_writer() {
        const SYSTEM: u32 = 4;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a temp");
        fsops::write_file_atomic(&path, b"x").unwrap();
        let written = last_write(&path).unwrap();
        let runs = |windows, kind, pid, n| writer_runs_since(windows, &path, kind, pid, n);
        let clearly = written + CLEARLY_LATER + 1;
        assert!(!runs(clearly, LeftoverKind::Temp, SYSTEM, 1));
        assert!(runs(clearly - 1, LeftoverKind::Temp, SYSTEM, 1));
        assert!(runs(clearly, LeftoverKind::Backup, SYSTEM, 1));

        // A number that no other write of these tests has.
        let (me, n) = (std::process::id(), 1_000_003);
        let running = Running::start(n);
        assert!(runs(clearly, LeftoverKind::Temp, me, n));
        drop(running);
        assert!(!runs(clearly, LeftoverKind::Temp, me, n));
    }

    /// Two hours before any process here started: a temp under a running process's id isn't that
    /// process's, for each caller; a backup's time says nothing; and a write of this process that
    /// runs counts, whatever the time.
    #[test] // spec: ARCH-074, ARCH-079, QA-121
    fn an_id_given_out_again_is_no_writer_for_any_caller() {
        // Shaped as a workspace's local folder, whose `thumbs` files the store can give a time.
        let local = tempfile::tempdir().unwrap();
        let dir = local.path().join("thumbs");
        fsops::ensure_dir(&dir).unwrap();
        let old = SystemTime::now() - Duration::from_secs(2 * 60 * 60);
        let put = |name: String, at: SystemTime| {
            let path = dir.join(name);
            fsops::write_file_atomic(&path, b"x").unwrap();
            fsops::touch_workspace_local_file(local.path(), &path, at).unwrap();
            path
        };
        let other = Other::start();
        let (other, me) = (other.0.id(), std::process::id());

        let zip = put(format!(".old.zip.lil-tmp-{other}-1"), old);
        assert!(is_dead_zip_temp(&zip));
        assert!(!swap_in_progress(&dir, "old.zip"));
        let zip = put(format!(".new.zip.lil-tmp-{other}-1"), SystemTime::now());
        assert!(!is_dead_zip_temp(&zip));
        assert!(swap_in_progress(&dir, "new.zip"));
        put(format!(".a.txt.lil-bak-{other}-1"), old);
        assert!(swap_in_progress(&dir, "a.txt"));

        // A number that no write of these tests has.
        let n = 1_000_001;
        let mine = put(format!(".mine.zip.lil-tmp-{me}-{n}"), old);
        let running = Running::start(n);
        assert!(!is_dead_zip_temp(&mine));
        assert!(swap_in_progress(&dir, "mine.zip"));
        drop(running);
        assert!(is_dead_zip_temp(&mine));
        assert!(!swap_in_progress(&dir, "mine.zip"));
    }
}
