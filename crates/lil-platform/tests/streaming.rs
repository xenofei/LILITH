//! `run_hidden_streaming` (QA-095): the runner's spawn for `claude`. Each stdout line reaches the
//! callback as it arrives, the input arrives on stdin, and a run past its time is killed with
//! every process it started.
//!
//! The child is this test binary run again with [`CHILD_VAR`] set (`streaming_child`), so no
//! other program is needed.

use std::ffi::OsStr;
use std::ops::ControlFlow;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use lil_platform::process::{
    ProcessInspector, SystemInspector, run_hidden_streaming, run_hidden_streaming_observed,
};

/// Chooses what `streaming_child` does: `lines`, `tree` or `sleep`.
const CHILD_VAR: &str = "LIL_STREAMING_CHILD";
/// The file `lines` waits for before it prints its second line.
const GATE_VAR: &str = "LIL_STREAMING_GATE";

/// The longest line `run_hidden_streaming` delivers: 16 MiB.
const LINE_CAP: usize = 16 * 1024 * 1024;

/// The child half. In a normal test run the variable is unset and this does nothing.
#[test]
fn streaming_child() {
    let Ok(mode) = std::env::var(CHILD_VAR) else {
        return;
    };
    match mode.as_str() {
        "lines" => {
            println!("@@first");
            // The parent makes the gate file when it sees `@@first`: the second line can only
            // come after the first one reached the callback.
            let gate = PathBuf::from(std::env::var_os(GATE_VAR).unwrap());
            let start = Instant::now();
            while !gate.exists() {
                if start.elapsed() > Duration::from_secs(10) {
                    println!("@@gate-timeout");
                    std::process::exit(9);
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let mut input = String::new();
            std::io::Read::read_to_string(&mut std::io::stdin(), &mut input).unwrap();
            println!("@@stdin:{}", input.trim_end());
            println!("@@second");
            std::process::exit(7);
        }
        "tree" => {
            let mut grandchild = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["streaming_child", "--exact", "--nocapture"])
                .env(CHILD_VAR, "sleep")
                .stdin(std::process::Stdio::null())
                .spawn()
                .unwrap();
            println!("@@grandchild:{}", grandchild.id());
            // The parent kills this process and the grandchild long before the minute is up.
            std::thread::sleep(Duration::from_secs(60));
            let _ = grandchild.wait();
        }
        "sleep" => std::thread::sleep(Duration::from_secs(60)),
        "long" => {
            // One line longer than the cap, then a short one.
            let mut out = std::io::stdout().lock();
            let line = vec![b'x'; LINE_CAP + 1024 * 1024];
            std::io::Write::write_all(&mut out, &line).unwrap();
            std::io::Write::write_all(&mut out, b"\n@@after\n").unwrap();
        }
        other => panic!("unknown mode {other}"),
    }
}

fn run(
    mode: &str,
    gate: Option<&Path>,
    within: Duration,
    mut on_line: impl FnMut(&str) -> ControlFlow<()>,
) -> lil_platform::process::Streamed {
    let exe = std::env::current_exe().unwrap();
    let args: Vec<&OsStr> = ["streaming_child", "--exact", "--nocapture"]
        .iter()
        .map(OsStr::new)
        .collect();
    let mut env = vec![(CHILD_VAR.into(), mode.into())];
    if let Some(gate) = gate {
        env.push((GATE_VAR.into(), gate.as_os_str().to_owned()));
    }
    run_hidden_streaming(
        &exe,
        &args,
        exe.parent().unwrap(),
        &env,
        &[],
        "Ünïcödé input\n".as_bytes(),
        within,
        &mut on_line,
    )
    .unwrap()
}

#[test] // spec: QA-095
fn run_hidden_streaming_streams_lines_and_kills_the_tree() {
    // Lines arrive while the child runs, and stdin carries the input.
    let tmp = tempfile::tempdir().unwrap();
    let gate = tmp.path().join("gate");
    let mut lines = Vec::new();
    let out = run("lines", Some(&gate), Duration::from_secs(60), |line| {
        if line.contains("@@first") {
            std::fs::write(&gate, b"").unwrap();
        }
        lines.push(line.to_string());
        ControlFlow::Continue(())
    });
    let ours: Vec<&str> = lines
        .iter()
        .filter_map(|l| l.find("@@").map(|at| &l[at..]))
        .collect();
    assert_eq!(
        ours,
        ["@@first", "@@stdin:Ünïcödé input", "@@second"],
        "{lines:?} {out:?}"
    );
    assert_eq!(out.code, Some(7), "{out:?}");
    assert!(!out.stopped);

    // A run past its time is killed, and so is every process it started.
    let started = Instant::now();
    let mut grandchild = None;
    let out = run("tree", None, Duration::from_secs(3), |line| {
        if let Some(at) = line.find("@@grandchild:") {
            grandchild = Some(line[at + 13..].trim().parse::<u32>().unwrap());
        }
        ControlFlow::Continue(())
    });
    let took = started.elapsed();
    assert_eq!(out.code, None, "{out:?}");
    assert!(!out.stopped);
    assert!(took < Duration::from_secs(8), "{took:?}");
    gone(grandchild.expect("the child named its grandchild"));
}

#[test] // spec: QA-095
fn run_hidden_streaming_stops_when_the_callback_says_so() {
    // The callback stops the run at a line: the child and everything it started are killed at
    // once, long before the run's time is up.
    let started = Instant::now();
    let mut grandchild = None;
    let out = run("tree", None, Duration::from_secs(60), |line| {
        if let Some(at) = line.find("@@grandchild:") {
            grandchild = Some(line[at + 13..].trim().parse::<u32>().unwrap());
            return ControlFlow::Break(());
        }
        ControlFlow::Continue(())
    });
    let took = started.elapsed();
    assert!(out.stopped, "{out:?}");
    assert_eq!(out.code, None, "{out:?}");
    assert!(took < Duration::from_secs(8), "{took:?}");
    gone(grandchild.expect("the child named its grandchild"));
}

#[test] // spec: QA-095
fn a_line_past_the_cap_is_cut() {
    let mut lines = Vec::new();
    let out = run("long", None, Duration::from_secs(60), |line| {
        lines.push(line.len());
        if line.contains("@@after") {
            lines.push(usize::MAX);
        }
        ControlFlow::Continue(())
    });
    assert_eq!(out.code, Some(0), "{out:?}");
    // The long line arrives cut at the cap, and the next line after it as usual.
    assert!(
        lines.contains(&LINE_CAP),
        "{:?}",
        &lines[..lines.len().min(8)]
    );
    assert!(lines.iter().all(|&n| n <= LINE_CAP || n == usize::MAX));
    assert!(lines.contains(&usize::MAX));
}

/// `run_hidden_streaming_observed` names the child before it runs: its process id and the
/// creation time the inspector reads for that id while it runs (the backup module's record of
/// each restic it starts, Appendix L).
#[test] // spec: OPS-050
fn the_observed_run_names_the_child_and_its_creation_time() {
    let exe = std::env::current_exe().unwrap();
    let args: Vec<&OsStr> = ["streaming_child", "--exact", "--nocapture"]
        .iter()
        .map(OsStr::new)
        .collect();
    let env = vec![(CHILD_VAR.into(), "tree".into())];
    let named = std::cell::RefCell::new(Vec::new());
    let mut seen = None;
    let out = run_hidden_streaming_observed(
        &exe,
        &args,
        exe.parent().unwrap(),
        &env,
        &[],
        b"",
        Duration::from_secs(60),
        &mut |pid, created| named.borrow_mut().push((pid, created)),
        &mut |line| {
            if line.contains("@@grandchild:") {
                // The child runs now: read its facts as the core's guard would.
                let (pid, _) = named.borrow()[0];
                let info = SystemInspector.inspect(pid).unwrap();
                seen = Some((pid, SystemInspector.started(pid).unwrap(), info.parent_pid));
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        },
    )
    .unwrap();
    assert!(out.stopped, "{out:?}");
    let named = named.into_inner();
    assert_eq!(named.len(), 1, "{named:?}");
    let (pid, created, parent) = seen.expect("the child ran");
    assert_eq!((pid, created), named[0]);
    assert_eq!(parent, Some(std::process::id()));
}

/// Waits up to 2 s for process `pid` to be gone.
fn gone(pid: u32) {
    let gone = Instant::now();
    loop {
        match lil_platform::process::open(pid) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => break,
            Ok(p) if p.exit_code().unwrap().is_some() => break,
            Ok(_) | Err(_) => {}
        }
        assert!(
            gone.elapsed() < Duration::from_secs(2),
            "the grandchild {pid} still runs"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}
