//! Fail points (QA-066, QA-055): named places in the store (and, for `jobs.*`, in a job's run
//! or its withdrawal;
//! for `confirm.after_answer`, in a confirmation's answer) where a test makes the next file call
//! fail, or ends the process as a crash would.
//!
//! `LIL_TEST_FAILPOINTS=<name>=<action>[,…]` arms them, read only on test channels
//! ([`armed`]); a build whose `LIL_BUILD_CHANNEL` is `stable` compiles every check to a constant
//! `Ok` ([`FailPoints::hit`] tests a compile-time constant first).
//!
//! In-process tests can also run code at a point ([`FailPoints::on`]). At a point, the hooks
//! run first, then the armed action. An `Err` from either is returned by `hit`, and the store
//! treats it as the OS error of the file call that follows the point (so
//! `io::Error::from_raw_os_error(1177)` simulates a 1177).

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use lil_platform::{BUILD_CHANNEL, Channel, Env};

/// The variable that arms fail points on a test channel.
pub const ENV_FAILPOINTS: &str = "LIL_TEST_FAILPOINTS";

/// Every fail point name (Global Constraints, "Fail points"), a closed list.
pub const NAMES: &[&str] = &[
    "store.write_temp",
    "store.replace",
    "store.after_replace",
    "store.between_renames",
    "store.put_back",
    "store.suite_toml",
    "store.after_output",
    "store.after_manifest",
    "store.after_jobs_log",
    "store.after_progress",
    "store.after_index",
    "store.after_seal",
    "watch.start",
    "jobs.after_submitting",
    "jobs.after_post",
    "jobs.after_outputs",
    // Plan FP: after a picture that a dead core left in ComfyUI's folder was copied into staging,
    // before ComfyUI's copy is removed.
    "jobs.after_rescue_copy",
    // After `Confirm::answer` commits the answer, before the `answered` event (Task 14).
    "confirm.after_answer",
    // After a write-ahead usage row commits, before the call is sent; after a usage line is
    // appended, before its row is removed and anything is settled (Task 15).
    "meter.after_pending",
    "meter.after_usage_line",
    // After a cap reservation commits, before the call runs (Task 16).
    "caps.after_reserve",
    // After the engine answered a paused lane's withdrawal, before the job's row
    // changes (plan 4a, CORE-160). Only `abort` means anything here: an error is logged and
    // the withdrawal goes on (Appendix G).
    "jobs.after_withdraw",
    // Plan 4b (Task 21c): after `workspace.create` made the folder, before it looks at it again
    // (a test registers a workspace around it here; the call then refuses and removes the folder).
    "workspace.after_create",
    // Plan RF: in `workspace.set_default`, before it waits for another switch of the default to
    // end (a test runs code here; an error changes nothing).
    "workspace.before_switch",
    // After `asset.trash` moved the whole asset folder to the trash, before the index hears
    // of it (plan 4b, Task 11; CORE-157).
    "store.after_asset_trash",
    // Plan 6c: in the dispatcher, after a call's idempotency row is finished and before its
    // tool's `finished` hook (a test's hook panics here; an error is ignored); and an error
    // at the line cap makes a mutating tool's `ok` count as too large to send.
    "tools.before_finished",
    "tools.result_too_large",
    // Plan 6c: in the dispatcher, when a call ended before its tool's `finished` hook, before
    // its stored idempotency row is released: the release waits while it errs, a minute at
    // most (a test retries the key meanwhile).
    "tools.before_unsettled_release",
    // Plan 6c: in the dispatcher, when a retry's key finds a stored `ok` whose tool has a
    // `replay` hook, after the row was read and before the hook is asked: the replay waits
    // while it errs, a minute at most.
    "tools.before_replay_hook",
    // Plan 6c: an error makes the release of an undone call's idempotency row fail (as a
    // database that can't be written would), in the dispatcher and in a tool's later release.
    "tools.row_release",
    // Plan 6c: in an add that made the password, after its answer was stored and before it
    // waits to know the answer reached the app: the add waits while it errs, a minute at most.
    "backup.before_delivery_wait",
    // Plan 6c: in `backup.run`, after its job was submitted and before the call announces it:
    // the call waits while it errs, a minute at most (a test holds it here until the job has
    // ended).
    "backup.run_submitted",
    // Plan 6c: in a `backup.run` job, after it claimed the run and before its first
    // destination: the job waits while it errs, a minute at most (a test cancels it here).
    "backup.run_claimed",
    // Plan 6c: in a `backup.run` job, after it released the run and before its end change is
    // queued: the job waits while it errs, a minute at most (a test starts a run here).
    "backup.run_ended",
    // Plan 6c: in a `backup.run` job's completion when it never ran (cancelled while it waited
    // in its lane), after it released the run and before its end change is queued: it waits
    // while it errs, a minute at most (a test starts a run here).
    "backup.run_never_ran",
    // Plan 6c: hit when a hold at a fail point (a test's hook erring there while the core
    // waits, a minute at most) ran out instead of being released, so a test can fail on it;
    // its result is ignored ([`FailPoints::hold_ran_out`]).
    "failpoints.hold_ran_out",
    // Plan 6c: when a new backup drive's sheet wasn't acknowledged by the app that asked,
    // before the core undoes the add: an error skips that undo, as if the core had stopped
    // there (its next start undoes the add).
    "backup.before_unseen_undo",
    // Plan 6c: after the app that asked acknowledged a new backup drive's sheet
    // (`backup/sheet_shown`), before the add drops its entry and is announced: the add waits
    // while it errs, a minute at most.
    "backup.before_unseen_clear",
    // Plan 6c: an error makes `backup/sheet_shown` count as late, as if the add's wait for it
    // had ended: it is refused and the add undone.
    "backup.sheet_late",
    // Plan 6c: an error makes the core close the connection of a `backup/sheet_shown` it took
    // instead of answering it, so the app can't tell whether it was heard.
    "backup.sheet_answer_lost",
    // Plan 6c: an error makes the core close the connection of a `backup/sheet_shown` before it
    // weighs it, so the add's wait ends as for a caller that left.
    "backup.sheet_request_lost",
    // Plan 6c: in `backup/sheet_shown`, before the acknowledgement is weighed against the end
    // of the add's wait: it waits while it errs, a minute at most.
    "backup.before_sheet_decision",
    // Plan 6c: in `backup/add_state`, after it read which drives are hidden and before it
    // reads the records (a test runs code here; an error changes nothing).
    "backup.before_add_state_records",
    // Plan 6c: in a replay of a stored `backup.destination_add`, after it read that the drive
    // is hidden and before it checks it by name (a test runs code here; an error changes
    // nothing).
    "backup.before_gone_check",
    // Plan 6c: in a retry of the new drives a start left, with the destinations' lock held and
    // before anything is decided (a test runs code here; an error changes nothing).
    "backup.before_left_retry",
    // Plan 6c: at each look of the retry of the new drives a start left, before it reads
    // whether one is due (a test counts the looks here; an error changes nothing).
    "backup.left_look",
    // Plan 6c: in `backup.destination_remove`, before it waits for the destinations' lock (a
    // test runs code here; an error changes nothing).
    "backup.before_remove_lock",
    // Plan 6c: in `backup/sheet_shown`, once the add's mark is cleared and before the add is
    // decided (a test runs code here, a fault included; erring, the clear reports an error
    // though it committed).
    "backup.mark_cleared",
    // Plan 6c: as the core reads whether an open add's mark is on disk, to decide it (errs: the
    // mark can't be read).
    "backup.mark_read",
    // Plan 6c: in the hub's open of a workspace, after the keys still pending of new backup
    // drives' adds undone while it wasn't open here were released, and before the rest of the
    // open (a test runs code here; an error changes nothing).
    "workspace.pending_keys_released",
    // Plan 6c: an error makes a new backup drive's mark fail to clear (as a database that
    // can't be written would).
    "backup.unseen_clear",
    // Plan 6c: an error makes `backup.destination_remove`'s flag on a new drive's mark fail
    // (as a database that can't be written would): nothing is removed.
    "backup.unseen_flag",
    // Plan 6c: an error makes the release of an unseen add's idempotency key fail (as a
    // database that can't be written would): at the start or a retry, its drive is held; in a
    // workspace's open, or its retry, the key is refused till it is released.
    "backup.key_release",
    // Plan 6c: once an unseen add's released key is no longer held, in a retry of the new
    // drives a start left, or as a workspace's pending keys are released (its open, or its
    // retry): a test runs code here; an error changes nothing.
    "backup.key_unheld",
    // Plan 6c: an error makes the new backup drives' marks unreadable (as a database that
    // can't be read would), at the core's start, at `backup.destination_remove`'s read, and as
    // a workspace opens (or its retry), where every stored add's replay is then refused.
    "backup.unseen_read",
    // Plan 6c: at the core's start, before its pass over the new backup drives a stopped core
    // left marked: the pass waits while it errs, a minute at most.
    "backup.before_unseen_pass",
    // Plan 6c: an error makes what a backup drive's runs learned unreadable (as a database
    // that can't be read would) for `lil doctor`'s backup checks.
    "backup.learned_read",
    // Plan 6c: after a restored workspace's local data was copied into its temporary folder,
    // before that folder is renamed into place (a test fails the fill here; Appendix L
    // "Bringing work back").
    "restore.before_fill_rename",
    // Plan 6c: in an integrity step, after a file's first block is read: the step waits while
    // it errs, a minute at most (a test holds a step here, mid-hash).
    "integrity.mid_hash",
    // Plan 6c: in an integrity step, as a database's check starts: the step waits while
    // it errs, a minute at most (a test holds a step here, in its database phase).
    "integrity.mid_check",
    // Plan 6c: in the integrity pass's idle look, once it found nothing holding the pass off
    // (a test runs code here; an error changes nothing).
    "integrity.idle_look",
    // Plan 6c: at each look of the integrity pass's idle steps, whatever holds the pass off (a
    // test counts the looks here; an error changes nothing).
    "integrity.look",
    // Plan 6c: in an integrity step, once the end of its cycle was saved (a test runs code
    // here; an error changes nothing).
    "integrity.cycle_done",
    // After `collection.delete` put the deleted entry in the trash, before the YAML edit takes
    // it out of `registry/collections.yaml` (plan 4b, Task 9; CORE-155).
    "collections.after_payload",
    // After the ComfyUI inbox committed a copy into `inbox/<import_id>/`, before its
    // `inbox.json` and seen row are written (plan 4b, Task 18; CORE-179).
    "inbox.after_copy",
    // After the ComfyUI inbox's last look at a stable new file, before it opens and checks the
    // source for its copy (plan 4b, Task 18; CORE-179).
    "inbox.before_copy",
    // After the ComfyUI inbox checked and hashed a source through its handle, before it stages
    // the copy from that handle; and after the staging, before the source is checked again
    // (plan 4b, Task 18; CORE-179).
    "inbox.before_stage",
    "inbox.after_stage",
    // After the ComfyUI inbox wrote a new entry's `inbox.json`, before the file's seen row
    // (plan 4b, Task 18; CORE-179).
    "inbox.after_record",
    // After a rescan's check of the ComfyUI inbox's output folder, before it lists the folder
    // (plan 4b, Task 18; CORE-179).
    "inbox.before_scan",
    // Plan DF, Task 19: before the core start's environment record is taken, in its own task
    // (QA-110); a test holds it here to see that the pipe doesn't wait on it.
    "diagnostics.before_env_record",
    // After `collection.save` put the entry whose `refs` or `rule` it replaces in the trash,
    // before the YAML edit; and the same in `trash.restore`'s swap of such an entry (plan 4c,
    // Task 5; CORE-155).
    "collections.after_replace_payload",
    // At the start of the suite scope's cap repair at start, before it reads anything (plan
    // DF, Task 10: `cap.reservations_held`'s failure mode).
    "caps.before_repair",
    // Before the watcher's whole-workspace rescan reconciles anything (plan DF, Task 10:
    // `watch.rescan_failed`'s failure mode).
    "watch.before_rescan",
    // As the core stops, once its state databases have closed, before the pipe closes and
    // Diagnostics' store after it (plan DF; a test holds the shutdown here; an error changes
    // nothing).
    "server.state_closed",
];

/// The exit code of the `abort` action.
pub const ABORT_EXIT_CODE: u32 = 0xDEAD;

/// `a == b`, usable in a `const`.
const fn str_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// False in a `stable` build: every [`FailPoints::hit`] is then a constant `Ok(())`.
const COMPILED_IN: bool = !str_eq(BUILD_CHANNEL, "stable");

/// What an armed fail point does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailAction {
    /// The process ends at once (`TerminateProcess`), as a crash would.
    Abort,
    /// Error 112, `ERROR_DISK_FULL`.
    DiskFull,
    /// Error 32, `ERROR_SHARING_VIOLATION` (retried by the store, then `store.busy`).
    Busy,
    /// Error 50, `ERROR_NOT_SUPPORTED` (`ReplaceFileW` unsupported: the two-rename fallback).
    Unsupported,
    /// An I/O error with no Windows code (`store.io`).
    Io,
}

impl FailAction {
    /// `abort`, `disk_full`, `busy`, `unsupported` or `io`.
    pub fn parse(s: &str) -> Option<FailAction> {
        Some(match s {
            "abort" => FailAction::Abort,
            "disk_full" => FailAction::DiskFull,
            "busy" => FailAction::Busy,
            "unsupported" => FailAction::Unsupported,
            "io" => FailAction::Io,
            _ => return None,
        })
    }

    /// The error the action stands for. `Abort` never returns.
    fn fire(self, name: &str) -> io::Error {
        match self {
            FailAction::Abort => {
                tracing::info!(point = name, "fail point: abort");
                lil_platform::process::terminate_self(ABORT_EXIT_CODE)
            }
            FailAction::DiskFull => io::Error::from_raw_os_error(112),
            FailAction::Busy => io::Error::from_raw_os_error(32),
            FailAction::Unsupported => io::Error::from_raw_os_error(50),
            FailAction::Io => io::Error::other(format!("fail point {name}: io")),
        }
    }
}

type Hook = Arc<dyn Fn() -> io::Result<()> + Send + Sync>;

/// The armed fail points of one core, plus the hooks of in-process tests.
pub struct FailPoints {
    actions: HashMap<String, FailAction>,
    hooks: Mutex<HashMap<String, Vec<Hook>>>,
}

impl fmt::Debug for FailPoints {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let hooked: Vec<String> = self
            .hooks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
            .cloned()
            .collect();
        f.debug_struct("FailPoints")
            .field("actions", &self.actions)
            .field("hooks", &hooked)
            .finish()
    }
}

impl FailPoints {
    fn empty() -> FailPoints {
        FailPoints {
            actions: HashMap::new(),
            hooks: Mutex::new(HashMap::new()),
        }
    }

    /// No point armed.
    pub fn none() -> Arc<FailPoints> {
        Arc::new(FailPoints::empty())
    }

    /// Parses `name=action[,…]`. An empty spec arms nothing. An unknown name or action is an
    /// error, so a typo never silently tests nothing.
    pub fn parse(spec: &str) -> Result<FailPoints, String> {
        let mut points = FailPoints::empty();
        for pair in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
            let (name, action) = pair
                .split_once('=')
                .ok_or_else(|| format!("`{pair}` is not name=action"))?;
            let (name, action) = (name.trim(), action.trim());
            if !NAMES.contains(&name) {
                return Err(format!(
                    "`{name}` is not a fail point; the names are {NAMES:?}"
                ));
            }
            let action = FailAction::parse(action)
                .ok_or_else(|| format!("`{action}` is not a fail point action"))?;
            points.actions.insert(name.to_string(), action);
        }
        Ok(points)
    }

    /// The points `LIL_TEST_FAILPOINTS` arms, read through `var`, when [`armed`] holds for the
    /// env's channel and this build; otherwise none.
    ///
    /// # Errors
    /// A spec that doesn't parse, with why: the core doesn't start, so a test never runs
    /// against fail points it didn't arm.
    pub fn from_env(
        env: &Env,
        var: &dyn Fn(&str) -> Option<String>,
    ) -> io::Result<Arc<FailPoints>> {
        if !armed(env.channel(), BUILD_CHANNEL) {
            return Ok(FailPoints::none());
        }
        let Some(spec) = var(ENV_FAILPOINTS) else {
            return Ok(FailPoints::none());
        };
        match FailPoints::parse(&spec) {
            Ok(points) => {
                if !points.actions.is_empty() {
                    tracing::info!(spec = %spec, "fail points armed");
                }
                Ok(Arc::new(points))
            }
            Err(why) => {
                tracing::error!(answered = true, spec = %spec, %why, "LIL_TEST_FAILPOINTS doesn't parse");
                Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("{ENV_FAILPOINTS} doesn't parse: {why}"),
                ))
            }
        }
    }

    /// Runs the point `name`: its hooks in the order they were added, then its armed action.
    /// The first `Err` is returned; `Abort` ends the process.
    pub fn hit(&self, name: &str) -> io::Result<()> {
        if !COMPILED_IN {
            return Ok(());
        }
        let hooks: Vec<Hook> = self
            .hooks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
            .cloned()
            .unwrap_or_default();
        for hook in hooks {
            hook()?;
        }
        match self.actions.get(name) {
            Some(action) => Err(action.fire(name)),
            None => Ok(()),
        }
    }

    /// A hold at the point `name` (the core waiting while it errs, a minute at most) ran out
    /// instead of being released by the test: says so, and runs `failpoints.hold_ran_out`, so
    /// a test can tell it from its own release (its result is ignored).
    pub fn hold_ran_out(&self, name: &str) {
        tracing::warn!(
            point = name,
            "a fail point's hold ran out, so the core goes on"
        );
        let _ = self.hit("failpoints.hold_ran_out");
    }

    /// Adds a hook that runs at the point `name` (in-process tests).
    ///
    /// # Panics
    /// If `name` is not one of [`NAMES`].
    pub fn on(&self, name: &str, hook: Box<dyn Fn() -> io::Result<()> + Send + Sync>) {
        assert!(
            NAMES.contains(&name),
            "`{name}` is not a fail point; the names are {NAMES:?}"
        );
        self.hooks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(name.to_string())
            .or_default()
            .push(Arc::from(hook));
    }
}

/// Fail points are read only on a `test-*` channel of a build whose channel isn't `stable`.
pub fn armed(channel: &Channel, build_channel: &str) -> bool {
    matches!(channel, Channel::Test(_)) && build_channel != "stable"
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The test kit's list (what the spec tests arm) and the core's (what `parse` accepts) are
    /// equal, now that Task 16 added `caps.after_reserve`. A spec that names a point the core
    /// lacks arms nothing at all, so a drift would silently test nothing.
    #[test] // spec: QA-066
    fn the_core_and_test_kit_fail_point_lists_agree() {
        let kit = lil_testkit::failpoints::NAMES;
        for name in NAMES {
            assert!(kit.contains(name), "{name} is not in the test kit's list");
        }
        for name in kit {
            assert!(
                NAMES.contains(name),
                "{name} is in the test kit's list but not in the core's"
            );
        }
    }

    #[test] // spec: QA-066
    fn parse_accepts_the_closed_lists_only() {
        let points = FailPoints::parse("store.replace=io, store.write_temp=disk_full").unwrap();
        assert_eq!(points.actions["store.replace"], FailAction::Io);
        assert_eq!(points.actions["store.write_temp"], FailAction::DiskFull);
        assert!(FailPoints::parse("").unwrap().actions.is_empty());
        for bad in [
            "store.replcae=io",
            "store.replace=crash",
            "store.replace",
            "=io",
        ] {
            assert!(FailPoints::parse(bad).is_err(), "{bad}");
        }
    }

    #[test] // spec: QA-066
    fn hooks_run_before_the_action_and_errors_carry_codes() {
        let points = FailPoints::parse("store.replace=unsupported").unwrap();
        let ran = Arc::new(Mutex::new(0));
        let seen = ran.clone();
        points.on(
            "store.replace",
            Box::new(move || {
                *seen.lock().unwrap() += 1;
                Ok(())
            }),
        );
        let err = points.hit("store.replace").unwrap_err();
        assert_eq!(err.raw_os_error(), Some(50));
        assert_eq!(*ran.lock().unwrap(), 1);
        assert!(points.hit("store.after_replace").is_ok());
        for (action, code) in [
            (FailAction::DiskFull, Some(112)),
            (FailAction::Busy, Some(32)),
            (FailAction::Unsupported, Some(50)),
            (FailAction::Io, None),
        ] {
            assert_eq!(action.fire("x").raw_os_error(), code, "{action:?}");
        }
        points.on(
            "store.put_back",
            Box::new(|| Err(io::Error::from_raw_os_error(1177))),
        );
        assert_eq!(
            points.hit("store.put_back").unwrap_err().raw_os_error(),
            Some(1177)
        );
    }

    #[test]
    fn str_eq_is_exact() {
        assert!(str_eq("stable", "stable"));
        assert!(!str_eq("stable", "stabl"));
        assert!(!str_eq("dev", "stable"));
    }
}
