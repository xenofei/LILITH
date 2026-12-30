//! The integrity pass over an index that isn't ready: its list of manifests may be empty, so nothing
//! is checked and no earlier finding is dropped (OPS-109; Appendix L "The integrity pass").

use std::path::Path;
use std::sync::{Condvar, Mutex};

use lil_platform::fs::{FileIdentity, Probe, SystemProbe, VolumeInfo};

use super::*;

/// A file that no manifest records: only the index reads it, in its first run.
const UNRECORDED: &str = "only the index reads this.txt";

/// The real files, but while it is held a read of [`UNRECORDED`] waits, and the index's first run
/// with it.
#[derive(Debug, Default)]
pub struct HeldIndex {
    held: Mutex<bool>,
    released: Condvar,
}

impl HeldIndex {
    fn hold(&self) {
        *self.held.lock().unwrap() = true;
    }

    pub fn release(&self) {
        *self.held.lock().unwrap() = false;
        self.released.notify_all();
    }
}

impl Probe for HeldIndex {
    fn identity(&self, path: &Path) -> std::io::Result<FileIdentity> {
        SystemProbe.identity(path)
    }

    fn volume_info(&self, path: &Path) -> std::io::Result<VolumeInfo> {
        SystemProbe.volume_info(path)
    }

    fn open_read(&self, path: &Path) -> std::io::Result<std::fs::File> {
        if path.ends_with(UNRECORDED) {
            let held = self.held.lock().unwrap();
            let _released = self
                .released
                .wait_timeout_while(held, DEADLINE, |held| *held)
                .unwrap();
        }
        SystemProbe.open_read(path)
    }
}

impl Fx {
    /// Stops the core, removes the workspace's `index.db`, and starts the core again with its
    /// index held in the rebuild that follows.
    fn restart_without_an_index(&mut self) {
        // A session opens the workspace, which makes its index.
        drop(self.cli());
        drop(self.core.take());
        remove(&self.env.workspace_local_dir(&self.ws).join("index.db"));
        let asset = self.ws.join("projects/sketchbook/assets/chr_paper_crane");
        write_file(&asset.join("prompts").join(UNRECORDED), b"unrecorded");
        self.index.hold();
        self.core = Some(start_in_thread(self.cfg.clone()));
    }

    /// A `cli` connection to the workspace with no fence, which would wait for the index.
    fn unfenced(&self) -> RawPipe {
        let mut pipe = RawPipe::connect(&self.env);
        let id = self.env.workspace_id(&self.ws);
        let hello = pipe.hello(json!({"workspace": id, "caller_kind": "cli"}));
        assert_eq!(hello["result"]["caller_kind"], "cli", "{hello}");
        pipe
    }
}

/// The job `id` runs, and stays running while the index isn't ready.
fn waits(pipe: &mut RawPipe, id: &str) {
    // The one window in which nothing may happen: a check that refuses does so at once.
    let waited = pipe.tool_ok("job.wait", json!({"job_id": id, "timeout_s": 1}), None);
    assert_eq!(waited["done"], false, "{waited}");
    assert_eq!(waited["job"]["status"], "running", "{waited}");
}

/// Three damaged files are on record, and `index.db` is gone. While it is rebuilt, a full check
/// waits, gives way to a backup, and an idle step passes the workspace over: the pass's findings
/// and the one in Diagnostics stay as they were, and no upkeep is said to have failed. Once the
/// index is ready, the idle pass carries on the cycle that the full check began, and finds all
/// three again.
#[test] // spec: OPS-109, QA-114
fn an_index_that_is_being_rebuilt_costs_no_finding() {
    let mut fx = Fx::new();
    three_faults(&fx.ws);
    let mut pipe = fx.cli();
    full_run(&mut pipe, "ir-1");
    let before = the_finding(&mut pipe);
    assert_eq!(before["occurrences"], 3, "{before}");
    drop(pipe);
    fx.restart_without_an_index();

    let mut pipe = fx.unfenced();
    let unchanged = |pipe: &mut RawPipe, when: &str| {
        let status = pipe.tool_ok("integrity.status", json!({}), None);
        assert_eq!(status["findings_total"], 3, "{when}: {status}");
        let finding = the_finding(pipe);
        for key in ["state", "occurrences"] {
            assert_eq!(finding[key], before[key], "{when}: {finding}");
        }
        let listed = pipe.tool_ok("diagnostics.findings", json!({}), None);
        assert!(
            !listed.to_string().contains("core.upkeep_failed"),
            "{when}: {listed}"
        );
    };
    let id = run(&mut pipe, json!({"full": true}), "ir-2");
    waits(&mut pipe, &id);
    unchanged(&mut pipe, "while the full check waits");
    // A backup waits for the job's lane, so the job gives way though the index isn't ready.
    let guard = fx.shared.lock.try_take().expect("the lock is free");
    let job = wait_job(&mut pipe, &id);
    unchanged(&mut pipe, "after the full check");
    assert_eq!(job["status"], "succeeded", "{job}");
    let result = &job["result"]["structured"];
    assert_eq!(result["cycle_done"], false, "{job}");
    assert_eq!(result["line"], STOPPED_FOR_BACKUP, "{job}");
    fx.seen_free(guard);

    let ended = fx.cycles.load(Ordering::SeqCst);
    fx.clock.advance(IDLE_AFTER);
    // The suite's database, whose cycle the full check began too, is still checked.
    wait_until("the idle pass checks the suite's database", || {
        fx.cycles.load(Ordering::SeqCst) > ended
    });
    fx.two_looks();
    assert_eq!(
        fx.cycles.load(Ordering::SeqCst),
        ended + 1,
        "no other cycle ends"
    );
    unchanged(&mut pipe, "after an idle step");

    fx.index.release();
    pipe.fence(&fx.ws);
    fx.clock.advance(IDLE_AFTER);
    wait_until("the workspace's cycle ends", || {
        fx.cycles.load(Ordering::SeqCst) > ended + 1
    });
    let status = pipe.tool_ok("integrity.status", json!({}), None);
    assert_eq!(status["findings_total"], 3, "{status}");
    let finding = the_finding(&mut pipe);
    assert_eq!(finding["state"], before["state"], "{finding}");
    assert_eq!(finding["occurrences"], 6, "{finding}");
}

/// A check asked for while the index's first run is under way, as every check is that starts the
/// core: it can be cancelled while it waits, and once the run has ended it checks everything.
#[test] // spec: OPS-109
fn a_check_waits_for_the_indexs_first_run() {
    let mut fx = Fx::new();
    three_faults(&fx.ws);
    fx.restart_without_an_index();
    let mut pipe = fx.unfenced();
    let id = run(&mut pipe, json!({"full": true}), "ir-1");
    waits(&mut pipe, &id);
    pipe.tool_ok("job.cancel", json!({"job_id": id}), Some("jc-1"));
    let job = wait_job(&mut pipe, &id);
    assert_eq!(job["status"], "cancelled", "{job}");

    let id = run(&mut pipe, json!({"full": true}), "ir-2");
    waits(&mut pipe, &id);
    fx.index.release();
    let job = wait_job(&mut pipe, &id);
    assert_eq!(job["status"], "succeeded", "{job}");
    let result = &job["result"]["structured"];
    assert_eq!(result["cycle_done"], true, "{job}");
    assert_eq!(result["found"], 3, "{job}");
}

/// An index whose first run failed gives no list: the check that waited for it ends, saying so.
#[test] // spec: OPS-109
fn a_check_ends_when_the_indexs_first_run_fails() {
    let mut fx = Fx::new();
    fx.restart_without_an_index();
    let mut pipe = fx.unfenced();
    let id = run(&mut pipe, json!({"full": true}), "ir-1");
    waits(&mut pipe, &id);
    let db = fx.env.workspace_local_dir(&fx.ws).join("index.db");
    let db = rusqlite::Connection::open(db).unwrap();
    db.busy_timeout(DEADLINE).unwrap();
    db.execute_batch("PRAGMA foreign_keys = OFF; DROP TABLE assets;")
        .unwrap();
    fx.index.release();
    let job = wait_job(&mut pipe, &id);
    assert_eq!(job["status"], "failed", "{job}");
    assert_eq!(job["error"]["code"], "state.unavailable", "{job}");
    assert_eq!(
        job["error"]["message"],
        "The workspace's index isn't ready yet, so its sealed files can't be listed. Try again in \
         a moment."
    );
}
