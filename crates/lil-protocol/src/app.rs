//! The `app/*` methods of protocol 1.1 (APP-043; Appendix F "`app/*` methods"): the
//! confirmation list and answer, and `app/caps.set` (CORE-008), whose result is the
//! [`CapsView`] `caps.get` returns too; and of protocol 1.2 (Appendix G "Pause GPU work"),
//! `app/queue.pause` and `app/queue.resume`, which need `queue.v1` and return a
//! [`QueueState`], and `app/desktop.set` (Appendix G "Notifications"), which needs `desktop.v1`
//! and returns the [`DesktopSettings`] `desktop.get` returns too, and `app/set_context`
//! (Appendix G "Session and listing tools"), which needs `context.v1` and sets the session's
//! project; and of protocol 1.4 (Appendix H), `app/thumbs.request`, `app/asset.trust` and
//! `app/asset.ai_edit`, which need `assets.v1`, and a confirmation's `files` and `facts`; and
//! of protocol 1.6 (Appendix M "App reports"), `app/diagnostics.report`, which needs
//! `diagnostics.v1`.
//!
//! The confirmation list is bounded in bytes (Appendix D "Framing", "bounded in bytes"): a
//! row's `arguments` longer than [`JSON_LISTED_BYTES`] of JSON are cut, with
//! `arguments_truncated: true`, and the lists that can grow without bound (`files` and the
//! facts' `versions`) are cut to their first [`ITEMS_LISTED`], with `files_truncated: true` or
//! `facts.versions_truncated: true`, so no one row passes the budget; `app/confirmation.get`
//! reads the whole confirmation. The rows end before their JSON passes `LIST_ROWS_BYTES`, with
//! a `next_cursor` for the rest. `app/confirmation.get` pages too: each page is the whole
//! view, its arguments whole, with as much of `files`, then of `facts.versions`, as keeps the
//! response line within `MAX_LINE_BYTES`, and a `next_cursor` (an offset across the two lists)
//! while any are left; the pages together hold all of both, in order.
//!
//! Every `app/*` method is for verified `ui:*` connections only, except the read-only
//! `app/confirmations.list` and `app/confirmation.get`, which `cli` may call too; the confirmation methods need
//! `confirmations.v1` or `caps.v1` in the session's shared capabilities, and `app/caps.set`
//! needs `caps.v1`. Params are parsed strictly: an unknown field
//! is -32602 (a caller-supplied `confirm: true` is never accepted anywhere, CORE-111).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::outcome::Cover;

/// `app/confirmations.list`.
pub const CONFIRMATIONS_LIST: &str = "app/confirmations.list";
/// `app/confirmation.answer`.
pub const CONFIRMATION_ANSWER: &str = "app/confirmation.answer";
/// `app/confirmation.get`: one confirmation with its whole arguments, by id.
pub const CONFIRMATION_GET: &str = "app/confirmation.get";

/// The most JSON of one value a listed row shows (ARCH-025, "bounded in bytes"): a
/// confirmation's `arguments` in `app/confirmations.list` (`arguments_truncated`), a job's
/// `result.structured` and `error.data` in `jobs.list`. Longer is cut by [`json_cut`]. The
/// same figure bounds a listed row's long text, cut by [`str_cut`]: a saved search's
/// `rule.text` in `collections.list` (`rule.text_truncated`) and a trash entry's `reason` in
/// `trash.list` (`reason_truncated`).
pub const JSON_LISTED_BYTES: usize = 4096;

/// `value`'s JSON text cut to its first [`JSON_LISTED_BYTES`], stopped before a character that
/// figure would split, as a string; `None` when the text is no longer than that.
#[must_use]
pub fn json_cut(value: &serde_json::Value) -> Option<serde_json::Value> {
    str_cut(&value.to_string()).map(serde_json::Value::String)
}

/// `text` cut to its first [`JSON_LISTED_BYTES`], stopped before a character that figure would
/// split; `None` when the text is no longer than that.
#[must_use]
pub fn str_cut(text: &str) -> Option<String> {
    if text.len() <= JSON_LISTED_BYTES {
        return None;
    }
    let mut end = JSON_LISTED_BYTES;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    Some(text[..end].to_string())
}

/// The most entries of a confirmation's `files`, or of its facts' `versions`, that
/// `app/confirmations.list` shows: longer lists are cut, with `files_truncated: true` or
/// `versions_truncated: true` (ARCH-025, "bounded in bytes"). `jobs.list` cuts a job's
/// `result.artifacts`, `cache_hit_nodes` and `subtasks` at the same count.
pub const ITEMS_LISTED: usize = 100;

/// `app/caps.set`.
pub const CAPS_SET: &str = "app/caps.set";

/// The capabilities an `app/*` confirmation method needs, any one of them.
pub const CONFIRMATION_CAPABILITIES: &[&str] = &["confirmations.v1", "caps.v1"];

/// The capability `app/caps.set` needs.
pub const CAPS_CAPABILITY: &str = "caps.v1";

/// `app/queue.pause` (protocol 1.2).
pub const QUEUE_PAUSE: &str = "app/queue.pause";
/// `app/queue.resume` (protocol 1.2).
pub const QUEUE_RESUME: &str = "app/queue.resume";
/// The capability `app/queue.pause` and `app/queue.resume` need.
pub const QUEUE_CAPABILITY: &str = "queue.v1";

/// `app/desktop.set` (protocol 1.2).
pub const DESKTOP_SET: &str = "app/desktop.set";
/// The capability `app/desktop.set` needs.
pub const DESKTOP_CAPABILITY: &str = "desktop.v1";

/// `app/set_context` (protocol 1.2).
pub const SET_CONTEXT: &str = "app/set_context";
/// The capability `app/set_context` needs.
pub const CONTEXT_CAPABILITY: &str = "context.v1";

/// `app/thumbs.request` (protocol 1.4).
pub const THUMBS_REQUEST: &str = "app/thumbs.request";
/// `app/asset.trust` (protocol 1.4): your Mark as trusted (ARCH-060).
pub const ASSET_TRUST: &str = "app/asset.trust";
/// `app/asset.ai_edit` (protocol 1.4): your This was an AI edit (CORE-034).
pub const ASSET_AI_EDIT: &str = "app/asset.ai_edit";
/// The capability the three `app/*` methods of protocol 1.4 need.
pub const ASSETS_CAPABILITY: &str = "assets.v1";

/// `app/diagnostics.report` (protocol 1.6; Appendix M "App reports"): an app's report of a
/// problem in itself, which the core turns into an occurrence of a finding.
pub const DIAGNOSTICS_REPORT: &str = "app/diagnostics.report";
/// The capability `app/diagnostics.report` needs.
pub const DIAGNOSTICS_CAPABILITY: &str = "diagnostics.v1";
// The codes an app may report are those `codes_meta` marks `app`
// ([`crate::codes_meta::app_codes`]); any other is `params.invalid`.
/// The longest operation id an app's report or pass names (`op`, [`is_app_op`]).
pub const APP_OP_MAX: usize = 64;

/// Whether `op` is an operation id an app's report or pass may name: 1 to [`APP_OP_MAX`] bytes of
/// `a`-`z`, `0`-`9`, `_` and `.`, such as `app_state.load`. A fixed id, so it never holds a path.
pub fn is_app_op(op: &str) -> bool {
    !op.is_empty()
        && op.len() <= APP_OP_MAX
        && op
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.')
}
/// The frozen-interface detector's heartbeat (Appendix M "App reports"): the stall watcher's
/// `{heartbeat: "frozen_interface"}` report.
pub const FROZEN_INTERFACE_HEARTBEAT: &str = "frozen_interface";
/// The heartbeats an app may report, each with its interval (Appendix M "Values": the
/// frozen-interface detector's, every 10 minutes while the stall watcher runs); any other name
/// is `params.invalid`.
pub const APP_HEARTBEATS: [(&str, std::time::Duration); 1] = [(
    FROZEN_INTERFACE_HEARTBEAT,
    std::time::Duration::from_secs(600),
)];

/// The most confirmations one `app/confirmations.list` returns, and its default.
pub const LIST_LIMIT_MAX: u32 = 500;
pub const LIST_LIMIT_DEFAULT: u32 = 100;

/// Which confirmations to list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ListWhich {
    /// Waiting for an answer.
    Pending,
    /// Answered, expired or cancelled.
    History,
}

/// `app/confirmations.list` params: `{state, limit? (1–500, default 100), cursor?}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConfirmationsListParams {
    pub state: ListWhich,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 500))]
    pub limit: Option<u32>,
    /// The `next_cursor` of the previous page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

impl ConfirmationsListParams {
    /// The limit to use: the given one, or 100. `Err` when it is outside 1–500.
    ///
    /// # Errors
    /// Why the limit is not acceptable.
    pub fn limit(&self) -> Result<u32, String> {
        match self.limit {
            None => Ok(LIST_LIMIT_DEFAULT),
            Some(n) if (1..=LIST_LIMIT_MAX).contains(&n) => Ok(n),
            Some(n) => Err(format!("limit {n} is not between 1 and {LIST_LIMIT_MAX}")),
        }
    }
}

/// One confirmation as the app shows it. `arguments` came from the agent: untrusted data.
/// Times are RFC 3339 UTC.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConfirmationView {
    /// `cf_<16 hex>`.
    pub id: String,
    pub tool: String,
    /// The call's arguments (untrusted).
    pub arguments: serde_json::Value,
    pub caller_kind: String,
    /// The project the call runs in (none without a workspace): an approval is for it only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    /// `confirm` before `cap`.
    pub covers: Vec<Cover>,
    /// The caps the call would pass (Task 16).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cap: Option<serde_json::Value>,
    /// `pending`, `approved`, `denied`, `expired` or `cancelled`.
    pub state: String,
    /// `app` or `claude_code`, once answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmed_via: Option<String>,
    pub created: String,
    pub expires_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered: Option<String>,
    /// From 1.4: the paths the call touches, filled from the tool's declaration and the call's
    /// arguments; absent for a tool that declares none (the card shows the arguments).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<Touch>>,
    /// From 1.4: what the tool tells you about the call (`asset.trash`: its dependents and
    /// sealed versions), as the confirmation stored it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub facts: Option<ConfirmFacts>,
    /// `true` when `arguments` is cut (in `app/confirmations.list` only): it is then the
    /// first [`JSON_LISTED_BYTES`] of the arguments' JSON text, as a string.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub arguments_truncated: bool,
    /// `true` when `files` is cut (in `app/confirmations.list` only): it then holds the first
    /// [`ITEMS_LISTED`] paths.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub files_truncated: bool,
}

impl ConfirmationView {
    /// The view as `app/confirmations.list` shows it: `arguments` whose JSON is longer than
    /// [`JSON_LISTED_BYTES`] become the string of its first bytes (cut on a character
    /// boundary), with `arguments_truncated: true`; `files` and the facts' `versions` longer
    /// than [`ITEMS_LISTED`] keep their first ones, with `files_truncated: true` or
    /// `versions_truncated: true`.
    #[must_use]
    pub fn listed(mut self) -> ConfirmationView {
        if let Some(files) = self.files.as_mut()
            && files.len() > ITEMS_LISTED
        {
            files.truncate(ITEMS_LISTED);
            self.files_truncated = true;
        }
        if let Some(facts) = self.facts.as_mut().and_then(ConfirmFacts::trash_mut)
            && facts.versions.len() > ITEMS_LISTED
        {
            facts.versions.truncate(ITEMS_LISTED);
            facts.versions_truncated = true;
        }
        if let Some(cut) = json_cut(&self.arguments) {
            self.arguments = cut;
            self.arguments_truncated = true;
        }
        self
    }
}

/// How a call touches a path (Appendix H "Confirmations"): wire `read`, `write`, `move`,
/// `delete`, `run`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TouchAccess {
    Read,
    Write,
    Move,
    Delete,
    Run,
}

/// A path a call touches: workspace-relative, or absolute for an outside file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Touch {
    pub path: String,
    pub access: TouchAccess,
}

/// A confirmation's facts: a tool-defined JSON object (Appendix H "Confirmations"), one of the
/// shapes the tools that have facts define. On the wire it is the variant's object alone, with
/// no tag; each variant has required fields no other variant has (`dependents`, `volume_guid`,
/// `id`), and the backup variants refuse unknown fields, so a view reads back as the variant
/// it was written as.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ConfirmFacts {
    /// `asset.trash`'s (Appendix H "Trash an asset").
    Trash(TrashFacts),
    /// `backup.destination_add`'s (Appendix L "Their confirmations").
    BackupAdd(BackupAddFacts),
    /// `backup.destination_remove`'s (Appendix L "Their confirmations").
    BackupRemove(BackupRemoveFacts),
}

impl ConfirmFacts {
    /// `asset.trash`'s facts, when these are they.
    #[must_use]
    pub fn trash(&self) -> Option<&TrashFacts> {
        match self {
            ConfirmFacts::Trash(t) => Some(t),
            _ => None,
        }
    }

    /// `asset.trash`'s facts, when these are they, to change.
    pub fn trash_mut(&mut self) -> Option<&mut TrashFacts> {
        match self {
            ConfirmFacts::Trash(t) => Some(t),
            _ => None,
        }
    }
}

impl From<TrashFacts> for ConfirmFacts {
    fn from(facts: TrashFacts) -> ConfirmFacts {
        ConfirmFacts::Trash(facts)
    }
}

/// Where `backup.destination_add` shows the recovery sheet it makes (Appendix L): the Backups
/// panel for a `ui:*` caller, the terminal that asked for a `cli` one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SheetTo {
    Panel,
    Terminal,
}

/// `backup.destination_add`'s facts (Appendix L "Their confirmations"): the drive, where it is
/// mounted now, its volume label, the destination's label, its free bytes, whether the call
/// makes the backup password (and so shows a recovery sheet), and where the sheet goes. No
/// secret.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupAddFacts {
    pub volume_guid: String,
    pub root: String,
    pub volume_label: String,
    pub label: String,
    pub free_bytes: u64,
    pub new_password: bool,
    pub sheet_to: SheetTo,
}

/// `backup.destination_remove`'s facts (Appendix L "Their confirmations"): the destination
/// forgotten and its label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BackupRemoveFacts {
    pub id: String,
    pub label: String,
}

/// `asset.trash`'s facts (Appendix H "Trash an asset"): the refs of the dependents shown (at
/// most 50), how many there are in all, and the sealed versions; and (owner decision
/// 2026-11-07) the locked paths the asset holds, for the card's warning "This asset holds N
/// locked files: <paths>", at most 50 shown, with how many there are in all. `locked` and
/// `locked_total` are absent when there are none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TrashFacts {
    pub dependents: Vec<String>,
    pub dependents_total: u32,
    pub versions: Vec<String>,
    /// Workspace-relative paths its manifest `locks`, sorted (at most 50).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locked: Vec<String>,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub locked_total: u32,
    /// `true` when `versions` is cut (in `app/confirmations.list` only): it then holds the first
    /// [`ITEMS_LISTED`].
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub versions_truncated: bool,
}

fn is_zero_u32(n: &u32) -> bool {
    *n == 0
}

/// `app/confirmations.list` result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConfirmationsListResult {
    /// Newest first. A row whose JSON still passes `ROW_LISTED_BYTES` after its cuts is a
    /// `RowStub` of its `id` and `state` (`row_cut: true`); `app/confirmation.get` reads it whole.
    pub confirmations: Vec<crate::jsonrpc::Listed<ConfirmationView>>,
    /// The next page's cursor, when the list stopped before the limit's end or the limit left
    /// rows; absent on the last page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// `app/confirmation.get` params.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConfirmationGetParams {
    pub confirmation_id: String,
    /// A `next_cursor` an earlier page gave; none for the first page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

/// `app/confirmation.get` result: one page of the confirmation (module docs). `confirmation`
/// is the whole view, its arguments whole, with this page's part of `files` and of
/// `facts.versions` (the files first, then the versions). Only when the arguments with the
/// view's other fields can't fit a line are they cut, with `arguments_truncated`: the request
/// can then be denied, never approved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConfirmationGetResult {
    pub confirmation: ConfirmationView,
    /// The next page's cursor while `files` or `facts.versions` have more; absent on the last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// An answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Approve,
    Deny,
}

/// What to do about a cap the call would pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CapAction {
    AllowOnce,
    Raise,
}

impl CapAction {
    /// `allow_once` or `raise`.
    pub fn wire(self) -> &'static str {
        match self {
            CapAction::AllowOnce => "allow_once",
            CapAction::Raise => "raise",
        }
    }
}

/// A cap's new limit, a decimal string in the display currency.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RaiseTo {
    pub cap: String,
    pub amount: String,
}

/// The cap part of an answer: `{action, raise_to?}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CapAnswer {
    pub action: CapAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raise_to: Option<RaiseTo>,
}

/// `app/confirmation.answer` params: `{confirmation_id, answer, cap?, toast_token?}`. From
/// protocol 1.2 a `toast_token` (32 hex, with `desktop.v1`) is a deny from a confirmation
/// toast: `answer: "deny"` only, and no `cap` (Appendix G "Deny from a toast").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConfirmationAnswerParams {
    pub confirmation_id: String,
    pub answer: Answer,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cap: Option<CapAnswer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toast_token: Option<String>,
}

/// `app/confirmation.answer` result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ConfirmationAnswerResult {
    pub confirmation: ConfirmationView,
}

/// A present field, `null` included: `Some(None)` for `null`, `Some(Some(v))` for a value (an
/// absent field is `None` through `#[serde(default)]`).
fn present<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

/// `app/caps.set` params: `{monthly?, per_call_max?, provider_monthly?: {<provider>: amount |
/// null}}`. Each amount is a decimal string in the display currency; an absent field is left
/// as it is and `null` clears the cap.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CapsSetParams {
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub monthly: Option<Option<String>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub per_call_max: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider_monthly: Option<std::collections::BTreeMap<String, Option<String>>>,
}

/// One cap as `caps.get` and `app/caps.set` show it. Amounts are decimal strings in the
/// display currency; `settled` and `held` are this period's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CapRow {
    /// `monthly`, `per_call_max` or `provider:<id>`.
    pub cap: String,
    pub limit: String,
    pub settled: String,
    pub held: String,
    /// `(settled + held) × 1000 / limit`, rounded down.
    pub ratio_permille: u64,
    /// The value in `suite.toml` doesn't parse: the cap counts as exceeded (it fails closed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invalid: Option<bool>,
}

/// `CapsView {display_currency, caps, period}` (Appendix F `caps.get`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CapsView {
    pub display_currency: String,
    pub caps: Vec<CapRow>,
    /// The local calendar month, `YYYY-MM`.
    pub period: String,
}

/// A lane `app/queue.*` names (CORE-121): wire `gpu-heavy` or `cpu`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
pub enum QueueLane {
    #[default]
    #[serde(rename = "gpu-heavy")]
    GpuHeavy,
    #[serde(rename = "cpu")]
    Cpu,
}

/// `app/queue.pause {lane?}` and `app/queue.resume {lane?, held_only?}` params (Appendix G
/// "Pause GPU work"): `lane` defaults to `gpu-heavy`; `held_only` is for a resume only, and
/// then releases the lane's jobs held by a restart and removes no reason.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueueParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lane: Option<QueueLane>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_only: Option<bool>,
}

/// A lane's pause (Appendix G "Pause GPU work"): `paused` while it has any reason; `held`
/// counts its queued jobs in `queue_paused` for any reason, a restart's included,
/// `restart_held` those a restart holds, and `withdrawn` the prompts the current pause
/// withdrew from the engine. `reasons` is an open set of names (`manual` and `fullscreen` in
/// plan 4a); an app shows one it doesn't know by its name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct QueueState {
    pub lane: QueueLane,
    pub paused: bool,
    pub reasons: Vec<String>,
    pub held: u32,
    pub restart_held: u32,
    pub withdrawn: u32,
}

/// `app/desktop.set {notifications?, quiet_while_fullscreen?, fullscreen_autopause?,
/// keep_awake_gpu?, show_point_and_note?}` params (Appendix G "Notifications"): a field left out stays as it is;
/// `notifications` names categories by their key, only those `desktop.get` lists.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DesktopSetParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notifications: Option<std::collections::BTreeMap<String, bool>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quiet_while_fullscreen: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fullscreen_autopause: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep_awake_gpu: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_point_and_note: Option<bool>,
}

/// Whether the channel's toasts can be posted (Appendix G "Ready").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToastsWire {
    Ready,
    /// The AUMID has never shown a toast; posting is allowed (plan 4a ruling 2026-10-24).
    NotYetShown,
    Unavailable,
}

/// The AUMID shortcut's state; `wrong` covers a wrong target, AUMID or CLSID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ShortcutWire {
    Ok,
    Missing,
    Wrong,
}

/// The channel's own scheme handler's state, the one toast URLs use; `.lilref` never changes
/// it (plan 4a ruling, 2026-10-25).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HandlersWire {
    Ok,
    Missing,
    OtherChannel,
}

/// `notification_path {toasts, toasts_reason?, shortcut, handlers}` (Appendix G "Ready"):
/// `toasts_reason` (`disabled_for_app`, `disabled_for_user`, `disabled_by_policy`, `elevated`
/// or `no_platform`) is there only while `toasts` is `unavailable`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct NotificationPath {
    pub toasts: ToastsWire,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toasts_reason: Option<String>,
    pub shortcut: ShortcutWire,
    pub handlers: HandlersWire,
}

/// `DesktopSettings` (Appendix G "Notifications"), what `desktop.get` and `app/desktop.set`
/// return. `notifications` holds each category this core knows, by its key; an app shows a
/// category it doesn't know by its key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DesktopSettings {
    pub notifications: std::collections::BTreeMap<String, bool>,
    pub quiet_while_fullscreen: bool,
    pub fullscreen_autopause: bool,
    pub keep_awake_gpu: bool,
    pub show_point_and_note: bool,
    pub keep_awake_available: bool,
    pub notification_path: NotificationPath,
}

/// `app/set_context` params: `{project: <slug> | null}`. `null` forgets the session's project.
// `{}` (no `project`) changes nothing and answers the current context (review M3). These are
// plain comments: doc comments would change the schema hash, and the wire shape is unchanged.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetContextParams {
    // `None`: not given; `Some(None)`: `null`; `Some(Some(slug))`: a project.
    #[serde(
        default,
        deserialize_with = "given",
        skip_serializing_if = "Option::is_none"
    )]
    // On the wire it is still an optional string or null.
    #[schemars(with = "Option<String>")]
    pub project: Option<Option<String>>,
}

/// A field that is present, `null` or not: `Some(value)`. Absent fields take the default.
fn given<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(d).map(Some)
}

/// `app/set_context`'s result: the session's workspace (chosen by its `core/hello`), the
/// project it has set, and the project a call naming none would use now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SetContextResult {
    pub workspace: Option<crate::session::WorkspaceInfo>,
    pub project: Option<String>,
    #[serde(default)]
    pub effective_project: Option<String>,
}

/// One item of `app/thumbs.request`: a workspace-relative path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ThumbItem {
    pub path: String,
}

/// `app/thumbs.request {items (1–500), tier: 96 | 160 | 256 | 384 | 512, scale? (1.0–4.0,
/// default 1), large_px? (513–4096, instead of tier)}` params (Appendix H "Thumbnails").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ThumbsRequestParams {
    pub items: Vec<ThumbItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub large_px: Option<u32>,
}

/// A thumbnail's state (Appendix H "Thumbnails"): wire `ready` (the cached PNG is there),
/// `pending` (it is being rendered and is announced on topic `thumbs`) or `icon` (no file: the
/// app draws the media kind's icon).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ThumbStateWire {
    Ready,
    Pending,
    Icon,
}

/// One thumbnail as `app/thumbs.request` answers it: `file` is the cached PNG's absolute path;
/// `px` the size it was rendered at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ThumbView {
    pub path: String,
    /// The SHA-256 of the bytes read; always present, `null` when the file couldn't be read or
    /// hashed.
    pub sha256: Option<String>,
    pub media_kind: String,
    pub renderer: String,
    pub state: ThumbStateWire,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    pub px: u32,
    /// The original picture's pixel size: only on a `ready` item above 512 px whose cache entry
    /// records it; absent otherwise, never `null`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original: Option<ThumbOriginal>,
}

/// An original picture's pixel size, `{w, h}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ThumbOriginal {
    pub w: u32,
    pub h: u32,
}

/// `app/thumbs.request` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ThumbsRequestResult {
    pub thumbs: Vec<ThumbView>,
}

/// `app/asset.trust {project?, asset_id, paths?}` params (Appendix H "Trust"): every untrusted
/// file of the asset when `paths` is left out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AssetTrustParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub asset_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paths: Option<Vec<String>>,
}

/// `app/asset.trust` result: the asset-relative paths now trusted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AssetTrustResult {
    pub trusted: Vec<String>,
}

/// `app/asset.ai_edit {project?, asset_id, path, sha256}` params (Appendix H "Attribution"):
/// the `human_edits[]` entry with that path and SHA-256.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AiEditParams {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
    pub asset_id: String,
    pub path: String,
    pub sha256: String,
}

/// `app/asset.ai_edit` result: the relabelled `human_edits[]` entry, as the manifest holds it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AiEditResult {
    pub human_edit: serde_json::Value,
}

/// `app/diagnostics.report` params (Appendix D, Appendix M "App reports"): a report
/// `{code, place, op?, message, data}`, a detector's heartbeat `{heartbeat}`, a pass
/// `{pass, place, op}`, or a finished session `{session}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum DiagnosticsReportParams {
    Report(AppReport),
    Heartbeat(AppHeartbeat),
    Pass(AppPass),
    Session(AppSession),
}

/// A report: `code` a code an app may report (`codes_meta`'s `app`), `place`
/// `<component>:<subject>` (Appendix M "Places and finding ids"), `op` the operation that met it
/// ([`is_app_op`]; a background code's report names one), `message` with its paths already
/// redacted by the app, `data` an object (`limited` is the core's, never the app's).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppReport {
    pub code: String,
    pub place: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op: Option<String>,
    pub message: String,
    pub data: serde_json::Map<String, serde_json::Value>,
}

/// A pass: the app's operation `op` ([`is_app_op`]) ran without failing at `place`, where it
/// reports `pass`, a background code an app may report: a good run of that operation (QA-114).
/// `settled` when the operation runs once for good on its subject and this one success settles
/// it: it counts as all the good runs its key needs (Appendix M, "settled"; QA-114).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppPass {
    pub pass: String,
    pub place: String,
    pub op: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub settled: bool,
}

/// A finished session of the app (Appendix M "App sessions", QA-114).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppSession {
    pub session: AppSessionRun,
}

/// A session in which you used the app and that ended cleanly, sent at the next start: a good
/// run of what it ran and didn't meet. `build` is the app's build id and `began_ms` when the
/// session began (Unix ms); `core_answered` says one core, of the same build, served it and
/// answered; `files` are the `.qml` and `.js` files it loaded, as a `qml:` place names them;
/// `met` the places where it met a code that has no pass.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppSessionRun {
    pub build: String,
    pub began_ms: i64,
    pub core_answered: bool,
    pub files: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub met: Vec<AppMet>,
}

/// A problem an app's session met: `code` at `place`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppMet {
    pub code: String,
    pub place: String,
}

/// A heartbeat: `heartbeat` one of [`APP_HEARTBEATS`]' names, with no code.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AppHeartbeat {
    pub heartbeat: String,
}

/// `app/diagnostics.report` result: `{}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DiagnosticsReportResult {}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Appendix H "Confirmations", Appendix L "Their confirmations": each facts shape goes on
    /// the wire as its own object, with no tag, and reads back as the variant it was written
    /// as; `asset.trash`'s wire is unchanged. A backup shape with a field it doesn't define is
    /// refused, so it can't be read as another one.
    #[test] // spec: CORE-109, APP-115
    fn each_facts_shape_round_trips_as_its_own_variant() {
        let trash = ConfirmFacts::Trash(TrashFacts {
            dependents: vec!["p/b".into()],
            dependents_total: 1,
            versions: vec!["1.0.0".into()],
            locked: vec!["projects/p/assets/a/x.png".into()],
            locked_total: 1,
            versions_truncated: false,
        });
        assert_eq!(
            serde_json::to_value(&trash).unwrap(),
            json!({"dependents": ["p/b"], "dependents_total": 1, "versions": ["1.0.0"],
                   "locked": ["projects/p/assets/a/x.png"], "locked_total": 1})
        );
        let bare = json!({"dependents": [], "dependents_total": 0, "versions": []});
        let add = ConfirmFacts::BackupAdd(BackupAddFacts {
            volume_guid: "{aaaaaaaa-0000-0000-0000-000000000001}".into(),
            root: "X:\\".into(),
            volume_label: "BLUE".into(),
            label: "Blue drive".into(),
            free_bytes: 5,
            new_password: true,
            sheet_to: SheetTo::Terminal,
        });
        assert_eq!(
            serde_json::to_value(&add).unwrap(),
            json!({"volume_guid": "{aaaaaaaa-0000-0000-0000-000000000001}", "root": "X:\\",
                   "volume_label": "BLUE", "label": "Blue drive", "free_bytes": 5,
                   "new_password": true, "sheet_to": "terminal"})
        );
        let remove = ConfirmFacts::BackupRemove(BackupRemoveFacts {
            id: "dst_0123abcd".into(),
            label: "Blue drive".into(),
        });
        assert_eq!(
            serde_json::to_value(&remove).unwrap(),
            json!({"id": "dst_0123abcd", "label": "Blue drive"})
        );
        for facts in [trash, add, remove] {
            let text = serde_json::to_string(&facts).unwrap();
            assert_eq!(serde_json::from_str::<ConfirmFacts>(&text).unwrap(), facts);
        }
        assert!(matches!(
            serde_json::from_value::<ConfirmFacts>(bare).unwrap(),
            ConfirmFacts::Trash(_)
        ));
        // A remove's shape with one more field is no variant; an add's without one neither.
        assert!(
            serde_json::from_value::<ConfirmFacts>(
                json!({"id": "dst_0123abcd", "label": "x", "root": "X:\\"})
            )
            .is_err()
        );
        assert!(
            serde_json::from_value::<ConfirmFacts>(json!({"volume_guid": "{x}", "label": "x"}))
                .is_err()
        );
    }

    /// ARCH-025: the one JSON cut every listed row uses: `None` for JSON of at most
    /// [`JSON_LISTED_BYTES`]; past that, the string of its first bytes, stopped before a
    /// character the figure would split.
    #[test] // spec: ARCH-025
    fn json_cut_stops_on_a_character_boundary() {
        assert_eq!(
            json_cut(&json!({"t": "a".repeat(JSON_LISTED_BYTES - 8)})),
            None
        );
        // `{"t":"` is 6 bytes, then 3-byte characters: byte 4096 falls inside one.
        let cut = json_cut(&json!({"t": "\u{2603}".repeat(2000)})).unwrap();
        let text = cut.as_str().unwrap();
        assert_eq!(text.len(), JSON_LISTED_BYTES - 1);
        assert!(text.starts_with("{\"t\":\"\u{2603}"));
        let ascii = json_cut(&json!("b".repeat(10_000))).unwrap();
        assert_eq!(ascii.as_str().unwrap().len(), JSON_LISTED_BYTES);
    }

    /// ARCH-025: the string cut a listed row's long text field uses (a saved search's
    /// `rule.text`, a trash entry's `reason`): `None` for a string of at most
    /// [`JSON_LISTED_BYTES`]; past that, its first bytes, stopped before a character the figure
    /// would split.
    #[test] // spec: ARCH-025
    fn str_cut_stops_on_a_character_boundary() {
        assert_eq!(str_cut(&"a".repeat(JSON_LISTED_BYTES)), None);
        assert_eq!(str_cut(""), None);
        let cut = str_cut(&"\u{2603}".repeat(2000)).unwrap();
        // 3-byte characters: byte 4096 falls inside the 1366th, so 1365 are kept.
        assert_eq!(cut.len(), JSON_LISTED_BYTES - 1);
        assert_eq!(cut, "\u{2603}".repeat(1365));
        let ascii = str_cut(&"b".repeat(JSON_LISTED_BYTES + 1)).unwrap();
        assert_eq!(ascii, "b".repeat(JSON_LISTED_BYTES));
    }

    /// A listed view cuts arguments over 4 KiB of JSON on a character boundary, and marks it.
    #[test] // spec: ARCH-025
    fn listed_arguments_are_cut_on_a_character_boundary() {
        let view = |arguments| ConfirmationView {
            id: "cf_1".into(),
            tool: "x".into(),
            arguments,
            caller_kind: "agent:test".into(),
            project: None,
            covers: vec![],
            cap: None,
            state: "pending".into(),
            confirmed_via: None,
            created: String::new(),
            expires_at: String::new(),
            answered: None,
            files: None,
            facts: None,
            arguments_truncated: false,
            files_truncated: false,
        };
        // `{"t":"` is 6 bytes, then 3-byte characters: byte 4096 falls inside one.
        let long = view(json!({"t": "\u{2603}".repeat(2000)})).listed();
        assert!(long.arguments_truncated);
        let text = long.arguments.as_str().unwrap();
        assert_eq!(text.len(), 4095, "the cut stops before the split character");
        assert!(text.starts_with(r#"{"t":""#));
        let wire = serde_json::to_value(&long).unwrap();
        assert_eq!(wire["arguments_truncated"], true);

        let exact = view(json!({"t": "a".repeat(4096 - 8)})).listed();
        assert!(!exact.arguments_truncated, "4096 bytes are shown whole");
        let wire = serde_json::to_value(&exact).unwrap();
        assert!(wire.get("arguments_truncated").is_none());
    }

    #[test] // spec: ARCH-088, APP-043
    fn set_context_params_are_strict_and_the_result_serialises() {
        let p: SetContextParams = serde_json::from_value(json!({"project": "harbor"})).unwrap();
        assert_eq!(p.project, Some(Some("harbor".to_string())));
        let cleared: SetContextParams = serde_json::from_value(json!({"project": null})).unwrap();
        assert_eq!(cleared.project, Some(None));
        // Review M3: `{}` is not `null`: it changes nothing.
        let unchanged: SetContextParams = serde_json::from_value(json!({})).unwrap();
        assert_eq!(unchanged, SetContextParams::default());
        assert_eq!(unchanged.project, None);
        for bad in [json!({"project": 3}), json!({"workspace": "x"})] {
            assert!(
                serde_json::from_value::<SetContextParams>(bad.clone()).is_err(),
                "{bad}"
            );
        }
        let result = SetContextResult {
            workspace: Some(crate::session::WorkspaceInfo {
                id: "0123456789abcdef".into(),
                path: r"C:\ws".into(),
            }),
            project: None,
            effective_project: Some("sketchbook".to_string()),
        };
        assert_eq!(
            serde_json::to_value(&result).unwrap(),
            json!({"workspace": {"id": "0123456789abcdef", "path": r"C:\ws"}, "project": null,
                   "effective_project": "sketchbook"})
        );
    }

    #[test] // spec: CORE-160, APP-043
    fn queue_params_are_strict_and_the_lane_defaults_to_gpu_heavy() {
        let p: QueueParams = serde_json::from_value(json!({})).unwrap();
        assert_eq!(p.lane.unwrap_or_default(), QueueLane::GpuHeavy);
        let p: QueueParams =
            serde_json::from_value(json!({"lane": "cpu", "held_only": true})).unwrap();
        assert_eq!((p.lane, p.held_only), (Some(QueueLane::Cpu), Some(true)));
        for bad in [
            json!({"lane": "gpu-light"}),
            json!({"lane": "gpu_heavy"}),
            json!({"reason": "manual"}),
        ] {
            assert!(
                serde_json::from_value::<QueueParams>(bad.clone()).is_err(),
                "{bad}"
            );
        }
        let state = QueueState {
            lane: QueueLane::GpuHeavy,
            paused: true,
            reasons: vec!["manual".into()],
            held: 2,
            restart_held: 1,
            withdrawn: 0,
        };
        assert_eq!(
            serde_json::to_value(&state).unwrap(),
            json!({"lane": "gpu-heavy", "paused": true, "reasons": ["manual"], "held": 2,
                   "restart_held": 1, "withdrawn": 0})
        );
    }

    #[test] // spec: APP-146, APP-039
    fn desktop_set_params_are_strict_and_settings_serialise() {
        let p: DesktopSetParams = serde_json::from_value(
            json!({"notifications": {"job_finished": false}, "keep_awake_gpu": true}),
        )
        .unwrap();
        assert!(!p.notifications.as_ref().unwrap()["job_finished"]);
        assert_eq!(
            (p.keep_awake_gpu, p.fullscreen_autopause),
            (Some(true), None)
        );
        let empty: DesktopSetParams = serde_json::from_value(json!({})).unwrap();
        assert_eq!(empty, DesktopSetParams::default());
        for bad in [
            json!({"keep_awake_available": true}),
            json!({"notifications": {"job_finished": "no"}}),
            json!({"fullscreen_autopause": 1}),
        ] {
            assert!(
                serde_json::from_value::<DesktopSetParams>(bad.clone()).is_err(),
                "{bad}"
            );
        }
        let settings = DesktopSettings {
            notifications: [("job_failed".to_string(), true)].into(),
            quiet_while_fullscreen: true,
            fullscreen_autopause: false,
            keep_awake_gpu: true,
            show_point_and_note: true,
            keep_awake_available: false,
            notification_path: NotificationPath {
                toasts: ToastsWire::Unavailable,
                toasts_reason: Some("disabled_for_app".into()),
                shortcut: ShortcutWire::Wrong,
                handlers: HandlersWire::OtherChannel,
            },
        };
        assert_eq!(
            serde_json::to_value(&settings).unwrap(),
            json!({"notifications": {"job_failed": true}, "quiet_while_fullscreen": true,
                   "fullscreen_autopause": false, "keep_awake_gpu": true,
                   "show_point_and_note": true, "keep_awake_available": false,
                   "notification_path": {"toasts": "unavailable",
                                         "toasts_reason": "disabled_for_app",
                                         "shortcut": "wrong", "handlers": "other_channel"}})
        );
        let path = NotificationPath {
            toasts: ToastsWire::NotYetShown,
            toasts_reason: None,
            shortcut: ShortcutWire::Ok,
            handlers: HandlersWire::Ok,
        };
        assert_eq!(
            serde_json::to_value(&path).unwrap(),
            json!({"toasts": "not_yet_shown", "shortcut": "ok", "handlers": "ok"})
        );
    }

    /// Appendix H "Thumbnails": a thumbnail's `state` is exactly `ready`, `pending` or `icon` on
    /// the wire (anything else is refused), and `sha256` is always present, `null` allowed.
    #[test] // spec: APP-038, APP-039
    fn thumb_view_state_is_one_of_three() {
        for (state, wire) in [
            (ThumbStateWire::Ready, "ready"),
            (ThumbStateWire::Pending, "pending"),
            (ThumbStateWire::Icon, "icon"),
        ] {
            let view = ThumbView {
                path: "projects/p/assets/a/x.png".into(),
                sha256: None,
                media_kind: "image".into(),
                renderer: "image@1".into(),
                state,
                file: None,
                px: 96,
                original: None,
            };
            let wire_json = serde_json::to_value(&view).unwrap();
            assert_eq!(wire_json["state"], wire);
            assert_eq!(
                wire_json["sha256"],
                serde_json::Value::Null,
                "present, null"
            );
            assert!(wire_json.get("file").is_none());
            assert_eq!(
                serde_json::from_value::<ThumbView>(wire_json).unwrap(),
                view
            );
        }
        for bad in ["done", "Ready", "", "ICON"] {
            let wire_json = json!({"path": "x", "sha256": null, "media_kind": "image",
                                   "renderer": "icon@1", "state": bad, "px": 96});
            assert!(
                serde_json::from_value::<ThumbView>(wire_json).is_err(),
                "{bad:?} is no state"
            );
        }
    }

    #[test] // spec: APP-038, ARCH-029
    fn thumb_view_original_is_absent_or_both_sides() {
        let mut view = ThumbView {
            path: "projects/p/assets/a/x.png".into(),
            sha256: Some("c".repeat(64)),
            media_kind: "image".into(),
            renderer: "image@2".into(),
            state: ThumbStateWire::Ready,
            file: Some("C:/thumbs/cc/x.png".into()),
            px: 1024,
            original: None,
        };
        let wire_json = serde_json::to_value(&view).unwrap();
        assert!(wire_json.get("original").is_none(), "absent, not null");
        assert_eq!(
            serde_json::from_value::<ThumbView>(wire_json).unwrap(),
            view
        );
        view.original = Some(ThumbOriginal { w: 3000, h: 1500 });
        let wire_json = serde_json::to_value(&view).unwrap();
        assert_eq!(wire_json["original"], json!({"w": 3000, "h": 1500}));
        assert_eq!(
            serde_json::from_value::<ThumbView>(wire_json).unwrap(),
            view
        );
    }

    #[test] // spec: APP-043, CORE-111
    fn app_params_are_strict() {
        let list: ConfirmationsListParams =
            serde_json::from_value(json!({"state": "history"})).unwrap();
        assert_eq!(list.state, ListWhich::History);
        assert_eq!(list.limit(), Ok(100));
        for n in [0, 501] {
            let p: ConfirmationsListParams =
                serde_json::from_value(json!({"state": "pending", "limit": n})).unwrap();
            assert!(p.limit().is_err(), "{n}");
        }
        assert!(
            serde_json::from_value::<ConfirmationsListParams>(json!({"state": "all"})).is_err()
        );

        let answer: ConfirmationAnswerParams = serde_json::from_value(json!({
            "confirmation_id": "cf_1", "answer": "approve",
            "cap": {"action": "raise", "raise_to": {"cap": "monthly", "amount": "20"}}
        }))
        .unwrap();
        assert_eq!(answer.answer, Answer::Approve);
        assert_eq!(answer.cap.unwrap().action.wire(), "raise");
        assert_eq!(answer.toast_token, None);
        let deny: ConfirmationAnswerParams = serde_json::from_value(json!({
            "confirmation_id": "cf_1", "answer": "deny",
            "toast_token": "0123456789abcdef0123456789abcdef"
        }))
        .unwrap();
        assert_eq!(
            deny.toast_token.as_deref(),
            Some("0123456789abcdef0123456789abcdef")
        );
        // A caller-supplied `confirm: true` is an unknown field, never accepted (CORE-111).
        let set: CapsSetParams = serde_json::from_value(
            json!({"monthly": "5", "per_call_max": null, "provider_monthly": {"a": "1", "b": null}}),
        )
        .unwrap();
        assert_eq!(set.monthly, Some(Some("5".into())));
        assert_eq!(set.per_call_max, Some(None), "null clears");
        assert_eq!(set.provider_monthly.unwrap()["b"], None);
        let empty: CapsSetParams = serde_json::from_value(json!({})).unwrap();
        assert_eq!(empty, CapsSetParams::default(), "absent leaves it as it is");
        assert!(serde_json::from_value::<CapsSetParams>(json!({"monthly_usd": "5"})).is_err());
        for bad in [
            json!({"confirmation_id": "cf_1", "answer": "approve", "confirm": true}),
            json!({"confirmation_id": "cf_1", "answer": "yes"}),
            json!({"confirmation_id": "cf_1", "answer": "deny", "cap": {"action": "never"}}),
        ] {
            assert!(
                serde_json::from_value::<ConfirmationAnswerParams>(bad.clone()).is_err(),
                "{bad}"
            );
        }
    }
}
