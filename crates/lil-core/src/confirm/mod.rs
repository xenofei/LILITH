//! The `confirm` module (CORE-014; ARCH-052–055, CORE-109–115, APP-044–046, APP-051, QA-016;
//! Appendix F "Confirmations"): agent safety confirmations, their answers, and the retries
//! that run an approved call.
//!
//! - **Who is asked.** An agent's (`assistant`, `mcp`, `cli`) call of a `destructive` or `exec`
//!   tool ([`AgentConfirm`], stage 5). Your own actions in an app never ask (CORE-109), except
//!   when a cap would be passed: any caller's call that would pass a cap asks about the cap
//!   (CORE-091, APP-054), and one call that needs both gets one confirmation covering
//!   `["confirm", "cap"]` (CORE-015 step 5, APP-045). A tool whose policy is `EveryCaller`
//!   (CORE-157, P4b-R33; `asset.trash`) asks every caller, your own app's calls too, always in
//!   the core's dialog.
//! - **Files and facts** (APP-115; Appendix H "Confirmations"). A confirmation lists the paths
//!   the call touches (`files`, filled from the tool's declaration; none for a tool that
//!   declares none) and the tool's `facts`, as at most 50 dependents shown; it stores the hash
//!   of the full facts, and the approved retry recomputes them: a different hash asks again
//!   instead of running (P4b-R9).
//! - **Cap answers** ([`Confirm::answer`]). Approving a confirmation that covers a cap takes a
//!   cap action: `allow_once` lets that one call (or `job.retry`) pass the caps once, and never
//!   changes them; `raise` sets the cap `raise_to` names through [`Caps::set`] first (your
//!   verified app's own caps change, CORE-008). Denying it is the cancel.
//! - **When it can be answered** ([`Confirm::answerable`]): while a verified `ui:*` connection
//!   whose shared capabilities hold `confirmations.v1` or `caps.v1` is open ([`UiPresence`]),
//!   or the notification path can reach you (from plan 4a the server's notifier;
//!   [`NoNotificationPath`] never does). Otherwise, and always for a non-interactive caller,
//!   the call gets `confirm.unavailable`.
//! - **Where it lives.** In the `state.db` of the call's scope (the suite one, or the
//!   workspace's), keyed by the call's idempotency row `(scope, key)` and bound to the tool and
//!   the arguments' hash. It expires [`Confirm::new`]'s `lifetime` after it was made (30
//!   minutes; `LIL_TEST_CONFIRM_LIFETIME_SECS` on a test channel).
//! - **The retry token is the idempotency key.** The dispatcher stores the
//!   `pending_confirmation` as the call's outcome; a retry with the key finds it and asks
//!   [`Confirm::on_replay`]: approved runs the call once, for the tool, arguments and project
//!   you saw, if the retry comes within the lifetime from your answer (the row is taken back
//!   with `StateDb::idem_reclaim`, so of racing retries exactly one runs it; later the approval
//!   has expired); denied, expired and cancelled release the key (a cancelled one answers
//!   `confirm.expired` in words that say it was cancelled); still pending replays the same
//!   `pending_confirmation` (a non-interactive caller gets `confirm.unavailable` instead, and
//!   the key stays). Answered, expired and cancelled rows older than 30 days are pruned with
//!   the idempotency rows.
//! - **Who answers.** Only a verified `ui:*` session ([`Confirm::answer`]; the router lets
//!   nobody else reach `app/confirmation.answer`), after a real input event in the shared
//!   dialog, which the core cannot see: it verifies the connection, not the click (APP-044).
//!   A caller-supplied `confirm: true` is an unknown field everywhere (CORE-111). Every answer
//!   records how it was given (`confirmed_via`), and the answered ones are the history.
//! - **Toast tokens** (P4a-R9; Appendix G "Deny from a toast"). The notifier mints one for
//!   each confirmation toast it posts and binds it here ([`Confirm::bind_toast_token`]), only
//!   while the confirmation is pending; it lives in memory with the pending entry, so the
//!   confirmation's end by any route (an answer, the expiry, a cancel) and a core stop kill it
//!   at once. An answer with a `toast_token` is a deny only, without a `cap`
//!   (`params.invalid`); the token is checked first and taken, so an unknown, dead or reused
//!   one is `confirm.unknown` whatever state the confirmation is in. No log line holds it.
//! - **`mcp_confirmation`** ([`McpConfirmation`], Appendix F: [`MCP_CONFIRMATION`] =
//!   `Core`). With `Core` an `mcp` call is confirmed like any agent call and no tool carries
//!   `anthropic/requiresUserInteraction` (ruling P3-R10: one prompt); with `ClaudeCode` the
//!   `destructive` and `exec` tools of an `mcp` session carry it, and such a call proceeds,
//!   recorded `approved` with `confirmed_via: claude_code` ([`Confirm::annotate`]); an
//!   `EveryCaller` tool carries no marker and gets the core's confirmation either way.
//! - **Events** on the `confirmations` topic: `{kind: "pending" | "answered" | "expired" |
//!   "cancelled", confirmation}`, each once per confirmation (every change is one
//!   `UPDATE … WHERE state = 'pending'`), except that an approval whose call isn't retried by
//!   its original `expires_at` is `expired` after its `answered` (CORE-115; one
//!   `UPDATE … WHERE state = 'approved'`), marked by the retry or by a list, whichever comes
//!   first.
//! - **Idle** (ARCH-020): [`Confirm::busy`] while a confirmation this core knows of is pending
//!   and not yet expired. [`Confirm::sweep`] (every second) marks the expired ones.
//! - **Known limit.** After a restart the core knows the suite database's pending
//!   confirmations ([`Confirm::load`] at start) and the default workspace's once it opens;
//!   another workspace's appear once a call opens that workspace.

mod stage;
mod store;

pub use stage::AgentConfirm;

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use lil_platform::{Clock, IdSource};
use lil_protocol::app::{
    Answer, CONFIRMATION_CAPABILITIES, CapAction, CapsSetParams, ConfirmFacts,
    ConfirmationAnswerParams, ConfirmationView, RaiseTo, Touch,
};
use lil_protocol::{
    CallerKind, CodeSpec, Cover, EffectClass, ErrorBody, NO_WORKSPACE, PendingConfirmation,
    ToolDescriptor, codes,
};
use serde_json::{Value, json};

use crate::events::{CORE_PROCESS, EventBus, Op, PlaceComponent, PlacedSink, panics};
use crate::lifecycle::IdleBlocker;
use crate::meter::Caps;
use crate::session::Session;
use crate::state::{StateDb, StateError, StateRegistry};
use crate::store::FailPoints;
pub use crate::tools::ConfirmedVia;
use crate::tools::{CapHit, ConfirmPolicy, IdemRef, Registry, cap_hits_json};

/// How many ended confirmation ids [`Confirm`] remembers.
const ENDED_KEPT: usize = 4096;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The newest ended confirmation ids, at most [`ENDED_KEPT`]: a queue for their order and a
/// set for the lookups.
#[derive(Debug, Default)]
struct Ended {
    order: VecDeque<String>,
    set: HashSet<String>,
}

impl Ended {
    fn add(&mut self, id: &str) {
        if self.set.insert(id.to_string()) {
            self.order.push_back(id.to_string());
            while self.order.len() > ENDED_KEPT {
                if let Some(old) = self.order.pop_front() {
                    self.set.remove(&old);
                }
            }
        }
    }

    fn forget(&mut self, id: &str) {
        if self.set.remove(id) {
            self.order.retain(|e| e != id);
        }
    }
}

/// The event topic of the confirmations.
pub const CONFIRMATIONS_TOPIC: &str = "confirmations";

/// The kinds of event [`CONFIRMATIONS_TOPIC`] carries.
#[derive(Debug, Clone, Copy)]
enum Announce {
    Pending,
    Answered,
    Expired,
    Cancelled,
}

/// The fail point after an answer is committed and before its `answered` event.
pub const AFTER_ANSWER: &str = "confirm.after_answer";

/// The `_meta` key that makes Claude Code prompt for a tool every time.
pub const REQUIRES_USER_INTERACTION: &str = "anthropic/requiresUserInteraction";

/// A confirmation's state (Appendix F): wire `pending`, `approved`, `denied`, `expired`,
/// `cancelled`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ConfState {
    Pending,
    Approved,
    Denied,
    Expired,
    Cancelled,
}

impl ConfState {
    pub fn wire(self) -> &'static str {
        match self {
            ConfState::Pending => "pending",
            ConfState::Approved => "approved",
            ConfState::Denied => "denied",
            ConfState::Expired => "expired",
            ConfState::Cancelled => "cancelled",
        }
    }

    pub fn parse(s: &str) -> Option<ConfState> {
        Some(match s {
            "pending" => ConfState::Pending,
            "approved" => ConfState::Approved,
            "denied" => ConfState::Denied,
            "expired" => ConfState::Expired,
            "cancelled" => ConfState::Cancelled,
            _ => return None,
        })
    }
}

/// One confirmation, as its `state.db` keeps it. Times are Unix seconds.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfirmationRow {
    /// `cf_<16 hex>`.
    pub id: String,
    /// The call's idempotency scope, `<caller kind>|<workspace id or none>`.
    pub scope: String,
    /// The call's idempotency key: the retry token.
    pub idem_key: String,
    /// The tool the confirmation is for (for a `job.retry`, the retried job's tool).
    pub tool: String,
    /// The hash of the call's idempotency row.
    pub args_hash: String,
    /// The tool's arguments, as the agent sent them (untrusted).
    pub arguments: Value,
    pub caller_kind: String,
    pub covers: Vec<Cover>,
    /// The caps the call would pass (Task 16).
    pub cap: Option<Value>,
    pub state: ConfState,
    pub confirmed_via: Option<ConfirmedVia>,
    pub created_utc: i64,
    pub expires_utc: i64,
    pub answered_utc: Option<i64>,
    /// The cap action of the answer (`allow_once`, `raise`).
    pub cap_action: Option<String>,
    /// The session that made the call.
    pub session_id: String,
    /// The call's resolved project (none without a workspace): the approval is for it.
    pub project: Option<String>,
    /// The paths the call touches, from the tool's declaration (none declared: `None`).
    pub files: Option<Vec<Touch>>,
    /// The tool's facts as you were shown them: at most 50 dependents (P4b-R33).
    pub facts: Option<ConfirmFacts>,
    /// The hash of the full facts, which the approved retry checks again (P4b-R9).
    pub facts_sha256: Option<String>,
}

impl ConfirmationRow {
    /// The workspace id of its scope, or `"none"`.
    fn workspace(&self) -> &str {
        workspace_of(&self.scope)
    }

    /// As `app/confirmations.list` and the events show it.
    pub fn view(&self) -> ConfirmationView {
        let time = lil_schema::time::rfc3339;
        ConfirmationView {
            id: self.id.clone(),
            tool: self.tool.clone(),
            arguments: self.arguments.clone(),
            caller_kind: self.caller_kind.clone(),
            project: self.project.clone(),
            covers: self.covers.clone(),
            cap: self.cap.clone(),
            state: self.state.wire().to_string(),
            confirmed_via: self.confirmed_via.map(|v| v.wire().to_string()),
            created: time(self.created_utc),
            expires_at: time(self.expires_utc),
            answered: self.answered_utc.map(time),
            files: self.files.clone(),
            facts: self.facts.clone(),
            arguments_truncated: false,
            files_truncated: false,
        }
    }

    /// The `pending_confirmation` result of its call.
    pub fn pending(&self) -> PendingConfirmation {
        PendingConfirmation {
            confirmation_id: self.id.clone(),
            retry_token: self.idem_key.clone(),
            expires_at: lil_schema::time::rfc3339(self.expires_utc),
            covers: self.covers.clone(),
        }
    }
}

/// The workspace id of an idempotency scope `<caller kind>|<workspace id or none>`.
fn workspace_of(scope: &str) -> &str {
    scope.rsplit_once('|').map_or(NO_WORKSPACE, |(_, ws)| ws)
}

/// How the core reaches you with no app open (plan 4a: toasts and `lil:confirm/<id>`). It may
/// read the desktop, so [`Confirm::answerable`] calls it off the async threads.
///
/// [`Confirm`] also tells it of each confirmation that becomes pending in this core and each
/// that ends by any route, straight away and in order, and asks it to reconcile its toasts
/// with the pending confirmations (at start, after a load, when the last app that can answer
/// closes). None of these may block.
pub trait NotificationPath: Send + Sync {
    fn reachable(&self) -> bool;
    /// A confirmation became pending.
    fn pending(&self, _view: &ConfirmationView) {}
    /// Confirmation `id` ended: answered, expired or cancelled.
    fn ended(&self, _id: &str) {}
    /// Reconcile the toasts with the pending confirmations.
    fn reconcile(&self) {}
}

/// Plan 3: there is no notification path, so it never reaches you (APP-051).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoNotificationPath;

impl NotificationPath for NoNotificationPath {
    fn reachable(&self) -> bool {
        false
    }
}

/// The verified `ui:*` connections open now that can answer a confirmation (their shared
/// capabilities hold `confirmations.v1` or `caps.v1`). The router counts them.
#[derive(Debug, Default)]
pub struct UiPresence {
    open: AtomicUsize,
}

impl UiPresence {
    pub fn new() -> Arc<UiPresence> {
        Arc::new(UiPresence::default())
    }

    /// One more such connection.
    pub fn opened(&self) {
        self.open.fetch_add(1, Ordering::SeqCst);
    }

    /// One fewer.
    pub fn closed(&self) {
        let _ = self
            .open
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1));
    }

    /// Whether one is open.
    pub fn any(&self) -> bool {
        self.open.load(Ordering::SeqCst) > 0
    }
}

/// Whether `session` can answer confirmations: a verified `ui:*` caller whose shared
/// capabilities hold `confirmations.v1` or `caps.v1` (APP-043, APP-044).
pub fn can_answer(session: &Session) -> bool {
    matches!(session.caller, CallerKind::Ui(_)) && has_confirmation_capability(session)
}

/// Whether `session`'s shared capabilities hold `confirmations.v1` or `caps.v1`.
pub fn has_confirmation_capability(session: &Session) -> bool {
    session
        .capabilities
        .iter()
        .any(|c| CONFIRMATION_CAPABILITIES.contains(&c.as_str()))
}

/// What a retry with the token of a stored `pending_confirmation` finds.
#[derive(Debug, Clone, PartialEq)]
pub enum Replay {
    /// Approved: run the call once. Boxed: a row is much larger than the other variants.
    Run(Box<ConfirmationRow>),
    StillPending(PendingConfirmation),
    Denied,
    /// Expired, or gone.
    Expired,
    /// Cancelled unanswered (an app's cap prompt when its app closed).
    Cancelled,
}

/// Appendix F's `mcp_confirmation`: whether Claude Code's own prompt is an `mcp` call's
/// confirmation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum McpConfirmation {
    /// The core's own confirmation; no tool carries the marker (ruling P3-R10).
    #[default]
    Core,
    /// Claude Code's prompt, through the marker on `destructive` and `exec` tools.
    ClaudeCode,
}

/// The value Appendix F records (verified 2026-10-18, Appendix B.3).
pub const MCP_CONFIRMATION: McpConfirmation = McpConfirmation::Core;

/// A call that needs a confirmation.
#[derive(Debug, Clone, PartialEq)]
pub struct ConfirmRequest {
    pub scope: String,
    pub idem_key: String,
    pub tool: String,
    pub args_hash: String,
    pub arguments: Value,
    pub caller_kind: String,
    pub session_id: String,
    /// The call's resolved project (none without a workspace).
    pub project: Option<String>,
    pub covers: Vec<Cover>,
    /// The caps the call would pass (Task 16).
    pub cap: Option<Vec<CapHit>>,
    /// The paths the call touches (none declared: `None`).
    pub files: Option<Vec<Touch>>,
    /// The tool's sealed facts and their hash (`tools::seal_facts`).
    pub facts: Option<ConfirmFacts>,
    pub facts_sha256: Option<String>,
}

/// Which confirmations [`Confirm::list`] gives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListState {
    Pending,
    History,
}

/// A pending confirmation this core knows of.
#[derive(Debug, Clone)]
struct Tracked {
    /// The workspace id of its scope (`"none"`: the suite database).
    workspace: String,
    expires_utc: i64,
    session_id: String,
    /// Made by a `ui:*` session: a cap confirmation, or an `EveryCaller` tool's (the only
    /// safety confirmations an app's own call gets, CORE-157). It ends with the app's session.
    ui_made: bool,
    /// The live toast token of its toast, if one was posted (module docs, "Toast tokens").
    toast_token: Option<String>,
}

/// The confirmations of every scope (module docs).
pub struct Confirm {
    states: Arc<StateRegistry>,
    events: Arc<EventBus>,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdSource>,
    presence: Arc<UiPresence>,
    notify: Arc<dyn NotificationPath>,
    lifetime: Duration,
    mcp: McpConfirmation,
    failpoints: Arc<FailPoints>,
    pending: Mutex<HashMap<String, Tracked>>,
    /// The newest confirmations that ended in this core: a read that raced the end never
    /// tracks one again. Taken under `pending`'s lock.
    ended: Mutex<Ended>,
    /// The caps: stage 5's cap half and a cap answer's `raise`.
    caps: std::sync::OnceLock<Arc<Caps>>,
    /// Who waits for a confirmation to end, by id ([`Confirm::wait_end`]).
    end_waiters: Mutex<HashMap<String, Vec<tokio::sync::oneshot::Sender<ConfState>>>>,
    /// When this core's confirmations started (Unix seconds, the core's clock): an app's
    /// pending confirmation made before it belongs to an earlier core run (re-check RL-1).
    started_utc: i64,
    /// The workspaces (their ids; the suite's is [`NO_WORKSPACE`]) whose sweep failed and
    /// hasn't since marked every due confirmation, kept only while open. The sweep runs every
    /// second, so only each workspace's first failure after a success is reported.
    sweep_failing: Mutex<HashSet<String>>,
}

impl std::fmt::Debug for Confirm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Confirm")
            .field("lifetime", &self.lifetime)
            .field("mcp", &self.mcp)
            .finish_non_exhaustive()
    }
}

impl Confirm {
    #[allow(
        clippy::too_many_arguments,
        reason = "the plan's signature, plus the core's fail points"
    )]
    pub fn new(
        states: Arc<StateRegistry>,
        events: Arc<EventBus>,
        clock: Arc<dyn Clock>,
        ids: Arc<dyn IdSource>,
        presence: Arc<UiPresence>,
        notify: Arc<dyn NotificationPath>,
        lifetime: Duration,
        mcp: McpConfirmation,
        failpoints: Arc<FailPoints>,
    ) -> Arc<Confirm> {
        let started_utc = clock
            .utc_now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX));
        Arc::new(Confirm {
            started_utc,
            states,
            events,
            clock,
            ids,
            presence,
            notify,
            lifetime,
            mcp,
            failpoints,
            pending: Mutex::new(HashMap::new()),
            ended: Mutex::new(Ended::default()),
            caps: std::sync::OnceLock::new(),
            end_waiters: Mutex::new(HashMap::new()),
            sweep_failing: Mutex::new(HashSet::new()),
        })
    }

    /// The caps the confirm stage checks and a cap answer raises (once; a second call is
    /// ignored).
    pub fn set_caps(&self, caps: Arc<Caps>) {
        let _ = self.caps.set(caps);
    }

    /// The caps, once set.
    pub fn caps(&self) -> Option<&Arc<Caps>> {
        self.caps.get()
    }

    /// `mcp_confirmation`.
    pub fn mcp(&self) -> McpConfirmation {
        self.mcp
    }

    /// The `ui:*` connections that can answer.
    pub fn presence(&self) -> &Arc<UiPresence> {
        &self.presence
    }

    /// The suite database.
    pub(crate) fn suite_db(&self) -> &StateDb {
        self.states.suite()
    }

    /// Whether a confirmation can be answered now (APP-051): an app that can answer is
    /// connected, or the notification path reaches you (read on a blocking thread: it may read
    /// the desktop).
    pub async fn answerable(&self) -> bool {
        if self.presence.any() {
            return true;
        }
        let notify = self.notify.clone();
        let sink = self.events.diagnostics_sink();
        tokio::task::spawn_blocking(move || notify.reachable())
            .await
            .inspect(|_| {
                sink.passed(
                    &codes::CORE_BUG,
                    PlaceComponent::Process,
                    CORE_PROCESS,
                    Op::of("confirm.notify_reachable"),
                );
            })
            .unwrap_or_else(|e| {
                tracing::error!(error = %e, "reading the notification path failed");
                sink.report(
                    &codes::CORE_BUG,
                    PlaceComponent::Process,
                    CORE_PROCESS,
                    Op::of("confirm.notify_reachable"),
                    &format!("Reading whether a notification can reach you failed: {e}"),
                    panics::joined(&e, serde_json::Value::Null),
                );
                false
            })
    }

    /// Binds `token` to the pending confirmation `id`'s toast (module docs, "Toast tokens"):
    /// `false`, and nothing bound, when `id` isn't pending in this core any more.
    pub fn bind_toast_token(&self, id: &str, token: String) -> bool {
        match self.tracked().get_mut(id) {
            Some(t) => {
                t.toast_token = Some(token);
                true
            }
            None => false,
        }
    }

    /// Unbinds `token` from `id` (its toast wasn't posted after all).
    pub fn forget_toast_token(&self, id: &str, token: &str) {
        let _ = self.take_toast_token(id, token);
    }

    /// Takes the live toast token of `id` when it is `token`: the token dies here, so it works
    /// once. `false` for any other token, and for a confirmation with none.
    fn take_toast_token(&self, id: &str, token: &str) -> bool {
        let mut tracked = self.tracked();
        let Some(t) = tracked.get_mut(id) else {
            return false;
        };
        if t.toast_token
            .as_deref()
            .is_some_and(|live| same_token(live, token))
        {
            t.toast_token = None;
            true
        } else {
            false
        }
    }

    /// Puts back a token [`Confirm::take_toast_token`] took, when the deny it carried could not
    /// be recorded (the database failed) and the confirmation is still pending.
    fn restore_toast_token(&self, id: &str, token: String) {
        if let Some(t) = self.tracked().get_mut(id)
            && t.toast_token.is_none()
        {
            t.toast_token = Some(token);
        }
    }

    fn now(&self) -> i64 {
        self.clock
            .utc_now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
    }

    fn lifetime_secs(&self) -> i64 {
        i64::try_from(self.lifetime.as_secs()).unwrap_or(i64::MAX)
    }

    fn tracked(&self) -> MutexGuard<'_, HashMap<String, Tracked>> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Knows `row` as pending; a toast token already bound to it stays.
    ///
    /// `true` when it wasn't known before. One that ended in this core (a list or a retry that
    /// read it before its answer landed) is never known again.
    fn track(&self, row: &ConfirmationRow) -> bool {
        let mut tracked = self.tracked();
        if lock(&self.ended).set.contains(&row.id) {
            return false;
        }
        let known = tracked.get(&row.id);
        let new = known.is_none();
        let toast_token = known.and_then(|t| t.toast_token.clone());
        tracked.insert(
            row.id.clone(),
            Tracked {
                workspace: row.workspace().to_string(),
                expires_utc: row.expires_utc,
                session_id: row.session_id.clone(),
                ui_made: row.caller_kind.starts_with("ui:"),
                toast_token,
            },
        );
        new
    }

    /// The ids of the pending confirmations this core knows of.
    pub fn tracked_ids(&self) -> HashSet<String> {
        self.tracked().keys().cloned().collect()
    }

    /// Forgets `id` as pending: it ended (its toast token dies with it), and the notification
    /// path is told.
    fn untrack(&self, id: &str) {
        {
            let mut tracked = self.tracked();
            lock(&self.ended).add(id);
            tracked.remove(id);
        }
        self.notify.ended(id);
    }

    /// The end of `id` couldn't be written: it is still pending, so a later list or retry may
    /// track it again (and its sweep or expiry then ends it).
    fn end_failed(&self, id: &str) {
        let _tracked = self.tracked();
        lock(&self.ended).forget(id);
    }

    /// Asks the notification path to reconcile its toasts with the pending confirmations
    /// (after a [`Confirm::load`] at start or of a workspace).
    pub fn reconcile_toasts(&self) {
        self.notify.reconcile();
    }

    /// A verified app's connection closed (after its cap confirmations were cancelled): when
    /// no app that can answer is left, the toasts are reconciled, so a confirmation whose
    /// toast was held back while the app was in front gets one (plan 4a clarification,
    /// 2026-10-25).
    pub fn after_app_closed(&self) {
        if !self.presence.any() {
            self.notify.reconcile();
        }
    }

    fn publish(&self, kind: Announce, row: &ConfirmationRow) {
        let confirmation = row.view();
        // One literal per kind, so the event registry's scan sees each (PDF-R4).
        let data = match kind {
            Announce::Pending => json!({"kind": "pending", "confirmation": confirmation}),
            Announce::Answered => json!({"kind": "answered", "confirmation": confirmation}),
            Announce::Expired => json!({"kind": "expired", "confirmation": confirmation}),
            Announce::Cancelled => json!({"kind": "cancelled", "confirmation": confirmation}),
        };
        self.events.publish(CONFIRMATIONS_TOPIC, data);
        if row.state != ConfState::Pending {
            for waiter in lock(&self.end_waiters).remove(&row.id).unwrap_or_default() {
                let _ = waiter.send(row.state);
            }
        }
    }

    /// Waits for the suite database's confirmation `id` to end, and gives the state it ended
    /// in: for an action taken on your answer itself, not on a retry (`core/drain`, ARCH-023).
    /// `None` when it can't be read or is unknown.
    pub async fn wait_end(&self, id: &str) -> Option<ConfState> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        lock(&self.end_waiters)
            .entry(id.to_string())
            .or_default()
            .push(tx);
        // It may have ended before the waiter was there.
        let ended = match store::get(self.suite_db(), id).await {
            Ok(Some(row)) if row.state != ConfState::Pending => Some(row.state),
            Ok(Some(_)) => return rx.await.ok(),
            Ok(None) | Err(_) => None,
        };
        lock(&self.end_waiters).remove(id);
        ended
    }

    /// The reporting route at the place of the workspace `id` (`"none"`: the core's own).
    fn placed(&self, workspace: &str) -> PlacedSink {
        let sink = self.events.diagnostics_sink();
        if workspace == NO_WORKSPACE {
            sink.at(PlaceComponent::Process, CORE_PROCESS)
        } else {
            sink.at(PlaceComponent::Workspace, workspace)
        }
    }

    /// The database of the workspace `id` (`"none"`: the suite one), if it is open.
    fn db_of(&self, workspace: &str) -> Option<Arc<StateDb>> {
        if workspace == NO_WORKSPACE {
            Some(self.states.suite_db())
        } else {
            self.states.workspace_db(workspace)
        }
    }

    /// The new row for `r`, pending or (with `state`) already answered.
    fn row_for(&self, r: ConfirmRequest, state: ConfState) -> ConfirmationRow {
        let now = self.now();
        let answered = state != ConfState::Pending;
        ConfirmationRow {
            id: self.ids.id("cf"),
            scope: r.scope,
            idem_key: r.idem_key,
            tool: r.tool,
            args_hash: r.args_hash,
            arguments: r.arguments,
            caller_kind: r.caller_kind,
            covers: ordered(r.covers),
            cap: r.cap.as_deref().map(cap_hits_json),
            state,
            confirmed_via: answered.then_some(ConfirmedVia::ClaudeCode),
            created_utc: now,
            expires_utc: now.saturating_add(self.lifetime_secs()),
            answered_utc: answered.then_some(now),
            cap_action: None,
            session_id: r.session_id,
            project: r.project,
            files: r.files,
            facts: r.facts,
            facts_sha256: r.facts_sha256,
        }
    }

    /// The pending confirmation of `r`'s call: the one its key has already (same arguments,
    /// not expired), else a new one, published as `pending`.
    ///
    /// # Errors
    /// The scope's database failed, or (for a workspace scope) is not open.
    pub async fn request(&self, r: ConfirmRequest) -> Result<PendingConfirmation, StateError> {
        let workspace = workspace_of(&r.scope).to_string();
        let db = self.db_of(&workspace).ok_or_else(|| {
            StateError::Io(format!("the state.db of workspace {workspace} is not open"))
        })?;
        let new = self.row_for(r, ConfState::Pending);
        let requested = store::request(&db, new, self.now()).await?;
        if let Some(ended) = &requested.ended {
            self.untrack(&ended.id);
            // `store::request` ends an earlier pending row only as expired or cancelled.
            let kind = if ended.state == ConfState::Expired {
                Announce::Expired
            } else {
                Announce::Cancelled
            };
            self.publish(kind, ended);
        }
        self.track(&requested.row);
        if requested.inserted {
            tracing::info!(
                confirmation = %requested.row.id,
                tool = %requested.row.tool,
                caller = %requested.row.caller_kind,
                "a call waits for your confirmation"
            );
            self.publish(Announce::Pending, &requested.row);
            self.notify.pending(&requested.row.view());
        }
        Ok(requested.row.pending())
    }

    /// What a retry of `idem` (in `db`), whose stored outcome is a `pending_confirmation`,
    /// gets: its key's newest confirmation decides. One that has expired is marked so now.
    ///
    /// # Errors
    /// The database failed.
    pub async fn on_replay(&self, db: &StateDb, idem: IdemRef<'_>) -> Result<Replay, StateError> {
        let Some(row) = store::latest(db, idem.scope, idem.key).await? else {
            return Ok(Replay::Expired);
        };
        if row.args_hash != idem.args_hash {
            return Ok(Replay::Expired);
        }
        Ok(match row.state {
            ConfState::Pending if row.expires_utc <= self.now() => {
                self.expire(db, &row.id).await?;
                Replay::Expired
            }
            // An app's question of an earlier core run, first seen now (another workspace):
            // its session ended with that run (re-check RL-1).
            ConfState::Pending if self.made_in_an_earlier_run(&row) => {
                self.cancel_earlier_run(db, &row).await?;
                Replay::Cancelled
            }
            ConfState::Pending => {
                // Known only now (a workspace opened after the start): its toast too.
                if self.track(&row) {
                    self.notify.pending(&row.view());
                }
                Replay::StillPending(row.pending())
            }
            // An approval holds until the confirmation's original `expires_at` (CORE-115); a
            // call not retried by then needs a fresh one, and the approval becomes `expired`. An
            // answer dated after now (the wall clock moved back) counts as expired too, so
            // moving the clock can never stretch an approval.
            ConfState::Approved
                if {
                    let (answered, now) = (row.answered_utc.unwrap_or(row.created_utc), self.now());
                    answered > now || row.expires_utc <= now
                } =>
            {
                if let Some(row) = store::expire_approval(db, &row.id).await? {
                    tracing::info!(confirmation = %row.id, "an approval expired before its call ran");
                    self.publish(Announce::Expired, &row);
                }
                Replay::Expired
            }
            ConfState::Approved => Replay::Run(Box::new(row)),
            ConfState::Denied => Replay::Denied,
            ConfState::Expired => Replay::Expired,
            ConfState::Cancelled => Replay::Cancelled,
        })
    }

    /// Ends the pending confirmation `id` in `db` as expired; publishes `expired` if this
    /// ended it.
    async fn expire(&self, db: &StateDb, id: &str) -> Result<(), StateError> {
        self.untrack(id);
        let ended = store::end(db, id, ConfState::Expired, None, None, None, None)
            .await
            .inspect_err(|_| self.end_failed(id))?;
        if let Some(row) = ended {
            tracing::info!(confirmation = %row.id, "a confirmation expired unanswered");
            self.publish(Announce::Expired, &row);
        }
        Ok(())
    }

    /// Records that Claude Code's own prompt confirmed `r`'s call (`mcp_confirmation =
    /// "claude_code"`): an `approved` row with `confirmed_via: claude_code`, in `db`.
    ///
    /// # Errors
    /// The database failed.
    pub async fn record_claude_code(
        &self,
        db: &StateDb,
        r: ConfirmRequest,
    ) -> Result<(), StateError> {
        let row = self.row_for(r, ConfState::Approved);
        store::insert_row(db, row.clone()).await?;
        self.publish(Announce::Answered, &row);
        Ok(())
    }

    /// Finds the confirmation `id` and its database: the one this core knows it in, else
    /// each writable database open now.
    async fn find(&self, id: &str) -> Result<Option<(Arc<StateDb>, ConfirmationRow)>, StateError> {
        let known = self.tracked().get(id).map(|t| t.workspace.clone());
        if let Some(db) = known.and_then(|ws| self.db_of(&ws))
            && let Some(row) = store::get(&db, id).await?
        {
            return Ok(Some((db, row)));
        }
        for (_, db) in self.states.writable_dbs() {
            if let Some(row) = store::get(&db, id).await? {
                return Ok(Some((db, row)));
            }
        }
        Ok(None)
    }

    /// Answers confirmation `p.confirmation_id` for `by`, a verified `ui:*` session that can
    /// answer ([`can_answer`]): the row after the answer, published as `answered` (after the
    /// `confirm.after_answer` fail point).
    ///
    /// An approval of a confirmation that covers a cap needs a cap action (module docs, "Cap
    /// answers"); `raise` changes the cap before the answer is recorded.
    ///
    /// With a `toast_token` it is a deny from a confirmation toast (module docs, "Toast
    /// tokens"): the token is checked, and taken, before anything about the confirmation, and
    /// every way the deny can't land is `confirm.unknown`; it is recorded `confirmed_via: app`
    /// like any app answer.
    ///
    /// # Errors
    /// `caller.not_allowed` for any other session; `confirm.unknown`; `confirm.expired` for one
    /// that expired or was cancelled; `confirm.already_answered`; `params.invalid` for a cap
    /// action on a confirmation that covers no cap, an approval of a cap without one, a
    /// `raise` without a valid `raise_to`, or a `toast_token` with an approval or a cap; the
    /// caps' errors for a `raise` (`caps.invalid`, the store's); `state.unavailable`.
    pub async fn answer(
        &self,
        by: &Session,
        mut p: ConfirmationAnswerParams,
    ) -> Result<ConfirmationRow, ErrorBody> {
        let Some(token) = p.toast_token.take() else {
            return self.answer_checked(by, p).await;
        };
        let trace_id = self.ids.id("t");
        let fail = |spec: &CodeSpec, message: String| ErrorBody::new(spec, message, &trace_id);
        let id = p.confirmation_id.clone();
        if !can_answer(by) {
            tracing::warn!(answered = true, caller = %by.caller, session = %by.id, "a toast deny from a session that can't answer; refused");
            return Err(fail(
                &codes::CALLER_NOT_ALLOWED,
                "Only the LILITH app can answer a confirmation.".into(),
            ));
        }
        if p.answer != Answer::Deny || p.cap.is_some() {
            return Err(fail(
                &codes::PARAMS_INVALID,
                "A toast's token only denies, and takes no cap action.".into(),
            ));
        }
        // The token is never logged: only the confirmation id.
        if !self.take_toast_token(&id, &token) {
            tracing::info!(confirmation = %id, "a toast deny whose token isn't live; refused");
            return Err(fail(
                &codes::CONFIRM_UNKNOWN,
                format!("This toast's Deny is no longer live for confirmation {id}."),
            ));
        }
        match self.answer_checked(by, p).await {
            Ok(row) => {
                tracing::info!(confirmation = %id, "a confirmation was denied from its toast");
                Ok(row)
            }
            Err(e) if e.code == codes::STATE_UNAVAILABLE.code => {
                self.restore_toast_token(&id, token);
                Err(e)
            }
            Err(e) if e.code == codes::CALLER_NOT_ALLOWED.code => Err(e),
            // Answered elsewhere or expired meanwhile: the window's codes aren't the toast's.
            Err(_) => Err(fail(
                &codes::CONFIRM_UNKNOWN,
                format!("This toast's Deny is no longer live for confirmation {id}."),
            )),
        }
    }

    /// [`Confirm::answer`] without a toast token.
    async fn answer_checked(
        &self,
        by: &Session,
        p: ConfirmationAnswerParams,
    ) -> Result<ConfirmationRow, ErrorBody> {
        let trace_id = self.ids.id("t");
        let fail = |spec: &CodeSpec, message: String| ErrorBody::new(spec, message, &trace_id);
        let state_error = |e: &StateError| {
            tracing::error!(answered = true, error = %e, "state.db failed while answering a confirmation");
            ErrorBody::new(
                &codes::STATE_UNAVAILABLE,
                "The core's state database is not available; answer again.",
                &trace_id,
            )
        };
        if !can_answer(by) {
            tracing::warn!(answered = true, caller = %by.caller, session = %by.id, "a confirmation answer from a session that can't answer; refused");
            return Err(fail(
                &codes::CALLER_NOT_ALLOWED,
                "Only the LILITH app can answer a confirmation.".into(),
            ));
        }
        let id = p.confirmation_id;
        let Some((db, row)) = self.find(&id).await.map_err(|e| state_error(&e))? else {
            return Err(fail(
                &codes::CONFIRM_UNKNOWN,
                format!("There is no confirmation {id}."),
            ));
        };
        if p.cap.is_some() && !row.covers.contains(&Cover::Cap) {
            return Err(fail(
                &codes::PARAMS_INVALID,
                format!("Confirmation {id} covers no cap, so it takes no cap action."),
            ));
        }
        let expired = || {
            fail(
                &codes::CONFIRM_EXPIRED,
                format!("Confirmation {id} expired before it was answered."),
            )
        };
        let ended = |row: &ConfirmationRow| match row.state {
            ConfState::Expired => expired(),
            // The same code, in words that don't say it ran out of time.
            ConfState::Cancelled => fail(
                &codes::CONFIRM_EXPIRED,
                format!("Confirmation {id} was cancelled before it was answered."),
            ),
            _ => fail(
                &codes::CONFIRM_ALREADY_ANSWERED,
                format!(
                    "Confirmation {id} was answered already ({}).",
                    row.state.wire()
                ),
            ),
        };
        if row.state != ConfState::Pending {
            return Err(ended(&row));
        }
        // Before anything changes: a raise must not land on a confirmation whose time is up.
        if row.expires_utc <= self.now() {
            self.expire(&db, &id).await.map_err(|e| state_error(&e))?;
            return Err(expired());
        }
        if p.answer == Answer::Approve && row.covers.contains(&Cover::Cap) {
            let Some(cap) = &p.cap else {
                return Err(fail(
                    &codes::PARAMS_INVALID,
                    format!(
                        "Confirmation {id} is about a cap: approve it with cap.action allow_once or raise, or deny it."
                    ),
                ));
            };
            if cap.action == CapAction::Raise {
                let raise = cap
                    .raise_to
                    .as_ref()
                    .and_then(raise_params)
                    .ok_or_else(|| {
                        fail(
                            &codes::PARAMS_INVALID,
                            format!(
                                "Raising a cap of confirmation {id} needs raise_to {{cap, amount}}, with cap monthly, per_call_max or provider:<id>."
                            ),
                        )
                    })?;
                let Some(caps) = self.caps() else {
                    return Err(fail(
                        &codes::CORE_BUG,
                        "The caps are not set up in this core. This is a bug in LILITH.".into(),
                    ));
                };
                caps.set(by, raise).await.map_err(|mut e| {
                    e.trace_id.clone_from(&trace_id);
                    e
                })?;
            }
        }
        let state = match p.answer {
            Answer::Approve => ConfState::Approved,
            Answer::Deny => ConfState::Denied,
        };
        let cap_action = p.cap.map(|c| c.action.wire().to_string());
        // Only while it has not expired: checked in the same statement as the answer.
        let now = self.now();
        let answered = store::end(
            &db,
            &id,
            state,
            Some(ConfirmedVia::App),
            Some(now),
            cap_action,
            Some(now),
        )
        .await
        .map_err(|e| state_error(&e))?;
        let Some(answered) = answered else {
            // Another answer, the expiry, or its time came first.
            let row = store::get(&db, &id)
                .await
                .map_err(|e| state_error(&e))?
                .unwrap_or(row);
            if row.state == ConfState::Pending {
                self.expire(&db, &id).await.map_err(|e| state_error(&e))?;
                return Err(expired());
            }
            return Err(ended(&row));
        };
        self.untrack(&id);
        tracing::info!(confirmation = %id, answer = answered.state.wire(), by = %by.caller, "a confirmation was answered");
        if let Err(e) = self.failpoints.hit(AFTER_ANSWER) {
            tracing::info!(error = %e, "fail point confirm.after_answer: the answered event is not published");
            return Ok(answered);
        }
        self.publish(Announce::Answered, &answered);
        Ok(answered)
    }

    /// At most `limit` confirmations of every writable database open now, newest first: the
    /// pending ones, or the history. Before the read, each database's due rows are ended:
    /// approvals whose call wasn't retried by their `expires_at` are marked expired, pending
    /// ones past their `expires_at` expire, and an app's question of an earlier core run is
    /// cancelled. So the read's LIMIT counts only rows the list keeps, and a page is never
    /// short of rows that are left (ARCH-025).
    ///
    /// # Errors
    /// `state.unavailable`.
    pub async fn list(
        &self,
        state: ListState,
        limit: u32,
    ) -> Result<Vec<ConfirmationRow>, ErrorBody> {
        let state_error = |e: &StateError| {
            tracing::error!(answered = true, error = %e, "state.db failed while listing confirmations");
            ErrorBody::new(
                &codes::STATE_UNAVAILABLE,
                "The core's state database is not available; list again.",
                self.ids.id("t"),
            )
        };
        let now = self.now();
        let mut rows = Vec::new();
        for (_, db) in self.states.writable_dbs() {
            // Approvals whose call wasn't retried by their `expires_at` (CORE-115).
            let expired = store::expire_unused_approvals(&db, now)
                .await
                .map_err(|e| state_error(&e))?;
            for row in &expired {
                tracing::info!(confirmation = %row.id, "an approval expired before its call ran");
                self.publish(Announce::Expired, row);
            }
            let due = store::pending_due(&db, now, self.started_utc)
                .await
                .map_err(|e| state_error(&e))?;
            for row in due {
                if row.expires_utc <= now {
                    self.expire(&db, &row.id)
                        .await
                        .map_err(|e| state_error(&e))?;
                } else if self.made_in_an_earlier_run(&row) {
                    // An app's question of an earlier core run, first seen now: it ends, and
                    // a history list shows it cancelled (re-check RL-1).
                    self.cancel_earlier_run(&db, &row)
                        .await
                        .map_err(|e| state_error(&e))?;
                }
            }
            let found = store::list(&db, state == ListState::Pending, limit)
                .await
                .map_err(|e| state_error(&e))?;
            for row in found {
                if row.state == ConfState::Pending {
                    self.track(&row);
                }
                rows.push(row);
            }
        }
        rows.sort_by_key(|r| std::cmp::Reverse(r.created_utc));
        rows.truncate(usize::try_from(limit).unwrap_or(usize::MAX));
        Ok(rows)
    }

    /// The confirmation `id`, with its whole arguments (`app/confirmation.get`).
    ///
    /// # Errors
    /// `confirm.unknown`; `state.unavailable`.
    pub async fn get(&self, id: &str) -> Result<ConfirmationRow, ErrorBody> {
        match self.find(id).await {
            Ok(Some((_, row))) => Ok(row),
            Ok(None) => Err(ErrorBody::new(
                &codes::CONFIRM_UNKNOWN,
                format!("There is no confirmation {id}."),
                self.ids.id("t"),
            )),
            Err(e) => {
                tracing::error!(answered = true, error = %e, "state.db failed while reading a confirmation");
                Err(ErrorBody::new(
                    &codes::STATE_UNAVAILABLE,
                    "The core's state database is not available; read it again.",
                    self.ids.id("t"),
                ))
            }
        }
    }

    /// Cancels the pending confirmations the `ui:*` session `session_id` made, whose
    /// connection closed (Appendix F): its cap confirmations, and an `EveryCaller` tool's
    /// (`asset.trash`, Task 10 review M5: an app's question ends with the app, so no approvable
    /// toast is left that would do nothing; reopen the app and ask again). Each is published as
    /// `cancelled`. An agent's safety confirmations stay: the agent retries with its token.
    pub async fn cancel_for_session(&self, session_id: &str) {
        let ids: Vec<(String, String)> = self
            .tracked()
            .iter()
            .filter(|(_, t)| t.session_id == session_id && t.ui_made)
            .map(|(id, t)| (id.clone(), t.workspace.clone()))
            .collect();
        for (id, workspace) in ids {
            self.untrack(&id);
            let Some(db) = self.db_of(&workspace) else {
                continue;
            };
            match store::end(&db, &id, ConfState::Cancelled, None, None, None, None).await {
                Ok(Some(row)) => {
                    tracing::info!(confirmation = %id, "an app's confirmation is cancelled: its app closed");
                    self.publish(Announce::Cancelled, &row);
                    self.placed(&workspace).passed(
                        &codes::CORE_UPKEEP_FAILED,
                        Op::of("confirm.cancel_for_session"),
                    );
                }
                Ok(None) => self.placed(&workspace).passed(
                    &codes::CORE_UPKEEP_FAILED,
                    Op::of("confirm.cancel_for_session"),
                ),
                Err(e) => {
                    self.end_failed(&id);
                    tracing::warn!(confirmation = %id, error = %e, "an app's confirmation could not be cancelled");
                    let diagnostics = self.placed(&workspace);
                    diagnostics.report(
                        &codes::CORE_UPKEEP_FAILED, Op::of("confirm.cancel_for_session"),
                        &format!("A confirmation of an app that closed could not be marked as cancelled; it is marked when a retry or a list finds it: {e}"),
                        serde_json::json!({"confirmation": id}),
                    );
                }
            }
        }
    }

    /// Marks the pending confirmations this core knows of whose time has passed as expired. A
    /// workspace's failure is reported only when it is its first since a sweep marked every
    /// due one of that workspace.
    pub async fn sweep(&self) {
        let now = self.now();
        let due: Vec<(String, String)> = self
            .tracked()
            .iter()
            .filter(|(_, t)| t.expires_utc <= now)
            .map(|(id, t)| (id.clone(), t.workspace.clone()))
            .collect();
        let mut marked = HashSet::new();
        // Each workspace's first failure of this sweep: the confirmation and the error.
        let mut failed: HashMap<String, (String, String)> = HashMap::new();
        for (id, workspace) in due {
            match self.db_of(&workspace) {
                Some(db) => match self.expire(&db, &id).await {
                    Ok(()) => {
                        marked.insert(workspace);
                    }
                    Err(e) => {
                        tracing::debug!(confirmation = %id, error = %e, "an expired confirmation could not be marked");
                        failed.entry(workspace).or_insert((id, e.to_string()));
                    }
                },
                // Its workspace closed: the row is marked when a retry or a list finds it.
                None => self.untrack(&id),
            }
        }
        for workspace in marked.iter().filter(|w| !failed.contains_key(*w)) {
            self.placed(workspace)
                .passed(&codes::CORE_UPKEEP_FAILED, Op::of("confirm.sweep_expired"));
        }
        let report = {
            let mut failing = lock(&self.sweep_failing);
            let failed_in: HashSet<String> = failed.keys().cloned().collect();
            let (report, next) =
                sweep_transition(&failing, &marked, &failed_in, &|w| self.db_of(w).is_some());
            *failing = next;
            report
        };
        for workspace in report {
            let Some((id, e)) = failed.remove(&workspace) else {
                continue;
            };
            tracing::warn!(confirmation = %id, error = %e, "an expired confirmation could not be marked");
            let diagnostics = self.placed(&workspace);
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED, Op::of("confirm.sweep_expired"),
                &format!("A confirmation whose time passed could not be marked as expired; it is marked when a retry or a list finds it: {e}"),
                serde_json::json!({"confirmation": id}),
            );
        }
    }

    /// Learns the pending confirmations of `db` (the suite database, or an open workspace's),
    /// as a core does at start: an agent's survive a restart (the agent retries with its
    /// token); an app's made in an earlier core run are cancelled ([`Confirm::made_in_an_earlier_run`]);
    /// a `core/drain` or `diagnostics.fix` of an earlier run is ended as expired (approving it
    /// would do nothing: its waiter ended with that run; ARCH-023, QA-112).
    /// Returns how many stay pending.
    ///
    /// # Errors
    /// The database failed.
    pub async fn load(&self, db: &StateDb) -> Result<usize, StateError> {
        let rows = store::pending(db).await?;
        let mut kept = 0;
        for row in &rows {
            if self.made_in_an_earlier_run(row) {
                self.cancel_earlier_run(db, row).await?;
                continue;
            }
            if [lil_protocol::method::DRAIN, "diagnostics.fix"].contains(&row.tool.as_str())
                && row.created_utc < self.started_utc
                && !self.tracked().contains_key(&row.id)
            {
                self.expire(db, &row.id).await?;
                continue;
            }
            self.track(row);
            kept += 1;
        }
        Ok(kept)
    }

    /// Whether `row` is a pending confirmation a `ui:*` session made before this core started
    /// (a cap prompt, an `EveryCaller` question): that session ended with the earlier core run,
    /// so nothing will end the question but its expiry (audit L-3, re-check RL-1). Decided by
    /// the row's creation time against this core's start, so a question an app makes while
    /// this core starts is never taken for one; and never for a row this core tracks, which it
    /// made itself (a wall clock moved back after the start makes this run's rows look older,
    /// re-check 2 RL2-1). `load`, `list` and a retry all decide through this.
    fn made_in_an_earlier_run(&self, row: &ConfirmationRow) -> bool {
        row.state == ConfState::Pending
            && row.caller_kind.starts_with("ui:")
            && row.created_utc < self.started_utc
            && !self.tracked().contains_key(&row.id)
    }

    /// Cancels `row` of `db`, an app's question of an earlier core run, as its app's exit
    /// would have; published `cancelled` if this ended it. Returns the ended row.
    async fn cancel_earlier_run(
        &self,
        db: &StateDb,
        row: &ConfirmationRow,
    ) -> Result<Option<ConfirmationRow>, StateError> {
        self.untrack(&row.id);
        let ended = store::end(db, &row.id, ConfState::Cancelled, None, None, None, None).await?;
        lock(&self.ended).add(&row.id);
        if let Some(ended) = &ended {
            tracing::info!(confirmation = %row.id, "an app's confirmation of an earlier core run is cancelled");
            self.publish(Announce::Cancelled, ended);
        }
        Ok(ended)
    }

    /// `tools` (of `reg`) as `caller` sees them in `tools/list`: with
    /// [`McpConfirmation::ClaudeCode`] an `mcp` session's `destructive` and `exec` tools carry
    /// `annotations["_meta"]["anthropic/requiresUserInteraction"] = true`, except the
    /// `EveryCaller` ones, whose confirmation is always the core's dialog (P4b-R33: Claude
    /// Code's prompt can't show their facts, so marking them would ask twice); otherwise no
    /// tool carries it (ruling P3-R10: the core's confirmation is the only prompt).
    pub fn annotate(
        &self,
        caller: &CallerKind,
        tools: Vec<ToolDescriptor>,
        reg: &Registry,
    ) -> Vec<ToolDescriptor> {
        let mark = *caller == CallerKind::Mcp && self.mcp == McpConfirmation::ClaudeCode;
        tools
            .into_iter()
            .map(|mut d| {
                let every_caller = reg.meta(&d.name).confirm_policy == ConfirmPolicy::EveryCaller;
                let meta = d
                    .annotations
                    .get_mut("_meta")
                    .and_then(Value::as_object_mut);
                if mark
                    && !every_caller
                    && matches!(d.effect, EffectClass::Destructive | EffectClass::Exec)
                {
                    match meta {
                        Some(meta) => {
                            meta.insert(REQUIRES_USER_INTERACTION.into(), Value::Bool(true));
                        }
                        None => {
                            d.annotations
                                .insert("_meta".into(), json!({ REQUIRES_USER_INTERACTION: true }));
                        }
                    }
                } else if let Some(meta) = meta {
                    meta.shift_remove(REQUIRES_USER_INTERACTION);
                }
                d
            })
            .collect()
    }
}

impl IdleBlocker for Confirm {
    fn name(&self) -> &'static str {
        "confirmations"
    }

    /// A confirmation this core knows of is pending and not yet expired (ARCH-020).
    fn busy(&self) -> bool {
        let now = self.now();
        self.tracked().values().any(|t| t.expires_utc > now)
    }

    /// A pending confirmation survives the restart, so it never holds a drain.
    fn holds_drain(&self) -> bool {
        false
    }
}

impl Confirm {
    /// [`IdleBlocker::busy`].
    pub fn busy(&self) -> bool {
        IdleBlocker::busy(self)
    }
}

/// Whether two toast tokens are equal, in time that doesn't depend on where they differ.
fn same_token(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// `confirm` before `cap`, each once.
fn ordered(covers: Vec<Cover>) -> Vec<Cover> {
    [Cover::Confirm, Cover::Cap]
        .into_iter()
        .filter(|c| covers.contains(c))
        .collect()
}

/// The `app/caps.set` change a cap answer's `raise_to` stands for, or `None` for a cap name
/// that isn't `monthly`, `per_call_max` or `provider:<id>`.
fn raise_params(to: &RaiseTo) -> Option<CapsSetParams> {
    let amount = Some(Some(to.amount.clone()));
    Some(match to.cap.as_str() {
        "monthly" => CapsSetParams {
            monthly: amount,
            ..CapsSetParams::default()
        },
        "per_call_max" => CapsSetParams {
            per_call_max: amount,
            ..CapsSetParams::default()
        },
        other => {
            let provider = other.strip_prefix("provider:").filter(|p| !p.is_empty())?;
            CapsSetParams {
                provider_monthly: Some(
                    [(provider.to_string(), Some(to.amount.clone()))]
                        .into_iter()
                        .collect(),
                ),
                ..CapsSetParams::default()
            }
        }
    })
}

/// One expiry sweep's step of the per-workspace failure latch: given the workspaces whose
/// sweep is `failing` (failed and hasn't since succeeded), those where this sweep `marked` a
/// due confirmation, and those where it `failed` to mark one, returns the workspaces whose
/// failure is reported now (the ones not already failing, sorted) and the new failing set. A
/// workspace leaves the set when this sweep marked one of its confirmations and none failed,
/// or when it is no longer `open` (it closed, so its confirmations are no longer swept).
fn sweep_transition(
    failing: &HashSet<String>,
    marked: &HashSet<String>,
    failed: &HashSet<String>,
    open: &dyn Fn(&str) -> bool,
) -> (Vec<String>, HashSet<String>) {
    let mut report: Vec<String> = failed.difference(failing).cloned().collect();
    report.sort();
    let next = failing
        .union(failed)
        .filter(|w| (failed.contains(*w) || !marked.contains(*w)) && open(w))
        .cloned()
        .collect();
    (report, next)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `Confirm` over a fresh suite database, and the env it lives in. The fields drop in
    /// order: the `Confirm`, which holds `state.db` open, before the env removes its folder.
    struct Fixture {
        confirm: Arc<Confirm>,
        env: lil_testkit::TestEnv,
    }

    impl std::ops::Deref for Fixture {
        type Target = Arc<Confirm>;

        fn deref(&self) -> &Arc<Confirm> {
            &self.confirm
        }
    }

    fn confirm() -> Fixture {
        let env = lil_testkit::TestEnv::new();
        let states = Arc::new(
            StateRegistry::open(&env.env, Arc::new(|what: &str| panic!("fatal: {what}"))).unwrap(),
        );
        let clock: Arc<dyn Clock> = lil_testkit::FakeClock::new();
        let confirm = Confirm::new(
            states,
            Arc::new(EventBus::new(clock.clone())),
            clock,
            Arc::new(lil_testkit::SeqIds::new()),
            UiPresence::new(),
            Arc::new(NoNotificationPath),
            Duration::from_secs(1800),
            McpConfirmation::Core,
            FailPoints::none(),
        );
        Fixture { confirm, env }
    }

    /// A test over the fixture leaves nothing of its folder: the `Confirm`, which holds the
    /// suite's `state.db` open, goes before the env removes the folder.
    #[test] // spec: QA-040
    fn a_test_over_the_fixture_leaves_no_folder_behind() {
        let root = {
            let c = confirm();
            assert!(c.track(&row("cf_1")));
            c.env.root().to_path_buf()
        };
        assert!(!root.exists(), "{} was left behind", root.display());
    }

    /// ARCH-025 (the pending list's pages): the expired rows are ended before the rows are
    /// read, so the read's LIMIT counts only rows the list keeps, and the pages, read as
    /// `app/confirmations.list` reads them, reach every row that is left. 102 pending rows, the
    /// newest just expired, pages of 100: 101 rows, each once.
    #[tokio::test] // spec: ARCH-025, CORE-115
    async fn every_pending_row_left_after_an_expiry_is_reached_through_the_cursor() {
        let confirm = confirm();
        let now = confirm.now();
        let db = confirm.states.writable_dbs()[0].1.clone();
        let mut want = Vec::new();
        for n in 0..102_i64 {
            let row = ConfirmationRow {
                id: format!("cf_{n:016x}"),
                scope: "agent:test|none".into(),
                idem_key: format!("k{n}"),
                tool: "x.exec".into(),
                args_hash: "ab".repeat(32),
                arguments: json!({}),
                caller_kind: "agent:test".into(),
                covers: vec![Cover::Confirm],
                cap: None,
                state: ConfState::Pending,
                confirmed_via: None,
                // Row 0 the newest; it expired just now.
                created_utc: now - 1 - n,
                expires_utc: if n == 0 { now } else { now + 1800 },
                answered_utc: None,
                cap_action: None,
                session_id: "s1".into(),
                project: None,
                files: None,
                facts: None,
                facts_sha256: None,
            };
            if n > 0 {
                want.push(row.id.clone());
            }
            store::insert_row(&db, row).await.unwrap();
        }
        let (limit, mut skip, mut seen) = (100_u32, 0_u32, Vec::new());
        loop {
            let rows = confirm
                .list(ListState::Pending, skip + limit + 1)
                .await
                .unwrap();
            let page = crate::rpc::confirmations_page(&rows, skip, limit);
            seen.extend(
                page.confirmations
                    .iter()
                    .map(|c| c.row().unwrap().id.clone()),
            );
            let Some(cursor) = page.next_cursor else {
                break;
            };
            skip = cursor.parse().unwrap();
        }
        seen.sort();
        want.sort();
        assert_eq!(seen, want);
        let gone = store::get(&db, "cf_0000000000000000")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(gone.state, ConfState::Expired);
    }

    /// Ruling P4b-R33 (and the single prompt of P3-R10): under `mcp_confirmation =
    /// "claude_code"` an `mcp` session's `tools/list` marks its `destructive` tools but not one
    /// that asks every caller, and that tool's call still gets the core's own
    /// `pending_confirmation`, with nothing recorded as Claude Code's answer.
    #[tokio::test] // spec: CORE-112, CORE-157, ARCH-054
    async fn every_caller_tools_use_the_core_dialog_in_claude_code_mode() {
        use crate::tools::{Dispatcher, PipelineHooks, TestGates, core_registry};
        use lil_protocol::{Outcome, ToolCallParams};
        let env = lil_testkit::TestEnv::new();
        let states = Arc::new(
            StateRegistry::open(&env.env, Arc::new(|what: &str| panic!("fatal: {what}"))).unwrap(),
        );
        let clock: Arc<dyn Clock> = lil_testkit::FakeClock::new();
        let ids: Arc<dyn IdSource> = Arc::new(lil_testkit::SeqIds::new());
        let events = Arc::new(EventBus::new(clock.clone()));
        let probe: Arc<dyn lil_platform::fs::Probe> = Arc::new(lil_platform::fs::SystemProbe);
        let hub = crate::workspace::WorkspaceHub::new(
            env.env.clone(),
            states.clone(),
            events.clone(),
            clock.clone(),
            ids.clone(),
            FailPoints::none(),
            probe.clone(),
            crate::watch::WatchConfig::default(),
        );
        let gates = Arc::new(TestGates::new());
        gates.set_facts(Ok(Some(ConfirmFacts::Trash(
            lil_protocol::app::TrashFacts {
                dependents: vec!["sketchbook/b".into(), "sketchbook/a".into()],
                dependents_total: 0,
                versions: vec!["1.0.0".into()],
                ..lil_protocol::app::TrashFacts::default()
            },
        ))));
        let reg = core_registry(
            true,
            &gates,
            &states,
            &hub,
            &env.env,
            &probe,
            Arc::default(),
            &crate::tools::AssetServices::unwired(),
        );
        let confirm = Confirm::new(
            states.clone(),
            events.clone(),
            clock.clone(),
            ids.clone(),
            UiPresence::new(),
            Arc::new(NoNotificationPath),
            Duration::from_secs(1800),
            McpConfirmation::ClaudeCode,
            FailPoints::none(),
        );
        let dispatcher = Dispatcher::new(
            reg,
            PipelineHooks {
                confirm: AgentConfirm::new(confirm.clone()),
                ..PipelineHooks::plan2()
            },
            states,
            events,
            hub,
            ids,
            clock.clone(),
            crate::lifecycle::Lifecycle::new(clock, crate::lifecycle::IDLE_EXIT_AFTER),
        );
        let reg = dispatcher.registry();
        let listed = confirm.annotate(&CallerKind::Mcp, reg.list_for(&CallerKind::Mcp), reg);
        let marked = |name: &str| {
            let d = listed.iter().find(|d| d.name == name).unwrap();
            d.annotations
                .get("_meta")
                .and_then(|m| m.get(REQUIRES_USER_INTERACTION))
                == Some(&json!(true))
        };
        assert!(
            marked("test.destructive"),
            "an agents-only destructive tool"
        );
        assert!(!marked("test.ask_everyone"), "an every-caller tool");

        confirm.presence().opened();
        let mcp = Arc::new(Session {
            id: "s_mcp".into(),
            caller: CallerKind::Mcp,
            non_interactive: false,
            workspace: None,
            capabilities: Vec::new(),
            client_pid: 1,
            profile_id: None,
        });
        let call = |name: &str, key: &str| ToolCallParams {
            name: name.into(),
            arguments: json!({"asset_id": "a"}).as_object().unwrap().clone(),
            idempotency_key: Some(key.into()),
            trace_id: None,
        };
        let out = dispatcher
            .call(mcp.clone(), call("test.ask_everyone", "k1"))
            .await;
        let Outcome::PendingConfirmation(p) = out else {
            panic!("expected pending_confirmation, got {out:?}");
        };
        let pending = confirm.list(ListState::Pending, 10).await.unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].id, p.confirmation_id);
        assert_eq!(pending[0].confirmed_via, None, "not Claude Code's answer");
        let facts = pending[0].view().facts.unwrap();
        let facts = facts.trash().unwrap();
        assert_eq!(facts.dependents, ["sketchbook/a", "sketchbook/b"]);
        assert_eq!(facts.dependents_total, 2);
        assert!(
            confirm
                .list(ListState::History, 10)
                .await
                .unwrap()
                .is_empty()
        );
    }

    fn row(id: &str) -> ConfirmationRow {
        ConfirmationRow {
            id: id.into(),
            scope: "cli|none".into(),
            idem_key: "k".into(),
            tool: "test.destructive".into(),
            args_hash: "h".into(),
            arguments: json!({}),
            caller_kind: "cli".into(),
            covers: vec![Cover::Confirm],
            cap: None,
            state: ConfState::Pending,
            confirmed_via: None,
            created_utc: 0,
            expires_utc: i64::MAX,
            answered_utc: None,
            cap_action: None,
            session_id: "s".into(),
            project: None,
            files: None,
            facts: None,
            facts_sha256: None,
        }
    }

    /// A toast token works once even while its confirmation is still pending (two denies
    /// racing), a wrong or another confirmation's token never, and a token a failed deny took
    /// is put back (P4a-R9).
    #[test] // spec: APP-022, ARCH-053
    fn a_toast_token_is_taken_once_and_restored_after_a_failed_deny() {
        let c = confirm();
        c.track(&row("cf_1"));
        c.track(&row("cf_2"));
        assert!(c.bind_toast_token("cf_1", "a".repeat(32)));
        assert!(c.bind_toast_token("cf_2", "b".repeat(32)));
        assert!(
            !c.bind_toast_token("cf_gone", "c".repeat(32)),
            "not pending"
        );
        assert!(!c.take_toast_token("cf_1", &"b".repeat(32)), "another's");
        assert!(!c.take_toast_token("cf_1", &"x".repeat(32)), "a wrong one");
        assert!(c.take_toast_token("cf_1", &"a".repeat(32)));
        assert!(!c.take_toast_token("cf_1", &"a".repeat(32)), "once");
        // A re-track (a retry, a list) keeps a live token.
        c.track(&row("cf_2"));
        c.restore_toast_token("cf_1", "a".repeat(32));
        assert!(c.take_toast_token("cf_1", &"a".repeat(32)), "restored");
        // The end kills it, and a read that raced the end never tracks it again.
        c.untrack("cf_2");
        assert!(!c.take_toast_token("cf_2", &"b".repeat(32)));
        assert!(!c.track(&row("cf_2")), "ended");
        assert!(!c.tracked_ids().contains("cf_2"));
        assert!(c.track(&row("cf_3")), "new");
        assert!(!c.track(&row("cf_3")), "known");
        // An end that couldn't be written leaves it trackable again.
        c.untrack("cf_3");
        c.end_failed("cf_3");
        assert!(c.track(&row("cf_3")), "still pending");
        assert!(same_token("ab", "ab") && !same_token("ab", "ac") && !same_token("ab", "abc"));
    }

    /// The expiry sweep's latch is kept per workspace: one workspace that keeps failing
    /// doesn't hide another's first failure, and a clean sweep that marked something lets a
    /// workspace report again.
    #[test] // spec: QA-106
    fn the_sweep_reports_each_workspaces_first_failure_after_a_success() {
        let set =
            |ws: &[&str]| -> HashSet<String> { ws.iter().map(|w| (*w).to_string()).collect() };
        let none = set(&[]);
        let all_open = |_: &str| true;
        let failing = none.clone();

        // A fails twice: reported the first time only.
        let (report, failing) = sweep_transition(&failing, &none, &set(&["A"]), &all_open);
        assert_eq!(report, ["A"]);
        let (report, failing) = sweep_transition(&failing, &none, &set(&["A"]), &all_open);
        assert!(report.is_empty(), "{report:?}");

        // B then fails while A still does: B is reported, A isn't again.
        let (report, failing) = sweep_transition(&failing, &none, &set(&["A", "B"]), &all_open);
        assert_eq!(report, ["B"]);
        assert_eq!(failing, set(&["A", "B"]));

        // A has a clean sweep that marked something: it leaves the set; B stays.
        let (report, failing) = sweep_transition(&failing, &set(&["A"]), &none, &all_open);
        assert!(report.is_empty(), "{report:?}");
        assert_eq!(failing, set(&["B"]));

        // A sweep that marked one of B's but failed another keeps B in the set.
        let (_, failing) = sweep_transition(&failing, &set(&["B"]), &set(&["B"]), &all_open);
        assert_eq!(failing, set(&["B"]));

        // A fails again: reported again.
        let (report, failing) = sweep_transition(&failing, &none, &set(&["A"]), &all_open);
        assert_eq!(report, ["A"]);
        assert_eq!(failing, set(&["A", "B"]));

        // B closes while failing: the next sweep drops it, and A stays.
        let (report, failing) = sweep_transition(&failing, &none, &none, &|w| w != "B");
        assert!(report.is_empty(), "{report:?}");
        assert_eq!(failing, set(&["A"]));
    }
}
