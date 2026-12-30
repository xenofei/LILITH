//! A leftover temp file whose process id Windows gave to another process: the id is in use, but not
//! by the temp's writer, which has ended (Appendix E, recovery rules).

use std::time::SystemTime;

use lil_platform::process::{ProcessInspector as _, SystemInspector};

use super::*;

/// A process that runs until this is dropped.
struct Waiting(std::process::Child);

impl Waiting {
    fn start() -> Waiting {
        let cmd = std::env::var_os("ComSpec").expect("%ComSpec% is set");
        let child = std::process::Command::new(cmd)
            .args(["/d", "/c", "set /p x="])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("start cmd.exe");
        Waiting(child)
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// When the process `pid` started.
fn started(pid: u32) -> SystemTime {
    // A `FILETIME` counts 100 ns ticks from 1601, 11,644,473,600 s before 1970.
    let ticks = SystemInspector.started(pid).expect("the process runs");
    SystemTime::UNIX_EPOCH + Duration::from_nanos(ticks * 100) - Duration::from_secs(11_644_473_600)
}

/// `notes/a.txt`, written by the store, its rename lost to a power cut: back under the temp name
/// of the process `pid`, last written at `at`. Returns the temp file's path.
#[allow(clippy::disallowed_methods)]
async fn lost_rename(ws: &Ws, store: &Store, pid: u32, at: SystemTime) -> String {
    put(store, "notes/a.txt", "the only copy", Expect::New).await;
    // A number that no write of this process has.
    let temp = format!("notes/.a.txt.lil-tmp-{pid}-1000000");
    std::fs::rename(ws.file("notes/a.txt"), ws.file(&temp)).unwrap();
    let file = std::fs::OpenOptions::new().write(true).open(ws.file(&temp));
    file.unwrap().set_modified(at).unwrap();
    temp
}

/// The id now belongs to a process that started long after the temp was written: another program,
/// or this core itself. The only copy goes back at this open.
#[tokio::test(start_paused = true)] // spec: ARCH-074, QA-011
async fn a_lost_rename_under_an_id_given_out_again_is_finished_by_recovery() {
    let other = Waiting::start();
    for pid in [other.0.id(), std::process::id()] {
        let ws = workspace();
        let store = ws.plain();
        let at = started(pid) - Duration::from_secs(2 * 60 * 60);
        let temp = lost_rename(&ws, &store, pid, at).await;
        let report = store.recover().await.expect("recover");
        assert_eq!(report.temps_restored, [p(&temp)], "{report:?}");
        assert_eq!(ws.read("notes/a.txt"), b"the only copy");
        assert_eq!(ws.names("notes"), ["a.txt"]);
    }
}

/// The id now belongs to a process that this user can't open, as Windows' own can't, so nothing is
/// known of its start. The temp was written before Windows itself started, so its writer is gone.
#[tokio::test(start_paused = true)] // spec: ARCH-074, QA-011
async fn a_lost_rename_from_before_windows_started_is_finished_whoever_has_the_id() {
    const SYSTEM: u32 = 4;
    let ws = workspace();
    let store = ws.plain();
    // In 2001.
    let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    let temp = lost_rename(&ws, &store, SYSTEM, at).await;
    let report = store.recover().await.expect("recover");
    assert_eq!(report.temps_restored, [p(&temp)], "{report:?}");
    assert_eq!(ws.read("notes/a.txt"), b"the only copy");
    assert_eq!(ws.names("notes"), ["a.txt"]);
}

/// A process that seems to have started a little after the temp was written can still be its
/// writer, on a clock that was set back: the temp stays.
#[tokio::test(start_paused = true)] // spec: ARCH-074, QA-011
async fn a_temp_written_shortly_before_its_process_started_stays() {
    let other = Waiting::start();
    for pid in [other.0.id(), std::process::id()] {
        let ws = workspace();
        let store = ws.plain();
        let at = started(pid) - Duration::from_secs(30);
        let temp = lost_rename(&ws, &store, pid, at).await;
        let report = store.recover().await.expect("recover");
        assert!(report.temps_restored.is_empty(), "{report:?}");
        assert!(report.temps_removed.is_empty(), "{report:?}");
        assert_eq!(ws.read(&temp), b"the only copy");
    }
}
