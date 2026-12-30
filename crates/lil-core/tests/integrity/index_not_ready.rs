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
        drop(self.core.take());
        remove(&self.env.workspace_local_dir(&self.ws).join("index.db"));
        let asset = self.ws.join("projects/sketchbook/assets/chr_paper_crane");
        write_file(&asset.join("prompts").join(UNRECORDED), b"unrecorded");
        self.index.hold();
        self.core = Some(start_in_thread(self.cfg.clone()));
    }
}

/// Three damaged files are on record, and `index.db` is gone. While it is rebuilt, a full check
/// ends with the refusal and an idle step passes the workspace over: the pass's findings and the
/// one in Diagnostics stay as they were, and no upkeep is said to have failed. Once the index is
/// ready, the idle pass carries on the cycle that the full check began, and finds all three again.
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

    // No fence: it waits for the index.
    let mut pipe = RawPipe::connect(&fx.env);
    let hello = pipe.hello(json!({"workspace": fx.env.workspace_id(&fx.ws), "caller_kind": "cli"}));
    assert_eq!(hello["result"]["caller_kind"], "cli", "{hello}");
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
    let job = wait_job(&mut pipe, &id);
    unchanged(&mut pipe, "after the full check");
    assert_eq!(job["status"], "failed", "{job}");
    assert_eq!(job["error"]["code"], "state.unavailable", "{job}");
    assert_eq!(
        job["error"]["message"],
        "The workspace's index isn't ready yet, so its sealed files can't be listed. Try again in \
         a moment."
    );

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
