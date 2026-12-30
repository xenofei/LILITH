//! The `diagnostics.*` tools, module `diagnostics` (always available, P4a-R24; the table in
//! the module docs of [`super`]). `tools` names no type of this module: the server calls
//! [`register_diagnostics_tools`].

use std::sync::Arc;

use lil_protocol::{EffectClass, ErrorBody, codes, is_valid_topic};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::bundle::{BundleResult, Destination, Form, Preview};
use super::envrecord::WhatChanged;
use super::findings::is_zero;
use super::known::{self, KnownIssue};
use super::{
    CheckInfo, DEFAULT_RECENT, DIAGNOSTICS_MODULE, Detail, Diagnostics, ErrorGroup, Finding,
    FixAnswer, FixOffer, FixRun, MAX_EVENT_PAGE, MAX_RECENT, Occurrence, Refused, State,
};
use crate::jobs::JobId;
use crate::telemetry::{format_ts, parse_ts};
use crate::tools::registry::CallCtx;
use crate::tools::{Registry, offers_allowed, typed_tool};

const RECENT_DESCRIPTION: &str = "Returns the core's recent errors grouped by code, the code \
    whose last error is newest first: for each, the code, how many of the core's last 1,000 \
    error outcomes had it, when the first and the last of them were (RFC 3339 UTC), the last \
    one's message (redacted as a diagnostics bundle is) and the tool it came from, or for a \
    job's failure the job's kind and id. `limit` is 1-200 (default 50).";

const BUNDLE_DESCRIPTION: &str = "Makes a diagnostics bundle. Without preview, it writes the \
    shareable bundle, one zip in the suite's diagnostics folder, and returns its path, size, \
    files and how many values were redacted. It holds Diagnostics' own health first, the \
    component versions, the redacted suite.toml, the recent errors, a hardware snapshot, the \
    engines' status and environment, and the newest 5 MiB of each process's newest log. With \
    finding (F- and 6 hex digits), it adds that finding's newest 100 occurrences, each with its \
    environment record, what changed and its known issue, and the logs are every process's \
    lines within 10 minutes of an occurrence, from every day file that time covers. With \
    job_id, it adds the job's kind, status, error code and times, never its arguments or \
    prompts. With preview true, it writes nothing outside the diagnostics folder: it builds the \
    bundle into a preview folder there and returns {preview, dir, form, warning?, files: \
    [{name, bytes, redactions, full_only?}]}, the shareable files; \
    diagnostics.bundle_save writes either form's zip. form is shareable (the default) or full, \
    which adds job_full.json (the job's summary and tool arguments, untrusted) and is made only \
    from a preview, whose warning the save step shows. \
    Redacted: secrets, Claude Code profile labels, e-mail addresses, Credential Manager names, \
    Windows SIDs, well-known token formats and open/ link targets; the user-profile folder \
    becomes %USERPROFILE%, the account name <user>, the computer name <machine>, and each \
    path <path>. The shareable form numbers custom nodes, model files not from a hub and file \
    names; the full form keeps them. Best effort: LILITH removes the names and paths it can \
    recognise; check the preview before you share it. Still in it: other programs' and network \
    adapters' names, and your hardware. Never a workspace file, a confirmation or the event log. The folder keeps the newest 10 bundles (and those of the last minute, and the \
    one before the newest); nothing is sent anywhere.";

const BUNDLE_SAVE_DESCRIPTION: &str = "Writes the zip of a bundle preview (bp_ and 16 hex \
    digits, from diagnostics.bundle with preview true) from its files as they were gathered: form \
    shareable leaves out job_full.json, form full holds it (the job's tool arguments and any \
    prompt in them); without form, the form the preview was made for. It writes to `to` when given, an absolute file path in a folder that \
    exists, never replacing a file there; else into the suite's diagnostics folder as \
    diagnostics.bundle does. Returns the zip's path, size, files and redactions. The preview \
    stays until diagnostics.bundle_discard removes it.";

const BUNDLE_DESTINATION_DESCRIPTION: &str = "Says whether a diagnostics bundle saved to `to` \
    (an absolute file path), or into the suite's diagnostics folder without it, would go into a \
    folder on a network or cloud-synced volume, where a sync client may copy it elsewhere: \
    {synced}, null when that can't be told. The save step asks it before it writes. It reads \
    nothing else and writes nothing.";

const BUNDLE_DISCARD_DESCRIPTION: &str = "Removes a bundle preview (bp_ and 16 hex digits) and \
    its files from the diagnostics folder.";

const HEALTH_DESCRIPTION: &str = "Returns Diagnostics' own health: how many events the core \
    dropped since it started, by reason (client_queue_full: a subscriber's event queue was full; \
    payload_too_large: an event too large to send; store_queue_full: an event the diagnostics \
    store's queue didn't take); how many events it published of a kind the event registry \
    doesn't declare; how many of the diagnostics store's writes didn't reach its file this run; \
    the store's size and its cap, and its pinned evidence (the open and recently fixed findings') \
    and that cap, in bytes; whether the store is on its file (ok) or keeps this run in memory \
    (memory_only); each detector's and diagnostics check's heartbeat, then each app detector's \
    (<caller>/<name>), with its last run (RFC 3339 UTC, or null), its interval in seconds and \
    whether it is late (no run for twice its interval, as the last watch judged it, which \
    raises diagnostics.heartbeat_missed); and how many clock jumps (the wall clock and the \
    monotonic clock moving more than 2 s apart) it saw.";

const FINDINGS_DESCRIPTION: &str = "Lists Diagnostics' findings, one per problem (an error \
    code) at one place (`<component>:<subject>`, such as engine:comfyui): those that need you \
    first, then by code and place. Each has its id (F- and 6 hex digits), state (new, ongoing, \
    came_back, snoozed, verifying, verified_fixed or dismissed), whether it needs you, its first \
    and last occurrence (RFC 3339 UTC) and how many times it happened. Every open finding is \
    listed, and a closed one until 90 days after it last happened; `state` and `needs_you` \
    narrow the list. An open one with `not_checked` true is at a drive or a workspace LILITH \
    doesn't look at any more, or about a backup drive that was removed: it is listed last, needs \
    nothing of you now, offers no fix and \
    stays until it is dismissed or LILITH looks there again. At most 1,000 are listed (those that \
    need you, then the open, then the newest); `left_out` says how many more there were.";

const FINDING_DESCRIPTION: &str = "Returns one finding by its id (F- and 6 hex digits) with its \
    newest 100 occurrence rows, oldest first: each with its time, message (redacted as a \
    diagnostics bundle is), data, and how many times it happened in the row's 100 ms \
    (`repeats`); `left_out` says how many older rows there are. When the finding matches one of \
    the suite's known issues, the finding's `known_issue` is its id (KI- and a number) and \
    `known_issue` beside the finding gives its title, its fix, its state (confirmed: no \
    workaround yet; mitigated: the fix works around it; resolved: fixed in the suite version \
    `resolved_in`). `what_changed` compares the environment of its first occurrence (the suite's \
    and apps' builds, Windows, the driver, ComfyUI and its nodes, PyTorch, Git, the models and \
    the settings) with that of the last run that worked: the newest earlier run of the same \
    kind (a job of the same kind, or a core start) that ended without this finding, `against` \
    {kind, key, ended}; a finding raised outside any job belongs to the core's start, which \
    covers the core's whole session. Each field that differs is {field, change: added, removed or changed, \
    was?, now?}; a setting is named by its key only, never its value. With no such run, \
    `against` is null and `reason` says why: first_run_unknown (the first occurrence happened \
    in no run, before the core's start was recorded, or its run's row or every occurrence is \
    no longer kept), no_earlier_good_run (no earlier run of that kind ended without it; one \
    still running may become it once it ends), or record_unknown (the record of either run \
    isn't kept). `fixes` are the fixes this finding offers, in order, the first the default: \
    each {id, label, asks, undo}, `asks` true when it asks you first and `undo` none (it can't \
    be undone), nothing (it changes nothing) or undoable (diagnostics.undo undoes its run); run \
    one with diagnostics.fix.";

const SEEN_DESCRIPTION: &str = "Marks findings as seen: each of `ids` that is new or came \
    back becomes ongoing (a finding that came back still says what it came back after). \
    Returns those findings. Only the person's, from the app or lil in a terminal: an agent is \
    refused.";

const SNOOZE_DESCRIPTION: &str = "Snoozes an open finding until `until` (RFC 3339 UTC, in the \
    future): it is snoozed until then, then ongoing (verifying if a fix was claimed). Returns \
    it. Only the person's, from the app or lil in a terminal: an agent is refused.";

const EVENTS_DESCRIPTION: &str = "Returns the event log's history from the diagnostics store: \
    the newest `limit` (1-1,000) of the events the core published, oldest first; of `topics` \
    when given; older than the event whose `id` is `before` when given. Telemetry samples, a \
    job's progress and status, and preview frames are not kept; the rest are kept 90 days, \
    within the store's 100 MB, across restarts. Each event has its `id` (higher for a later \
    one), when it was published (`at`, RFC 3339 UTC), and its topic, seq, kind, data, `v` and \
    `span` as it was published. Without `before`, `seqs` gives each topic's seq when the \
    history was read: a live event of that topic at or below it is already in the history (or \
    left out), and a later one isn't. `more`: the page ended early to fit one line; read on \
    with `before`. `data_left_out`: the bytes of an event too large for a line, its data null.";

const DISMISS_DESCRIPTION: &str = "Dismisses a finding. If it happens again it comes back \
    (came_back). Returns it. Only the person's, from the app or lil in a terminal: an agent is \
    refused.";

const CHECKS_DESCRIPTION: &str = "Lists the diagnostics checks of the suite's setup: each \
    with its id, its error code (check.<id>), its severity (problem: its finding needs you; \
    info: it doesn't), the ids of the fixes its finding offers, when it runs by itself (start: at app start and \
    when the PC is idle; idle: when idle; doctor_only: only when asked), whether it needs a \
    running engine, how often it runs by itself at most (interval_s), and its last run (RFC 3339 \
    UTC) and that run's state (ok, fixed, problem, warning, info or skipped) when it has run. A check \
    whose last run is info and that an offer completes has a `suggestion` {text, fix: {id, \
    label, asks, undo}, failed?}: what is missing in plain words and the offer that adds it, run \
    with diagnostics.fix {check, fix}; it opens no finding. `failed` {code, message} says why \
    the offer's last approved run didn't work.";

const CHECK_RUN_DESCRIPTION: &str = "Runs one diagnostics check by its id now and returns its \
    result {id, state, detail}. It changes nothing: the workspace checks run in the default \
    workspace as workspace.doctor with fix false does, and a backup drive's check opens that \
    drive's backups, which can take minutes. A problem opens the check's finding at \
    check:<id>, as does an info of a check whose code doesn't need you; a pass verifies the \
    check's open finding. The finding it opened or verified is returned with it; a problem \
    another check's finding tells already comes with none.";

const FIX_DESCRIPTION: &str = "Runs one of a finding's fixes (its code's fixes that its place \
    allows, the first being the default button; a late heartbeat at an app's place has none): \
    `finding` is its id (F- and 6 hex digits), `fix` a fix id such as \
    run_check_again, show_job or restart_core. A fix that changes nothing runs at once. A fix \
    that deletes, can't be undone, installs something or touches the agents' rules asks you \
    first: the answer is then {pending_confirmation}, and the fix runs once you approve it in the \
    LILITH app. Otherwise it returns the fix run {id, finding, fix, at, result: done, failed or \
    undone, undo?}. A fix that changed something and is done marks the finding verifying until \
    its check passes again. workspace.doctor's offers (lfs_baseline, pre_commit, legacy_names, \
    claude_rules) are refused for an agent. A fix that ran and failed is diagnostics.fix_failed. \
    With `check` (a check's id) instead of `finding`, it runs the offer the check's suggestion \
    names (diagnostics.checks): it always asks first, naming what it adds, and answers \
    {pending_confirmation}; on your approval the offer runs and the check runs again. Give \
    exactly one of `finding` and `check`.";

const UNDO_DESCRIPTION: &str = "Undoes a fix run (fr_ and 16 hex digits) that is done, of a fix \
    that can be undone, while its finding is kept. Returns the run, now undone; the finding is \
    no longer claimed fixed by it.";

const MARK_FIXED_DESCRIPTION: &str = "Marks a finding as fixed (Mark as fixed): its fix is \
    claimed by you and it is verifying until its check passes again or, for a problem no check \
    can test, what failed runs 5 times without it. It is never verified by time alone; if it \
    happens again it comes back. Returns it. A closed finding is params.invalid. Only \
    the person's, from the app or lil in a terminal: an agent is refused.";

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FixArgs {
    /// A finding's id: `F-` and 6 hex digits. Give this or `check`.
    #[serde(default)]
    finding: Option<String>,
    /// A check's id whose suggestion names `fix` (`diagnostics.checks`). Give this or `finding`.
    #[serde(default)]
    check: Option<String>,
    /// One of the finding's fixes, by its id (`run_check_again`, `restart_core`, ...).
    fix: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct UndoArgs {
    /// A fix run's id: `fr_` and 16 hex digits.
    fix_run: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct CheckArgs {
    /// A check's id, as diagnostics.checks lists it.
    id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct ChecksResult {
    checks: Vec<CheckInfo>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct FindingsArgs {
    /// Only the findings in this state.
    #[serde(default)]
    state: Option<State>,
    /// Only the findings that need you (true) or don't (false).
    #[serde(default)]
    needs_you: Option<bool>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct IdArgs {
    /// A finding's id: `F-` and 6 hex digits.
    id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SeenArgs {
    /// Findings' ids.
    ids: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SnoozeArgs {
    /// A finding's id.
    id: String,
    /// RFC 3339 UTC, in the future.
    until: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct EventsArgs {
    /// Only events older than this one: an event's `id` from an earlier answer.
    #[serde(default)]
    before: Option<i64>,
    /// Only events of these topics.
    #[serde(default)]
    topics: Option<Vec<String>>,
    /// 1–1000.
    #[schemars(range(min = 1, max = 1000))]
    limit: u32,
}

/// `diagnostics.finding`'s answer: [`Detail`] (its fix runs included), its finding with the id
/// of the known issue it matches, and that issue beside it ([`known`]).
#[derive(Debug, Serialize, JsonSchema)]
struct FindingAnswer {
    finding: FindingRow,
    occurrences: Vec<Occurrence>,
    /// How many older occurrence rows were left out; none when not there.
    #[serde(default, skip_serializing_if = "is_zero")]
    left_out: u64,
    /// Its fix runs, oldest first; none when not there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    fix_runs: Vec<FixRun>,
    /// The known issue the finding matches.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    known_issue: Option<&'static KnownIssue>,
    /// What changed since the last run that worked.
    what_changed: WhatChanged,
    /// The fixes it offers ([`Diagnostics::fix_offers`]), the first the default; empty for none,
    /// as while it isn't checked any more.
    fixes: Vec<FixOffer>,
}

/// A finding with its `known_issue` (Appendix M "A finding"). It stands in for that field until
/// [`Finding`] has it; then [`FindingAnswer`] holds the `Finding` itself and this goes.
#[derive(Debug, Serialize, JsonSchema)]
struct FindingRow {
    #[serde(flatten)]
    finding: Finding,
    /// `KI-<n>`, when it matches a known issue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    known_issue: Option<String>,
}

impl FindingAnswer {
    fn of(
        detail: Detail,
        known_issue: Option<&'static KnownIssue>,
        fixes: Vec<FixOffer>,
    ) -> FindingAnswer {
        FindingAnswer {
            finding: FindingRow {
                finding: detail.finding,
                known_issue: known_issue.map(|k| k.id.clone()),
            },
            occurrences: detail.occurrences,
            left_out: detail.left_out,
            fix_runs: detail.fix_runs,
            known_issue,
            what_changed: detail.what_changed,
            fixes,
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
struct Changed {
    findings: Vec<Finding>,
}

/// A refused change as the call's error: an id no finding has is
/// `diagnostics.finding_unknown`; a closed finding can't be snoozed (`params.invalid`). Neither
/// message holds the id, a detail that "Recent errors" would show.
fn refused(r: &Refused, trace_id: &str) -> ErrorBody {
    match r {
        Refused::Unknown(_) => ErrorBody::new(
            &codes::DIAGNOSTICS_FINDING_UNKNOWN,
            "Diagnostics holds no finding with that id",
            trace_id.to_string(),
        ),
        Refused::Closed(_) => ErrorBody::new(
            &codes::PARAMS_INVALID,
            "this finding is closed (verified fixed or dismissed); only an open one can be \
             snoozed or marked as fixed",
            trace_id.to_string(),
        ),
        Refused::NotFuture(until_ms) => ErrorBody::new(
            &codes::PARAMS_INVALID,
            format!("until ({}) is not in the future", format_ts(*until_ms)),
            trace_id.to_string(),
        ),
    }
}

/// The summary of a change.
fn changed_summary(verb: &str, findings: &[Finding]) -> String {
    let ids: Vec<&str> = findings.iter().map(|f| f.id.as_str()).collect();
    format!("{verb} {}", ids.join(", "))
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RecentArgs {
    /// 1–200 (default 50).
    #[serde(default)]
    #[schemars(range(min = 1, max = 200))]
    limit: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct RecentResult {
    errors: Vec<ErrorGroup>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BundleArgs {
    /// A job (`j_<16 hex>`) whose kind, status, code and times the bundle adds (and, in the
    /// full form, its summary and tool arguments).
    #[serde(default)]
    job_id: Option<String>,
    /// A finding's id (`F-` and 6 hex digits) whose occurrences, and the logs of their time,
    /// the bundle holds.
    #[serde(default)]
    finding: Option<String>,
    /// Build it into a preview folder under the diagnostics folder instead of writing the zip.
    #[serde(default)]
    preview: bool,
    /// `shareable` (the default) or `full`, which only a preview makes.
    #[serde(default)]
    form: Form,
}

/// `diagnostics.bundle`'s answer: the zip written, or the preview.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(untagged)]
enum BundleAnswer {
    Written(BundleResult),
    Previewed(Preview),
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct BundleSaveArgs {
    /// A preview's id: `bp_` and 16 hex digits.
    preview: String,
    /// `shareable` or `full`; the preview's own form when not given.
    #[serde(default)]
    form: Option<Form>,
    /// An absolute path for the zip, in a folder that exists; the diagnostics folder when not
    /// given.
    #[serde(default)]
    to: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DestinationArgs {
    /// An absolute path for the zip; the diagnostics folder when not given.
    #[serde(default)]
    to: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct PreviewArgs {
    /// A preview's id: `bp_` and 16 hex digits.
    preview: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct Discarded {}

/// Registers the `diagnostics.*` tools (the table in the module docs of [`super`]) on `reg`.
pub fn register_diagnostics_tools(reg: &mut Registry, diagnostics: &Arc<Diagnostics>) {
    register_findings_tools(reg, diagnostics);
    register_check_tools(reg, diagnostics);
    register_fix_tools(reg, diagnostics);
    let d = diagnostics.clone();
    reg.register(typed_tool(
        "diagnostics.recent",
        RECENT_DESCRIPTION,
        EffectClass::Read,
        DIAGNOSTICS_MODULE,
        move |ctx, args: RecentArgs| {
            let d = d.clone();
            Box::pin(async move {
                let limit = args.limit.unwrap_or(DEFAULT_RECENT);
                if !(1..=MAX_RECENT).contains(&limit) {
                    return Err(ErrorBody::new(
                        &codes::PARAMS_INVALID,
                        format!("limit is 1-{MAX_RECENT}, not {limit}"),
                        ctx.trace_id.clone(),
                    ));
                }
                // The read waits for the store's writer: off the runtime's workers.
                let errors = tokio::task::spawn_blocking(move || d.recent(limit))
                    .await
                    .map_err(|e| {
                        ErrorBody::new(
                            &codes::CORE_BUG,
                            format!("diagnostics.recent stopped: {e}. This is a bug in LILITH."),
                            ctx.trace_id.clone(),
                        )
                    })?;
                let summary = format!("{} error code(s)", errors.len());
                Ok((RecentResult { errors }, summary))
            })
        },
    ));
    let d = diagnostics.clone();
    reg.register(typed_tool(
        "diagnostics.bundle",
        BUNDLE_DESCRIPTION,
        EffectClass::Write,
        DIAGNOSTICS_MODULE,
        move |ctx, args: BundleArgs| {
            let d = d.clone();
            Box::pin(async move {
                let job = args.job_id.map(JobId);
                let finding = args.finding.as_deref();
                if args.preview {
                    let preview = d
                        .bundle_preview(ctx, job.as_ref(), finding, args.form)
                        .await?;
                    let summary = format!(
                        "diagnostics bundle preview {} ({} files)",
                        preview.preview,
                        preview.files.len()
                    );
                    return Ok((BundleAnswer::Previewed(preview), summary));
                }
                if args.form == Form::Full {
                    return Err(ErrorBody::new(
                        &codes::PARAMS_INVALID,
                        "the full bundle is made only from a preview: call diagnostics.bundle \
                         with preview true, then diagnostics.bundle_save"
                            .to_string(),
                        ctx.trace_id.clone(),
                    ));
                }
                let result = d.bundle(ctx, job.as_ref(), finding).await?;
                let summary = format!(
                    "diagnostics bundle {} ({} files, {} redactions)",
                    file_name(&result.path),
                    result.files.len(),
                    result.redactions
                );
                Ok((BundleAnswer::Written(result), summary))
            })
        },
    ));
    register_bundle_tools(reg, diagnostics);
    let d = diagnostics.clone();
    reg.register(typed_tool(
        "diagnostics.events",
        EVENTS_DESCRIPTION,
        EffectClass::Read,
        DIAGNOSTICS_MODULE,
        move |ctx, args: EventsArgs| {
            let d = d.clone();
            Box::pin(async move {
                let invalid = |message: String| {
                    ErrorBody::new(&codes::PARAMS_INVALID, message, ctx.trace_id.clone())
                };
                if !(1..=MAX_EVENT_PAGE).contains(&args.limit) {
                    return Err(invalid(format!(
                        "limit is 1-{MAX_EVENT_PAGE}, not {}",
                        args.limit
                    )));
                }
                if let Some(bad) = args.topics.iter().flatten().find(|t| !is_valid_topic(t)) {
                    return Err(invalid(format!("{bad:?} is not a valid topic name")));
                }
                let limit = usize::try_from(args.limit).unwrap_or(usize::MAX);
                // The read waits for the store's writer: off the runtime's workers.
                let history = tokio::task::spawn_blocking(move || {
                    d.event_history(args.before, args.topics.as_deref(), limit)
                })
                .await
                .map_err(|e| {
                    ErrorBody::new(
                        &codes::CORE_BUG,
                        format!("diagnostics.events stopped: {e}. This is a bug in LILITH."),
                        ctx.trace_id.clone(),
                    )
                })?;
                let summary = format!("{} event(s)", history.events.len());
                Ok((history, summary))
            })
        },
    ));
    let d = diagnostics.clone();
    reg.register(typed_tool(
        "diagnostics.health",
        HEALTH_DESCRIPTION,
        EffectClass::Read,
        DIAGNOSTICS_MODULE,
        move |ctx, _args: NoArgs| {
            let d = d.clone();
            Box::pin(async move {
                // It reads the store's size: off the runtime's workers.
                let health = tokio::task::spawn_blocking(move || d.health())
                    .await
                    .map_err(|e| {
                        ErrorBody::new(
                            &codes::CORE_BUG,
                            format!("diagnostics.health stopped: {e}. This is a bug in LILITH."),
                            ctx.trace_id.clone(),
                        )
                    })?;
                let dropped: u64 = health.dropped.values().sum();
                let late = health.heartbeats.iter().filter(|h| h.late).count();
                let summary = format!(
                    "{dropped} event(s) dropped, {} of an unknown kind, {} failed store \
                     write(s), {late} late heartbeat(s)",
                    health.unknown_kinds, health.store_write_failures
                );
                Ok((health, summary))
            })
        },
    ));
}

/// `diagnostics.bundle_save` and `diagnostics.bundle_discard` (a preview's save or discard), and
/// `diagnostics.bundle_destination` (where a save would go). A preview Diagnostics doesn't hold
/// is `diagnostics.finding_unknown` (Appendix M "Tools").
fn register_bundle_tools(reg: &mut Registry, diagnostics: &Arc<Diagnostics>) {
    let d = diagnostics.clone();
    reg.register(typed_tool(
        "diagnostics.bundle_destination",
        BUNDLE_DESTINATION_DESCRIPTION,
        EffectClass::Read,
        DIAGNOSTICS_MODULE,
        move |ctx, args: DestinationArgs| {
            let d = d.clone();
            Box::pin(async move {
                let answer: Destination = d
                    .bundle_destination(&ctx.trace_id, args.to.as_deref())
                    .await?;
                let summary = format!(
                    "diagnostics bundle destination: {}",
                    match answer.synced {
                        Some(true) => "synced",
                        Some(false) => "local",
                        None => "not known",
                    }
                );
                Ok((answer, summary))
            })
        },
    ));
    let d = diagnostics.clone();
    reg.register(typed_tool(
        "diagnostics.bundle_save",
        BUNDLE_SAVE_DESCRIPTION,
        EffectClass::Write,
        DIAGNOSTICS_MODULE,
        move |ctx, args: BundleSaveArgs| {
            let d = d.clone();
            Box::pin(async move {
                let result = d
                    .bundle_save(&ctx.trace_id, &args.preview, args.form, args.to.as_deref())
                    .await?;
                let summary = format!(
                    "diagnostics bundle {} ({} files, {} redactions)",
                    file_name(&result.path),
                    result.files.len(),
                    result.redactions
                );
                Ok((result, summary))
            })
        },
    ));
    let d = diagnostics.clone();
    reg.register(typed_tool(
        "diagnostics.bundle_discard",
        BUNDLE_DISCARD_DESCRIPTION,
        EffectClass::Write,
        DIAGNOSTICS_MODULE,
        move |ctx, args: PreviewArgs| {
            let d = d.clone();
            Box::pin(async move {
                d.bundle_discard(&ctx.trace_id, &args.preview).await?;
                let summary = format!("diagnostics bundle preview {} discarded", args.preview);
                Ok((Discarded {}, summary))
            })
        },
    ));
}

/// `diagnostics.checks` and `diagnostics.check_run`. An unknown check is
/// `diagnostics.finding_unknown` (Appendix M "Tools").
fn register_check_tools(reg: &mut Registry, diagnostics: &Arc<Diagnostics>) {
    let d = diagnostics.clone();
    reg.register(typed_tool(
        "diagnostics.checks",
        CHECKS_DESCRIPTION,
        EffectClass::Read,
        DIAGNOSTICS_MODULE,
        move |_ctx, _args: NoArgs| {
            let d = d.clone();
            Box::pin(async move {
                let checks = d.checks();
                let summary = format!("{} check(s)", checks.len());
                Ok((ChecksResult { checks }, summary))
            })
        },
    ));
    let d = diagnostics.clone();
    reg.register(typed_tool(
        "diagnostics.check_run",
        CHECK_RUN_DESCRIPTION,
        EffectClass::Write,
        DIAGNOSTICS_MODULE,
        move |ctx, args: CheckArgs| {
            let d = d.clone();
            Box::pin(async move {
                let ran = d.run_check(&args.id).await.ok_or_else(|| {
                    ErrorBody::new(
                        &codes::DIAGNOSTICS_FINDING_UNKNOWN,
                        format!(
                            "Diagnostics has no check {}; diagnostics.checks lists them",
                            args.id
                        ),
                        ctx.trace_id.clone(),
                    )
                })?;
                let summary = format!("{}: {}", ran.check.state.as_str(), ran.check.detail);
                Ok((ran, summary))
            })
        },
    ));
}

/// `diagnostics.fix`, `.undo` and `.mark_fixed` (the fix lifecycle, [`super::fixes`]).
fn register_fix_tools(reg: &mut Registry, diagnostics: &Arc<Diagnostics>) {
    let d = diagnostics.clone();
    reg.register(typed_tool(
        "diagnostics.fix",
        FIX_DESCRIPTION,
        EffectClass::Write,
        DIAGNOSTICS_MODULE,
        move |ctx, args: FixArgs| {
            let d = d.clone();
            Box::pin(async move {
                let answer = match (&args.finding, &args.check) {
                    (Some(finding), None) => {
                        d.fix(finding, &args.fix, &ctx.session, &ctx.trace_id)
                            .await?
                    }
                    (None, Some(check)) => FixAnswer::Asked {
                        pending_confirmation: d
                            .suggested_fix(check, &args.fix, &ctx.session, &ctx.trace_id)
                            .await?,
                    },
                    _ => {
                        return Err(ErrorBody::new(
                            &codes::PARAMS_INVALID,
                            "give exactly one of finding and check".to_string(),
                            ctx.trace_id.clone(),
                        ));
                    }
                };
                let summary = match &answer {
                    FixAnswer::Ran(run) => {
                        format!("{} {}: {}", run.fix, run.id, run.result.as_str())
                    }
                    FixAnswer::Asked {
                        pending_confirmation,
                    } => format!(
                        "{} waits for your confirmation {}",
                        args.fix, pending_confirmation.confirmation_id
                    ),
                };
                Ok((answer, summary))
            })
        },
    ));
    let d = diagnostics.clone();
    reg.register(typed_tool(
        "diagnostics.undo",
        UNDO_DESCRIPTION,
        EffectClass::Write,
        DIAGNOSTICS_MODULE,
        move |ctx, args: UndoArgs| {
            let d = d.clone();
            Box::pin(async move {
                let run = d.undo(&args.fix_run, &ctx.trace_id).await?;
                let summary = format!("{} {}: undone", run.fix, run.id);
                Ok((run, summary))
            })
        },
    ));
    let d = diagnostics.clone();
    reg.register(typed_tool(
        "diagnostics.mark_fixed",
        MARK_FIXED_DESCRIPTION,
        EffectClass::Write,
        DIAGNOSTICS_MODULE,
        move |ctx, args: IdArgs| {
            let d = d.clone();
            Box::pin(async move {
                yours(ctx, "marks a finding as fixed")?;
                let findings = d
                    .mark_fixed(&args.id)
                    .map_err(|r| refused(&r, &ctx.trace_id))?;
                let summary = changed_summary("marked as fixed", &findings);
                Ok((Changed { findings }, summary))
            })
        },
    ));
}

/// Refuses a session that isn't the person's, as `workspace.doctor`'s offers do
/// ([`offers_allowed`]): what these tools record is "by you".
fn yours(ctx: &CallCtx, what: &str) -> Result<(), ErrorBody> {
    if offers_allowed(&ctx.session) {
        return Ok(());
    }
    Err(ErrorBody::new(
        &codes::CALLER_NOT_ALLOWED,
        format!(
            "Only the person {what}, from the app or lil in a terminal; this session can't. \
             Nothing was changed."
        ),
        ctx.trace_id.clone(),
    ))
}

/// `diagnostics.findings`, `.finding`, `.seen`, `.snooze` and `.dismiss`.
fn register_findings_tools(reg: &mut Registry, diagnostics: &Arc<Diagnostics>) {
    let d = diagnostics.clone();
    reg.register(typed_tool(
        "diagnostics.findings",
        FINDINGS_DESCRIPTION,
        EffectClass::Read,
        DIAGNOSTICS_MODULE,
        move |_ctx, args: FindingsArgs| {
            let d = d.clone();
            Box::pin(async move {
                let listed = d.findings(args.state, args.needs_you);
                let summary = format!("{} finding(s)", listed.findings.len());
                Ok((listed, summary))
            })
        },
    ));
    let d = diagnostics.clone();
    reg.register(typed_tool(
        "diagnostics.finding",
        FINDING_DESCRIPTION,
        EffectClass::Read,
        DIAGNOSTICS_MODULE,
        move |ctx, args: IdArgs| {
            let d = d.clone();
            Box::pin(async move {
                let id = args.id.clone();
                // The read waits for the store's writer: off the runtime's workers.
                let detail = tokio::task::spawn_blocking(move || {
                    d.finding(&id).map(|detail| {
                        let known = known::for_finding(&d, &detail.finding);
                        let f = &detail.finding;
                        let fixes = if f.not_checked {
                            Vec::new()
                        } else {
                            d.fix_offers(&f.code, &f.place)
                        };
                        FindingAnswer::of(detail, known, fixes)
                    })
                })
                .await
                .map_err(|e| {
                    ErrorBody::new(
                        &codes::CORE_BUG,
                        format!("diagnostics.finding stopped: {e}. This is a bug in LILITH."),
                        ctx.trace_id.clone(),
                    )
                })?
                .ok_or_else(|| refused(&Refused::Unknown(args.id), &ctx.trace_id))?;
                let f = &detail.finding.finding;
                let summary = format!("{} ({}, {})", f.id, f.code, f.state.as_str());
                Ok((detail, summary))
            })
        },
    ));
    let d = diagnostics.clone();
    reg.register(typed_tool(
        "diagnostics.seen",
        SEEN_DESCRIPTION,
        EffectClass::Write,
        DIAGNOSTICS_MODULE,
        move |ctx, args: SeenArgs| {
            let d = d.clone();
            Box::pin(async move {
                yours(ctx, "marks a finding as seen")?;
                let findings = d.seen(&args.ids).map_err(|r| refused(&r, &ctx.trace_id))?;
                let summary = changed_summary("seen", &findings);
                Ok((Changed { findings }, summary))
            })
        },
    ));
    let d = diagnostics.clone();
    reg.register(typed_tool(
        "diagnostics.snooze",
        SNOOZE_DESCRIPTION,
        EffectClass::Write,
        DIAGNOSTICS_MODULE,
        move |ctx, args: SnoozeArgs| {
            let d = d.clone();
            Box::pin(async move {
                yours(ctx, "snoozes a finding")?;
                let until_ms = parse_ts(&args.until).ok_or_else(|| {
                    ErrorBody::new(
                        &codes::PARAMS_INVALID,
                        format!("until is an RFC 3339 UTC time, not {:?}", args.until),
                        ctx.trace_id.clone(),
                    )
                })?;
                let findings = d
                    .snooze(&args.id, until_ms)
                    .map_err(|r| refused(&r, &ctx.trace_id))?;
                let summary = changed_summary("snoozed", &findings);
                Ok((Changed { findings }, summary))
            })
        },
    ));
    let d = diagnostics.clone();
    reg.register(typed_tool(
        "diagnostics.dismiss",
        DISMISS_DESCRIPTION,
        EffectClass::Write,
        DIAGNOSTICS_MODULE,
        move |ctx, args: IdArgs| {
            let d = d.clone();
            Box::pin(async move {
                yours(ctx, "dismisses a finding")?;
                let findings = d
                    .dismiss(&args.id)
                    .map_err(|r| refused(&r, &ctx.trace_id))?;
                let summary = changed_summary("dismissed", &findings);
                Ok((Changed { findings }, summary))
            })
        },
    ));
}

/// A bundle's file name alone, as the call ledger's summary names it: never its folder, which
/// can name the account or a folder you picked.
fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map_or_else(
        || "<path>".to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::diagnostics::known::KnownIssues;
    use crate::tools::registry::schema_2020_12;

    /// Every name any `required` list in `schema` holds.
    fn required(schema: &Value, out: &mut Vec<String>) {
        match schema {
            Value::Object(map) => {
                if let Some(Value::Array(names)) = map.get("required") {
                    out.extend(names.iter().filter_map(Value::as_str).map(String::from));
                }
                map.values().for_each(|v| required(v, out));
            }
            Value::Array(items) => items.iter().for_each(|v| required(v, out)),
            _ => {}
        }
    }

    #[test] // spec: QA-119
    fn the_finding_answers_schema_requires_only_what_is_always_there() {
        let schema = schema_2020_12::<FindingAnswer>();
        let mut names = Vec::new();
        required(&schema, &mut names);
        for optional in [
            "left_out",
            "fix_runs",
            "known_issue",
            "resolved_in",
            "reason",
            "was",
            "now",
        ] {
            assert!(
                !names.iter().any(|n| n == optional),
                "{optional}: {schema:#}"
            );
        }
        for always in [
            "finding",
            "occurrences",
            "id",
            "code",
            "fix",
            "state",
            "what_changed",
            "against",
            "fields",
            "field",
            "change",
        ] {
            assert!(names.iter().any(|n| n == always), "{always}: {schema:#}");
        }
    }

    #[test] // spec: QA-119
    fn a_finding_that_matches_a_known_issue_shows_its_id_fix_and_state() {
        let list = KnownIssues::parse(
            "last = 1\nretired = []\n[[issue]]\nid = \"KI-1\"\ntitle = \"A problem.\"\n\
             fix = \"Do this.\"\nstate = \"resolved\"\nresolved_in = \"0.3.0\"\n\
             [issue.matches]\ncodes = [\"comfyui.unreachable\"]\n",
        )
        .expect("the fixture");
        let issue: &'static KnownIssue = Box::leak(Box::new(list.issues[0].clone()));
        let detail = || Detail {
            finding: Finding {
                id: "F-000001".into(),
                code: "comfyui.unreachable".into(),
                place: "engine:comfyui".into(),
                state: State::New,
                needs_you: true,
                not_checked: false,
                first_at: "2026-12-19T00:00:00.000Z".into(),
                last_at: "2026-12-19T00:00:00.000Z".into(),
                occurrences: 1,
                snoozed_until: None,
                claim: None,
                came_back_after: None,
                caused_by: None,
                causes: Vec::new(),
                explanation: "comfyui.unreachable".into(),
            },
            occurrences: Vec::new(),
            left_out: 0,
            fix_runs: Vec::new(),
            what_changed: WhatChanged {
                against: None,
                fields: Vec::new(),
                reason: Some(crate::diagnostics::envrecord::NoComparison::NoEarlierGoodRun),
            },
        };

        let shown =
            serde_json::to_value(FindingAnswer::of(detail(), Some(issue), Vec::new())).unwrap();
        assert_eq!(shown["finding"]["known_issue"], "KI-1", "{shown}");
        assert_eq!(shown["finding"]["id"], "F-000001", "{shown}");
        assert_eq!(
            shown["known_issue"],
            json!({"id": "KI-1", "title": "A problem.", "fix": "Do this.",
                   "state": "resolved", "resolved_in": "0.3.0"})
        );
        assert!(shown.get("left_out").is_none(), "{shown}");
        assert!(shown.get("fix_runs").is_none(), "{shown}");
        assert_eq!(shown["fixes"], json!([]), "always there: {shown}");

        let plain = serde_json::to_value(FindingAnswer::of(detail(), None, Vec::new())).unwrap();
        assert!(plain.get("known_issue").is_none(), "{plain}");
        assert!(plain["finding"].get("known_issue").is_none(), "{plain}");
    }

    /// Every tool that asks for your own clicks in an app too (CORE-109): those that ask every
    /// caller, and Diagnostics' fixes that ask first (`diagnostics.fix`, its fix book's
    /// confirmation). Each has a name in words in the confirmations the apps show (`actionNames`
    /// in the UI kit's ConfirmText.js), so an app's request for it never reads as "another
    /// action"; and every name there is of a tool that exists. The registry is the server's:
    /// `core_registry` and Diagnostics' tools.
    #[test] // spec: CORE-109, APP-115, QA-112
    fn every_tool_that_asks_your_own_clicks_has_a_name_in_words() {
        use std::path::Path;

        use lil_platform::fs::{Probe, SystemProbe};
        use lil_platform::{Clock, IdSource};
        use lil_testkit::{FakeClock, SeqIds, TestEnv};

        use crate::diagnostics::{Diagnostics, DiagnosticsSources, STORE_FILE, Store};
        use crate::events::EventBus;
        use crate::state::{OnFatal, StateRegistry};
        use crate::store::FailPoints;
        use crate::tools::core_registry;
        use crate::tools::registry::ConfirmPolicy;
        use crate::tools::services::AssetServices;
        use crate::tools::test_tools::TestGates;
        use crate::watch::WatchConfig;
        use crate::workspace::WorkspaceHub;

        let env = TestEnv::new();
        let no_fatal: OnFatal = Arc::new(|what: &str| panic!("unexpected fatal report: {what}"));
        let states = Arc::new(StateRegistry::open(&env.env, no_fatal).unwrap());
        let clock: Arc<dyn Clock> = FakeClock::new();
        let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new());
        let events = Arc::new(EventBus::new(clock.clone()));
        let probe: Arc<dyn Probe> = Arc::new(SystemProbe);
        let hub = WorkspaceHub::new(
            env.env.clone(),
            states.clone(),
            events.clone(),
            clock.clone(),
            ids,
            FailPoints::none(),
            probe.clone(),
            WatchConfig::default(),
        );
        let mut reg = core_registry(
            false,
            &Arc::new(TestGates::new()),
            &states,
            &hub,
            &env.env,
            &probe,
            Arc::default(),
            &AssetServices::unwired(),
        );
        let diagnostics = Diagnostics::new(
            env.env.clone(),
            clock.clone(),
            events,
            DiagnosticsSources::default(),
            Store::open(&env.env.local_dir().join(STORE_FILE), clock),
        );
        register_diagnostics_tools(&mut reg, &diagnostics);

        let mut asks: Vec<String> = reg
            .descriptors()
            .into_iter()
            .map(|d| d.name)
            .filter(|name| reg.meta(name).confirm_policy == ConfirmPolicy::EveryCaller)
            .collect();
        assert!(asks.iter().any(|t| t == "asset.trash"), "{asks:?}");
        asks.push("diagnostics.fix".to_string());
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../apps/lil-ui-kit/qml/dialogs/ConfirmText.js");
        let text = std::fs::read_to_string(&path).unwrap();
        let start = text
            .find("const actionNames = {")
            .expect("ConfirmText.js names its actions in `actionNames`");
        let names = &text[start..start + text[start..].find('}').unwrap()];
        for tool in &asks {
            assert!(
                names.contains(&format!("\"{tool}\": \"")),
                "{tool} asks for your own clicks but has no name in words in {}",
                path.display()
            );
        }
        let tools: Vec<String> = reg.descriptors().into_iter().map(|d| d.name).collect();
        let named: Vec<&str> = names
            .lines()
            .filter_map(|line| line.trim().strip_prefix('"')?.split_once("\": \""))
            .map(|(tool, _)| tool)
            .collect();
        assert!(named.len() >= asks.len(), "{named:?}");
        for tool in named {
            assert!(
                tools.iter().any(|t| t == tool),
                "{tool} is named in {} but is no tool",
                path.display()
            );
        }
    }
}
