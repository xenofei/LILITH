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
pub const MODEL_MISSING: CodeSpec = spec("model.missing", C::UserFixable, R::AfterResolve, true);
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
/// A redirect chain loops or ends at no asset (ARCH-125). Message: "The redirect for <name>
/// leads nowhere: <reason>."; `data: {chain: [name], reason: "cycle" | "target_missing", to?}`.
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
/// search or collection is already called <name>."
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
        ("model.missing", C::UserFixable, R::AfterResolve, true),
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
        assert_eq!(TABLE.len(), 88);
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
    /// provisional, after `pick_log.append_failed` in Appendix D's order.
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
        let at = ALL.iter().position(|a| **a == NOTE_UNKNOWN).unwrap();
        assert_eq!(
            &ALL[at - 1..at + 2],
            &[&PICK_LOG_APPEND_FAILED, &NOTE_UNKNOWN, &NOTE_LIMIT]
        );
    }

    /// Plan 6c's ten codes (Appendix D, Appendix L), each with its category and retry, not
    /// provisional, at the end of the table in Appendix D's order.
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
        assert_eq!(&ALL[ALL.len() - specs.len()..], specs.as_slice());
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
