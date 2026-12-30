//! The event registry (QA-107, PDF-R4): every event kind the suite publishes, by topic, with
//! its fields, the rule that owns it and the registry version that added it. The core's bus
//! checks each publish against it ([`lookup`]): in test and dev builds an undeclared topic or
//! kind panics, in a stable build it is delivered and counted as unknown (QA-117). The event
//! log and the event viewer read the same table, so a declared kind always displays.
//!
//! - **Topics.** A topic is named whole (`jobs`), or, for a per-id topic, as a pattern
//!   `<name>:*`, which matches `<name>:` followed by a non-empty id (`job:j_1`).
//! - **Kinds.** An event's kind is its data's string `kind`. A topic whose events carry no
//!   `kind` (`preview:<job_id>`, `open_requests:<app>`) declares [`NO_KIND`]; an event without
//!   a string `kind` is looked up as [`NO_KIND`]. Only `test:*` (`test.emit`, on test
//!   channels only) declares [`ANY_KIND`]: a test puts anything there.
//! - **Fields.** The data's keys besides `kind`; a name ending in `?` is sometimes left out.
//! - **Versions.** A kind keeps its entry for good: a retired one is marked with the
//!   [`REGISTRY_VERSION`] that retired it, and no kind's name is ever declared again on its
//!   topic. Adding or retiring a kind raises [`REGISTRY_VERSION`]. Every event carries the
//!   version it was written under (`v`, QA-107).
//! - **Span budgets** ([`SPAN_BUDGETS`], QA-107, PDF-R5). A span kind may declare a
//!   slow-operation budget in milliseconds; the first time a span of that kind runs past it,
//!   the core publishes one `diagnostics` `slow_operation`.
//! - **The event log's leave-outs** ([`left_out_of_event_log`], APP-134): the kinds that repeat
//!   state at a high rate, which the diagnostics store and the event log don't keep.

use crate::events::SpanKind;

/// The registry's version: raised by each change to [`EVENTS`]. 2 added `slow_operation`, `failure`,
/// `finding_changed`, `check_ran`, `fix_ran`, `clock_jump` and `health`; 3 added `restore_failed`,
/// `backup_changed` and `integrity_mismatch`.
pub const REGISTRY_VERSION: u32 = 3;

/// The kind of a topic whose events carry no `kind` (module docs).
pub const NO_KIND: &str = "";

/// Any kind at all: `test:*` only (module docs).
pub const ANY_KIND: &str = "*";

/// One declared event kind (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventKind {
    /// The topic, or a per-id topic's pattern `<name>:*`.
    pub topic: &'static str,
    /// The data's `kind`, [`NO_KIND`] or [`ANY_KIND`].
    pub kind: &'static str,
    /// The data's other keys; `name?` is sometimes left out.
    pub fields: &'static [&'static str],
    /// The spec rule that owns the kind.
    pub rule: &'static str,
    /// The [`REGISTRY_VERSION`] that added it.
    pub added: u32,
    /// The [`REGISTRY_VERSION`] that retired it.
    pub retired: Option<u32>,
}

const fn kind(
    topic: &'static str,
    kind: &'static str,
    fields: &'static [&'static str],
    rule: &'static str,
) -> EventKind {
    EventKind {
        topic,
        kind,
        fields,
        rule,
        added: 1,
        retired: None,
    }
}

/// `k`, added in registry version `version` rather than 1.
const fn since(version: u32, k: EventKind) -> EventKind {
    EventKind {
        added: version,
        ..k
    }
}

/// Every event kind, retired ones included (module docs).
pub const EVENTS: &[EventKind] = &[
    // `workspace`: the open workspace (Appendix E, ARCH-044) and every asset event's
    // announcement (Appendix J).
    kind(
        "workspace",
        "asset_changed",
        &["project", "asset_id", "change"],
        "ARCH-032",
    ),
    kind("workspace", "orphans", &["paths"], "CORE-038"),
    kind("workspace", "git_paused", &[], "ARCH-083"),
    kind("workspace", "git_resumed", &[], "ARCH-083"),
    kind("workspace", "rescan", &[], "ARCH-079"),
    kind("workspace", "default_changed", &["id", "path"], "ARCH-044"),
    kind(
        "workspace",
        "watcher_unavailable",
        &["reason", "code?"],
        "ARCH-079",
    ),
    kind(
        "workspace",
        "volume_warning",
        &["id", "path", "warnings"],
        "ARCH-044",
    ),
    kind(
        "workspace",
        "instruction_file",
        &["path", "change"],
        "CORE-040",
    ),
    kind(
        "workspace",
        "collection",
        &["id", "previous?", "replaced_entry_id?"],
        "CORE-155",
    ),
    // `asset:<ref>` (ARCH-044; Appendix E, H, J).
    kind("asset:*", "created", &[], "ARCH-044"),
    kind("asset:*", "manifest", &[], "ARCH-044"),
    kind("asset:*", "candidate_run", &["run_id"], "CORE-025"),
    kind("asset:*", "version_sealed", &["version"], "CORE-026"),
    kind("asset:*", "status", &["status"], "ARCH-044"),
    kind(
        "asset:*",
        "human_edit",
        &["path", "sha256", "previous_sha256"],
        "CORE-034",
    ),
    kind("asset:*", "needs_repair", &["path"], "CORE-154"),
    kind("asset:*", "missing", &["path"], "CORE-038"),
    kind(
        "asset:*",
        "notes_changed",
        &["id?", "change", "open_notes"],
        "CORE-180",
    ),
    kind(
        "asset:*",
        "restored",
        &["version", "restored_from"],
        "CORE-177",
    ),
    // A restore as new version that failed: the version asked for and the
    // error's code only.
    since(
        3,
        kind(
            "asset:*",
            "restore_failed",
            &["version", "error"],
            "CORE-177",
        ),
    ),
    kind(
        "asset:*",
        "deprecated",
        &["deprecated", "status", "previous"],
        "CORE-170",
    ),
    kind(
        "asset:*",
        "mark",
        &["asset", "run_id?", "take?", "previous"],
        "CORE-152",
    ),
    kind("asset:*", "moved", &["from", "to"], "CORE-153"),
    kind("asset:*", "trashed", &["entry_id"], "CORE-157"),
    kind("asset:*", "untrashed", &["entry_id"], "CORE-157"),
    // `project:<slug>` (ARCH-044; Appendix E, H).
    kind("project:*", "progress", &[], "ARCH-044"),
    kind("project:*", "status", &["status?"], "ARCH-044"),
    kind(
        "project:*",
        "notes_changed",
        &["id?", "change", "open_notes", "asset_id"],
        "CORE-180",
    ),
    kind(
        "project:*",
        "deprecated",
        &["asset_id", "deprecated", "status", "previous"],
        "CORE-170",
    ),
    kind(
        "project:*",
        "mark",
        &["asset", "run_id?", "take?", "previous"],
        "CORE-152",
    ),
    kind("project:*", "moved", &["from", "to"], "CORE-153"),
    kind(
        "project:*",
        "trashed",
        &["asset_id", "entry_id"],
        "CORE-157",
    ),
    kind(
        "project:*",
        "untrashed",
        &["asset_id", "entry_id"],
        "CORE-157",
    ),
    // Jobs and engines (Appendix G "Topics").
    kind("jobs", "job", &["job"], "ARCH-032"),
    kind("jobs", "queue", &["state"], "CORE-160"),
    kind("job:*", "status", &["job"], "ARCH-032"),
    kind("job:*", "progress", &["value", "max", "node?"], "ARCH-032"),
    kind("job:*", "retrying", &["attempt", "of"], "ARCH-072"),
    kind("job:*", "watchdog", &["watchdog"], "ARCH-072"),
    kind("job:*", "unresponsive", &["on"], "ARCH-072"),
    kind("preview:*", NO_KIND, &["format", "data_b64"], "ARCH-033"),
    kind("engines", "status", &["engine", "error?"], "ARCH-032"),
    kind("engines", "outside_job", &["engine"], "ARCH-032"),
    kind("engines", "restart_needed", &["engine"], "ARCH-032"),
    // Confirmations, spending and telemetry (Appendix G "Topics").
    kind("confirmations", "pending", &["confirmation"], "ARCH-055"),
    kind("confirmations", "answered", &["confirmation"], "ARCH-055"),
    kind("confirmations", "expired", &["confirmation"], "ARCH-055"),
    kind("confirmations", "cancelled", &["confirmation"], "ARCH-055"),
    kind("usage", "record", &["record"], "ARCH-081"),
    kind(
        "caps",
        "alert",
        &[
            "cap",
            "threshold_pct",
            "spent_pct",
            "spent",
            "currency",
            "period",
        ],
        "CORE-089",
    ),
    kind("caps", "changed", &["caps"], "CORE-008"),
    kind("caps", "invalid", &["caps"], "CORE-008"),
    kind("caps", "changed_outside", &[], "CORE-008"),
    kind("telemetry", "sample", &["snapshot"], "CORE-059"),
    kind("telemetry", "alert", &["alert"], "CORE-059"),
    kind("telemetry", "alert_cleared", &["id"], "CORE-059"),
    // Libraries, interchange, thumbnails and the inbox.
    kind(
        "resources",
        "saved",
        &[
            "resource_kind",
            "id",
            "scope",
            "updated?",
            "replaced_entry_id?",
            "restored_entry_id?",
        ],
        "APP-078",
    ),
    kind(
        "resources",
        "deleted",
        &["resource_kind", "id", "scope", "entry_id"],
        "APP-078",
    ),
    kind(
        "open_requests:*",
        NO_KIND,
        &["target", "intent", "focus"],
        "APP-063",
    ),
    kind(
        "thumbs",
        "ready",
        &[
            "sha256",
            "renderer",
            "px",
            "file",
            "original?",
            "expected_sha256?",
        ],
        "APP-038",
    ),
    kind(
        "thumbs",
        "icon",
        &["sha256", "media_kind", "expected_sha256?"],
        "APP-038",
    ),
    kind("inbox", "watching", &["state"], "CORE-179"),
    kind("inbox", "new", &["import_id"], "CORE-179"),
    kind("inbox", "kept", &["import_id"], "CORE-179"),
    kind("inbox", "dismissed", &["import_id"], "CORE-179"),
    // Backups and the integrity pass (Appendix L "The `backups` topic").
    since(
        3,
        kind(
            "backups",
            "backup_changed",
            &["state", "line", "destination", "phase", "job"],
            "OPS-084",
        ),
    ),
    since(
        3,
        kind(
            "backups",
            "integrity_mismatch",
            &["code", "message", "mismatch", "at"],
            "OPS-109",
        ),
    ),
    // The desktop and diagnostics.
    kind("desktop", "fullscreen", &["on"], "CORE-160"),
    kind("desktop", "resumed", &["slept_from", "at"], "ARCH-127"),
    kind("desktop", "settings", &["settings"], "APP-146"),
    kind(
        "diagnostics",
        "error",
        &["code", "tool?", "job_id?", "at"],
        "ARCH-121",
    ),
    since(
        2,
        kind(
            "diagnostics",
            "slow_operation",
            &["span", "span_kind", "budget_ms", "took_ms"],
            "QA-107",
        ),
    ),
    // Plan DF's findings (Appendix M "The `diagnostics` topic"): one `failure` per occurrence
    // row, one `finding_changed` per change of a finding's state (`was` null for its first).
    since(
        2,
        kind(
            "diagnostics",
            "failure",
            &["code", "place", "finding", "message"],
            "QA-113",
        ),
    ),
    since(
        2,
        kind(
            "diagnostics",
            "finding_changed",
            &["finding", "state", "was"],
            "QA-113",
        ),
    ),
    // One `check_ran` per diagnostics check run (Appendix M "Diagnostics checks").
    since(
        2,
        kind(
            "diagnostics",
            "check_ran",
            &["check", "state", "finding?"],
            "QA-108",
        ),
    ),
    // One `fix_ran` per fix run and undo (Appendix M "Fixes").
    since(
        2,
        kind(
            "diagnostics",
            "fix_ran",
            &["fix_run", "finding", "fix", "result", "error?"],
            "QA-112",
        ),
    ),
    // Diagnostics watches itself (Appendix M "Diagnostics watches itself"): a clock jump's
    // marker, and its health when it changes (the fields of `diagnostics.health`).
    since(
        2,
        kind(
            "diagnostics",
            "clock_jump",
            &["wall_ms", "monotonic_ms"],
            "QA-117",
        ),
    ),
    since(
        2,
        kind(
            "diagnostics",
            "health",
            &[
                "dropped",
                "unknown_kinds",
                "store_write_failures",
                "store_bytes",
                "store_cap",
                "pinned_bytes",
                "pinned_cap",
                "heartbeats",
                "clock_jumps",
                "store",
            ],
            "QA-117",
        ),
    ),
    // `test.emit`'s topics, on test channels only (QA-066).
    kind("test:*", ANY_KIND, &[], "QA-066"),
];

/// A span kind's slow-operation budget (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpanBudget {
    /// The span kind it applies to.
    pub kind: SpanKind,
    /// How long a span of the kind may run, in milliseconds, before it is slow.
    pub budget_ms: u64,
    /// The spec rule that owns it.
    pub rule: &'static str,
}

/// The span kinds that declare a slow-operation budget (module docs). A tool call is a
/// `server` span; a detector run, a check run and a core start are `internal` ones. A job
/// (`consumer`) declares none: an engine job's length is its work's.
pub const SPAN_BUDGETS: &[SpanBudget] = &[
    SpanBudget {
        kind: SpanKind::Server,
        budget_ms: 5_000,
        rule: "QA-107",
    },
    SpanBudget {
        kind: SpanKind::Internal,
        budget_ms: 10_000,
        rule: "QA-107",
    },
];

/// The slow-operation budget of a span of `kind`, in milliseconds; `None` when its kind
/// declares none.
pub fn span_budget(kind: SpanKind) -> Option<u64> {
    SPAN_BUDGETS
        .iter()
        .find(|b| b.kind == kind)
        .map(|b| b.budget_ms)
}

/// Whether `topic` is `pattern`'s topic: the same name, or for a pattern `<name>:*`,
/// `<name>:` and a non-empty id.
pub fn topic_matches(pattern: &str, topic: &str) -> bool {
    match pattern.strip_suffix('*') {
        Some(prefix) => topic.strip_prefix(prefix).is_some_and(|id| !id.is_empty()),
        None => pattern == topic,
    }
}

/// The entry that declares `kind` on `topic` ([`NO_KIND`] for an event with no string
/// `kind`), retired or not; `None` when none does.
pub fn lookup(topic: &str, kind: &str) -> Option<&'static EventKind> {
    EVENTS
        .iter()
        .find(|e| topic_matches(e.topic, topic) && (e.kind == kind || e.kind == ANY_KIND))
}

/// Whether the event log leaves out an event on `topic` whose data's string `kind` is `kind`
/// (APP-134; Appendix M "The event log"): a `telemetry` `sample`, a `job:<id>` `progress` or
/// `status` (the same summary as that change's `jobs` event), and every frame of
/// `preview:<job_id>`. Each repeats state it already carries, at a high rate.
pub fn left_out_of_event_log(topic: &str, kind: Option<&str>) -> bool {
    if topic_matches("preview:*", topic) {
        return true;
    }
    match kind {
        Some("sample") => topic == "telemetry",
        Some("progress" | "status") => topic_matches("job:*", topic),
        _ => false,
    }
}
