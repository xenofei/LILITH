//! Fail points (QA-066, QA-055): the variable a test sets on a test-channel core, and its
//! value.
//!
//! `LIL_TEST_FAILPOINTS=<name>=<action>[,…]`. A core reads it only on test channels, and builds
//! whose `LIL_BUILD_CHANNEL` is `stable` compile the checks out. Actions: `abort`, `disk_full`,
//! `busy`, `unsupported` and `io` (Global Constraints, "Fail points").

/// The variable that arms fail points in a test-channel core.
pub const ENV: &str = "LIL_TEST_FAILPOINTS";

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
    // Plan 3 (Global Constraints, "Fail points added").
    "jobs.after_submitting",
    "jobs.after_post",
    "jobs.after_outputs",
    // Plan FP: after a picture that a dead core left in ComfyUI's folder was copied into staging,
    // before ComfyUI's copy is removed.
    "jobs.after_rescue_copy",
    "meter.after_pending",
    "meter.after_usage_line",
    "caps.after_reserve",
    "confirm.after_answer",
    // Plan 4a (Global Constraints, "Fail points added").
    "jobs.after_withdraw",
    // Plan 4b (Task 21c).
    "workspace.after_create",
    // Plan RF: in `workspace.set_default`, before it waits for another switch to end.
    "workspace.before_switch",
    // Plan 4b, Task 11: after `asset.trash` moved the asset folder, before the index hears.
    "store.after_asset_trash",
    // Plan 6c: in the dispatcher, before a tool's `finished` hook, and at the line cap (an
    // error makes an `ok` too large to send); in `backup.run`, after its job was submitted;
    // before the undo of a new drive whose sheet didn't reach the app (an error skips it), and
    // after an acknowledged one's sheet, before it drops its entry (it waits while it errs).
    "tools.before_finished",
    "tools.result_too_large",
    // Before the release of a call's row when it ended before its tool's hook (it waits while
    // it errs).
    "tools.before_unsettled_release",
    // Before a tool's replay hook is asked of a stored `ok` (it waits while it errs).
    "tools.before_replay_hook",
    // An undone call's row release fails; an add waits before its delivery wait.
    "tools.row_release",
    "backup.before_delivery_wait",
    "backup.run_submitted",
    // A run's job between its claim and its first destination, and between its release and
    // its end change.
    "backup.run_claimed",
    "backup.run_ended",
    // A run's job that never ran, between its release and its end change; and a hold at a
    // fail point that ran out instead of being released.
    "backup.run_never_ran",
    "failpoints.hold_ran_out",
    "backup.before_unseen_undo",
    "backup.before_unseen_clear",
    // A sheet's acknowledgement counts as late: refused, and the add undone.
    "backup.sheet_late",
    // An acknowledgement taken, its answer lost: the core closes the connection instead.
    "backup.sheet_answer_lost",
    // An acknowledgement lost before the core weighs it: the connection closes instead.
    "backup.sheet_request_lost",
    // An acknowledgement held before it is weighed against the end of the add's wait.
    "backup.before_sheet_decision",
    // `backup/add_state` between its read of the hidden drives and its read of the records.
    "backup.before_add_state_records",
    // A replay of a stored add, between its read of the hidden drives and its check by name.
    "backup.before_gone_check",
    // A retry of the new drives a start left, with the destinations' lock held, before it decides.
    "backup.before_left_retry",
    // Each look of that retry; a remove before it waits for the destinations' lock.
    "backup.left_look",
    "backup.before_remove_lock",
    // An acknowledgement's mark just cleared; the read of an open add's mark that decides it.
    "backup.mark_cleared",
    "backup.mark_read",
    // The hub's open of a workspace, once the keys pending there of undone adds are released.
    "workspace.pending_keys_released",
    "backup.unseen_clear",
    "backup.unseen_flag",
    "backup.key_release",
    // Once an unseen add's released key is no longer held (a retry, or a workspace's release).
    "backup.key_unheld",
    "backup.unseen_read",
    "backup.before_unseen_pass",
    "backup.learned_read",
    // Plan 6c: before a restored workspace's filled local data folder is renamed into place.
    "restore.before_fill_rename",
    // Plan 6c: in an integrity step, after a file's first block is read (it waits while it errs).
    "integrity.mid_hash",
    // Plan 6c: in an integrity step, as a database's check starts (it waits while it errs).
    "integrity.mid_check",
    // Plan 6c: an idle look that found nothing holding the pass off; a cycle's end saved.
    "integrity.idle_look",
    // Every look of the idle pass, whatever holds it off.
    "integrity.look",
    "integrity.cycle_done",
    // Plan 4b, Task 9: after `collection.delete` put the entry in the trash, before the YAML edit.
    "collections.after_payload",
    // Plan 4b, Task 18: after the inbox copied a file into `inbox/<import_id>/`, before its
    // `inbox.json`; and after its last look at a stable new file, before it opens the source.
    "inbox.after_copy",
    "inbox.before_copy",
    // Before the inbox stages a checked source from its handle, and after the staging.
    "inbox.before_stage",
    "inbox.after_stage",
    // After the inbox wrote a new entry's `inbox.json`, before the file's seen row.
    "inbox.after_record",
    // After a rescan's check of the inbox's output folder, before it lists the folder.
    "inbox.before_scan",
    // Plan 4c, Task 5: after `collection.save` put the list it replaces in the trash, before the
    // YAML edit (and the same in a restore's swap).
    "collections.after_replace_payload",
    // Plan DF, Task 10: at the start of the suite scope's cap repair at start.
    "caps.before_repair",
    // Plan DF, Task 10: before the watcher's whole-workspace rescan reconciles anything.
    "watch.before_rescan",
    // Plan DF, Task 19: before the core start's environment record is taken, in its own task.
    "diagnostics.before_env_record",
    // Plan DF: as the core stops, its state databases closed, the pipe and Diagnostics' store not.
    "server.state_closed",
];

/// Every fail point action, a closed list.
pub const ACTIONS: &[&str] = &["abort", "disk_full", "busy", "unsupported", "io"];

/// The value of [`ENV`] for `points`: `name=action` pairs joined by `,`, in the given order.
///
/// # Panics
/// If a name is not in [`NAMES`] or an action not in [`ACTIONS`]: a core ignores an unknown
/// fail point, so a typo would otherwise make the test silently test nothing.
pub fn spec(points: &[(&str, &str)]) -> String {
    points
        .iter()
        .map(|(name, action)| {
            assert!(
                NAMES.contains(name),
                "unknown fail point name {name:?}; the names are {NAMES:?}"
            );
            assert!(
                ACTIONS.contains(action),
                "unknown fail point action {action:?} for {name}; the actions are {ACTIONS:?}"
            );
            format!("{name}={action}")
        })
        .collect::<Vec<_>>()
        .join(",")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: QA-066
    fn failpoint_spec_formats_pairs() {
        assert_eq!(ENV, "LIL_TEST_FAILPOINTS");
        assert_eq!(spec(&[]), "");
        assert_eq!(spec(&[("store.replace", "abort")]), "store.replace=abort");
        assert_eq!(
            spec(&[
                ("store.between_renames", "abort"),
                ("watch.start", "unsupported"),
                ("store.write_temp", "disk_full"),
            ]),
            "store.between_renames=abort,watch.start=unsupported,store.write_temp=disk_full"
        );
        // Every name and action of the closed lists is accepted.
        assert_eq!((NAMES.len(), ACTIONS.len()), (75, 5));
        for name in NAMES {
            for action in ACTIONS {
                assert_eq!(spec(&[(name, action)]), format!("{name}={action}"));
            }
        }
        // A typo panics instead of arming nothing.
        for bad in [
            ("store.replcae", "abort"),
            ("store.replace", "crash"),
            ("Store.replace", "abort"),
            ("store.replace", "Abort"),
            ("a=b", "abort"),
            ("store.replace", "a,b"),
            ("", "io"),
        ] {
            assert!(
                std::panic::catch_unwind(|| spec(&[bad])).is_err(),
                "{bad:?} was accepted"
            );
        }
    }
}
