//! Agent safety confirmations (ARCH-020, ARCH-052–055, CORE-109–115, APP-044–046, APP-051,
//! QA-016; Appendix F "Confirmations", "`app/*` methods"): who is asked, who can answer, what a
//! retry with the token gets, and the `tools/list` marker of `mcp_confirmation`.
//!
//! Most tests build the dispatcher and [`Confirm`] directly with the fake clock and ids
//! (QA-031): an app "connects" by [`UiPresence::opened`]. The router's part (only a verified
//! `ui:*` connection answers, the capability gate, events, a restart) runs over the pipe of an
//! in-process core with the `ui:test` app. Wall-clock durations are failure deadlines only.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use lil_core::confirm::{
    AgentConfirm, Confirm, ConfirmRequest, ListState, McpConfirmation, NoNotificationPath,
    UiPresence,
};
use lil_core::identity::TrustedDirs;
use lil_core::lifecycle::{DrainReason, Lifecycle};
use lil_core::session::Session;
use lil_core::state::StateRegistry;
use lil_core::tools::{
    ConfirmPolicy, Dispatcher, PipelineHooks, TestGates, Tool, core_registry, typed_tool,
};
use lil_core::{CoreConfig, CoreThread, start_in_thread};
use lil_platform::{Clock, IdSource};
use lil_protocol::app::{
    Answer, ConfirmFacts, ConfirmationAnswerParams, Touch, TouchAccess, TrashFacts,
};
use lil_protocol::{CallerKind, Cover, EffectClass, Outcome, ToolCallParams, ToolOutput};
use lil_testkit::{FakeClock, RawPipe, SeqIds, TestApp, TestEnv, ensure_built};
use serde_json::{Value, json};

/// Failure deadline for anything the test waits on.
const DEADLINE: Duration = Duration::from_secs(30);
/// The lifetime of a confirmation (Appendix F).
const LIFETIME: Duration = Duration::from_secs(30 * 60);

// ---------------------------------------------------------------------------------------------
// The dispatcher and `Confirm`, built directly.
// ---------------------------------------------------------------------------------------------

struct Fx {
    confirm: Arc<Confirm>,
    clock: Arc<FakeClock>,
    /// `test.ask_everyone`'s facts are what the test sets here.
    gates: Arc<TestGates>,
    dispatcher: Dispatcher,
    /// Last: the dispatcher holds the suite `state.db`, which must close before the folder goes.
    env: TestEnv,
}

/// An `exec` tool that counts its runs.
fn exec_tool() -> Arc<dyn Tool> {
    #[derive(serde::Deserialize, schemars::JsonSchema)]
    #[serde(deny_unknown_fields)]
    struct NoArgs {}
    #[derive(serde::Serialize, schemars::JsonSchema)]
    struct Ran {
        runs: u64,
    }
    let runs = Arc::new(AtomicU64::new(0));
    typed_tool(
        "x.exec",
        "An exec test tool that counts its runs.",
        EffectClass::Exec,
        "test",
        move |_ctx, _args: NoArgs| {
            let runs = runs.fetch_add(1, Ordering::SeqCst) + 1;
            Box::pin(async move { Ok((Ran { runs }, format!("run {runs}"))) })
        },
    )
}

fn fixture(mcp: McpConfirmation) -> Fx {
    let env = TestEnv::new();
    let states = Arc::new(
        StateRegistry::open(
            &env.env,
            Arc::new(|what: &str| panic!("unexpected fatal report: {what}")),
        )
        .expect("the suite state.db"),
    );
    let clock = FakeClock::new();
    let dyn_clock: Arc<dyn Clock> = clock.clone();
    let events = Arc::new(lil_core::events::EventBus::new(dyn_clock.clone()));
    let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new());
    let probe: Arc<dyn lil_platform::fs::Probe> = Arc::new(lil_platform::fs::SystemProbe);
    let hub = lil_core::workspace::WorkspaceHub::new(
        env.env.clone(),
        states.clone(),
        events.clone(),
        dyn_clock.clone(),
        ids.clone(),
        lil_core::store::FailPoints::none(),
        probe.clone(),
        lil_core::watch::WatchConfig::default(),
    );
    let gates = Arc::new(TestGates::new());
    let mut reg = core_registry(
        true,
        &gates,
        &states,
        &hub,
        &env.env,
        &probe,
        Arc::default(),
        &lil_core::tools::AssetServices::unwired(),
    );
    reg.register(exec_tool());
    let confirm = Confirm::new(
        states.clone(),
        events.clone(),
        dyn_clock.clone(),
        ids.clone(),
        UiPresence::new(),
        Arc::new(NoNotificationPath),
        LIFETIME,
        mcp,
        lil_core::store::FailPoints::none(),
    );
    let hooks = PipelineHooks {
        confirm: AgentConfirm::new(confirm.clone()),
        ..PipelineHooks::plan2()
    };
    let lifecycle = Lifecycle::new(dyn_clock.clone(), lil_core::lifecycle::IDLE_EXIT_AFTER);
    let dispatcher = Dispatcher::new(
        reg,
        hooks,
        states.clone(),
        events,
        hub,
        ids,
        dyn_clock,
        lifecycle,
    );
    Fx {
        confirm,
        clock,
        gates,
        dispatcher,
        env,
    }
}

const ALL_CAPABILITIES: &[&str] = lil_protocol::CAPABILITIES;

fn session(caller: CallerKind, id: &str, non_interactive: bool) -> Arc<Session> {
    Arc::new(Session {
        id: id.into(),
        caller,
        non_interactive,
        workspace: None,
        capabilities: ALL_CAPABILITIES.iter().map(|c| (*c).to_string()).collect(),
        client_pid: 1,
        profile_id: None,
    })
}

fn cli() -> Arc<Session> {
    session(CallerKind::Cli, "s_cli", false)
}

fn app() -> Arc<Session> {
    session(CallerKind::Ui("test".into()), "s_app", false)
}

fn params(name: &str, args: Value, key: Option<&str>) -> ToolCallParams {
    let Value::Object(arguments) = args else {
        panic!("arguments must be an object");
    };
    ToolCallParams {
        name: name.into(),
        arguments,
        idempotency_key: key.map(str::to_string),
        trace_id: None,
    }
}

impl Fx {
    async fn call(
        &self,
        s: &Arc<Session>,
        name: &str,
        args: Value,
        key: &str,
    ) -> Outcome<ToolOutput> {
        self.dispatcher
            .call(s.clone(), params(name, args, Some(key)))
            .await
    }

    async fn answer(&self, id: &str, answer: Answer) -> lil_core::confirm::ConfirmationRow {
        self.confirm
            .answer(
                &app(),
                ConfirmationAnswerParams {
                    confirmation_id: id.into(),
                    answer,
                    toast_token: None,
                    cap: None,
                },
            )
            .await
            .unwrap_or_else(|e| panic!("the answer was refused: {e:?}"))
    }

    /// How often `test.destructive` has run, by running it once more as you (your own
    /// destructive call runs at once): the count before that run.
    async fn destructive_runs(&self) -> u64 {
        let out = self
            .call(&app(), "test.destructive", json!({}), &next_key())
            .await;
        ok(&out)["count"].as_u64().unwrap() - 1
    }

    async fn history(&self) -> Vec<lil_core::confirm::ConfirmationRow> {
        self.confirm.list(ListState::History, 500).await.unwrap()
    }

    async fn pending(&self) -> Vec<lil_core::confirm::ConfirmationRow> {
        self.confirm.list(ListState::Pending, 500).await.unwrap()
    }
}

fn next_key() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("k-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

fn code(outcome: &Outcome<ToolOutput>) -> String {
    match outcome {
        Outcome::Error { error } => error.code.clone(),
        other => panic!("expected an error, got {other:?}"),
    }
}

fn ok(outcome: &Outcome<ToolOutput>) -> Value {
    match outcome {
        Outcome::Ok(out) => out.structured.clone(),
        other => panic!("expected ok, got {other:?}"),
    }
}

fn pending(outcome: &Outcome<ToolOutput>) -> lil_protocol::PendingConfirmation {
    match outcome {
        Outcome::PendingConfirmation(p) => p.clone(),
        other => panic!("expected pending_confirmation, got {other:?}"),
    }
}

#[tokio::test] // spec: ARCH-052, ARCH-055, APP-051, QA-016, CORE-017, CORE-113
async fn agent_destructive_or_exec_is_pending_when_an_app_is_connected_else_unavailable() {
    let fx = fixture(McpConfirmation::Core);
    let agents = [CallerKind::Cli, CallerKind::Mcp, CallerKind::Assistant];
    for tool in ["test.destructive", "x.exec"] {
        for caller in &agents {
            let s = session(caller.clone(), "s_agent", false);
            let out = fx.call(&s, tool, json!({}), &next_key()).await;
            assert_eq!(code(&out), "confirm.unavailable", "{caller} {tool}");
        }
    }
    assert!(fx.history().await.is_empty(), "nothing was asked");

    fx.confirm.presence().opened();
    for tool in ["test.destructive", "x.exec"] {
        for caller in &agents {
            let s = session(caller.clone(), "s_agent", false);
            let key = next_key();
            let p = pending(&fx.call(&s, tool, json!({}), &key).await);
            assert!(p.confirmation_id.starts_with("cf_"), "{p:?}");
            assert_eq!(p.retry_token, key);
            assert_eq!(p.covers, [Cover::Confirm]);
            assert!(!p.expires_at.is_empty());
        }
    }
    assert_eq!(fx.pending().await.len(), 6);
    assert_eq!(fx.destructive_runs().await, 0, "nothing ran");
    // The app closing makes them unanswerable again.
    fx.confirm.presence().closed();
    let out = fx
        .call(&cli(), "test.destructive", json!({}), &next_key())
        .await;
    assert_eq!(code(&out), "confirm.unavailable");
}

#[tokio::test] // spec: CORE-109, ARCH-052
async fn own_actions_never_ask() {
    let fx = fixture(McpConfirmation::Core);
    for _ in 0..2 {
        let out = fx.call(&app(), "x.exec", json!({}), &next_key()).await;
        ok(&out);
    }
    fx.confirm.presence().opened();
    assert_eq!(fx.destructive_runs().await, 0);
    assert_eq!(fx.destructive_runs().await, 1);
    assert!(fx.pending().await.is_empty() && fx.history().await.is_empty());
    // An agent's write never asks either.
    let out = fx
        .call(&cli(), "test.write", json!({"label": "w"}), &next_key())
        .await;
    ok(&out);
}

/// `test.ask_everyone`'s arguments: its touch is `projects/harbor/assets/crane/`.
fn ask_args() -> Value {
    json!({"project": "harbor", "asset_id": "crane"})
}

/// Facts with `n` dependents `sketchbook/dep_00`… (sorted as given) and two versions.
fn facts_with(n: usize) -> TrashFacts {
    TrashFacts {
        dependents: (0..n).map(|i| format!("sketchbook/dep_{i:02}")).collect(),
        dependents_total: 0,
        versions: vec!["1.0.0".into(), "1.1.0".into()],
        ..TrashFacts::default()
    }
}

/// `asset.trash`'s shape of `facts` (the test tool's facts are that shape).
fn trash(facts: ConfirmFacts) -> TrashFacts {
    match facts {
        ConfirmFacts::Trash(facts) => facts,
        other => panic!("not trash facts: {other:?}"),
    }
}

/// The pending confirmation `id`, as the app lists it.
async fn pending_view(fx: &Fx, id: &str) -> lil_protocol::app::ConfirmationView {
    fx.pending()
        .await
        .into_iter()
        .find(|r| r.id == id)
        .unwrap_or_else(|| panic!("{id} is not pending"))
        .view()
}

/// CORE-157 (P4b-R9, P4b-R33): a tool whose policy is `EveryCaller` asks your own app's call
/// too, in the shared dialog, and agents' calls as any destructive tool's; once you approve,
/// the retry runs it once. Other tools still never ask the app.
#[tokio::test] // spec: CORE-157, ARCH-052, CORE-109, APP-044
async fn an_every_caller_tool_asks_the_app_too() {
    let fx = fixture(McpConfirmation::Core);
    // While nothing can answer it, the app's own call fails closed like an agent's.
    let out = fx
        .call(&app(), "test.ask_everyone", ask_args(), &next_key())
        .await;
    assert_eq!(code(&out), "confirm.unavailable");
    fx.confirm.presence().opened();
    let k = next_key();
    let p = pending(&fx.call(&app(), "test.ask_everyone", ask_args(), &k).await);
    assert_eq!(p.covers, [Cover::Confirm]);
    assert_eq!(p.retry_token, k);
    assert_eq!(
        pending_view(&fx, &p.confirmation_id).await.caller_kind,
        "ui:test"
    );
    for caller in [CallerKind::Cli, CallerKind::Mcp, CallerKind::Assistant] {
        let s = session(caller.clone(), "s_agent", false);
        pending(
            &fx.call(&s, "test.ask_everyone", ask_args(), &next_key())
                .await,
        );
    }
    // Still pending: the same confirmation, and nothing ran.
    let again = pending(&fx.call(&app(), "test.ask_everyone", ask_args(), &k).await);
    assert_eq!(again, p);
    fx.answer(&p.confirmation_id, Answer::Approve).await;
    let ran = fx.call(&app(), "test.ask_everyone", ask_args(), &k).await;
    assert_eq!(ok(&ran)["count"], 1, "{ran:?}");
    let replay = fx.call(&app(), "test.ask_everyone", ask_args(), &k).await;
    assert_eq!(ok(&replay)["count"], 1, "it runs once");
    // Every other tool is as before: your destructive call runs at once.
    assert_eq!(fx.destructive_runs().await, 0);
    assert_eq!(fx.pending().await.len(), 3, "the agents' three");
}

/// A retry with your approval whose facts are what you saw runs the call once; the facts you
/// saw show 50 of the 60 dependents and count all 60 (P4b-R33).
#[tokio::test] // spec: CORE-157, CORE-091, APP-115
async fn a_retry_with_the_same_facts_runs_once() {
    let fx = fixture(McpConfirmation::Core);
    fx.confirm.presence().opened();
    // Given out of order: the core sorts them before hashing and showing.
    let mut facts = facts_with(60);
    facts.dependents.reverse();
    facts.dependents_total = 7;
    fx.gates.set_facts(Ok(Some(facts.into())));
    let k = next_key();
    let p = pending(&fx.call(&app(), "test.ask_everyone", ask_args(), &k).await);
    let shown = pending_view(&fx, &p.confirmation_id)
        .await
        .facts
        .map(trash)
        .unwrap();
    assert_eq!(shown.dependents.len(), 50);
    assert_eq!(shown.dependents, facts_with(50).dependents);
    assert_eq!(
        shown.dependents_total, 60,
        "the core's count, not the tool's"
    );
    assert_eq!(shown.versions, ["1.0.0", "1.1.0"]);
    fx.answer(&p.confirmation_id, Answer::Approve).await;
    let ran = fx.call(&app(), "test.ask_everyone", ask_args(), &k).await;
    assert_eq!(ok(&ran)["count"], 1, "{ran:?}");
    let replay = fx.call(&app(), "test.ask_everyone", ask_args(), &k).await;
    assert_eq!(ok(&replay)["count"], 1, "it runs once");
    let history = fx.history().await;
    assert_eq!(history.len(), 1, "no second confirmation");
    assert_eq!(history[0].facts.clone().map(trash).as_ref(), Some(&shown));
    assert_eq!(history[0].facts_sha256.as_ref().map(String::len), Some(64));
}

/// P4b-R9: the approved retry recomputes the facts, and a different hash makes a new
/// confirmation instead of running: when a shown dependent changed, and when only one beyond
/// the 50 shown did (the shown facts are then the same, the hash isn't).
#[tokio::test] // spec: CORE-157, CORE-091
async fn a_retry_with_changed_facts_asks_again() {
    let fx = fixture(McpConfirmation::Core);
    fx.confirm.presence().opened();
    let mut facts = facts_with(60);
    fx.gates.set_facts(Ok(Some(facts.clone().into())));
    let k = next_key();
    let first = pending(&fx.call(&app(), "test.ask_everyone", ask_args(), &k).await);
    fx.answer(&first.confirmation_id, Answer::Approve).await;

    // A shown dependent changed.
    facts.dependents[3] = "sketchbook/dep_03x".into();
    fx.gates.set_facts(Ok(Some(facts.clone().into())));
    let second = pending(&fx.call(&app(), "test.ask_everyone", ask_args(), &k).await);
    assert_ne!(second.confirmation_id, first.confirmation_id);
    assert_eq!(second.retry_token, k);
    let shown = pending_view(&fx, &second.confirmation_id)
        .await
        .facts
        .map(trash)
        .unwrap();
    assert_eq!(shown.dependents[3], "sketchbook/dep_03x");
    fx.answer(&second.confirmation_id, Answer::Approve).await;

    // Only the 55th changed: the 50 shown are the same, the hash is not.
    facts.dependents[54] = "sketchbook/dep_54x".into();
    fx.gates.set_facts(Ok(Some(facts.clone().into())));
    let third = pending(&fx.call(&app(), "test.ask_everyone", ask_args(), &k).await);
    assert_ne!(third.confirmation_id, second.confirmation_id);
    let shown_now = pending_view(&fx, &third.confirmation_id)
        .await
        .facts
        .map(trash)
        .unwrap();
    assert_eq!(shown_now, shown, "what the card shows didn't change");
    let rows = fx.history().await;
    let hash_of = |id: &str| {
        rows.iter()
            .find(|r| r.id == id)
            .and_then(|r| r.facts_sha256.clone())
            .unwrap()
    };
    assert_ne!(
        hash_of(&second.confirmation_id),
        hash_of(&first.confirmation_id)
    );
    let third_row = fx
        .pending()
        .await
        .into_iter()
        .find(|r| r.id == third.confirmation_id)
        .unwrap();
    assert_ne!(
        third_row.facts_sha256.unwrap(),
        hash_of(&second.confirmation_id)
    );

    // Nothing ran; once you approve what is there now, it runs once.
    fx.answer(&third.confirmation_id, Answer::Approve).await;
    let ran = fx.call(&app(), "test.ask_everyone", ask_args(), &k).await;
    assert_eq!(ok(&ran)["count"], 1, "{ran:?}");
}

/// P4b-R9 (review I1): facts that appear after a confirmation whose tool had none ask again at
/// the approved retry: "none" is facts too, and its hash is stored.
#[tokio::test] // spec: CORE-157, CORE-091
async fn a_retry_whose_facts_appear_asks_again() {
    let fx = fixture(McpConfirmation::Core);
    fx.confirm.presence().opened();
    fx.gates.set_facts(Ok(None));
    let k = next_key();
    let first = pending(&fx.call(&app(), "test.ask_everyone", ask_args(), &k).await);
    assert_eq!(pending_view(&fx, &first.confirmation_id).await.facts, None);
    fx.answer(&first.confirmation_id, Answer::Approve).await;
    fx.gates.set_facts(Ok(Some(facts_with(3).into())));
    let second = pending(&fx.call(&app(), "test.ask_everyone", ask_args(), &k).await);
    assert_ne!(second.confirmation_id, first.confirmation_id);
    let shown = pending_view(&fx, &second.confirmation_id)
        .await
        .facts
        .map(trash)
        .unwrap();
    assert_eq!(shown.dependents_total, 3);
    fx.answer(&second.confirmation_id, Answer::Approve).await;
    let ran = fx.call(&app(), "test.ask_everyone", ask_args(), &k).await;
    assert_eq!(ok(&ran)["count"], 1, "{ran:?}");
}

/// The reverse of the above: facts that vanish after the confirmation ask again too.
#[tokio::test] // spec: CORE-157, CORE-091
async fn a_retry_whose_facts_vanish_asks_again() {
    let fx = fixture(McpConfirmation::Core);
    fx.confirm.presence().opened();
    fx.gates.set_facts(Ok(Some(facts_with(3).into())));
    let k = next_key();
    let first = pending(&fx.call(&app(), "test.ask_everyone", ask_args(), &k).await);
    fx.answer(&first.confirmation_id, Answer::Approve).await;
    fx.gates.set_facts(Ok(None));
    let second = pending(&fx.call(&app(), "test.ask_everyone", ask_args(), &k).await);
    assert_ne!(second.confirmation_id, first.confirmation_id);
    assert_eq!(pending_view(&fx, &second.confirmation_id).await.facts, None);
    fx.answer(&second.confirmation_id, Answer::Approve).await;
    let ran = fx.call(&app(), "test.ask_everyone", ask_args(), &k).await;
    assert_eq!(ok(&ran)["count"], 1, "{ran:?}");
}

/// Review M1: the hash covers `versions` sorted (Appendix H: "the full sorted dependents list
/// and versions"), so the same versions in another order don't ask again; the card keeps the
/// tool's order.
#[tokio::test] // spec: CORE-157, CORE-091
async fn a_retry_with_reordered_versions_runs_once() {
    let fx = fixture(McpConfirmation::Core);
    fx.confirm.presence().opened();
    let mut facts = facts_with(2);
    facts.versions = vec!["1.1.0".into(), "1.0.0".into(), "2.0.0".into()];
    fx.gates.set_facts(Ok(Some(facts.clone().into())));
    let k = next_key();
    let p = pending(&fx.call(&app(), "test.ask_everyone", ask_args(), &k).await);
    let shown = pending_view(&fx, &p.confirmation_id)
        .await
        .facts
        .map(trash)
        .unwrap();
    assert_eq!(
        shown.versions,
        ["1.1.0", "1.0.0", "2.0.0"],
        "the tool's order"
    );
    fx.answer(&p.confirmation_id, Answer::Approve).await;
    facts.versions.reverse();
    fx.gates.set_facts(Ok(Some(facts.into())));
    let ran = fx.call(&app(), "test.ask_everyone", ask_args(), &k).await;
    assert_eq!(ok(&ran)["count"], 1, "{ran:?}");
}

/// Review M3: the cap-only prompt after an approved call (`ConfirmStage::cap_needed`) reads the
/// facts again; when they differ from the approval's hash, it covers the safety confirmation as
/// well as the cap, so approving the cap alone can't let unconfirmed facts through. Driven at
/// the stage, since no gate changes the facts between the dispatcher's two reads.
#[tokio::test] // spec: CORE-157, CORE-091, APP-045
async fn a_cap_prompt_after_changed_facts_covers_confirm_too() {
    use lil_core::tools::{
        CapHit, ConfirmDecision, ConfirmInput, ConfirmStage, Estimate, IdemRef, seal_facts,
    };
    use lil_schema::money::Money;
    let fx = fixture(McpConfirmation::Core);
    fx.confirm.presence().opened();
    let stage = AgentConfirm::new(fx.confirm.clone());
    let reg = fx.dispatcher.registry();
    let d = reg.get("test.ask_everyone").unwrap().descriptor().clone();
    let (args, s) = (ask_args(), app());
    let hits = vec![CapHit {
        cap: "monthly".into(),
        limit: Money::parse_decimal("10").unwrap(),
        settled: Money::ZERO,
        held: Money::parse_decimal("9").unwrap(),
        estimate: Money::parse_decimal("2").unwrap(),
        currency: "USD".into(),
        rate: None,
        set_again: false,
    }];
    let seen = seal_facts(Some(facts_with(2).into())).sha256;
    let input = |key: &'static str| ConfirmInput {
        session: &s,
        descriptor: &d,
        estimate: &Estimate::Zero,
        args: &args,
        idem: Some(IdemRef {
            scope: "ui:test|none",
            key,
            args_hash: "h",
        }),
        workspace: None,
        project: None,
        retry: false,
        always_confirm: false,
        meta: reg.meta("test.ask_everyone"),
        approved_facts_sha256: Some(&seen),
    };
    let covers = |decision: ConfirmDecision| match decision {
        ConfirmDecision::Pending(p) => p.covers,
        other => panic!("expected pending, got {other:?}"),
    };
    // The facts are the approved ones: the cap only.
    fx.gates.set_facts(Ok(Some(facts_with(2).into())));
    let same = stage.cap_needed(input("k-same"), hits.clone()).await;
    assert_eq!(covers(same), [Cover::Cap]);
    // They changed after the approved retry compared them: the safety confirmation too.
    fx.gates.set_facts(Ok(Some(facts_with(3).into())));
    let changed = stage.cap_needed(input("k-changed"), hits.clone()).await;
    assert_eq!(covers(changed), [Cover::Confirm, Cover::Cap]);
    let row = fx
        .pending()
        .await
        .into_iter()
        .find(|r| r.idem_key == "k-changed")
        .unwrap();
    assert_eq!(row.facts.map(trash).unwrap().dependents_total, 3);
    // Facts that vanished count as changed as well.
    fx.gates.set_facts(Ok(None));
    let vanished = stage.cap_needed(input("k-vanished"), hits).await;
    assert_eq!(covers(vanished), [Cover::Confirm, Cover::Cap]);
}

/// P4b-R9: a facts function that fails refuses the call with its error before anything is
/// asked, and so does one that fails at the approved retry (nothing runs).
#[tokio::test] // spec: CORE-157
async fn a_facts_error_refuses_before_asking() {
    let fx = fixture(McpConfirmation::Core);
    fx.confirm.presence().opened();
    fx.gates.set_facts(Err("the index isn't ready".into()));
    let out = fx
        .call(&app(), "test.ask_everyone", ask_args(), &next_key())
        .await;
    assert_eq!(code(&out), "state.unavailable", "{out:?}");
    assert!(fx.pending().await.is_empty() && fx.history().await.is_empty());

    fx.gates.set_facts(Ok(Some(facts_with(2).into())));
    let k = next_key();
    let p = pending(&fx.call(&app(), "test.ask_everyone", ask_args(), &k).await);
    fx.answer(&p.confirmation_id, Answer::Approve).await;
    fx.gates.set_facts(Err("the index isn't ready".into()));
    let out = fx.call(&app(), "test.ask_everyone", ask_args(), &k).await;
    assert_eq!(code(&out), "state.unavailable", "{out:?}");
    // The key was released: a call with it now is a new call, which asks again.
    fx.gates.set_facts(Ok(Some(facts_with(2).into())));
    let again = pending(&fx.call(&app(), "test.ask_everyone", ask_args(), &k).await);
    assert_ne!(again.confirmation_id, p.confirmation_id);
}

/// APP-115 (Appendix H "Confirmations"): a confirmation lists the paths the call touches,
/// filled from the tool's declaration and the call's arguments.
#[tokio::test] // spec: APP-115, CORE-157
async fn confirmation_view_lists_declared_files() {
    let fx = fixture(McpConfirmation::Core);
    fx.confirm.presence().opened();
    let p = pending(
        &fx.call(&app(), "test.ask_everyone", ask_args(), &next_key())
            .await,
    );
    let view = pending_view(&fx, &p.confirmation_id).await;
    assert_eq!(
        view.files,
        Some(vec![Touch {
            path: "projects/harbor/assets/crane/".into(),
            access: TouchAccess::Delete,
        }])
    );
    let wire = serde_json::to_value(&view).unwrap();
    assert_eq!(
        wire["files"],
        json!([{"path": "projects/harbor/assets/crane/", "access": "delete"}])
    );
    assert_eq!(
        wire["arguments"],
        ask_args(),
        "the arguments are still there"
    );
    // No facts set: none on the card.
    assert!(wire.get("facts").is_none(), "{wire}");
    // Without a `project` argument or a call project (no workspace), the touch can't be filled:
    // no files, and the card shows the arguments.
    let q = pending(
        &fx.call(
            &app(),
            "test.ask_everyone",
            json!({"asset_id": "crane"}),
            &next_key(),
        )
        .await,
    );
    assert_eq!(pending_view(&fx, &q.confirmation_id).await.files, None);
}

/// APP-115 (plan 4a clarification): a tool that declares no touches gets no `files`, and its
/// card shows the arguments.
#[tokio::test] // spec: APP-115
async fn a_tool_without_a_declaration_has_no_files() {
    let fx = fixture(McpConfirmation::Core);
    fx.confirm.presence().opened();
    let p = pending(
        &fx.call(
            &cli(),
            "test.destructive",
            json!({"cost": "0"}),
            &next_key(),
        )
        .await,
    );
    let view = pending_view(&fx, &p.confirmation_id).await;
    assert_eq!(view.files, None);
    assert_eq!(view.facts, None);
    let wire = serde_json::to_value(&view).unwrap();
    assert!(
        wire.get("files").is_none() && wire.get("facts").is_none(),
        "{wire}"
    );
    assert_eq!(wire["arguments"], json!({"cost": "0"}));
}

#[tokio::test] // spec: QA-016, ARCH-055, APP-051, CORE-113
async fn non_interactive_never_gets_pending() {
    let fx = fixture(McpConfirmation::Core);
    fx.confirm.presence().opened();
    for caller in [CallerKind::Cli, CallerKind::Mcp] {
        let s = session(caller, "s_script", true);
        let out = fx
            .call(&s, "test.destructive", json!({}), &next_key())
            .await;
        assert_eq!(code(&out), "confirm.unavailable");
    }
    assert!(fx.pending().await.is_empty());
    assert!(fx.history().await.is_empty());
    assert_eq!(fx.destructive_runs().await, 0);

    // I2: a non-interactive retry of an interactive call's pending token gets the error too,
    // and the key stays for the interactive retry.
    let k = next_key();
    let p = pending(&fx.call(&cli(), "test.destructive", json!({}), &k).await);
    let script = session(CallerKind::Cli, "s_script", true);
    let out = fx.call(&script, "test.destructive", json!({}), &k).await;
    assert_eq!(code(&out), "confirm.unavailable");
    let again = pending(&fx.call(&cli(), "test.destructive", json!({}), &k).await);
    assert_eq!(again, p, "the key was kept");
    // Once you approved it, the call is yours to let run, from wherever it is retried.
    fx.answer(&p.confirmation_id, Answer::Approve).await;
    let ran = fx.call(&script, "test.destructive", json!({}), &k).await;
    assert_eq!(ok(&ran)["count"], 2, "after the probe above");
}

#[tokio::test] // spec: CORE-111
async fn confirm_true_argument_is_never_accepted() {
    let fx = fixture(McpConfirmation::Core);
    fx.confirm.presence().opened();
    for tool in ["test.destructive", "x.exec"] {
        let out = fx
            .call(&cli(), tool, json!({"confirm": true}), &next_key())
            .await;
        assert_eq!(code(&out), "params.invalid", "{tool}");
    }
    // And on the wire: `confirm` is no field of `tools/call` nor of an answer.
    let forged = json!({
        "name": "test.destructive", "arguments": {}, "idempotency_key": "k", "confirm": true
    });
    assert!(serde_json::from_value::<ToolCallParams>(forged).is_err());
    assert!(
        serde_json::from_value::<ConfirmationAnswerParams>(
            json!({"confirmation_id": "cf_1", "answer": "approve", "confirm": true})
        )
        .is_err()
    );
    assert_eq!(fx.destructive_runs().await, 0);
}

#[tokio::test] // spec: ARCH-053, APP-044, CORE-111
async fn only_a_verified_ui_session_can_answer_directly() {
    let fx = fixture(McpConfirmation::Core);
    fx.confirm.presence().opened();
    let p = pending(
        &fx.call(&cli(), "test.destructive", json!({}), &next_key())
            .await,
    );
    let ask = |answer| ConfirmationAnswerParams {
        confirmation_id: p.confirmation_id.clone(),
        answer,
        toast_token: None,
        cap: None,
    };
    // Agents never answer, and an app whose hello shared no confirmation capability can't.
    let mut lacking = (*app()).clone();
    lacking.capabilities = vec!["events.v1".into(), "tools.v1".into()];
    for by in [
        cli(),
        session(CallerKind::Mcp, "s_mcp", false),
        session(CallerKind::Assistant, "s_engine", false),
        Arc::new(lacking),
    ] {
        let e = fx
            .confirm
            .answer(&by, ask(Answer::Approve))
            .await
            .unwrap_err();
        assert_eq!(e.code, "caller.not_allowed", "{}", by.caller);
    }
    assert_eq!(fx.pending().await.len(), 1, "still pending");
    let e = fx
        .confirm
        .answer(
            &app(),
            ConfirmationAnswerParams {
                confirmation_id: "cf_ffffffffffffffff".into(),
                answer: Answer::Approve,
                toast_token: None,
                cap: None,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(e.code, "confirm.unknown");
    let cap = fx
        .confirm
        .answer(
            &app(),
            ConfirmationAnswerParams {
                toast_token: None,
                cap: Some(lil_protocol::app::CapAnswer {
                    action: lil_protocol::app::CapAction::AllowOnce,
                    raise_to: None,
                }),
                ..ask(Answer::Approve)
            },
        )
        .await
        .unwrap_err();
    assert_eq!(
        cap.code, "params.invalid",
        "a confirm-only prompt takes no cap action"
    );
    fx.answer(&p.confirmation_id, Answer::Approve).await;
    let again = fx
        .confirm
        .answer(&app(), ask(Answer::Deny))
        .await
        .unwrap_err();
    assert_eq!(again.code, "confirm.already_answered");
}

#[tokio::test] // spec: APP-046, CORE-111
async fn answers_record_confirmed_via_and_show_in_history() {
    let fx = fixture(McpConfirmation::Core);
    fx.confirm.presence().opened();
    let args = json!({"cost": "1"});
    let yes = pending(
        &fx.call(&cli(), "test.destructive", args.clone(), &next_key())
            .await,
    );
    fx.clock.advance(Duration::from_secs(5));
    let no = pending(&fx.call(&cli(), "x.exec", json!({}), &next_key()).await);
    fx.answer(&yes.confirmation_id, Answer::Approve).await;
    fx.answer(&no.confirmation_id, Answer::Deny).await;
    assert!(fx.pending().await.is_empty());
    let history = fx.history().await;
    assert_eq!(history.len(), 2, "{history:?}");
    // Newest first.
    let (denied, approved) = (&history[0], &history[1]);
    assert_eq!(approved.id, yes.confirmation_id);
    assert_eq!(approved.state.wire(), "approved");
    assert_eq!(denied.state.wire(), "denied");
    for row in [approved, denied] {
        let view = row.view();
        assert_eq!(view.confirmed_via.as_deref(), Some("app"), "{view:?}");
        assert_eq!(view.caller_kind, "cli");
        assert!(view.answered.is_some(), "{view:?}");
        assert_eq!(view.covers, [Cover::Confirm]);
    }
    assert_eq!(approved.tool, "test.destructive");
    assert_eq!(approved.arguments, args, "the arguments you saw");
    assert_eq!(denied.tool, "x.exec");
}

#[tokio::test] // spec: CORE-115, CORE-091
async fn deny_and_expiry_return_their_codes_and_release_the_key() {
    let fx = fixture(McpConfirmation::Core);
    fx.confirm.presence().opened();
    let k = next_key();
    let first = pending(&fx.call(&cli(), "test.destructive", json!({}), &k).await);
    // A retry before the answer: the same pending confirmation.
    let same = pending(&fx.call(&cli(), "test.destructive", json!({}), &k).await);
    assert_eq!(same, first);
    fx.answer(&first.confirmation_id, Answer::Deny).await;
    let denied = fx.call(&cli(), "test.destructive", json!({}), &k).await;
    assert_eq!(code(&denied), "confirm.denied");
    // The key was released: the same key asks again, with a new confirmation.
    let second = pending(&fx.call(&cli(), "test.destructive", json!({}), &k).await);
    assert_ne!(second.confirmation_id, first.confirmation_id);

    // 30 minutes later it has expired.
    fx.clock.advance(LIFETIME);
    let expired = fx.call(&cli(), "test.destructive", json!({}), &k).await;
    assert_eq!(code(&expired), "confirm.expired");
    let third = pending(&fx.call(&cli(), "test.destructive", json!({}), &k).await);
    assert_ne!(third.confirmation_id, second.confirmation_id);
    // Answering an expired one is too late, and the retry gets confirm.expired.
    fx.clock.advance(LIFETIME + Duration::from_secs(1));
    let late = fx
        .confirm
        .answer(
            &app(),
            ConfirmationAnswerParams {
                confirmation_id: third.confirmation_id.clone(),
                answer: Answer::Approve,
                toast_token: None,
                cap: None,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(late.code, "confirm.expired");
    let expired = fx.call(&cli(), "test.destructive", json!({}), &k).await;
    assert_eq!(code(&expired), "confirm.expired");
    let states: Vec<&str> = fx.history().await.iter().map(|r| r.state.wire()).collect();
    assert_eq!(states, ["expired", "expired", "denied"]);
    assert_eq!(fx.destructive_runs().await, 0, "nothing ran");
}

/// An approval holds until the confirmation's original `expires_at`, not for a lifetime from
/// its answer: a call not retried by then gets `confirm.expired`, and the confirmation becomes
/// `expired`, marked by the retry or by a list of the history, whichever comes first. An
/// approval whose call ran stays `approved`.
#[tokio::test] // spec: CORE-115, CORE-091
async fn an_approval_expires_at_its_original_expires_at() {
    let fx = fixture(McpConfirmation::Core);
    fx.confirm.presence().opened();
    let state_of = |history: &[lil_core::confirm::ConfirmationRow], id: &str| -> String {
        history
            .iter()
            .find(|r| r.id == id)
            .map(|r| r.state.wire().to_string())
            .unwrap_or_else(|| panic!("no {id} in the history"))
    };
    // Retried before its expires_at: the call runs.
    let k = next_key();
    let p = pending(&fx.call(&cli(), "test.destructive", json!({}), &k).await);
    fx.clock.advance(LIFETIME - Duration::from_secs(2));
    fx.answer(&p.confirmation_id, Answer::Approve).await;
    fx.clock.advance(Duration::from_secs(1));
    let ran = fx.call(&cli(), "test.destructive", json!({}), &k).await;
    assert_eq!(ok(&ran)["count"], 1, "{ran:?}");

    // Approved a second before its expires_at, retried at it: expired, though only just
    // answered.
    let k2 = next_key();
    let q = pending(&fx.call(&cli(), "test.destructive", json!({}), &k2).await);
    fx.clock.advance(LIFETIME - Duration::from_secs(1));
    fx.answer(&q.confirmation_id, Answer::Approve).await;
    fx.clock.advance(Duration::from_secs(1));
    let expired = fx.call(&cli(), "test.destructive", json!({}), &k2).await;
    assert_eq!(code(&expired), "confirm.expired");
    assert_eq!(state_of(&fx.history().await, &q.confirmation_id), "expired");
    let fresh = pending(&fx.call(&cli(), "test.destructive", json!({}), &k2).await);
    assert_ne!(
        fresh.confirmation_id, q.confirmation_id,
        "a fresh confirmation"
    );

    // Approved and never retried: the history shows it expired once its time has passed.
    let k3 = next_key();
    let r = pending(&fx.call(&cli(), "test.destructive", json!({}), &k3).await);
    fx.answer(&r.confirmation_id, Answer::Approve).await;
    assert_eq!(
        state_of(&fx.history().await, &r.confirmation_id),
        "approved"
    );
    fx.clock.advance(LIFETIME);
    let history = fx.history().await;
    assert_eq!(state_of(&history, &r.confirmation_id), "expired");
    // The one whose call ran stays approved.
    assert_eq!(state_of(&history, &p.confirmation_id), "approved");
    let late = fx.call(&cli(), "test.destructive", json!({}), &k3).await;
    assert_eq!(code(&late), "confirm.expired");
    assert_eq!(
        fx.destructive_runs().await,
        1,
        "only the call retried in time ran"
    );
}

/// N1: moving the wall clock back never stretches an approval: an answer dated after now
/// counts as expired.
#[tokio::test] // spec: CORE-115, CORE-012
async fn a_clock_moved_back_expires_an_approval() {
    let fx = fixture(McpConfirmation::Core);
    fx.confirm.presence().opened();
    let k = next_key();
    let p = pending(&fx.call(&cli(), "test.destructive", json!({}), &k).await);
    fx.answer(&p.confirmation_id, Answer::Approve).await;
    fx.clock.shift_utc(-3 * 3600);
    let out = fx.call(&cli(), "test.destructive", json!({}), &k).await;
    assert_eq!(code(&out), "confirm.expired");
    assert_eq!(fx.destructive_runs().await, 0, "it never ran");
}

/// M6: answered, expired and cancelled confirmations go with the idempotency rows after 30
/// days; pending and recent ones stay.
#[tokio::test] // spec: CORE-016, APP-046
async fn old_confirmations_are_pruned() {
    let fx = fixture(McpConfirmation::Core);
    fx.confirm.presence().opened();
    let old = pending(&fx.call(&cli(), "x.exec", json!({}), &next_key()).await);
    fx.answer(&old.confirmation_id, Answer::Deny).await;
    fx.clock.advance(Duration::from_secs(29 * 24 * 3600));
    let recent = pending(&fx.call(&cli(), "x.exec", json!({}), &next_key()).await);
    fx.answer(&recent.confirmation_id, Answer::Deny).await;
    fx.clock.advance(Duration::from_secs(2 * 24 * 3600));
    // Any call with a key runs the prune.
    let waiting = pending(&fx.call(&cli(), "x.exec", json!({}), &next_key()).await);
    let history: Vec<String> = fx.history().await.into_iter().map(|r| r.id).collect();
    assert_eq!(history, [recent.confirmation_id]);
    let pending_now: Vec<String> = fx.pending().await.into_iter().map(|r| r.id).collect();
    assert_eq!(pending_now, [waiting.confirmation_id]);
}

/// M5, M2: in a workspace (the usual case) the confirmation lives in the workspace's
/// `state.db`, and the approval is for the call's resolved project: one that now resolves to
/// another project asks again.
#[tokio::test] // spec: ARCH-099, ARCH-088, CORE-091
async fn workspace_confirmations_live_there_and_bind_the_project() {
    let fx = fixture(McpConfirmation::Core);
    let folder = fx.env.make_workspace("ws");
    fx.env.register_workspace(&folder, true);
    fx.dispatcher.hub().refresh_default();
    let canonical = std::fs::canonicalize(&folder).unwrap();
    let text = canonical.to_string_lossy().into_owned();
    let ws = lil_core::workspace::WorkspaceRef {
        id: lil_platform::Env::workspace_hash(&canonical),
        path: std::path::PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text)),
    };
    let agent = Arc::new(Session {
        workspace: Some(ws.clone()),
        ..(*cli()).clone()
    });
    fx.confirm.presence().opened();
    let k = next_key();
    let p = pending(&fx.call(&agent, "test.destructive", json!({}), &k).await);
    let listed = fx.pending().await;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].scope, format!("cli|{}", ws.id));
    // A workspace without projects: its default project (CORE-182).
    assert_eq!(listed[0].project.as_deref(), Some("gallery"));
    assert!(fx.confirm.busy());
    let suite_rows: i64 = rusqlite::Connection::open_with_flags(
        fx.env.env.suite_state_db(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap()
    .query_row("SELECT count(*) FROM confirmations", [], |r| r.get(0))
    .unwrap();
    assert_eq!(suite_rows, 0, "not in the suite state.db");
    fx.answer(&p.confirmation_id, Answer::Approve).await;

    // The call would now run in another project: the approval doesn't cover it.
    fx.dispatcher.active_projects().set(&agent.id, "other");
    let q = pending(&fx.call(&agent, "test.destructive", json!({}), &k).await);
    assert_ne!(q.confirmation_id, p.confirmation_id);
    let listed = fx.pending().await;
    assert_eq!(listed[0].project.as_deref(), Some("other"));
    fx.answer(&q.confirmation_id, Answer::Approve).await;
    let ran = fx.call(&agent, "test.destructive", json!({}), &k).await;
    assert_eq!(ok(&ran)["count"], 1);
    let replay = fx.call(&agent, "test.destructive", json!({}), &k).await;
    assert_eq!(ok(&replay)["count"], 1, "once");
    assert!(!fx.confirm.busy());
}

#[tokio::test] // spec: CORE-016, CORE-091, ARCH-053
async fn retry_with_other_arguments_is_a_conflict() {
    let fx = fixture(McpConfirmation::Core);
    fx.confirm.presence().opened();
    let k = next_key();
    let p = pending(&fx.call(&cli(), "test.destructive", json!({}), &k).await);
    let other = fx
        .call(&cli(), "test.destructive", json!({"cost": "1"}), &k)
        .await;
    assert_eq!(code(&other), "idempotency.conflict");
    fx.answer(&p.confirmation_id, Answer::Approve).await;
    let other = fx
        .call(&cli(), "test.destructive", json!({"cost": "1"}), &k)
        .await;
    assert_eq!(
        code(&other),
        "idempotency.conflict",
        "approval is for what you saw"
    );
    let ran = fx.call(&cli(), "test.destructive", json!({}), &k).await;
    assert_eq!(ok(&ran)["count"], 1);
}

#[tokio::test] // spec: ARCH-053, CORE-016, CORE-091
async fn another_caller_kind_cannot_use_the_token() {
    let fx = fixture(McpConfirmation::Core);
    fx.confirm.presence().opened();
    let k = next_key();
    let p = pending(&fx.call(&cli(), "test.destructive", json!({}), &k).await);
    fx.answer(&p.confirmation_id, Answer::Approve).await;
    // The token is the cli caller's key: another caller kind's call with it is a call of its
    // own, in its own scope, and asks for itself.
    for caller in [CallerKind::Mcp, CallerKind::Assistant] {
        let s = session(caller.clone(), "s_other", false);
        let theirs = pending(&fx.call(&s, "test.destructive", json!({}), &k).await);
        assert_ne!(theirs.confirmation_id, p.confirmation_id, "{caller}");
    }
    assert_eq!(fx.destructive_runs().await, 0, "nothing ran on the token");
    let ran = fx.call(&cli(), "test.destructive", json!({}), &k).await;
    assert_eq!(
        ok(&ran)["count"],
        2,
        "the owner's call runs (after the probe above)"
    );
    let replay = fx.call(&cli(), "test.destructive", json!({}), &k).await;
    assert_eq!(ok(&replay)["count"], 2, "once");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)] // spec: CORE-016, CORE-091
async fn approve_and_retry_race_runs_once() {
    let fx = Arc::new(fixture(McpConfirmation::Core));
    fx.confirm.presence().opened();
    let k = next_key();
    let p = pending(&fx.call(&cli(), "test.destructive", json!({}), &k).await);
    // Retries race the answer and each other.
    let retry = |fx: Arc<Fx>, k: String| async move {
        fx.call(&cli(), "test.destructive", json!({}), &k).await
    };
    let mut racing: Vec<_> = (0..8)
        .map(|_| tokio::spawn(retry(fx.clone(), k.clone())))
        .collect();
    fx.answer(&p.confirmation_id, Answer::Approve).await;
    racing.extend((0..8).map(|_| tokio::spawn(retry(fx.clone(), k.clone()))));
    let mut ran = Vec::new();
    for out in racing {
        match out.await.unwrap() {
            Outcome::Ok(out) => ran.push(out.structured["count"].as_u64().unwrap()),
            Outcome::PendingConfirmation(q) => assert_eq!(q, p),
            Outcome::Error { error } => {
                assert_eq!(error.code, "idempotency.in_progress", "{error:?}");
            }
        }
    }
    assert!(ran.iter().all(|&n| n == 1), "{ran:?}");
    let last = fx.call(&cli(), "test.destructive", json!({}), &k).await;
    assert_eq!(ok(&last)["count"], 1, "it ran once");
    assert_eq!(fx.destructive_runs().await, 1);
}

#[tokio::test] // spec: ARCH-054, CORE-112, APP-046
async fn mcp_sessions_get_no_marker_and_core_confirmations() {
    let marked = |tools: &[lil_protocol::ToolDescriptor]| -> Vec<String> {
        tools
            .iter()
            .filter(|t| {
                t.annotations
                    .get("_meta")
                    .and_then(|m| m.get("anthropic/requiresUserInteraction"))
                    == Some(&json!(true))
            })
            .map(|t| t.name.clone())
            .collect()
    };
    // "core": no tool of any session carries the marker; an mcp call is any agent call.
    let core = fixture(McpConfirmation::Core);
    let reg = core.dispatcher.registry();
    for caller in [CallerKind::Mcp, CallerKind::Cli] {
        let listed = core.confirm.annotate(&caller, reg.list_for(&caller), reg);
        assert!(
            marked(&listed).is_empty(),
            "{caller}: {:?}",
            marked(&listed)
        );
    }
    let mcp = session(CallerKind::Mcp, "s_mcp", false);
    let out = core
        .call(&mcp, "test.destructive", json!({}), &next_key())
        .await;
    assert_eq!(code(&out), "confirm.unavailable");
    core.confirm.presence().opened();
    pending(
        &core
            .call(&mcp, "test.destructive", json!({}), &next_key())
            .await,
    );
    assert_eq!(core.destructive_runs().await, 0);

    // "claude_code": the mcp session's destructive and exec tools carry it (not one that asks
    // every caller, whose confirmation is always the core's: P4b-R33), and its call proceeds,
    // recorded as Claude Code's confirmation; other sessions are as before.
    let cc = fixture(McpConfirmation::ClaudeCode);
    let reg = cc.dispatcher.registry();
    let listed = cc
        .confirm
        .annotate(&CallerKind::Mcp, reg.list_for(&CallerKind::Mcp), reg);
    let names = marked(&listed);
    assert!(names.contains(&"test.destructive".to_string()), "{names:?}");
    assert!(names.contains(&"x.exec".to_string()), "{names:?}");
    for t in &listed {
        assert_eq!(
            names.contains(&t.name),
            t.effect.needs_agent_confirmation()
                && reg.meta(&t.name).confirm_policy == ConfirmPolicy::AgentsOnly,
            "{}",
            t.name
        );
    }
    let cli_listed = cc
        .confirm
        .annotate(&CallerKind::Cli, reg.list_for(&CallerKind::Cli), reg);
    assert!(marked(&cli_listed).is_empty());
    let out = cc
        .call(&mcp, "test.destructive", json!({}), &next_key())
        .await;
    assert_eq!(ok(&out)["count"], 1);
    let history = cc.history().await;
    assert_eq!(history.len(), 1, "{history:?}");
    let view = history[0].view();
    assert_eq!(view.state, "approved");
    assert_eq!(view.confirmed_via.as_deref(), Some("claude_code"));
    assert_eq!(view.caller_kind, "mcp");
    // A non-interactive mcp call (no person saw a prompt) fails closed (M1).
    let script = session(CallerKind::Mcp, "s_mcp_script", true);
    let out = cc
        .call(&script, "test.destructive", json!({}), &next_key())
        .await;
    assert_eq!(code(&out), "confirm.unavailable");
    assert_eq!(cc.history().await.len(), 1, "nothing recorded for it");
    // A cli call still gets the core's confirmation.
    let out = cc
        .call(&cli(), "test.destructive", json!({}), &next_key())
        .await;
    assert_eq!(code(&out), "confirm.unavailable");
}

#[tokio::test] // spec: CORE-114, APP-054
async fn ui_cap_prompts_are_cancelled_when_the_app_closes() {
    let fx = fixture(McpConfirmation::Core);
    let request = |caller: &str, session: &str, covers: Vec<Cover>| ConfirmRequest {
        scope: format!("{caller}|none"),
        idem_key: next_key(),
        tool: "test.destructive".into(),
        args_hash: "h".into(),
        arguments: json!({}),
        caller_kind: caller.into(),
        session_id: session.into(),
        project: None,
        covers,
        cap: None,
        files: None,
        facts: None,
        facts_sha256: None,
    };
    let cap = fx
        .confirm
        .request(request("ui:test", "s_app", vec![Cover::Cap]))
        .await
        .unwrap();
    let agent = fx
        .confirm
        .request(request("cli", "s_cli", vec![Cover::Confirm]))
        .await
        .unwrap();
    // An agent's session ending leaves its safety confirmation: the agent retries.
    fx.confirm.cancel_for_session("s_cli").await;
    assert_eq!(fx.pending().await.len(), 2);
    fx.confirm.cancel_for_session("s_app").await;
    let pending: Vec<String> = fx.pending().await.into_iter().map(|r| r.id).collect();
    assert_eq!(pending, [agent.confirmation_id]);
    let history = fx.history().await;
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].id, cap.confirmation_id);
    assert_eq!(history[0].state.wire(), "cancelled");
}

#[tokio::test] // spec: ARCH-020
async fn pending_confirmations_hold_idle() {
    let fx = fixture(McpConfirmation::Core);
    let idle_after = Duration::from_secs(60);
    let clock: Arc<dyn Clock> = fx.clock.clone();
    let lifecycle = Lifecycle::new(clock, idle_after);
    lifecycle.add_blocker(fx.confirm.clone());
    assert!(!fx.confirm.busy());
    fx.confirm.presence().opened();
    let p = pending(
        &fx.call(&cli(), "test.destructive", json!({}), &next_key())
            .await,
    );
    assert!(fx.confirm.busy());
    for _ in 0..3 {
        fx.clock.advance(idle_after);
        assert_eq!(lifecycle.tick(), None, "a pending confirmation holds idle");
    }
    // Answered, it no longer does; nor does one that expired.
    fx.answer(&p.confirmation_id, Answer::Approve).await;
    assert!(!fx.confirm.busy());
    pending(
        &fx.call(&cli(), "test.destructive", json!({}), &next_key())
            .await,
    );
    assert!(fx.confirm.busy());
    fx.clock.advance(LIFETIME);
    assert!(!fx.confirm.busy(), "an expired confirmation holds nothing");
    assert_eq!(lifecycle.tick(), None, "the idle period starts now");
    fx.clock.advance(idle_after);
    assert_eq!(lifecycle.tick(), Some(DrainReason::Idle));

    // A pending confirmation never holds a drain: it is still there after the restart.
    pending(
        &fx.call(&cli(), "test.destructive", json!({}), &next_key())
            .await,
    );
    assert!(fx.confirm.busy());
    lifecycle.begin_drain(DrainReason::Requested);
    let report = tokio::time::timeout(DEADLINE, lifecycle.run_shutdown())
        .await
        .expect("the drain was not held");
    assert_eq!(report.reason, DrainReason::Requested);
}

// ---------------------------------------------------------------------------------------------
// Over the pipe of an in-process core, with the `ui:test` app.
// ---------------------------------------------------------------------------------------------

/// An in-process core that trusts the test binaries' folder for apps (`lil-test-app.exe`).
fn core(env: &TestEnv) -> CoreThread {
    let base = CoreConfig::for_env(env.env.clone()).expect("core config");
    start_in_thread(CoreConfig {
        clock: FakeClock::new(),
        ids: Arc::new(SeqIds::new()),
        test_parent_pid: None,
        trusted: TrustedDirs {
            app_dirs: vec![ensure_built().dir.clone()],
            test_app: true,
            ..base.trusted.clone()
        },
        ..base
    })
}

fn connect(env: &TestEnv, hello: Value) -> RawPipe {
    let mut pipe = RawPipe::connect(env);
    let response = pipe.hello(hello);
    assert_eq!(response["result"]["status"], "ok", "hello: {response}");
    pipe
}

fn pending_id(outcome: &Value) -> String {
    assert_eq!(outcome["status"], "pending_confirmation", "{outcome}");
    outcome["confirmation_id"].as_str().unwrap().to_string()
}

fn answer_with(c: &mut TestApp, id: &str, answer: &str) -> Value {
    c.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": answer}),
    )
}

/// The next `confirmations` event of `app` (failure deadline 30 s).
fn next_confirmation_event(app: &mut TestApp) -> Value {
    loop {
        let event = app
            .next_event(DEADLINE)
            .expect("a confirmations event within the deadline");
        if event["topic"] == "confirmations" {
            return event["data"].clone();
        }
    }
}

#[test] // spec: ARCH-053, APP-044, CORE-111, CORE-113, APP-051
fn only_a_verified_ui_session_can_answer() {
    let env = TestEnv::new();
    let _core = core(&env);

    // CORE-113 (plan 3): a confirmation can be answered only while a verified `ui:*` connection
    // is open. A connection that merely *claims* `ui:test` resolves to `cli` here (this process
    // is no app), so with only that open an agent's destructive call is `confirm.unavailable`.
    {
        let _claims = connect(&env, json!({"caller_kind": "ui:test"}));
        let mut lonely = connect(&env, json!({}));
        let out = lonely.tool("test.destructive", json!({}), Some(&next_key()));
        assert_eq!(out["error"]["code"], "confirm.unavailable", "{out}");
    }

    let mut app = TestApp::start(&env, None, &[]);
    assert_eq!(app.hello()["caller_kind"], "ui:test");
    let mut agent = connect(&env, json!({}));
    let k = next_key();
    let id = pending_id(&agent.tool("test.destructive", json!({}), Some(&k)));

    // The agent's own connection, and one that claims to be an app (this test process is
    // no app, so it is `cli`), can't answer.
    let mut claims_app = connect(&env, json!({"caller_kind": "ui:test"}));
    for pipe in [&mut agent, &mut claims_app] {
        let refused = pipe.call(
            "app/confirmation.answer",
            json!({"confirmation_id": id, "answer": "approve"}),
        );
        assert_eq!(
            refused["result"]["error"]["code"], "caller.not_allowed",
            "{refused}"
        );
        // `confirm: true` is never a way in either.
        let forged = pipe.call(
            "tools/call",
            json!({"name": "test.destructive", "arguments": {}, "idempotency_key": k, "confirm": true}),
        );
        assert_eq!(forged["error"]["code"], -32602, "{forged}");
    }
    // `cli` may read the list (Appendix F); it still shows the confirmation pending.
    let listed = agent.call("app/confirmations.list", json!({"state": "pending"}));
    assert_eq!(listed["result"]["status"], "ok", "{listed}");
    assert_eq!(listed["result"]["confirmations"][0]["id"], id.as_str());
    assert_eq!(listed["result"]["confirmations"][0]["state"], "pending");
    let forged = app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve", "confirm": true}),
    );
    assert_eq!(forged["error"]["code"], -32602, "{forged}");

    let answered = answer_with(&mut app, &id, "approve");
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
    assert_eq!(answered["result"]["confirmation"]["state"], "approved");
    assert_eq!(answered["result"]["confirmation"]["confirmed_via"], "app");
    let ran = agent.tool("test.destructive", json!({}), Some(&k));
    assert_eq!(ran["structured"]["count"], 1, "{ran}");
    let replay = agent.tool("test.destructive", json!({}), Some(&k));
    assert_eq!(replay, ran, "it runs once");
}

#[test] // spec: APP-054, APP-046
fn answering_anywhere_publishes_answered_once() {
    let env = TestEnv::new();
    let _core = core(&env);
    let mut first = TestApp::start(&env, None, &["confirmations"]);
    let mut second = TestApp::start(&env, None, &["confirmations"]);
    let mut agent = connect(&env, json!({}));
    let id = pending_id(&agent.tool("test.destructive", json!({}), Some(&next_key())));
    for app in [&mut first, &mut second] {
        let event = next_confirmation_event(app);
        assert_eq!(event["kind"], "pending", "{event}");
        assert_eq!(event["confirmation"]["id"], id.as_str(), "{event}");
    }
    let answered = answer_with(&mut first, &id, "approve");
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
    let late = answer_with(&mut second, &id, "deny");
    assert_eq!(
        late["result"]["error"]["code"], "confirm.already_answered",
        "{late}"
    );
    // A later confirmation marks the end: the events between are all there were.
    let marker = pending_id(&agent.tool("test.destructive", json!({}), Some(&next_key())));
    for app in [&mut first, &mut second] {
        let mut seen = Vec::new();
        loop {
            let event = next_confirmation_event(app);
            if event["confirmation"]["id"] == marker.as_str() {
                break;
            }
            seen.push(event);
        }
        assert_eq!(seen.len(), 1, "{seen:?}");
        assert_eq!(seen[0]["kind"], "answered");
        assert_eq!(seen[0]["confirmation"]["id"], id.as_str());
        assert_eq!(seen[0]["confirmation"]["state"], "approved");
    }
}

#[test] // spec: APP-043, APP-051
fn app_methods_need_the_capability() {
    let env = TestEnv::new();
    let _core = core(&env);
    let mut old = TestApp::start_with_capabilities(&env, None, &[], &["events.v1", "tools.v1"]);
    assert_eq!(old.hello()["caller_kind"], "ui:test");
    for (method, params) in [
        ("app/confirmations.list", json!({"state": "pending"})),
        ("app/confirmation.get", json!({"confirmation_id": "cf_1"})),
        (
            "app/confirmation.answer",
            json!({"confirmation_id": "cf_1", "answer": "approve"}),
        ),
    ] {
        let refused = old.call(method, params);
        assert_eq!(
            refused["result"]["error"]["code"], "caller.not_allowed",
            "{method}: {refused}"
        );
    }
    // Such an app can't answer, so it doesn't make a confirmation answerable.
    let mut agent = connect(&env, json!({}));
    let out = agent.tool("test.destructive", json!({}), Some(&next_key()));
    assert_eq!(out["error"]["code"], "confirm.unavailable", "{out}");

    let mut app = TestApp::start(&env, None, &[]);
    let listed = app.call("app/confirmations.list", json!({"state": "history"}));
    assert_eq!(listed["result"]["status"], "ok", "{listed}");
    let unknown = app.call("app/not.a.method", json!({}));
    assert_eq!(unknown["error"]["code"], -32601, "{unknown}");
    let bad = app.call(
        "app/confirmations.list",
        json!({"state": "pending", "limit": 0}),
    );
    assert_eq!(bad["error"]["code"], -32602, "{bad}");
    let out = agent.tool("test.destructive", json!({}), Some(&next_key()));
    pending_id(&out);
}

/// ARCH-025 ("bounded in bytes"; Appendix H `app/confirmations.list`): the list pages with
/// `next_cursor`, and `app/confirmation.get` reads one confirmation with its whole arguments,
/// for the app and `cli` alike. (The cuts by bytes are `rpc`'s unit test.)
#[test] // spec: ARCH-025, APP-043
fn the_list_pages_and_get_reads_one_whole() {
    let env = TestEnv::new();
    let _core = core(&env);
    let mut app = TestApp::start(&env, None, &[]);
    let mut agent = connect(&env, json!({}));
    let older = pending_id(&agent.tool("test.destructive", json!({}), Some(&next_key())));
    let newer =
        pending_id(&agent.tool("test.destructive", json!({"cost": "0"}), Some(&next_key())));

    let first = app.call(
        "app/confirmations.list",
        json!({"state": "pending", "limit": 1}),
    );
    assert_eq!(first["result"]["status"], "ok", "{first}");
    let listed = first["result"]["confirmations"].as_array().unwrap();
    assert_eq!(listed.len(), 1, "{first}");
    let cursor = first["result"]["next_cursor"].as_str().expect("a cursor");
    let second = app.call(
        "app/confirmations.list",
        json!({"state": "pending", "limit": 1, "cursor": cursor}),
    );
    assert_eq!(second["result"]["status"], "ok", "{second}");
    assert!(second["result"].get("next_cursor").is_none(), "{second}");
    let mut ids = vec![
        listed[0]["id"].as_str().unwrap().to_string(),
        second["result"]["confirmations"][0]["id"]
            .as_str()
            .unwrap()
            .to_string(),
    ];
    ids.sort();
    let mut want = vec![older, newer.clone()];
    want.sort();
    assert_eq!(ids, want);
    let bad = app.call(
        "app/confirmations.list",
        json!({"state": "pending", "cursor": "nope"}),
    );
    assert_eq!(bad["error"]["code"], -32602, "{bad}");

    let params = json!({"confirmation_id": newer});
    for got in [
        app.call("app/confirmation.get", params.clone()),
        agent.call("app/confirmation.get", params),
    ] {
        assert_eq!(got["result"]["status"], "ok", "{got}");
        let confirmation = &got["result"]["confirmation"];
        assert_eq!(confirmation["id"], newer.as_str());
        assert_eq!(confirmation["arguments"], json!({"cost": "0"}));
        assert!(confirmation.get("arguments_truncated").is_none(), "{got}");
    }
    let unknown = app.call(
        "app/confirmation.get",
        json!({"confirmation_id": "cf_0000000000000000"}),
    );
    assert_eq!(
        unknown["result"]["error"]["code"], "confirm.unknown",
        "{unknown}"
    );
}

#[test] // spec: CORE-091, CORE-115, QA-007
fn pending_survives_core_restart_and_runs_once() {
    let env = TestEnv::new();
    let k = next_key();
    let id = {
        let _core = core(&env);
        let _app = TestApp::start(&env, None, &[]);
        let mut agent = connect(&env, json!({}));
        pending_id(&agent.tool("test.destructive", json!({}), Some(&k)))
    };
    let core = core(&env);
    assert!(
        core.core().confirm().busy(),
        "the new core knows the pending confirmation"
    );
    let mut app = TestApp::start(&env, None, &[]);
    let listed = app.call("app/confirmations.list", json!({"state": "pending"}));
    assert_eq!(
        listed["result"]["confirmations"][0]["id"],
        id.as_str(),
        "{listed}"
    );
    let mut agent = connect(&env, json!({}));
    assert_eq!(
        pending_id(&agent.tool("test.destructive", json!({}), Some(&k))),
        id,
        "the same confirmation"
    );
    let answered = answer_with(&mut app, &id, "approve");
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
    let ran = agent.tool("test.destructive", json!({}), Some(&k));
    assert_eq!(ran["structured"]["count"], 1, "{ran}");
    assert_eq!(agent.tool("test.destructive", json!({}), Some(&k)), ran);
    assert!(!core.core().confirm().busy());
}

/// Review I1: the marker the core sets (`annotations["_meta"]`) reaches the top level of the
/// MCP `_meta` that Claude Code reads, never a nested `_meta`.
#[tokio::test] // spec: ARCH-054, CORE-112, AI-111
async fn claude_code_marker_lowers_to_the_top_level_of_mcp_meta() {
    const MARKER: &str = "anthropic/requiresUserInteraction";
    let cc = fixture(McpConfirmation::ClaudeCode);
    let reg = cc.dispatcher.registry();
    let listed = cc
        .confirm
        .annotate(&CallerKind::Mcp, reg.list_for(&CallerKind::Mcp), reg);
    assert!(listed.iter().any(|t| t.effect.needs_agent_confirmation()));
    for t in &listed {
        let meta = lil_protocol::lowering::mcp_meta(t);
        assert!(
            !meta.contains_key("_meta"),
            "{}: nested _meta {meta:?}",
            t.name
        );
        let marked = meta.get(MARKER) == Some(&json!(true));
        assert_eq!(
            marked,
            t.effect.needs_agent_confirmation()
                && reg.meta(&t.name).confirm_policy == ConfirmPolicy::AgentsOnly,
            "{}: {meta:?}",
            t.name
        );
    }
    // With "core" no lowered tool carries it.
    let core = fixture(McpConfirmation::Core);
    let reg = core.dispatcher.registry();
    for t in core
        .confirm
        .annotate(&CallerKind::Mcp, reg.list_for(&CallerKind::Mcp), reg)
    {
        let meta = lil_protocol::lowering::mcp_meta(&t);
        assert!(
            !meta.contains_key(MARKER) && !meta.contains_key("_meta"),
            "{}",
            t.name
        );
    }
}

// ---------------------------------------------------------------------------------------------
// The notification path (plan 4a): the notifier over a fake desktop.
// ---------------------------------------------------------------------------------------------

/// A notifier over `FakeDesktop` (ready, shortcut and handlers `ok`, every category on), its
/// desktop settings and the fake.
struct PathRig {
    notifier: Arc<lil_core::interchange::Notifier>,
    fake: Arc<lil_platform::desktop_fake::FakeDesktop>,
    store: Arc<lil_core::desktop::DesktopSettingsStore>,
    _watch: Arc<lil_core::desktop::DesktopWatch>,
    _env: TestEnv,
}

impl PathRig {
    async fn new() -> PathRig {
        let env = TestEnv::new();
        let clock: Arc<dyn Clock> = FakeClock::new();
        let events = Arc::new(lil_core::events::EventBus::new(clock.clone()));
        let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new());
        let fake = Arc::new(lil_platform::desktop_fake::FakeDesktop::new());
        let store = lil_core::desktop::DesktopSettingsStore::load(
            env.env.clone(),
            fake.clone(),
            env.root().join("lil-image.exe"),
            clock.clone(),
            ids.clone(),
            events.clone(),
            lil_core::store::FailPoints::none(),
        );
        let watch = lil_core::desktop::DesktopWatch::start(
            fake.clone(),
            clock.clone(),
            lil_core::desktop::POLL_EVERY,
            events.clone(),
        );
        let notifier =
            lil_core::interchange::Notifier::start(lil_core::interchange::NotifierParts {
                desktop: fake.clone(),
                watch: watch.clone(),
                settings: store.clone(),
                events,
                apps: Arc::new(lil_core::desktop::UiApps::default()),
                env: env.env.clone(),
                clock,
                ids,
            })
            .await;
        PathRig {
            notifier,
            fake,
            store,
            _watch: watch,
            _env: env,
        }
    }

    /// Whether the path reaches you, after `desktop.get {fresh: true}`.
    async fn reachable_fresh(&self) -> bool {
        self.store.get(true).await;
        self.reachable()
    }

    fn reachable(&self) -> bool {
        use lil_core::confirm::NotificationPath as _;
        self.notifier.reachable()
    }

    async fn category(&self, on: bool) {
        self.store
            .set(lil_protocol::app::DesktopSetParams {
                notifications: Some([("confirmation_waiting".to_string(), on)].into()),
                ..Default::default()
            })
            .await
            .unwrap();
    }
}

#[tokio::test] // spec: ARCH-055, APP-051, QA-016, CORE-113
async fn reachable_needs_toasts_shortcut_handlers_and_the_category() {
    use lil_platform::desktop::{HandlerState, ShortcutState, ToastsState};
    let rig = PathRig::new().await;
    assert!(
        rig.reachable_fresh().await,
        "ready, ok, ok and the category on"
    );
    // `not_yet_shown` counts as ready.
    rig.fake.set_toasts_state(ToastsState::NotYetShown);
    assert!(rig.reachable_fresh().await);
    rig.fake.set_toasts_state(ToastsState::Ready);

    for shortcut in [
        ShortcutState::Missing,
        ShortcutState::WrongTarget,
        ShortcutState::WrongAumid,
        ShortcutState::WrongClsid,
    ] {
        rig.fake.set_shortcut(shortcut);
        assert!(!rig.reachable_fresh().await, "{shortcut:?}");
    }
    rig.fake.set_shortcut(ShortcutState::Ok);
    for handlers in [
        HandlerState::Missing,
        HandlerState::OtherChannel(r"C:\other\lil-image.exe".into()),
    ] {
        rig.fake.set_handlers(handlers.clone());
        assert!(!rig.reachable_fresh().await, "{handlers:?}");
    }
    rig.fake.set_handlers(HandlerState::Ok);
    assert!(rig.reachable_fresh().await);

    rig.category(false).await;
    assert!(!rig.reachable_fresh().await, "confirmation_waiting off");
    rig.category(true).await;
    assert!(rig.reachable_fresh().await);

    // The reading is cached for 10 s (P4a-R33): a change shows after `desktop.get {fresh}`...
    rig.fake
        .set_toasts_state(ToastsState::Unavailable("disabled_for_user"));
    assert!(rig.reachable(), "served from the cache");
    assert!(!rig.reachable_fresh().await);
    // ...except a cached `not_yet_shown`, read again on each call, so its end as
    // `no_platform` answers at once (plan 4a clarification, 2026-10-25).
    rig.fake.set_toasts_state(ToastsState::NotYetShown);
    assert!(rig.reachable_fresh().await);
    rig.fake
        .set_toasts_state(ToastsState::Unavailable("no_platform"));
    assert!(!rig.reachable(), "no_platform at once");
}

#[tokio::test] // spec: APP-022, ARCH-055, QA-016
async fn reachable_is_false_when_windows_turns_the_apps_toasts_off() {
    use lil_platform::desktop::ToastsState;
    let rig = PathRig::new().await;
    for reason in [
        "disabled_for_app",
        "disabled_for_user",
        "disabled_by_policy",
        "elevated",
        "no_platform",
    ] {
        rig.fake.set_toasts_state(ToastsState::Unavailable(reason));
        let got = rig.store.get(true).await;
        assert_eq!(
            got.notification_path.toasts,
            lil_protocol::app::ToastsWire::Unavailable,
            "{reason}"
        );
        assert_eq!(
            got.notification_path.toasts_reason.as_deref(),
            Some(reason),
            "desktop.get names it"
        );
        assert!(!rig.reachable(), "{reason}");
    }
}

#[tokio::test] // spec: APP-022, ARCH-055
async fn an_elevated_core_is_never_reachable() {
    use lil_platform::desktop::{NotifierSetting, ToastsState, toasts_state_for};
    for setting in [NotifierSetting::Enabled, NotifierSetting::NotYetShown] {
        assert_eq!(
            toasts_state_for(Some(setting), true),
            ToastsState::Unavailable("elevated"),
            "{setting:?}"
        );
    }
    let rig = PathRig::new().await;
    rig.fake
        .set_toasts_state(toasts_state_for(Some(NotifierSetting::Enabled), true));
    assert!(!rig.reachable_fresh().await);
}

/// `test.desktop` on `pipe`.
fn fake_desktop(pipe: &mut RawPipe, args: Value) -> Value {
    let out = pipe.tool("test.desktop", args, Some(&next_key()));
    assert_eq!(out["status"], "ok", "{out}");
    out["structured"].clone()
}

/// The notification path ready on a test core: toasts, shortcut and handlers in place, another
/// program in front; the recorded toasts cleared.
fn path_ready(pipe: &mut RawPipe) {
    fake_desktop(
        pipe,
        json!({"toasts": "ready", "shortcut": true, "handlers": true, "foreground": "other",
               "clear": true}),
    );
}

fn confirmation_posts(pipe: &mut RawPipe) -> Vec<Value> {
    fake_desktop(pipe, json!({}))["toasts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["op"] == "post" && t["group"] == "confirmation_waiting")
        .cloned()
        .collect()
}

/// Polls until `id`'s confirmation toast is posted.
fn toast_of(pipe: &mut RawPipe, id: &str) -> Value {
    let deadline = std::time::Instant::now() + DEADLINE;
    loop {
        if let Some(t) = confirmation_posts(pipe)
            .into_iter()
            .find(|t| t["tag"] == id)
        {
            return t;
        }
        assert!(std::time::Instant::now() < deadline, "no toast for {id}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test] // spec: ARCH-055, QA-016, APP-051
fn an_unreachable_path_answers_unavailable_at_once_without_an_app() {
    let env = TestEnv::new();
    let _core = core(&env);
    let mut agent = connect(&env, json!({}));
    // A test core starts as before the notification setup: the handlers are missing.
    let started = std::time::Instant::now();
    let out = agent.tool("test.destructive", json!({}), Some(&next_key()));
    assert_eq!(out["error"]["code"], "confirm.unavailable", "{out}");
    // Toasts off in Windows: the same, at once.
    path_ready(&mut agent);
    fake_desktop(&mut agent, json!({"toasts": "disabled_for_user"}));
    let out = agent.tool("test.destructive", json!({}), Some(&next_key()));
    assert_eq!(out["error"]["code"], "confirm.unavailable", "{out}");
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "no wait: {:?}",
        started.elapsed()
    );
    assert!(confirmation_posts(&mut agent).is_empty());
}

#[test] // spec: ARCH-055, CORE-113, APP-051, QA-016
fn a_call_waits_without_an_app_when_reachable() {
    let env = TestEnv::new();
    let _core = core(&env);
    let mut agent = connect(&env, json!({}));
    path_ready(&mut agent);
    let k = next_key();
    let id = pending_id(&agent.tool("test.destructive", json!({}), Some(&k)));
    let toast = toast_of(&mut agent, &id);
    assert_eq!(
        toast["launch"],
        format!("{}:confirm/{id}", env.env.activation_scheme()),
        "{toast}"
    );
    assert_eq!(toast["title"], "Confirmation waiting", "{toast}");
    assert_eq!(
        toast["body"], "A script (lil) wants to run test.destructive",
        "{toast}"
    );

    // An app connected later answers it; the retry runs once.
    let mut app = TestApp::start(&env, None, &[]);
    let answered = answer_with(&mut app, &id, "approve");
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
    let ran = agent.tool("test.destructive", json!({}), Some(&k));
    assert_eq!(ran["structured"]["count"], 1, "{ran}");
    let replay = agent.tool("test.destructive", json!({}), Some(&k));
    assert_eq!(replay, ran, "it runs once");
}

#[test] // spec: QA-016, ARCH-055, APP-051
fn non_interactive_callers_still_get_unavailable() {
    let env = TestEnv::new();
    let _core = core(&env);
    let mut setup = connect(&env, json!({}));
    path_ready(&mut setup);
    let mut quiet = connect(&env, json!({"caller_kind": "cli", "non_interactive": true}));
    let out = quiet.tool("test.destructive", json!({}), Some(&next_key()));
    assert_eq!(out["error"]["code"], "confirm.unavailable", "{out}");
    // The interactive contrast waits through the toast; the refused call has none.
    let id = pending_id(&setup.tool("test.destructive", json!({}), Some(&next_key())));
    toast_of(&mut setup, &id);
    let tags: Vec<Value> = confirmation_posts(&mut setup)
        .iter()
        .map(|t| t["tag"].clone())
        .collect();
    assert_eq!(tags, [json!(id)], "none for the non-interactive call");
}

#[test] // spec: APP-146, ARCH-055
fn turning_the_category_off_makes_calls_unavailable_without_an_app() {
    let env = TestEnv::new();
    let _core = core(&env);
    let mut agent = connect(&env, json!({}));
    path_ready(&mut agent);
    pending_id(&agent.tool("test.destructive", json!({}), Some(&next_key())));
    {
        let mut app = TestApp::start_with_capabilities(&env, None, &[], ALL_CAPABILITIES);
        let set = app.call(
            "app/desktop.set",
            json!({"notifications": {"confirmation_waiting": false}}),
        );
        assert_eq!(set["result"]["status"], "ok", "{set}");
    }
    // Until the core has seen the app go, the call may still wait with it.
    let deadline = std::time::Instant::now() + DEADLINE;
    loop {
        let out = agent.tool("test.destructive", json!({}), Some(&next_key()));
        if out["status"] == "error" {
            assert_eq!(out["error"]["code"], "confirm.unavailable", "{out}");
            break;
        }
        assert!(std::time::Instant::now() < deadline, "still {out}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A `core/drain` or `diagnostics.fix` confirmation an earlier core run left pending is ended as
/// expired when the core starts: approving it could do nothing (its waiter died with that run),
/// so it never keeps the new core up (ARCH-023, plan 4c follow-up) and never reads as an approved
/// fix that didn't run. An agent's pending call survives.
#[tokio::test] // spec: ARCH-023, QA-112
async fn an_earlier_runs_drain_and_fix_confirmations_expire_at_start() {
    let env = TestEnv::new();
    let states = Arc::new(
        StateRegistry::open(&env.env, Arc::new(|what: &str| panic!("fatal: {what}"))).unwrap(),
    );
    let clock = FakeClock::new();
    let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new());
    let run = || {
        let dyn_clock: Arc<dyn Clock> = clock.clone();
        Confirm::new(
            states.clone(),
            Arc::new(lil_core::events::EventBus::new(dyn_clock.clone())),
            dyn_clock,
            ids.clone(),
            UiPresence::new(),
            Arc::new(NoNotificationPath),
            LIFETIME,
            McpConfirmation::Core,
            lil_core::store::FailPoints::none(),
        )
    };
    let request = |key: &str, tool: &str| ConfirmRequest {
        scope: "cli|none".into(),
        idem_key: key.into(),
        tool: tool.into(),
        args_hash: "h".into(),
        arguments: json!({}),
        caller_kind: "cli".into(),
        session_id: "s_cli".into(),
        project: None,
        covers: vec![Cover::Confirm],
        cap: None,
        files: None,
        facts: None,
        facts_sha256: None,
    };
    let earlier = run();
    let drain = earlier
        .request(request("core:drain", "core/drain"))
        .await
        .unwrap();
    let fix = earlier
        .request(request("diagnostics.fix|k|orphan_trash", "diagnostics.fix"))
        .await
        .unwrap();
    let agent = earlier
        .request(request("k-agent", "test.destructive"))
        .await
        .unwrap();
    drop(earlier);
    clock.advance(Duration::from_secs(1));

    let next = run();
    assert_eq!(
        next.load(states.suite()).await.unwrap(),
        1,
        "only the agent's stays"
    );
    let tracked = next.tracked_ids();
    assert!(tracked.contains(&agent.confirmation_id), "{tracked:?}");
    let history = next.list(ListState::History, 50).await.unwrap();
    for ended in [&drain, &fix] {
        assert!(!tracked.contains(&ended.confirmation_id), "{tracked:?}");
        let row = history.iter().find(|r| r.id == ended.confirmation_id);
        assert_eq!(row.map(|r| r.state.wire()), Some("expired"));
    }
    // Asked again, the fix gets a question of its own, about what is there now.
    let again = next
        .request(request("diagnostics.fix|k|orphan_trash", "diagnostics.fix"))
        .await
        .unwrap();
    assert_ne!(again.confirmation_id, fix.confirmation_id);
}

/// I2: a reconcile posts a toast for each pending confirmation that has none, and removes a
/// confirmation toast left in the notification centre whose confirmation isn't pending.
#[tokio::test] // spec: APP-146, APP-022, ARCH-055
async fn a_reconcile_posts_the_missing_toasts_and_clears_stale_ones() {
    use lil_platform::desktop::{Desktop as _, Toast};
    use lil_platform::desktop_fake::ToastOp;
    let rig = PathRig::new().await;
    let states = Arc::new(
        StateRegistry::open(
            &rig._env.env,
            Arc::new(|what: &str| panic!("fatal: {what}")),
        )
        .unwrap(),
    );
    let clock: Arc<dyn Clock> = FakeClock::new();
    // A `Confirm` whose notification path is the rig's notifier.
    let confirm = Confirm::new(
        states,
        Arc::new(lil_core::events::EventBus::new(clock.clone())),
        clock,
        Arc::new(SeqIds::new()),
        UiPresence::new(),
        rig.notifier.clone(),
        LIFETIME,
        McpConfirmation::Core,
        lil_core::store::FailPoints::none(),
    );
    rig.notifier.set_confirm(&confirm);
    let request = |key: &str| ConfirmRequest {
        scope: "cli|none".into(),
        idem_key: key.into(),
        tool: "test.destructive".into(),
        args_hash: "h".into(),
        arguments: json!({}),
        caller_kind: "cli".into(),
        session_id: "s_cli".into(),
        project: None,
        covers: vec![Cover::Confirm],
        cap: None,
        files: None,
        facts: None,
        facts_sha256: None,
    };
    let posted = |fake: &lil_platform::desktop_fake::FakeDesktop, tag: &str| {
        fake.records()
            .iter()
            .any(|r| r.op == ToastOp::Post && r.tag == tag)
    };
    // One that became pending while toasts couldn't be posted: it has none.
    rig.fake
        .set_shortcut(lil_platform::desktop::ShortcutState::Missing);
    rig.store.get(true).await;
    let missed = confirm.request(request("k-missed")).await.unwrap();
    rig.fake
        .set_shortcut(lil_platform::desktop::ShortcutState::Ok);
    rig.store.get(true).await;
    // A toast an earlier run left for a confirmation that isn't pending any more.
    rig.fake
        .post(&Toast {
            tag: "cf_stale".into(),
            group: "confirmation_waiting".into(),
            xml: "<toast/>".into(),
            silent: false,
        })
        .unwrap();
    confirm.reconcile_toasts();
    let deadline = std::time::Instant::now() + DEADLINE;
    loop {
        let removed = rig
            .fake
            .records()
            .iter()
            .any(|r| r.op == ToastOp::Remove && r.tag == "cf_stale");
        if removed && posted(&rig.fake, &missed.confirmation_id) {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{:?}",
            rig.fake.records()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(
        rig.fake.history(),
        [(
            missed.confirmation_id.clone(),
            "confirmation_waiting".to_string()
        )]
    );
}

/// N6: a re-post the reconcile can't make (here the category is off) leaves no earlier run's
/// toast behind with its dead Deny.
#[tokio::test] // spec: APP-146, APP-022
async fn a_refused_re_post_removes_the_earlier_runs_toast() {
    use lil_platform::desktop::{Desktop as _, Toast};
    use lil_platform::desktop_fake::ToastOp;
    let rig = PathRig::new().await;
    let states = Arc::new(
        StateRegistry::open(
            &rig._env.env,
            Arc::new(|what: &str| panic!("fatal: {what}")),
        )
        .unwrap(),
    );
    let clock: Arc<dyn Clock> = FakeClock::new();
    let confirm = Confirm::new(
        states,
        Arc::new(lil_core::events::EventBus::new(clock.clone())),
        clock,
        Arc::new(SeqIds::new()),
        UiPresence::new(),
        rig.notifier.clone(),
        LIFETIME,
        McpConfirmation::Core,
        lil_core::store::FailPoints::none(),
    );
    rig.notifier.set_confirm(&confirm);
    rig.category(false).await;
    let waiting = confirm
        .request(ConfirmRequest {
            scope: "cli|none".into(),
            idem_key: "k-old".into(),
            tool: "test.destructive".into(),
            args_hash: "h".into(),
            arguments: json!({}),
            caller_kind: "cli".into(),
            session_id: "s_cli".into(),
            project: None,
            covers: vec![Cover::Confirm],
            cap: None,
            files: None,
            facts: None,
            facts_sha256: None,
        })
        .await
        .unwrap();
    // The earlier run's toast of it, with a Deny no core accepts any more.
    rig.fake
        .post(&Toast {
            tag: waiting.confirmation_id.clone(),
            group: "confirmation_waiting".into(),
            xml: "<toast/>".into(),
            silent: false,
        })
        .unwrap();
    confirm.reconcile_toasts();
    let deadline = std::time::Instant::now() + DEADLINE;
    while !rig
        .fake
        .records()
        .iter()
        .any(|r| r.op == ToastOp::Remove && r.tag == waiting.confirmation_id)
    {
        assert!(
            std::time::Instant::now() < deadline,
            "{:?}",
            rig.fake.records()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(rig.fake.history().is_empty());
}
