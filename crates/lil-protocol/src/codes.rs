//! Stable error codes (QA-003–006): one constant per row of the spec Appendix D table.
//!
//! Rows marked `provisional` are defined now and confirmed by the plan that first returns them.

use crate::outcome::{ErrorBody, ErrorCategory, RetryPolicy};

/// One error code with its fixed category and retry policy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeSpec {
    pub code: &'static str,
    pub category: ErrorCategory,
    pub retry: RetryPolicy,
    pub provisional: bool,
}

impl ErrorBody {
    /// An error with `spec`'s code, category and retry policy and no detail, fix or data.
    pub fn new(
        spec: &CodeSpec,
        message: impl Into<String>,
        trace_id: impl Into<String>,
    ) -> ErrorBody {
        ErrorBody {
            code: spec.code.to_string(),
            category: spec.category,
            message: message.into(),
            detail: None,
            fix: None,
            data: None,
            data_truncated: false,
            trace_id: trace_id.into(),
            retry: spec.retry,
        }
    }

    /// This error with `data`, added to the data it has. A project's, asset's, collection's or file's name goes here,
    /// under `project`, `asset_id`, `collection` or `file`, never into the message: the message
    /// is kept in Diagnostics and goes into its shareable bundle, and an app shows the name from
    /// here (Appendix M "Bundles and the redaction preview").
    #[must_use]
    pub fn about(mut self, data: serde_json::Value) -> ErrorBody {
        match (&mut self.data, data) {
            (Some(serde_json::Value::Object(has)), serde_json::Value::Object(more)) => {
                has.extend(more);
            }
            (has, data) => *has = Some(data),
        }
        self
    }
}

const fn spec(
    code: &'static str,
    category: ErrorCategory,
    retry: RetryPolicy,
    provisional: bool,
) -> CodeSpec {
    CodeSpec {
        code,
        category,
        retry,
        provisional,
    }
}

use ErrorCategory as C;
use RetryPolicy as R;

pub const CONFIRM_DENIED: CodeSpec = spec("confirm.denied", C::Declined, R::Never, false);
/// Confirmed by plan 3.
pub const CONFIRM_EXPIRED: CodeSpec = spec("confirm.expired", C::Cancelled, R::AfterResolve, false);
pub const CONFIRM_UNAVAILABLE: CodeSpec = spec(
    "confirm.unavailable",
    C::UserFixable,
    R::AfterResolve,
    false,
);
pub const CAP_EXCEEDED: CodeSpec = spec("cap.exceeded", C::UserFixable, R::AfterResolve, false);
/// Confirmed by plan 3.
pub const DOC_HELD_ELSEWHERE: CodeSpec = spec(
    "doc.held_elsewhere",
    C::DataConflict,
    R::AfterResolve,
    false,
);
/// Confirmed by plan 2b. `data.backup` names the backup's workspace-relative path when a
/// put-back couldn't finish.
pub const STORE_HASH_CONFLICT: CodeSpec = spec(
    "store.hash_conflict",
    C::DataConflict,
    R::AfterResolve,
    false,
);
/// Confirmed by plan 2b.
pub const WORKSPACE_REQUIRED: CodeSpec =
    spec("workspace.required", C::UserFixable, R::AfterResolve, false);
/// `data.core_protocol` carries the core's `"M.m"` (frozen across majors).
pub const PROTOCOL_INCOMPATIBLE: CodeSpec = spec(
    "protocol.incompatible",
    C::UserFixable,
    R::AfterResolve,
    false,
);
pub const ENGINE_CLAUDE_CODE_UNTESTED_VERSION: CodeSpec = spec(
    "engine.claude_code.untested_version",
    C::UserFixable,
    R::AfterResolve,
    true,
);
pub const ENGINE_CLAUDE_CODE_NOT_SIGNED_IN: CodeSpec = spec(
    "engine.claude_code.not_signed_in",
    C::UserFixable,
    R::AfterResolve,
    false,
);
/// Confirmed by plan 3.
pub const COMFYUI_UNREACHABLE: CodeSpec =
    spec("comfyui.unreachable", C::ExternalDown, R::Auto, false);
pub const MODEL_MISSING: CodeSpec = spec("model.missing", C::UserFixable, R::AfterResolve, false);
pub const PROVIDER_RATE_LIMITED: CodeSpec =
    spec("provider.rate_limited", C::Transient, R::Auto, true);
pub const PROVIDER_SPEND_LIMIT: CodeSpec =
    spec("provider.spend_limit", C::ExternalDown, R::Never, false);
/// A hosted provider refused the content (QA-005, round 13); no adapter returns it until plan 6b.
pub const PROVIDER_CONTENT_REFUSED: CodeSpec = spec(
    "provider.content_refused",
    C::UserFixable,
    R::AfterResolve,
    true,
);
pub const QUOTA_PLAN_LIMIT: CodeSpec =
    spec("quota.plan_limit", C::ExternalDown, R::AfterResolve, true);
pub const WORKSPACE_UNKNOWN: CodeSpec =
    spec("workspace.unknown", C::UserFixable, R::AfterResolve, false);
/// The message names the active default workspace and how to change it.
pub const WORKSPACE_UNSUPPORTED: CodeSpec = spec(
    "workspace.unsupported",
    C::UserFixable,
    R::AfterResolve,
    false,
);
pub const TOOL_UNKNOWN: CodeSpec = spec("tool.unknown", C::UserFixable, R::AfterResolve, false);
pub const PARAMS_INVALID: CodeSpec = spec("params.invalid", C::UserFixable, R::AfterResolve, false);
pub const IDEMPOTENCY_KEY_REQUIRED: CodeSpec = spec(
    "idempotency.key_required",
    C::UserFixable,
    R::AfterResolve,
    false,
);
pub const IDEMPOTENCY_CONFLICT: CodeSpec =
    spec("idempotency.conflict", C::DataConflict, R::Never, false);
pub const IDEMPOTENCY_IN_PROGRESS: CodeSpec = spec(
    "idempotency.in_progress",
    C::Transient,
    R::SameIdempotencyKey,
    false,
);
pub const CALLER_NOT_ALLOWED: CodeSpec = spec("caller.not_allowed", C::Declined, R::Never, false);
pub const CALLER_ENGINE_TOKEN_INVALID: CodeSpec =
    spec("caller.engine_token_invalid", C::Declined, R::Never, false);
pub const CORE_DRAINING: CodeSpec =
    spec("core.draining", C::Transient, R::SameIdempotencyKey, false);
/// No core could be reached or started (ruling P3-R25): wait, then retry with the same key.
pub const CORE_UNREACHABLE: CodeSpec = spec(
    "core.unreachable",
    C::Transient,
    R::SameIdempotencyKey,
    false,
);
pub const CORE_BUG: CodeSpec = spec("core.bug", C::Bug, R::Never, false);
pub const STATE_UNAVAILABLE: CodeSpec = spec(
    "state.unavailable",
    C::Transient,
    R::SameIdempotencyKey,
    false,
);

// Plan 2b (Appendix D), in table order.

/// A target held past the 10 s retry budget.
pub const STORE_BUSY: CodeSpec = spec("store.busy", C::Transient, R::SameIdempotencyKey, false);
/// Budget, reserved name, outside the workspace, a sealed folder, `registry/ledger.csv`.
pub const STORE_PATH_INVALID: CodeSpec =
    spec("store.path_invalid", C::UserFixable, R::AfterResolve, false);
pub const STORE_DISK_FULL: CodeSpec =
    spec("store.disk_full", C::UserFixable, R::AfterResolve, false);
pub const STORE_IO: CodeSpec = spec("store.io", C::Transient, R::SameIdempotencyKey, false);
/// Git still active after 60 s.
pub const STORE_GIT_BUSY: CodeSpec =
    spec("store.git_busy", C::Transient, R::SameIdempotencyKey, false);
/// The path is in the manifest's `locks` (CORE-035).
pub const STORE_LOCKED: CodeSpec = spec("store.locked", C::DataConflict, R::AfterResolve, false);
/// Another core holds `core.lock`.
pub const WORKSPACE_READ_ONLY: CodeSpec = spec(
    "workspace.read_only",
    C::UserFixable,
    R::AfterResolve,
    false,
);
pub const WORKSPACE_PATH_INVALID: CodeSpec = spec(
    "workspace.path_invalid",
    C::UserFixable,
    R::AfterResolve,
    false,
);
pub const PROJECT_UNKNOWN: CodeSpec =
    spec("project.unknown", C::UserFixable, R::AfterResolve, false);
pub const PROJECT_EXISTS: CodeSpec = spec("project.exists", C::DataConflict, R::Never, false);
/// Also an unknown run or file.
pub const ASSET_UNKNOWN: CodeSpec = spec("asset.unknown", C::UserFixable, R::AfterResolve, false);
/// Fix: "Collect into workspace", agent hint `asset.collect`.
pub const ASSET_LINK_EXTERNAL: CodeSpec = spec(
    "asset.link_external",
    C::UserFixable,
    R::AfterResolve,
    false,
);
pub const VERSION_EXISTS: CodeSpec =
    spec("version.exists", C::DataConflict, R::AfterResolve, false);
pub const STATUS_INVALID_TRANSITION: CodeSpec = spec(
    "status.invalid_transition",
    C::UserFixable,
    R::AfterResolve,
    false,
);
pub const MANIFEST_NEEDS_REPAIR: CodeSpec = spec(
    "manifest.needs_repair",
    C::UserFixable,
    R::AfterResolve,
    false,
);
pub const YAML_UNSUPPORTED_EDIT: CodeSpec = spec(
    "yaml.unsupported_edit",
    C::UserFixable,
    R::AfterResolve,
    false,
);
pub const REF_INVALID: CodeSpec = spec("ref.invalid", C::UserFixable, R::AfterResolve, false);
pub const REF_HASH_MISMATCH: CodeSpec =
    spec("ref.hash_mismatch", C::DataConflict, R::AfterResolve, false);
pub const TRASH_UNKNOWN: CodeSpec = spec("trash.unknown", C::UserFixable, R::AfterResolve, false);
pub const TRASH_RESTORE_CONFLICT: CodeSpec = spec(
    "trash.restore_conflict",
    C::DataConflict,
    R::AfterResolve,
    false,
);

// Plan 3 (Appendix D), in table order.

pub const JOB_UNKNOWN: CodeSpec = spec("job.unknown", C::UserFixable, R::AfterResolve, false);
pub const JOB_NOT_RETRYABLE: CodeSpec = spec("job.not_retryable", C::UserFixable, R::Never, false);
pub const ENGINE_UNKNOWN: CodeSpec = spec("engine.unknown", C::UserFixable, R::Never, false);
pub const ENGINE_ATTACHED: CodeSpec = spec("engine.attached", C::Declined, R::Never, false);
pub const ENGINE_NOT_CONFIGURED: CodeSpec = spec(
    "engine.not_configured",
    C::UserFixable,
    R::AfterResolve,
    false,
);
pub const COMFYUI_NOT_LOOPBACK: CodeSpec = spec(
    "comfyui.not_loopback",
    C::UserFixable,
    R::AfterResolve,
    false,
);
pub const COMFYUI_START_FAILED: CodeSpec = spec(
    "comfyui.start_failed",
    C::ExternalDown,
    R::AfterResolve,
    false,
);
pub const COMFYUI_OUT_OF_MEMORY: CodeSpec =
    spec("comfyui.out_of_memory", C::Transient, R::Auto, false);
pub const COMFYUI_EXECUTION_FAILED: CodeSpec = spec(
    "comfyui.execution_failed",
    C::UserFixable,
    R::AfterResolve,
    false,
);
pub const COMFYUI_NODE_INSTALL_FAILED: CodeSpec = spec(
    "comfyui.node_install_failed",
    C::ExternalDown,
    R::AfterResolve,
    false,
);
pub const COMFYUI_PARTNER_NODES: CodeSpec = spec(
    "comfyui.partner_nodes",
    C::UserFixable,
    R::AfterResolve,
    false,
);
pub const RESOURCE_UNKNOWN: CodeSpec =
    spec("resource.unknown", C::UserFixable, R::AfterResolve, false);
pub const RESOURCE_KIND_UNKNOWN: CodeSpec =
    spec("resource.kind_unknown", C::UserFixable, R::Never, false);
pub const RESOURCE_AMBIGUOUS_SCOPE: CodeSpec =
    spec("resource.ambiguous_scope", C::UserFixable, R::Never, false);
pub const HANDLER_NONE: CodeSpec = spec("handler.none", C::UserFixable, R::AfterResolve, false);
pub const CONFIRM_UNKNOWN: CodeSpec = spec("confirm.unknown", C::UserFixable, R::Never, false);
pub const CONFIRM_ALREADY_ANSWERED: CodeSpec =
    spec("confirm.already_answered", C::DataConflict, R::Never, false);
pub const CAPS_INVALID: CodeSpec = spec("caps.invalid", C::UserFixable, R::AfterResolve, false);

// Plan 4a (Appendix D).

/// `job.move` of a job that isn't waiting its turn (CORE-160).
pub const JOB_NOT_QUEUED: CodeSpec = spec("job.not_queued", C::DataConflict, R::Never, false);
/// `job.not_queued`'s message (Appendix D).
pub const JOB_NOT_QUEUED_MESSAGE: &str = "Only a job that is waiting its turn can be moved; this one is with the engine, running or finished.";

// Plan 4b (Appendix D), in table order (P4b-R7: Task 10 defines every one; Task 7 returns
// `asset.trashed` and `ref.redirect_broken`, Task 8 `repair.not_needed`, and the others follow
// with the tasks that return them).

/// `asset.trash` while a job, a sign-off or a document hold uses the asset (CORE-157).
/// Message: [`ASSET_IN_USE_MESSAGE`].
pub const ASSET_IN_USE: CodeSpec = spec("asset.in_use", C::DataConflict, R::AfterResolve, false);
/// `asset.in_use`'s message (Appendix D).
pub const ASSET_IN_USE_MESSAGE: &str =
    "This asset is in use by a job, a sign-off or an open document. Try again when that is done.";
/// A ref resolves to an asset that is in the trash (ARCH-125, CORE-157). Message: "This asset
/// is in the trash (entry <entry_id>). Restore it with trash.restore."; `data: {entry_id}`.
pub const ASSET_TRASHED: CodeSpec = spec("asset.trashed", C::UserFixable, R::AfterResolve, false);
/// A redirect chain loops or ends at no asset (ARCH-125). Message: "A redirect leads nowhere:
/// <reason>. The chain: <name> → …" (the chain last, as the store cuts a ref like a path);
/// `data: {chain: [name], reason: "cycle" | "target_missing", to?}`.
pub const REF_REDIRECT_BROKEN: CodeSpec = spec(
    "ref.redirect_broken",
    C::UserFixable,
    R::AfterResolve,
    false,
);
/// A collection or saved search id that `registry/collections.yaml` doesn't hold (CORE-155).
pub const COLLECTION_UNKNOWN: CodeSpec =
    spec("collection.unknown", C::UserFixable, R::AfterResolve, false);
/// A collection name already used, compared case-insensitively (CORE-155). Message: "A saved
/// search or collection has this name already.", `data: {name, collection}`
pub const COLLECTION_NAME_TAKEN: CodeSpec = spec(
    "collection.name_taken",
    C::DataConflict,
    R::AfterResolve,
    false,
);
/// `asset.accept_move` on an asset that isn't `moved`, or `asset.make_independent` on one that
/// isn't a `copy` or `duplicate_uuid` (CORE-154). Message: [`REPAIR_NOT_NEEDED_MESSAGE`].
pub const REPAIR_NOT_NEEDED: CodeSpec = spec("repair.not_needed", C::UserFixable, R::Never, false);
/// `repair.not_needed`'s message (Appendix D).
pub const REPAIR_NOT_NEEDED_MESSAGE: &str = "This asset doesn't need that repair.";
/// An inbox entry (`import_id`) the inbox doesn't hold (CORE-179).
pub const INBOX_UNKNOWN: CodeSpec = spec("inbox.unknown", C::UserFixable, R::AfterResolve, false);
/// A Review decision the pick log couldn't take (CORE-176): a Diagnostics entry only, never a
/// call's outcome; the decision stands and nothing appends the line again.
pub const PICK_LOG_APPEND_FAILED: CodeSpec =
    spec("pick_log.append_failed", C::Transient, R::Never, false);
/// A region note `id` the asset's manifest doesn't hold (CORE-180); `data: {id}`.
pub const NOTE_UNKNOWN: CodeSpec = spec("note.unknown", C::UserFixable, R::AfterResolve, false);
/// An asset already holds 500 counted region notes (CORE-180, OD-20); `data: {limit: 500}`.
pub const NOTE_LIMIT: CodeSpec = spec("note.limit", C::UserFixable, R::AfterResolve, false);

// Plan 6c (Appendix D, Appendix L), in table order.

/// A backup with no destination to go to (OPS-051).
pub const BACKUP_NO_DESTINATION: CodeSpec = spec(
    "backup.no_destination",
    C::UserFixable,
    R::AfterResolve,
    false,
);
/// The drive isn't connected, isn't the one added, or holds no repository where its record
/// says (restic exit code 10; OPS-051).
pub const BACKUP_DESTINATION_MISSING: CodeSpec = spec(
    "backup.destination_missing",
    C::UserFixable,
    R::AfterResolve,
    false,
);
/// A repository, the workspace or a restore's folder inside a synced folder (OPS-061,
/// OPS-063); `data: {provider}`.
pub const BACKUP_SYNCED_FOLDER: CodeSpec = spec(
    "backup.synced_folder",
    C::UserFixable,
    R::AfterResolve,
    false,
);
/// A destination on the physical disk it would protect.
pub const BACKUP_SAME_DISK: CodeSpec = spec("backup.same_disk", C::UserFixable, R::Never, false);
/// A run while another is out (one `BackupLock` for the core).
pub const BACKUP_BUSY: CodeSpec = spec("backup.busy", C::Transient, R::SameIdempotencyKey, false);
/// restic exit code 3: the backup is kept, some files couldn't be read (OPS-076);
/// `data: {count}`.
pub const BACKUP_PARTIAL: CodeSpec = spec("backup.partial", C::UserFixable, R::AfterResolve, false);
/// restic exit code 12: the password on this PC doesn't open the repository.
pub const BACKUP_WRONG_PASSWORD: CodeSpec = spec(
    "backup.wrong_password",
    C::UserFixable,
    R::AfterResolve,
    false,
);
/// `backup/reconnect`: the recovery sheet's password opens the repository but isn't the
/// password the suite's other destinations hold (OPS-050: one password for all).
pub const BACKUP_PASSWORD_DIFFERS: CodeSpec = spec(
    "backup.password_differs",
    C::UserFixable,
    R::AfterResolve,
    false,
);
/// Any other restic failure; the message is restic's last error with paths removed.
pub const BACKUP_TOOL: CodeSpec = spec("backup.tool", C::ExternalDown, R::AfterResolve, false);
/// A finding of the integrity pass (OPS-109), never a call's outcome: it repairs nothing.
pub const INTEGRITY_MISMATCH: CodeSpec =
    spec("integrity.mismatch", C::DataConflict, R::Never, false);

// Plan DF (Appendix D, Appendix M), in table order. Every one but `diagnostics.finding_unknown`
// and `diagnostics.fix_failed` is a Diagnostics entry only, never a call's outcome.

/// The diagnostics store can't be opened or written, so this run's diagnostics are kept in memory
/// (QA-105). A Diagnostics entry only.
pub const DIAGNOSTICS_STORE_UNAVAILABLE: CodeSpec = spec(
    "diagnostics.store_unavailable",
    C::Transient,
    R::Never,
    false,
);
/// A detector or diagnostics check hasn't run for twice its interval (QA-117).
pub const DIAGNOSTICS_HEARTBEAT_MISSED: CodeSpec =
    spec("diagnostics.heartbeat_missed", C::Bug, R::Never, false);
/// A finding id, fix run, check or bundle preview that Diagnostics doesn't hold (Appendix M).
pub const DIAGNOSTICS_FINDING_UNKNOWN: CodeSpec = spec(
    "diagnostics.finding_unknown",
    C::UserFixable,
    R::Never,
    false,
);
/// A fix ran and failed (QA-112).
pub const DIAGNOSTICS_FIX_FAILED: CodeSpec = spec(
    "diagnostics.fix_failed",
    C::UserFixable,
    R::AfterResolve,
    false,
);
/// A diagnostics bundle or preview left out a file it holds as a rule: `suite.toml` or a log couldn't be
/// read, or the logs reached their 32 MiB in all (Appendix G). A Diagnostics entry only.
pub const DIAGNOSTICS_BUNDLE_INCOMPLETE: CodeSpec = spec(
    "diagnostics.bundle_incomplete",
    C::Transient,
    R::Never,
    false,
);
/// Background failure (QA-106): the index closed or is rebuilding.
pub const INDEX_UNAVAILABLE: CodeSpec = spec("index.unavailable", C::Transient, R::Never, false);
/// Background failure (QA-106): the folder watcher was lost.
pub const WATCH_LOST: CodeSpec = spec("watch.lost", C::Transient, R::Never, false);
/// Background failure (QA-106): a rescan failed.
pub const WATCH_RESCAN_FAILED: CodeSpec =
    spec("watch.rescan_failed", C::Transient, R::Never, false);
/// Background failure (QA-106): `telemetry.db` couldn't be opened (CORE-059).
pub const TELEMETRY_MEMORY_ONLY: CodeSpec =
    spec("telemetry.memory_only", C::Transient, R::Never, false);
/// Background failure (QA-106): the inbox can't watch its folder.
pub const INBOX_WATCH_FAILED: CodeSpec = spec("inbox.watch_failed", C::Transient, R::Never, false);
/// Background failure (QA-106): usage rows left `pending`.
pub const USAGE_PENDING: CodeSpec = spec("usage.pending", C::Transient, R::Never, false);
/// Background failure (QA-106): a thumbnail can't be made.
pub const THUMBS_FAILED: CodeSpec = spec("thumbs.failed", C::Transient, R::Never, false);
/// Background failure (QA-106): some of the suite's own upkeep, done on its own, didn't
/// finish (tidying leftover files, keeping copies, saving or recovering its bookkeeping,
/// re-checking the index); it tries again later.
pub const CORE_UPKEEP_FAILED: CodeSpec = spec("core.upkeep_failed", C::Transient, R::Never, false);
/// Background failure (QA-106): a file the suite reads on its own can't be read, doesn't
/// parse, is missing or doesn't match its record, so it was skipped or its defaults used.
pub const STORE_FILE_UNUSABLE: CodeSpec =
    spec("store.file_unusable", C::UserFixable, R::Never, false);
/// Background failure (QA-106): a restored file of a sealed version folder couldn't be made
/// read-only again, or doesn't match the hash its manifest records, so it is unprotected.
pub const STORE_SEAL_FAILED: CodeSpec = spec("store.seal_failed", C::UserFixable, R::Never, false);
/// Background failure (QA-106): the spending reserved for calls or jobs of an earlier core run
/// couldn't be settled at start, so it counts against the caps until the core starts again.
pub const CAP_RESERVATIONS_HELD: CodeSpec =
    spec("cap.reservations_held", C::Transient, R::Never, false);
/// Background failure (QA-106): the PC refused keep-awake's power request while it says the
/// request is available, so it may sleep during a GPU-heavy job.
pub const DESKTOP_KEEP_AWAKE_FAILED: CodeSpec = spec(
    "desktop.keep_awake_failed",
    C::ExternalDown,
    R::Never,
    false,
);
/// Background failure (QA-106): the core couldn't write down something it keeps track of in
/// the background (a job's new state, a usage line, hardware readings, spending set aside for a
/// call or job), so Jobs, Usage, the Hardware panel or the caps may show an old or incomplete
/// state. What stays held is settled at the next start; a lost record isn't written later.
pub const CORE_RECORD_FAILED: CodeSpec = spec("core.record_failed", C::Transient, R::Never, false);
/// Background failure (QA-106): a process wrote its `log_capped` line today (ARCH-117).
pub const LOG_CAPPED: CodeSpec = spec("log.capped", C::Transient, R::Never, false);
/// Background failure (QA-106): an engine exited when the suite didn't stop it (QA-109).
pub const ENGINE_EXITED: CodeSpec = spec("engine.exited", C::ExternalDown, R::Never, false);
/// A volume the suite writes to is about to fill (QA-109).
pub const DISK_FILLING: CodeSpec = spec("disk.filling", C::UserFixable, R::Never, false);
/// A queued job held by a paused or held queue (QA-109).
pub const JOB_HELD: CodeSpec = spec("job.held", C::UserFixable, R::Never, false);
/// An app's interface thread didn't answer (QA-109).
pub const UI_FROZEN: CodeSpec = spec("ui.frozen", C::Bug, R::Never, false);
/// A Qt message of warning level or above, or a QML warning (QA-118).
pub const UI_QT_WARNING: CodeSpec = spec("ui.qt_warning", C::Bug, R::Never, false);
/// The core is connected but doesn't answer (APP-034).
pub const CORE_NOT_ANSWERING: CodeSpec = spec("core.not_answering", C::Transient, R::Never, false);
/// Background failure (QA-106) of an app: a file the app keeps its own state in (its layout,
/// its state, a shared panel's state) can't be read or written, the app can't tell where its
/// folders are, or it can't open the default workspace, so it opens with what the file held, or
/// its workspace, left out, or a change isn't kept.
pub const APP_STATE_UNUSABLE: CodeSpec =
    spec("app.state_unusable", C::UserFixable, R::Never, false);
/// Background failure (QA-106) of an app: its own tidying (an old copy, a backup or an export
/// copy it no longer needs) didn't finish; it tries again later.
pub const APP_UPKEEP_FAILED: CodeSpec = spec("app.upkeep_failed", C::Transient, R::Never, false);
/// Background failure (QA-106) of an app: a part of the app that works on its own (a thread, a
/// hook, a write it waits for at closing) didn't start, or didn't stop in time.
pub const APP_WORKER_FAILED: CodeSpec = spec("app.worker_failed", C::Transient, R::Never, false);
/// Background failure (QA-106) of an app: a call the app makes to the core on its own (following
/// a panel's events, asking for thumbnails) failed, so a panel may miss what it shows until the
/// call is made again.
pub const APP_CORE_CALL_FAILED: CodeSpec =
    spec("app.core_call_failed", C::Transient, R::Never, false);
/// Background failure (QA-106) of an app: a launch handed to it (a second start, a link, a
/// notification's button) didn't reach its window or the core, or was lost.
pub const APP_LAUNCH_FAILED: CodeSpec = spec("app.launch_failed", C::Transient, R::Never, false);
/// A stale `index.lock` (ARCH-083).
pub const GIT_LOCK_STALE: CodeSpec = spec("git.lock_stale", C::UserFixable, R::Never, false);
/// An orphan to put back or move to the trash (CORE-038).
pub const STORE_ORPHAN: CodeSpec = spec("store.orphan", C::DataConflict, R::Never, false);
/// A cap alert opens a finding (QA-098).
pub const CAP_ALERT: CodeSpec = spec("cap.alert", C::UserFixable, R::Never, false);
/// A Hardware alert opens a finding (QA-098).
pub const HARDWARE_ALERT: CodeSpec = spec("hardware.alert", C::UserFixable, R::Never, false);
/// The diagnostics check `git_floor` (OPS-006).
pub const CHECK_GIT_FLOOR: CodeSpec = spec("check.git_floor", C::UserFixable, R::Never, false);
/// The diagnostics check `torch_build` (IMG-116).
pub const CHECK_TORCH_BUILD: CodeSpec = spec("check.torch_build", C::UserFixable, R::Never, false);
// The workspace checks of `workspace.doctor`, as diagnostics checks (QA-108), in its order.
pub const CHECK_GIT_REPOSITORY: CodeSpec =
    spec("check.git.repository", C::UserFixable, R::Never, false);
pub const CHECK_GIT_CORE_LONGPATHS: CodeSpec =
    spec("check.git.core_longpaths", C::UserFixable, R::Never, false);
pub const CHECK_GIT_LFS_SETLOCKABLEREADONLY: CodeSpec = spec(
    "check.git.lfs_setlockablereadonly",
    C::UserFixable,
    R::Never,
    false,
);
pub const CHECK_GIT_CORE_AUTOCRLF: CodeSpec =
    spec("check.git.core_autocrlf", C::UserFixable, R::Never, false);
pub const CHECK_GITIGNORE_ENTRIES: CodeSpec =
    spec("check.gitignore.entries", C::UserFixable, R::Never, false);
pub const CHECK_GITATTRIBUTES_ENTRIES: CodeSpec = spec(
    "check.gitattributes.entries",
    C::UserFixable,
    R::Never,
    false,
);
pub const CHECK_LFS_BASELINE: CodeSpec =
    spec("check.lfs.baseline", C::UserFixable, R::Never, false);
pub const CHECK_GIT_PRE_COMMIT: CodeSpec =
    spec("check.git.pre_commit", C::UserFixable, R::Never, false);
pub const CHECK_GIT_PLAIN_BINARIES: CodeSpec =
    spec("check.git.plain_binaries", C::UserFixable, R::Never, false);
pub const CHECK_SEALED_READONLY: CodeSpec =
    spec("check.sealed.readonly", C::UserFixable, R::Never, false);
pub const CHECK_WORKSPACE_VOLUME: CodeSpec =
    spec("check.workspace.volume", C::UserFixable, R::Never, false);
pub const CHECK_WORKSPACE_WATCHER: CodeSpec =
    spec("check.workspace.watcher", C::UserFixable, R::Never, false);
pub const CHECK_WORKSPACE_ORPHANS: CodeSpec =
    spec("check.workspace.orphans", C::UserFixable, R::Never, false);
pub const CHECK_WORKSPACE_NEEDS_REPAIR: CodeSpec = spec(
    "check.workspace.needs_repair",
    C::UserFixable,
    R::Never,
    false,
);
pub const CHECK_WORKSPACE_MISSING: CodeSpec =
    spec("check.workspace.missing", C::UserFixable, R::Never, false);
pub const CHECK_LEGACY_NAMES: CodeSpec =
    spec("check.legacy.names", C::UserFixable, R::Never, false);
pub const CHECK_LEGACY_UNREADABLE: CodeSpec =
    spec("check.legacy.unreadable", C::UserFixable, R::Never, false);
pub const CHECK_LEGACY_STRAY_FILE: CodeSpec =
    spec("check.legacy.stray_file", C::UserFixable, R::Never, false);
pub const CHECK_LEGACY_SEALED_REFS: CodeSpec =
    spec("check.legacy.sealed_refs", C::UserFixable, R::Never, false);
pub const CHECK_CLAUDE_RULES: CodeSpec =
    spec("check.claude.rules", C::UserFixable, R::Never, false);
pub const CHECK_INSTRUCTION_WORKSPACE_FOLDER: CodeSpec = spec(
    "check.instruction.workspace_folder",
    C::UserFixable,
    R::Never,
    false,
);
pub const CHECK_INSTRUCTION_FILES: CodeSpec =
    spec("check.instruction.files", C::UserFixable, R::Never, false);
// Its backup checks (OPS-103), `check.backup.drive` for every drive's.
pub const CHECK_BACKUP_RESTIC: CodeSpec =
    spec("check.backup.restic", C::UserFixable, R::Never, false);
pub const CHECK_BACKUP_DESTINATIONS: CodeSpec =
    spec("check.backup.destinations", C::UserFixable, R::Never, false);
pub const CHECK_BACKUP_DRIVE: CodeSpec =
    spec("check.backup.drive", C::UserFixable, R::Never, false);
pub const CHECK_BACKUP_AGE: CodeSpec = spec("check.backup.age", C::UserFixable, R::Never, false);

// Plan FP (Appendix D).

/// Background failure (QA-106): something ComfyUI may load models from can't be read (an extra
/// paths file, a folder or a model file), so LILITH's lists may miss models (CORE-130);
/// `data: {path, what}`, `what` one of `paths_file`, `folder` and `file`. A Diagnostics entry
/// only, never a call's outcome.
pub const MODEL_UNREADABLE: CodeSpec = spec("model.unreadable", C::UserFixable, R::Never, false);

/// Every code, in table order.
pub const ALL: &[&CodeSpec] = &[
    &CONFIRM_DENIED,
    &CONFIRM_EXPIRED,
    &CONFIRM_UNAVAILABLE,
    &CAP_EXCEEDED,
    &DOC_HELD_ELSEWHERE,
    &STORE_HASH_CONFLICT,
    &WORKSPACE_REQUIRED,
    &PROTOCOL_INCOMPATIBLE,
    &ENGINE_CLAUDE_CODE_UNTESTED_VERSION,
    &ENGINE_CLAUDE_CODE_NOT_SIGNED_IN,
    &COMFYUI_UNREACHABLE,
    &MODEL_MISSING,
    &PROVIDER_RATE_LIMITED,
    &PROVIDER_SPEND_LIMIT,
    &PROVIDER_CONTENT_REFUSED,
    &QUOTA_PLAN_LIMIT,
    &WORKSPACE_UNKNOWN,
    &WORKSPACE_UNSUPPORTED,
    &TOOL_UNKNOWN,
    &PARAMS_INVALID,
    &IDEMPOTENCY_KEY_REQUIRED,
    &IDEMPOTENCY_CONFLICT,
    &IDEMPOTENCY_IN_PROGRESS,
    &CALLER_NOT_ALLOWED,
    &CALLER_ENGINE_TOKEN_INVALID,
    &CORE_DRAINING,
    &CORE_UNREACHABLE,
    &CORE_BUG,
    &STATE_UNAVAILABLE,
    &STORE_BUSY,
    &STORE_PATH_INVALID,
    &STORE_DISK_FULL,
    &STORE_IO,
    &STORE_GIT_BUSY,
    &STORE_LOCKED,
    &WORKSPACE_READ_ONLY,
    &WORKSPACE_PATH_INVALID,
    &PROJECT_UNKNOWN,
    &PROJECT_EXISTS,
    &ASSET_UNKNOWN,
    &ASSET_LINK_EXTERNAL,
    &VERSION_EXISTS,
    &STATUS_INVALID_TRANSITION,
    &MANIFEST_NEEDS_REPAIR,
    &YAML_UNSUPPORTED_EDIT,
    &REF_INVALID,
    &REF_HASH_MISMATCH,
    &TRASH_UNKNOWN,
    &TRASH_RESTORE_CONFLICT,
    &JOB_UNKNOWN,
    &JOB_NOT_RETRYABLE,
    &ENGINE_UNKNOWN,
    &ENGINE_ATTACHED,
    &ENGINE_NOT_CONFIGURED,
    &COMFYUI_NOT_LOOPBACK,
    &COMFYUI_START_FAILED,
    &COMFYUI_OUT_OF_MEMORY,
    &COMFYUI_EXECUTION_FAILED,
    &COMFYUI_NODE_INSTALL_FAILED,
    &COMFYUI_PARTNER_NODES,
    &RESOURCE_UNKNOWN,
    &RESOURCE_KIND_UNKNOWN,
    &RESOURCE_AMBIGUOUS_SCOPE,
    &HANDLER_NONE,
    &CONFIRM_UNKNOWN,
    &CONFIRM_ALREADY_ANSWERED,
    &CAPS_INVALID,
    &JOB_NOT_QUEUED,
    &ASSET_IN_USE,
    &ASSET_TRASHED,
    &REF_REDIRECT_BROKEN,
    &COLLECTION_UNKNOWN,
    &COLLECTION_NAME_TAKEN,
    &REPAIR_NOT_NEEDED,
    &INBOX_UNKNOWN,
    &PICK_LOG_APPEND_FAILED,
    &NOTE_UNKNOWN,
    &NOTE_LIMIT,
    &BACKUP_NO_DESTINATION,
    &BACKUP_DESTINATION_MISSING,
    &BACKUP_SYNCED_FOLDER,
    &BACKUP_SAME_DISK,
    &BACKUP_BUSY,
    &BACKUP_PARTIAL,
    &BACKUP_WRONG_PASSWORD,
    &BACKUP_PASSWORD_DIFFERS,
    &BACKUP_TOOL,
    &INTEGRITY_MISMATCH,
    &DIAGNOSTICS_STORE_UNAVAILABLE,
    &DIAGNOSTICS_HEARTBEAT_MISSED,
    &DIAGNOSTICS_FINDING_UNKNOWN,
    &DIAGNOSTICS_FIX_FAILED,
    &DIAGNOSTICS_BUNDLE_INCOMPLETE,
    &INDEX_UNAVAILABLE,
    &WATCH_LOST,
    &WATCH_RESCAN_FAILED,
    &TELEMETRY_MEMORY_ONLY,
    &INBOX_WATCH_FAILED,
    &USAGE_PENDING,
    &THUMBS_FAILED,
    &CORE_UPKEEP_FAILED,
    &STORE_FILE_UNUSABLE,
    &STORE_SEAL_FAILED,
    &CAP_RESERVATIONS_HELD,
    &DESKTOP_KEEP_AWAKE_FAILED,
    &CORE_RECORD_FAILED,
    &LOG_CAPPED,
    &ENGINE_EXITED,
    &DISK_FILLING,
    &JOB_HELD,
    &UI_FROZEN,
    &UI_QT_WARNING,
    &CORE_NOT_ANSWERING,
    &APP_STATE_UNUSABLE,
    &APP_UPKEEP_FAILED,
    &APP_WORKER_FAILED,
    &APP_CORE_CALL_FAILED,
    &APP_LAUNCH_FAILED,
    &GIT_LOCK_STALE,
    &STORE_ORPHAN,
    &CAP_ALERT,
    &HARDWARE_ALERT,
    &CHECK_GIT_FLOOR,
    &CHECK_TORCH_BUILD,
    &CHECK_GIT_REPOSITORY,
    &CHECK_GIT_CORE_LONGPATHS,
    &CHECK_GIT_LFS_SETLOCKABLEREADONLY,
    &CHECK_GIT_CORE_AUTOCRLF,
    &CHECK_GITIGNORE_ENTRIES,
    &CHECK_GITATTRIBUTES_ENTRIES,
    &CHECK_LFS_BASELINE,
    &CHECK_GIT_PRE_COMMIT,
    &CHECK_GIT_PLAIN_BINARIES,
    &CHECK_SEALED_READONLY,
    &CHECK_WORKSPACE_VOLUME,
    &CHECK_WORKSPACE_WATCHER,
    &CHECK_WORKSPACE_ORPHANS,
    &CHECK_WORKSPACE_NEEDS_REPAIR,
    &CHECK_WORKSPACE_MISSING,
    &CHECK_LEGACY_NAMES,
    &CHECK_LEGACY_UNREADABLE,
    &CHECK_LEGACY_STRAY_FILE,
    &CHECK_LEGACY_SEALED_REFS,
    &CHECK_CLAUDE_RULES,
    &CHECK_INSTRUCTION_WORKSPACE_FOLDER,
    &CHECK_INSTRUCTION_FILES,
    &CHECK_BACKUP_RESTIC,
    &CHECK_BACKUP_DESTINATIONS,
    &CHECK_BACKUP_DRIVE,
    &CHECK_BACKUP_AGE,
    &MODEL_UNREADABLE,
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::outcome::ErrorCategory as C;
    use crate::outcome::RetryPolicy as R;

    /// The Global Constraints / spec Appendix D error-code table, row by row.
    const TABLE: &[(&str, C, R, bool)] = &[
        ("confirm.denied", C::Declined, R::Never, false),
        ("confirm.expired", C::Cancelled, R::AfterResolve, false),
        (
            "confirm.unavailable",
            C::UserFixable,
            R::AfterResolve,
            false,
        ),
        ("cap.exceeded", C::UserFixable, R::AfterResolve, false),
        (
            "doc.held_elsewhere",
            C::DataConflict,
            R::AfterResolve,
            false,
        ),
        (
            "store.hash_conflict",
            C::DataConflict,
            R::AfterResolve,
            false,
        ),
        ("workspace.required", C::UserFixable, R::AfterResolve, false),
        (
            "protocol.incompatible",
            C::UserFixable,
            R::AfterResolve,
            false,
        ),
        (
            "engine.claude_code.untested_version",
            C::UserFixable,
            R::AfterResolve,
            true,
        ),
        (
            "engine.claude_code.not_signed_in",
            C::UserFixable,
            R::AfterResolve,
            false,
        ),
        ("comfyui.unreachable", C::ExternalDown, R::Auto, false),
        ("model.missing", C::UserFixable, R::AfterResolve, false),
        ("provider.rate_limited", C::Transient, R::Auto, true),
        ("provider.spend_limit", C::ExternalDown, R::Never, false),
        (
            "provider.content_refused",
            C::UserFixable,
            R::AfterResolve,
            true,
        ),
        ("quota.plan_limit", C::ExternalDown, R::AfterResolve, true),
        ("workspace.unknown", C::UserFixable, R::AfterResolve, false),
        (
            "workspace.unsupported",
            C::UserFixable,
            R::AfterResolve,
            false,
        ),
        ("tool.unknown", C::UserFixable, R::AfterResolve, false),
        ("params.invalid", C::UserFixable, R::AfterResolve, false),
        (
            "idempotency.key_required",
            C::UserFixable,
            R::AfterResolve,
            false,
        ),
        ("idempotency.conflict", C::DataConflict, R::Never, false),
        (
            "idempotency.in_progress",
            C::Transient,
            R::SameIdempotencyKey,
            false,
        ),
        ("caller.not_allowed", C::Declined, R::Never, false),
        ("caller.engine_token_invalid", C::Declined, R::Never, false),
        ("core.draining", C::Transient, R::SameIdempotencyKey, false),
        (
            "core.unreachable",
            C::Transient,
            R::SameIdempotencyKey,
            false,
        ),
        ("core.bug", C::Bug, R::Never, false),
        (
            "state.unavailable",
            C::Transient,
            R::SameIdempotencyKey,
            false,
        ),
        ("store.busy", C::Transient, R::SameIdempotencyKey, false),
        ("store.path_invalid", C::UserFixable, R::AfterResolve, false),
        ("store.disk_full", C::UserFixable, R::AfterResolve, false),
        ("store.io", C::Transient, R::SameIdempotencyKey, false),
        ("store.git_busy", C::Transient, R::SameIdempotencyKey, false),
        ("store.locked", C::DataConflict, R::AfterResolve, false),
        (
            "workspace.read_only",
            C::UserFixable,
            R::AfterResolve,
            false,
        ),
        (
            "workspace.path_invalid",
            C::UserFixable,
            R::AfterResolve,
            false,
        ),
        ("project.unknown", C::UserFixable, R::AfterResolve, false),
        ("project.exists", C::DataConflict, R::Never, false),
        ("asset.unknown", C::UserFixable, R::AfterResolve, false),
        (
            "asset.link_external",
            C::UserFixable,
            R::AfterResolve,
            false,
        ),
        ("version.exists", C::DataConflict, R::AfterResolve, false),
        (
            "status.invalid_transition",
            C::UserFixable,
            R::AfterResolve,
            false,
        ),
        (
            "manifest.needs_repair",
            C::UserFixable,
            R::AfterResolve,
            false,
        ),
        (
            "yaml.unsupported_edit",
            C::UserFixable,
            R::AfterResolve,
            false,
        ),
        ("ref.invalid", C::UserFixable, R::AfterResolve, false),
        ("ref.hash_mismatch", C::DataConflict, R::AfterResolve, false),
        ("trash.unknown", C::UserFixable, R::AfterResolve, false),
        (
            "trash.restore_conflict",
            C::DataConflict,
            R::AfterResolve,
            false,
        ),
        ("job.unknown", C::UserFixable, R::AfterResolve, false),
        ("job.not_retryable", C::UserFixable, R::Never, false),
        ("engine.unknown", C::UserFixable, R::Never, false),
        ("engine.attached", C::Declined, R::Never, false),
        (
            "engine.not_configured",
            C::UserFixable,
            R::AfterResolve,
            false,
        ),
        (
            "comfyui.not_loopback",
            C::UserFixable,
            R::AfterResolve,
            false,
        ),
        (
            "comfyui.start_failed",
            C::ExternalDown,
            R::AfterResolve,
            false,
        ),
        ("comfyui.out_of_memory", C::Transient, R::Auto, false),
        (
            "comfyui.execution_failed",
            C::UserFixable,
            R::AfterResolve,
            false,
        ),
        (
            "comfyui.node_install_failed",
            C::ExternalDown,
            R::AfterResolve,
            false,
        ),
        (
            "comfyui.partner_nodes",
            C::UserFixable,
            R::AfterResolve,
            false,
        ),
        ("resource.unknown", C::UserFixable, R::AfterResolve, false),
        ("resource.kind_unknown", C::UserFixable, R::Never, false),
        ("resource.ambiguous_scope", C::UserFixable, R::Never, false),
        ("handler.none", C::UserFixable, R::AfterResolve, false),
        ("confirm.unknown", C::UserFixable, R::Never, false),
        ("confirm.already_answered", C::DataConflict, R::Never, false),
        ("caps.invalid", C::UserFixable, R::AfterResolve, false),
        ("job.not_queued", C::DataConflict, R::Never, false),
        ("asset.in_use", C::DataConflict, R::AfterResolve, false),
        ("asset.trashed", C::UserFixable, R::AfterResolve, false),
        (
            "ref.redirect_broken",
            C::UserFixable,
            R::AfterResolve,
            false,
        ),
        ("collection.unknown", C::UserFixable, R::AfterResolve, false),
        (
            "collection.name_taken",
            C::DataConflict,
            R::AfterResolve,
            false,
        ),
        ("repair.not_needed", C::UserFixable, R::Never, false),
        ("inbox.unknown", C::UserFixable, R::AfterResolve, false),
        ("pick_log.append_failed", C::Transient, R::Never, false),
        ("note.unknown", C::UserFixable, R::AfterResolve, false),
        ("note.limit", C::UserFixable, R::AfterResolve, false),
        (
            "backup.no_destination",
            C::UserFixable,
            R::AfterResolve,
            false,
        ),
        (
            "backup.destination_missing",
            C::UserFixable,
            R::AfterResolve,
            false,
        ),
        (
            "backup.synced_folder",
            C::UserFixable,
            R::AfterResolve,
            false,
        ),
        ("backup.same_disk", C::UserFixable, R::Never, false),
        ("backup.busy", C::Transient, R::SameIdempotencyKey, false),
        ("backup.partial", C::UserFixable, R::AfterResolve, false),
        (
            "backup.wrong_password",
            C::UserFixable,
            R::AfterResolve,
            false,
        ),
        (
            "backup.password_differs",
            C::UserFixable,
            R::AfterResolve,
            false,
        ),
        ("backup.tool", C::ExternalDown, R::AfterResolve, false),
        ("integrity.mismatch", C::DataConflict, R::Never, false),
        (
            "diagnostics.store_unavailable",
            C::Transient,
            R::Never,
            false,
        ),
        ("diagnostics.heartbeat_missed", C::Bug, R::Never, false),
        (
            "diagnostics.finding_unknown",
            C::UserFixable,
            R::Never,
            false,
        ),
        (
            "diagnostics.fix_failed",
            C::UserFixable,
            R::AfterResolve,
            false,
        ),
        (
            "diagnostics.bundle_incomplete",
            C::Transient,
            R::Never,
            false,
        ),
        ("index.unavailable", C::Transient, R::Never, false),
        ("watch.lost", C::Transient, R::Never, false),
        ("watch.rescan_failed", C::Transient, R::Never, false),
        ("telemetry.memory_only", C::Transient, R::Never, false),
        ("inbox.watch_failed", C::Transient, R::Never, false),
        ("usage.pending", C::Transient, R::Never, false),
        ("thumbs.failed", C::Transient, R::Never, false),
        ("core.upkeep_failed", C::Transient, R::Never, false),
        ("store.file_unusable", C::UserFixable, R::Never, false),
        ("store.seal_failed", C::UserFixable, R::Never, false),
        ("cap.reservations_held", C::Transient, R::Never, false),
        (
            "desktop.keep_awake_failed",
            C::ExternalDown,
            R::Never,
            false,
        ),
        ("core.record_failed", C::Transient, R::Never, false),
        ("log.capped", C::Transient, R::Never, false),
        ("engine.exited", C::ExternalDown, R::Never, false),
        ("disk.filling", C::UserFixable, R::Never, false),
        ("job.held", C::UserFixable, R::Never, false),
        ("ui.frozen", C::Bug, R::Never, false),
        ("ui.qt_warning", C::Bug, R::Never, false),
        ("core.not_answering", C::Transient, R::Never, false),
        ("app.state_unusable", C::UserFixable, R::Never, false),
        ("app.upkeep_failed", C::Transient, R::Never, false),
        ("app.worker_failed", C::Transient, R::Never, false),
        ("app.core_call_failed", C::Transient, R::Never, false),
        ("app.launch_failed", C::Transient, R::Never, false),
        ("git.lock_stale", C::UserFixable, R::Never, false),
        ("store.orphan", C::DataConflict, R::Never, false),
        ("cap.alert", C::UserFixable, R::Never, false),
        ("hardware.alert", C::UserFixable, R::Never, false),
        ("check.git_floor", C::UserFixable, R::Never, false),
        ("check.torch_build", C::UserFixable, R::Never, false),
        ("check.git.repository", C::UserFixable, R::Never, false),
        ("check.git.core_longpaths", C::UserFixable, R::Never, false),
        (
            "check.git.lfs_setlockablereadonly",
            C::UserFixable,
            R::Never,
            false,
        ),
        ("check.git.core_autocrlf", C::UserFixable, R::Never, false),
        ("check.gitignore.entries", C::UserFixable, R::Never, false),
        (
            "check.gitattributes.entries",
            C::UserFixable,
            R::Never,
            false,
        ),
        ("check.lfs.baseline", C::UserFixable, R::Never, false),
        ("check.git.pre_commit", C::UserFixable, R::Never, false),
        ("check.git.plain_binaries", C::UserFixable, R::Never, false),
        ("check.sealed.readonly", C::UserFixable, R::Never, false),
        ("check.workspace.volume", C::UserFixable, R::Never, false),
        ("check.workspace.watcher", C::UserFixable, R::Never, false),
        ("check.workspace.orphans", C::UserFixable, R::Never, false),
        (
            "check.workspace.needs_repair",
            C::UserFixable,
            R::Never,
            false,
        ),
        ("check.workspace.missing", C::UserFixable, R::Never, false),
        ("check.legacy.names", C::UserFixable, R::Never, false),
        ("check.legacy.unreadable", C::UserFixable, R::Never, false),
        ("check.legacy.stray_file", C::UserFixable, R::Never, false),
        ("check.legacy.sealed_refs", C::UserFixable, R::Never, false),
        ("check.claude.rules", C::UserFixable, R::Never, false),
        (
            "check.instruction.workspace_folder",
            C::UserFixable,
            R::Never,
            false,
        ),
        ("check.instruction.files", C::UserFixable, R::Never, false),
        ("check.backup.restic", C::UserFixable, R::Never, false),
        ("check.backup.destinations", C::UserFixable, R::Never, false),
        ("check.backup.drive", C::UserFixable, R::Never, false),
        ("check.backup.age", C::UserFixable, R::Never, false),
        ("model.unreadable", C::UserFixable, R::Never, false),
    ];

    /// `^[a-z_]+(\.[a-z_]+)+$`
    fn is_namespaced(code: &str) -> bool {
        let parts: Vec<&str> = code.split('.').collect();
        parts.len() >= 2
            && parts
                .iter()
                .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'))
    }

    #[test] // spec: QA-003, QA-004, QA-005
    fn code_specs_follow_the_table() {
        assert_eq!(TABLE.len(), 151);
        assert_eq!(ALL.len(), TABLE.len());
        for (spec, (code, category, retry, provisional)) in ALL.iter().zip(TABLE) {
            assert_eq!(spec.code, *code);
            assert_eq!(spec.category, *category, "{code}");
            assert_eq!(spec.retry, *retry, "{code}");
            assert_eq!(spec.provisional, *provisional, "{code}");
            assert!(is_namespaced(spec.code), "{code} is not namespaced");
        }
        let unique: std::collections::BTreeSet<_> = ALL.iter().map(|s| s.code).collect();
        assert_eq!(unique.len(), ALL.len(), "duplicate codes");

        for bad in [
            "core",
            "Core.bug",
            "core.",
            ".bug",
            "core..bug",
            "core.bug1",
            "core-x.bug",
        ] {
            assert!(!is_namespaced(bad), "{bad}");
        }

        let body = ErrorBody::new(&IDEMPOTENCY_IN_PROGRESS, "busy", "t1");
        assert_eq!(body.code, "idempotency.in_progress");
        assert_eq!(body.category, C::Transient);
        assert_eq!(body.retry, R::SameIdempotencyKey);
        assert_eq!(body.message, "busy");
        assert_eq!(body.trace_id, "t1");
        assert!(body.detail.is_none() && body.fix.is_none() && body.data.is_none());
    }

    /// Plan 4a's code (Appendix D): `job.not_queued`, `data_conflict`, `never`, with its
    /// message.
    #[test] // spec: CORE-160, QA-003
    fn job_not_queued_is_in_the_table() {
        assert!(ALL.iter().any(|s| **s == JOB_NOT_QUEUED));
        assert_eq!(JOB_NOT_QUEUED.code, "job.not_queued");
        assert_eq!(JOB_NOT_QUEUED.category, C::DataConflict);
        assert_eq!(JOB_NOT_QUEUED.retry, R::Never);
        assert_eq!(
            JOB_NOT_QUEUED_MESSAGE,
            "Only a job that is waiting its turn can be moved; this one is with the engine, running or finished."
        );
    }

    /// Plan 4b's seven codes (Appendix D; P4b-R7), each with its category and retry, in the
    /// table and in Appendix D's order; `asset.in_use` with its message.
    #[test] // spec: CORE-157, ARCH-125, CORE-155, CORE-154, CORE-179, QA-003
    fn the_seven_new_codes_are_in_the_table() {
        let want = [
            ("asset.in_use", C::DataConflict, R::AfterResolve),
            ("asset.trashed", C::UserFixable, R::AfterResolve),
            ("ref.redirect_broken", C::UserFixable, R::AfterResolve),
            ("collection.unknown", C::UserFixable, R::AfterResolve),
            ("collection.name_taken", C::DataConflict, R::AfterResolve),
            ("repair.not_needed", C::UserFixable, R::Never),
            ("inbox.unknown", C::UserFixable, R::AfterResolve),
        ];
        let specs = [
            &ASSET_IN_USE,
            &ASSET_TRASHED,
            &REF_REDIRECT_BROKEN,
            &COLLECTION_UNKNOWN,
            &COLLECTION_NAME_TAKEN,
            &REPAIR_NOT_NEEDED,
            &INBOX_UNKNOWN,
        ];
        for (spec, (code, category, retry)) in specs.iter().zip(want) {
            assert_eq!(
                (spec.code, spec.category, spec.retry),
                (code, category, retry)
            );
            assert!(!spec.provisional, "{code}");
            assert!(ALL.contains(spec), "{code} is in ALL");
            assert!(
                TABLE.contains(&(code, category, retry, false)),
                "{code} is in the table"
            );
        }
        let at: Vec<usize> = specs
            .iter()
            .map(|s| ALL.iter().position(|a| a == s).unwrap())
            .collect();
        assert!(
            at.windows(2).all(|w| w[0] < w[1]),
            "Appendix D's order: {at:?}"
        );
        assert_eq!(
            ASSET_IN_USE_MESSAGE,
            "This asset is in use by a job, a sign-off or an open document. Try again when that is done."
        );
    }

    /// Plan 4c's two region-note codes (Appendix D): `user_fixable`, `after_resolve`, not
    /// provisional, right after the pick log's code in Appendix D's order.
    #[test] // spec: CORE-180, QA-003
    fn the_two_note_codes_are_in_the_table() {
        let want = [
            ("note.unknown", C::UserFixable, R::AfterResolve),
            ("note.limit", C::UserFixable, R::AfterResolve),
        ];
        for (spec, (code, category, retry)) in [&NOTE_UNKNOWN, &NOTE_LIMIT].iter().zip(want) {
            assert_eq!(
                (spec.code, spec.category, spec.retry),
                (code, category, retry)
            );
            assert!(!spec.provisional, "{code}");
            assert!(ALL.contains(spec), "{code} is in ALL");
            assert!(
                TABLE.contains(&(code, category, retry, false)),
                "{code} is in the table"
            );
        }
        let at = ALL
            .iter()
            .position(|a| *a == &PICK_LOG_APPEND_FAILED)
            .unwrap();
        assert_eq!(&ALL[at + 1..at + 3], &[&NOTE_UNKNOWN, &NOTE_LIMIT]);
    }

    /// Plan 6c's ten codes (Appendix D, Appendix L), each with its category and retry, not
    /// provisional, right after plan 4c's note codes in Appendix D's order.
    #[test] // spec: QA-003
    fn the_ten_backup_codes_are_in_the_table() {
        let want = [
            (
                &BACKUP_NO_DESTINATION,
                ("backup.no_destination", C::UserFixable, R::AfterResolve),
            ),
            (
                &BACKUP_DESTINATION_MISSING,
                (
                    "backup.destination_missing",
                    C::UserFixable,
                    R::AfterResolve,
                ),
            ),
            (
                &BACKUP_SYNCED_FOLDER,
                ("backup.synced_folder", C::UserFixable, R::AfterResolve),
            ),
            (
                &BACKUP_SAME_DISK,
                ("backup.same_disk", C::UserFixable, R::Never),
            ),
            (
                &BACKUP_BUSY,
                ("backup.busy", C::Transient, R::SameIdempotencyKey),
            ),
            (
                &BACKUP_PARTIAL,
                ("backup.partial", C::UserFixable, R::AfterResolve),
            ),
            (
                &BACKUP_WRONG_PASSWORD,
                ("backup.wrong_password", C::UserFixable, R::AfterResolve),
            ),
            (
                &BACKUP_PASSWORD_DIFFERS,
                ("backup.password_differs", C::UserFixable, R::AfterResolve),
            ),
            (
                &BACKUP_TOOL,
                ("backup.tool", C::ExternalDown, R::AfterResolve),
            ),
            (
                &INTEGRITY_MISMATCH,
                ("integrity.mismatch", C::DataConflict, R::Never),
            ),
        ];
        for (spec, (code, category, retry)) in want {
            assert_eq!(
                (spec.code, spec.category, spec.retry),
                (code, category, retry)
            );
            assert!(!spec.provisional, "{code}");
            assert!(
                TABLE.contains(&(code, category, retry, false)),
                "{code} is in the table"
            );
        }
        let specs: Vec<&CodeSpec> = want.iter().map(|(s, _)| *s).collect();
        let at = ALL.iter().position(|a| *a == &NOTE_LIMIT).unwrap();
        assert_eq!(&ALL[at + 1..=at + specs.len()], specs.as_slice());
    }

    /// The two codes that were only named elsewhere (Appendix D): `provider.content_refused`
    /// (provisional) after `provider.spend_limit`, and the pick log's `pick_log.append_failed`
    /// after `inbox.unknown`.
    #[test] // spec: QA-005, CORE-176, QA-003
    fn the_content_refusal_and_pick_log_codes_are_in_the_table() {
        let want = [
            (
                &PROVIDER_CONTENT_REFUSED,
                &PROVIDER_SPEND_LIMIT,
                (
                    "provider.content_refused",
                    C::UserFixable,
                    R::AfterResolve,
                    true,
                ),
            ),
            (
                &PICK_LOG_APPEND_FAILED,
                &INBOX_UNKNOWN,
                ("pick_log.append_failed", C::Transient, R::Never, false),
            ),
        ];
        for (spec, before, row) in want {
            assert_eq!(
                (spec.code, spec.category, spec.retry, spec.provisional),
                row
            );
            assert!(TABLE.contains(&row), "{} is in the table", row.0);
            let at = ALL.iter().position(|a| *a == spec).unwrap();
            assert_eq!(ALL[at - 1], before, "{} follows {}", row.0, before.code);
        }
    }

    /// Plan 4b's `repair.not_needed` (Appendix D; Task 8): `user_fixable`, `never`, with its
    /// message.
    #[test] // spec: CORE-154, QA-003
    fn repair_not_needed_is_in_the_table() {
        assert!(ALL.iter().any(|s| **s == REPAIR_NOT_NEEDED));
        assert_eq!(REPAIR_NOT_NEEDED.code, "repair.not_needed");
        assert_eq!(REPAIR_NOT_NEEDED.category, C::UserFixable);
        assert_eq!(REPAIR_NOT_NEEDED.retry, R::Never);
        assert_eq!(
            REPAIR_NOT_NEEDED_MESSAGE,
            "This asset doesn't need that repair."
        );
    }
}
