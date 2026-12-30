//! Ending a stand-in program the way Claude Code ends a session's tools: `taskkill /T /F`, which
//! takes the program and everything it started (ARCH-019).

use std::path::PathBuf;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use lil_platform::process::{ProcessInspector as _, SystemInspector};

/// A failure deadline only, never a measurement (QA-031).
const DEADLINE: Duration = Duration::from_secs(30);

/// `taskkill /T /F /PID <child>`, and waits until `child` has ended. `taskkill` is only ever given
/// a process id, and only that of `child`, which this very test process must have started: that is
/// checked right before the call, and the open `Child` keeps Windows from giving its id to another
/// process meanwhile.
///
/// # Panics
/// If `child` isn't a child of this process, or still runs after 30 s.
pub fn tree_kill(child: &mut Child) {
    let pid = child.id();
    let info = SystemInspector
        .inspect(pid)
        .unwrap_or_else(|e| panic!("cannot inspect the stand-in program {pid}: {e}"));
    assert_eq!(
        info.parent_pid,
        Some(std::process::id()),
        "process {pid} ({}) was not started by this test; it is left alone",
        info.image.display()
    );
    let system_root = std::env::var_os("SystemRoot").expect("%SystemRoot% is set");
    let taskkill = PathBuf::from(system_root).join(r"System32\taskkill.exe");
    let out = Command::new(&taskkill)
        .args(["/T", "/F", "/PID", &pid.to_string()])
        .output()
        .unwrap_or_else(|e| panic!("cannot run {}: {e}", taskkill.display()));
    // Not its exit code: it ends the children first, and a program that then ends by itself, as
    // the fake `claude` does, makes it report a failure.
    let deadline = Instant::now() + DEADLINE;
    while child.try_wait().expect("wait for the program").is_none() {
        assert!(
            Instant::now() < deadline,
            "process {pid} still runs after taskkill: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}
