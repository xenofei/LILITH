//! Starting a program that outlives the one that starts it (ARCH-019).
//!
//! Windows records which process created another, and `taskkill /T` ends a program with
//! everything below it. A detached child, in a process group of its own and out of the job
//! ([`process::spawn_detached`]), is still below its creator. So the start takes two steps: a
//! short-lived *launcher* starts the program and ends, and the program's recorded parent is then a
//! process that is gone.
//!
//! The two halves talk over the launcher's stdin and stdout:
//!
//! 1. [`run_launcher`], in the launcher, starts the program, with [`process::spawn_detached`] or
//!    [`process::spawn_no_activate`], and writes one line: `pid <n>`, or
//!    `error <Windows error code>`.
//! 2. It keeps its own handle to the program. While that is open Windows can't give the process id
//!    to another process, and a program that has already ended can still be opened.
//! 3. [`spawn_orphan`], in the program that wants the start, opens the process id and closes the
//!    launcher's stdin; the launcher ends. It ends after [`HOLD`] in any case.

use std::io::{self, BufRead as _, BufReader, Read as _, Write as _};
use std::os::windows::io::{AsRawHandle as _, OwnedHandle};
use std::os::windows::process::CommandExt as _;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{ERROR_GEN_FAILURE, HANDLE};
use windows::Win32::System::Threading::{CREATE_NO_WINDOW, WaitForSingleObject};

use crate::process::{self, ProcessHandle, SpawnRequest};

/// The argument that makes a program act as a launcher ([`run_launcher`]).
pub const LAUNCH_ARG: &str = "--launch";

/// How long a launcher whose stdin stays open keeps its handle to the program it started.
const HOLD: Duration = Duration::from_secs(5);

/// The longest line a launcher writes, with room to spare.
const LINE_MAX: u64 = 64;

/// Runs the launcher `req` (a program that calls [`run_launcher`]) and returns a handle to the
/// program it started, whose recorded parent has then ended. Blocks for at most `within`.
///
/// A launcher that ends without a line never ran (a missing library, say): what is returned is
/// then its own handle, once it has ended, so the caller reads that exit code as it reads the
/// program's.
///
/// # Errors
/// - The Windows error of the start that failed, the launcher's or the program's own, as
///   [`process::spawn_detached`] gives it.
/// - [`io::ErrorKind::TimedOut`], with no Windows error code, when `within` runs out. The launcher
///   isn't stopped, so the program may still start.
pub fn spawn_orphan(req: &SpawnRequest, within: Duration) -> io::Result<ProcessHandle> {
    let deadline = Instant::now() + within;
    let left = || deadline.saturating_duration_since(Instant::now());
    let mut launcher = start_launcher(req)?;
    let stdin = launcher.stdin.take();
    let stdout = launcher.stdout.take().expect("stdout is piped");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let read = BufReader::new(stdout.take(LINE_MAX)).read_line(&mut line);
        let _ = tx.send(read.map(|_| line));
    });
    let line = rx.recv_timeout(left()).map_err(|_| timed_out())??;
    if line.is_empty() {
        wait_end(&launcher, left());
        let pid = launcher.id();
        return Ok(ProcessHandle::from_owned(OwnedHandle::from(launcher), pid));
    }
    let program = process::open(started_pid(&line)?)?;
    // The process id was the program's for as long as the launcher held it.
    if launcher.try_wait()?.is_some() {
        return Err(timed_out());
    }
    drop(stdin);
    wait_end(&launcher, left());
    Ok(program)
}

/// The launcher's half (module docs): runs `start`, which starts the program detached, says so on
/// stdout and holds the program until stdin closes, for [`HOLD`] at most. The caller then ends the
/// process.
pub fn run_launcher(start: impl FnOnce() -> io::Result<ProcessHandle>) {
    let started = start();
    let line = match &started {
        Ok(handle) => format!("pid {}\n", handle.pid()),
        Err(e) => {
            let code = e.raw_os_error().unwrap_or(ERROR_GEN_FAILURE.0 as i32);
            format!("error {code}\n")
        }
    };
    let mut stdout = io::stdout().lock();
    let told = stdout
        .write_all(line.as_bytes())
        .and_then(|()| stdout.flush());
    if started.is_ok() && told.is_ok() {
        let (open, closed) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            let _ = io::copy(&mut io::stdin(), &mut io::sink());
            drop(open);
        });
        let _ = closed.recv_timeout(HOLD);
    }
    // Held until here (module docs, step 2).
    drop(started);
}

/// Starts `req` with its stdin and stdout piped, in the exe's folder as
/// [`process::spawn_detached`] does, so it never keeps the caller's folder in use.
fn start_launcher(req: &SpawnRequest) -> io::Result<Child> {
    let mut command = Command::new(&req.exe);
    command
        .args(&req.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0);
    for name in &req.remove_env {
        command.env_remove(name);
    }
    for (name, value) in &req.extra_env {
        command.env(name, value);
    }
    if let Some(dir) = req.exe.parent().filter(|d| !d.as_os_str().is_empty()) {
        command.current_dir(dir);
    }
    let _spawning = process::spawn_lock();
    command.spawn()
}

/// The process id in a launcher's `line`, or the Windows error it names.
fn started_pid(line: &str) -> io::Result<u32> {
    let unreadable = || io::Error::other(format!("the launcher's answer is unreadable: {line:?}"));
    match line.trim_end().split_once(' ') {
        Some(("pid", pid)) => pid.parse().map_err(|_| unreadable()),
        Some(("error", code)) => Err(code
            .parse()
            .map_or_else(|_| unreadable(), io::Error::from_raw_os_error)),
        _ => Err(unreadable()),
    }
}

fn timed_out() -> io::Error {
    io::Error::new(
        io::ErrorKind::TimedOut,
        "the launcher didn't answer in time",
    )
}

/// Waits for `child` to end, for at most `within`.
fn wait_end(child: &Child, within: Duration) {
    let ms = u32::try_from(within.as_millis()).unwrap_or(u32::MAX - 1);
    // SAFETY: `child` keeps its process handle open for the call.
    unsafe { WaitForSingleObject(HANDLE(child.as_raw_handle()), ms) };
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::process::spawn_detached;

    /// A failure deadline only, never a measurement (QA-031).
    const DEADLINE: Duration = Duration::from_secs(30);

    fn request(exe: &Path, args: &[&str]) -> SpawnRequest {
        SpawnRequest {
            exe: exe.to_path_buf(),
            args: args.iter().map(Into::into).collect(),
            extra_env: Vec::new(),
            remove_env: Vec::new(),
        }
    }

    /// `cmd.exe /d /c <line>`, standing in for a launcher.
    fn stand_in(line: &str) -> SpawnRequest {
        let cmd = PathBuf::from(std::env::var_os("ComSpec").expect("%ComSpec% is set"));
        request(&cmd, &["/d", "/c", line])
    }

    /// Whatever keeps a program from starting reads the same as from [`spawn_detached`], whether
    /// it stops the launcher or the program behind it.
    #[test] // spec: ARCH-018, ARCH-019
    fn a_start_that_fails_gives_the_error_of_a_plain_start() {
        let temp = tempfile::tempdir().unwrap();
        let text = temp.path().join("not a program.exe");
        std::fs::write(&text, "text").unwrap();
        for exe in [
            temp.path().join("missing.exe"),
            temp.path().join("no such folder").join("missing.exe"),
            text,
        ] {
            let plain = spawn_detached(&request(&exe, &[])).unwrap_err();
            let orphan = spawn_orphan(&request(&exe, &[]), DEADLINE).unwrap_err();
            assert_eq!(orphan.raw_os_error(), plain.raw_os_error(), "{exe:?}");
            assert_eq!(orphan.to_string(), plain.to_string());
        }
        let told = spawn_orphan(&stand_in("echo error 193"), DEADLINE).unwrap_err();
        assert_eq!(told.raw_os_error(), Some(193));
    }

    #[test] // spec: ARCH-019
    fn a_launcher_that_never_ran_gives_its_own_exit_code() {
        let handle = spawn_orphan(&stand_in("exit 7"), DEADLINE).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let code = rt.block_on(async { tokio::time::timeout(DEADLINE, handle.wait()).await });
        assert_eq!(code.expect("it ends").unwrap(), 7);
    }

    /// The caller isn't kept by a launcher that says nothing.
    #[test] // spec: ARCH-019
    fn a_launcher_that_says_nothing_is_timed_out() {
        // `set /p` waits for a line on stdin, which closes once the start is given up.
        let err = spawn_orphan(&stand_in("set /p x="), Duration::from_millis(100)).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert_eq!(err.raw_os_error(), None);
    }
}
