//! Each error code's diagnostics metadata (QA-106, QA-113, QA-115; PDF-R9; Appendix M "Codes'
//! diagnostics metadata"): one row per code of [`codes::ALL`](crate::codes::ALL), in its order.
//! A code without a row fails the error catalogue's build check (QA-122).

use crate::codes::{self as c, CodeSpec};

/// A fix of the diagnostics fixes registry (QA-112; Appendix M "Fixes"), by its id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FixId {
    RemoveStaleLock,
    OrphanPutBack,
    OrphanTrash,
    RestartCore,
    RunCheckAgain,
    ShowJob,
    LfsBaseline,
    PreCommit,
    LegacyNames,
    ClaudeRules,
}

impl FixId {
    /// Every fix, in Appendix M's order.
    pub const ALL: &[FixId] = &[
        FixId::RemoveStaleLock,
        FixId::OrphanPutBack,
        FixId::OrphanTrash,
        FixId::RestartCore,
        FixId::RunCheckAgain,
        FixId::ShowJob,
        FixId::LfsBaseline,
        FixId::PreCommit,
        FixId::LegacyNames,
        FixId::ClaudeRules,
    ];

    /// The fix's id, as Appendix M names it.
    pub const fn id(self) -> &'static str {
        match self {
            FixId::RemoveStaleLock => "remove_stale_lock",
            FixId::OrphanPutBack => "orphan_put_back",
            FixId::OrphanTrash => "orphan_trash",
            FixId::RestartCore => "restart_core",
            FixId::RunCheckAgain => "run_check_again",
            FixId::ShowJob => "show_job",
            FixId::LfsBaseline => "lfs_baseline",
            FixId::PreCommit => "pre_commit",
            FixId::LegacyNames => "legacy_names",
            FixId::ClaudeRules => "claude_rules",
        }
    }
}

/// One code's diagnostics metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeMeta {
    /// Its findings need you: the suite can't recover by itself and something must be done
    /// (QA-113). Only these notify (QA-115).
    pub needs_you: bool,
    /// The codes whose findings it holds back (inhibition, QA-115).
    pub causes: &'static [&'static str],
    /// It warns of work about to be lost, so its notification passes the rate cap (QA-115).
    pub imminent_loss: bool,
    /// Its fixes (QA-112), in order; the first is the default button.
    pub fixes: &'static [FixId],
    /// A background failure (QA-106), never a call's outcome.
    pub background: bool,
    /// An app may report it (`app/diagnostics.report`; Appendix M "App reports"): a problem an
    /// app meets in itself. Every other code is the core's own.
    pub app: bool,
}

/// Its findings don't need you: the suite retries or the problem passes by itself, it was a
/// choice (declined, cancelled), the call itself was wrong (an unknown name, an invalid
/// argument: nothing stays broken), it is a bug, fixed in the suite and not by you, or it is a
/// check whose only failing state is `info`, which opens no finding that needs you.
const QUIET: CodeMeta = CodeMeta {
    needs_you: false,
    causes: &[],
    imminent_loss: false,
    fixes: &[],
    background: false,
    app: false,
};
/// Its findings need you: the problem stays until you change something (a setting, a file, a
/// sign-in, an engine, a disk, a conflict to settle, something another program or you hold).
const NEEDS_YOU: CodeMeta = CodeMeta {
    needs_you: true,
    ..QUIET
};
/// A background failure (QA-106) that doesn't need you: the suite recovers from it, or there is
/// nothing to do about it (a lost pick log line, a usage line left pending, upkeep that runs
/// again later).
const BACKGROUND: CodeMeta = CodeMeta {
    background: true,
    ..QUIET
};
/// A background failure (QA-106) the suite doesn't recover from by itself, so it needs you: an
/// engine that exited, a folder watch lost or a rescan failed (both last until the workspace is
/// opened again, as the core's next start does), hardware readings kept in
/// memory or reserved spending left unsettled (both until the core restarts), a change the core
/// couldn't write down (settled at the next start, or lost), a file the suite can't use or a
/// sealed file left unprotected (until it is mended), a sealed file or a database that no longer
/// matches its record (until it is restored), keep-awake refused, a file an app keeps its
/// state in that it can't read or write, a model folder or file that can't be read.
const BACKGROUND_NEEDS_YOU: CodeMeta = CodeMeta {
    needs_you: true,
    ..BACKGROUND
};
/// Work about to be lost (QA-115): it needs you and passes the rate cap.
const IMMINENT_LOSS: CodeMeta = CodeMeta {
    imminent_loss: true,
    ..NEEDS_YOU
};

impl CodeMeta {
    const fn with_fixes(self, fixes: &'static [FixId]) -> CodeMeta {
        CodeMeta { fixes, ..self }
    }

    /// This metadata, of a code an app reports.
    const fn by_app(self) -> CodeMeta {
        CodeMeta { app: true, ..self }
    }
}

/// Every code's metadata, in [`codes::ALL`](crate::codes::ALL)'s order. Three codes cause others
/// (inhibition, QA-115): `store.orphan` and `watch.lost`, each the check that finds the same
/// problem, and `disk.filling`, what the suite then can't write. No finding follows from
/// `engine.exited` yet.
pub const META: &[(&CodeSpec, CodeMeta)] = &[
    (&c::CONFIRM_DENIED, QUIET),
    (&c::CONFIRM_EXPIRED, QUIET),
    (&c::CONFIRM_UNAVAILABLE, NEEDS_YOU),
    (&c::CAP_EXCEEDED, NEEDS_YOU),
    (&c::DOC_HELD_ELSEWHERE, NEEDS_YOU),
    (&c::STORE_HASH_CONFLICT, NEEDS_YOU),
    (&c::WORKSPACE_REQUIRED, NEEDS_YOU),
    (&c::PROTOCOL_INCOMPATIBLE, NEEDS_YOU),
    (&c::ENGINE_CLAUDE_CODE_UNTESTED_VERSION, NEEDS_YOU),
    (&c::ENGINE_CLAUDE_CODE_NOT_SIGNED_IN, NEEDS_YOU),
    (&c::COMFYUI_UNREACHABLE, QUIET),
    (&c::MODEL_MISSING, NEEDS_YOU),
    (&c::PROVIDER_RATE_LIMITED, QUIET),
    (&c::PROVIDER_SPEND_LIMIT, NEEDS_YOU),
    (&c::PROVIDER_CONTENT_REFUSED, QUIET),
    (&c::QUOTA_PLAN_LIMIT, NEEDS_YOU),
    (&c::WORKSPACE_UNKNOWN, QUIET),
    (&c::WORKSPACE_UNSUPPORTED, QUIET),
    (&c::TOOL_UNKNOWN, QUIET),
    (&c::PARAMS_INVALID, QUIET),
    (&c::IDEMPOTENCY_KEY_REQUIRED, QUIET),
    (&c::IDEMPOTENCY_CONFLICT, QUIET),
    (&c::IDEMPOTENCY_IN_PROGRESS, QUIET),
    (&c::CALLER_NOT_ALLOWED, QUIET),
    (&c::CALLER_ENGINE_TOKEN_INVALID, QUIET),
    (&c::CORE_DRAINING, QUIET),
    (&c::CORE_UNREACHABLE, QUIET),
    (&c::CORE_BUG, QUIET),
    (
        &c::STATE_UNAVAILABLE,
        QUIET.with_fixes(&[FixId::RestartCore]),
    ),
    (&c::STORE_BUSY, QUIET),
    (&c::STORE_PATH_INVALID, QUIET),
    (&c::STORE_DISK_FULL, NEEDS_YOU),
    (&c::STORE_IO, QUIET),
    (&c::STORE_GIT_BUSY, QUIET),
    (&c::STORE_LOCKED, NEEDS_YOU),
    (&c::WORKSPACE_READ_ONLY, NEEDS_YOU),
    (&c::WORKSPACE_PATH_INVALID, QUIET),
    (&c::PROJECT_UNKNOWN, QUIET),
    (&c::PROJECT_EXISTS, QUIET),
    (&c::ASSET_UNKNOWN, QUIET),
    (&c::ASSET_LINK_EXTERNAL, NEEDS_YOU),
    (&c::VERSION_EXISTS, QUIET),
    (&c::STATUS_INVALID_TRANSITION, QUIET),
    (&c::MANIFEST_NEEDS_REPAIR, NEEDS_YOU),
    (&c::YAML_UNSUPPORTED_EDIT, NEEDS_YOU),
    (&c::REF_INVALID, QUIET),
    (&c::REF_HASH_MISMATCH, NEEDS_YOU),
    (&c::TRASH_UNKNOWN, QUIET),
    (&c::TRASH_RESTORE_CONFLICT, NEEDS_YOU),
    (&c::JOB_UNKNOWN, QUIET),
    (&c::JOB_NOT_RETRYABLE, QUIET),
    (&c::ENGINE_UNKNOWN, QUIET),
    (&c::ENGINE_ATTACHED, QUIET),
    (&c::ENGINE_NOT_CONFIGURED, NEEDS_YOU),
    (&c::COMFYUI_NOT_LOOPBACK, NEEDS_YOU),
    (&c::COMFYUI_START_FAILED, NEEDS_YOU),
    (&c::COMFYUI_OUT_OF_MEMORY, QUIET),
    (&c::COMFYUI_EXECUTION_FAILED, NEEDS_YOU),
    (&c::COMFYUI_NODE_INSTALL_FAILED, NEEDS_YOU),
    (&c::COMFYUI_PARTNER_NODES, NEEDS_YOU),
    (&c::RESOURCE_UNKNOWN, QUIET),
    (&c::RESOURCE_KIND_UNKNOWN, QUIET),
    (&c::RESOURCE_AMBIGUOUS_SCOPE, QUIET),
    (&c::HANDLER_NONE, NEEDS_YOU),
    (&c::CONFIRM_UNKNOWN, QUIET),
    (&c::CONFIRM_ALREADY_ANSWERED, QUIET),
    (&c::CAPS_INVALID, QUIET),
    (&c::JOB_NOT_QUEUED, QUIET),
    (&c::ASSET_IN_USE, QUIET),
    (&c::ASSET_TRASHED, NEEDS_YOU),
    (&c::REF_REDIRECT_BROKEN, NEEDS_YOU),
    (&c::COLLECTION_UNKNOWN, QUIET),
    (&c::COLLECTION_NAME_TAKEN, QUIET),
    (&c::REPAIR_NOT_NEEDED, QUIET),
    (&c::INBOX_UNKNOWN, QUIET),
    (&c::PICK_LOG_APPEND_FAILED, BACKGROUND),
    (&c::NOTE_UNKNOWN, QUIET),
    (&c::NOTE_LIMIT, NEEDS_YOU),
    (&c::BACKUP_NO_DESTINATION, NEEDS_YOU),
    (&c::BACKUP_DESTINATION_MISSING, NEEDS_YOU),
    (&c::BACKUP_SYNCED_FOLDER, NEEDS_YOU),
    (&c::BACKUP_SAME_DISK, QUIET),
    (&c::BACKUP_BUSY, QUIET),
    (&c::BACKUP_PARTIAL, NEEDS_YOU),
    (&c::BACKUP_WRONG_PASSWORD, NEEDS_YOU),
    (&c::BACKUP_PASSWORD_DIFFERS, QUIET),
    (&c::BACKUP_TOOL, NEEDS_YOU),
    (&c::INTEGRITY_MISMATCH, BACKGROUND_NEEDS_YOU),
    (
        &c::DIAGNOSTICS_STORE_UNAVAILABLE,
        IMMINENT_LOSS.with_fixes(&[FixId::RestartCore]),
    ),
    (
        &c::DIAGNOSTICS_HEARTBEAT_MISSED,
        QUIET.with_fixes(&[FixId::RestartCore]),
    ),
    (&c::DIAGNOSTICS_FINDING_UNKNOWN, QUIET),
    (&c::DIAGNOSTICS_FIX_FAILED, NEEDS_YOU),
    // The bundle is written all the same, with every other file. A file that couldn't be read
    // is in a bundle made once it can be; a log past the logs' 32 MiB is only in a bundle made
    // from a finding, whose logs are those of its time, unless it is one already: that log is
    // too big for it. A bundle that leaves nothing out passes it for the files it read again.
    (&c::DIAGNOSTICS_BUNDLE_INCOMPLETE, QUIET),
    (&c::INDEX_UNAVAILABLE, BACKGROUND),
    (
        &c::WATCH_LOST,
        CodeMeta {
            causes: &["check.workspace.watcher"],
            ..BACKGROUND_NEEDS_YOU.with_fixes(&[FixId::RestartCore])
        },
    ),
    (
        &c::WATCH_RESCAN_FAILED,
        BACKGROUND_NEEDS_YOU.with_fixes(&[FixId::RestartCore]),
    ),
    (
        &c::TELEMETRY_MEMORY_ONLY,
        BACKGROUND_NEEDS_YOU.with_fixes(&[FixId::RestartCore]),
    ),
    (&c::INBOX_WATCH_FAILED, BACKGROUND),
    (&c::USAGE_PENDING, BACKGROUND),
    (&c::THUMBS_FAILED, BACKGROUND),
    (&c::CORE_UPKEEP_FAILED, BACKGROUND),
    (&c::STORE_FILE_UNUSABLE, BACKGROUND_NEEDS_YOU),
    (&c::STORE_SEAL_FAILED, BACKGROUND_NEEDS_YOU),
    (
        &c::CAP_RESERVATIONS_HELD,
        BACKGROUND_NEEDS_YOU.with_fixes(&[FixId::RestartCore]),
    ),
    (&c::DESKTOP_KEEP_AWAKE_FAILED, BACKGROUND_NEEDS_YOU),
    // No fix: the next start settles what stays held anyway, and a lost record isn't written
    // later, so a restart only costs what is running.
    (&c::CORE_RECORD_FAILED, BACKGROUND_NEEDS_YOU),
    (&c::LOG_CAPPED, BACKGROUND),
    (&c::ENGINE_EXITED, BACKGROUND_NEEDS_YOU),
    // What the suite can't write once a drive is full. A place doesn't name its drive, so these
    // are linked by code, to any full drive that holds the workspace or the local data.
    (
        &c::DISK_FILLING,
        CodeMeta {
            causes: &[
                "core.record_failed",
                "diagnostics.store_unavailable",
                "telemetry.memory_only",
                "app.state_unusable",
            ],
            ..IMMINENT_LOSS
        },
    ),
    (&c::JOB_HELD, NEEDS_YOU.with_fixes(&[FixId::ShowJob])),
    (&c::UI_FROZEN, QUIET.by_app()),
    (&c::UI_QT_WARNING, QUIET.by_app()),
    (
        &c::CORE_NOT_ANSWERING,
        QUIET.with_fixes(&[FixId::RestartCore]).by_app(),
    ),
    // An app's background failures: the app reports them, and tries again itself.
    (&c::APP_STATE_UNUSABLE, BACKGROUND_NEEDS_YOU.by_app()),
    (&c::APP_UPKEEP_FAILED, BACKGROUND.by_app()),
    (&c::APP_WORKER_FAILED, BACKGROUND.by_app()),
    (&c::APP_CORE_CALL_FAILED, BACKGROUND.by_app()),
    (&c::APP_LAUNCH_FAILED, BACKGROUND.by_app()),
    (
        &c::GIT_LOCK_STALE,
        NEEDS_YOU.with_fixes(&[FixId::RemoveStaleLock]),
    ),
    (
        &c::STORE_ORPHAN,
        CodeMeta {
            causes: &["check.workspace.orphans"],
            ..NEEDS_YOU.with_fixes(&[FixId::OrphanPutBack, FixId::OrphanTrash])
        },
    ),
    (&c::CAP_ALERT, QUIET),
    (&c::HARDWARE_ALERT, QUIET),
    (
        &c::CHECK_GIT_FLOOR,
        NEEDS_YOU.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_TORCH_BUILD,
        NEEDS_YOU.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_GIT_REPOSITORY,
        NEEDS_YOU.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_GIT_CORE_LONGPATHS,
        NEEDS_YOU.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_GIT_LFS_SETLOCKABLEREADONLY,
        NEEDS_YOU.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_GIT_CORE_AUTOCRLF,
        NEEDS_YOU.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_GITIGNORE_ENTRIES,
        NEEDS_YOU.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_GITATTRIBUTES_ENTRIES,
        NEEDS_YOU.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_LFS_BASELINE,
        NEEDS_YOU.with_fixes(&[FixId::LfsBaseline, FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_GIT_PRE_COMMIT,
        NEEDS_YOU.with_fixes(&[FixId::PreCommit, FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_GIT_PLAIN_BINARIES,
        QUIET.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_SEALED_READONLY,
        NEEDS_YOU.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_WORKSPACE_VOLUME,
        NEEDS_YOU.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_WORKSPACE_WATCHER,
        NEEDS_YOU.with_fixes(&[FixId::RestartCore, FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_WORKSPACE_ORPHANS,
        NEEDS_YOU.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_WORKSPACE_NEEDS_REPAIR,
        NEEDS_YOU.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_WORKSPACE_MISSING,
        NEEDS_YOU.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_LEGACY_NAMES,
        NEEDS_YOU.with_fixes(&[FixId::LegacyNames, FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_LEGACY_UNREADABLE,
        QUIET.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_LEGACY_STRAY_FILE,
        QUIET.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_LEGACY_SEALED_REFS,
        QUIET.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_CLAUDE_RULES,
        NEEDS_YOU.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_INSTRUCTION_WORKSPACE_FOLDER,
        NEEDS_YOU.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_INSTRUCTION_FILES,
        QUIET.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_BACKUP_RESTIC,
        NEEDS_YOU.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_BACKUP_DESTINATIONS,
        NEEDS_YOU.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_BACKUP_DRIVE,
        NEEDS_YOU.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (
        &c::CHECK_BACKUP_AGE,
        NEEDS_YOU.with_fixes(&[FixId::RunCheckAgain]),
    ),
    (&c::MODEL_UNREADABLE, BACKGROUND_NEEDS_YOU),
];

/// `code`'s metadata, or `None` for a code that has none.
pub fn meta(code: &str) -> Option<&'static CodeMeta> {
    META.iter().find(|(s, _)| s.code == code).map(|(_, m)| m)
}

/// The codes an app may report (`app`), in [`codes::ALL`](crate::codes::ALL)'s order:
/// `app/diagnostics.report` takes these and no other (Appendix M "App reports").
pub fn app_codes() -> impl Iterator<Item = &'static CodeSpec> {
    META.iter().filter(|(_, m)| m.app).map(|(s, _)| *s)
}

/// `code`, when an app may report it ([`app_codes`]).
pub fn app_code(code: &str) -> Option<&'static CodeSpec> {
    app_codes().find(|s| s.code == code)
}
