//! Fixes as buttons and the fix lifecycle (QA-003, QA-112, QA-114; PDF-R11, PDF-R12; Appendix
//! M "Fixes", "Claims from commits", "A finding"): `Diagnostics` in process with a fake clock,
//! the confirmations built directly (an app "connects" by `UiPresence::opened` and answers
//! through `Confirm::answer`), and the fix tools through a real test-channel core.
//!
//! The fixes whose work is plan DF Task 28's and Task 29's are pinned as "not built yet"; the
//! tests that need a fix that can be undone, or one that deletes, give `orphan_put_back` and
//! `orphan_trash` a test work of their own (`Fixes::with_work`), with Appendix M's label, asking
//! and undo. Wall-clock durations are failure deadlines only (QA-031).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use futures_util::future::BoxFuture;
use lil_core::confirm::{Confirm, ListState, McpConfirmation, NoNotificationPath, UiPresence};
use lil_core::diagnostics::checks::{CheckFuture, CheckRun, Runs};
use lil_core::diagnostics::fixes::{build_claims, claims_of};
use lil_core::diagnostics::store::ms;
use lil_core::diagnostics::{
    Check, CheckSources, CheckState, Component, CoreRestart, DIAGNOSTICS_TOPIC, Diagnostics,
    DiagnosticsSources, Finding, FixAnswer, FixResult, FixWork, Fixes, GOOD_RUNS, Place, Ran,
    Refused, STORE_FILE, State, Store,
};
use lil_core::events::EventBus;
use lil_core::session::Session;
use lil_core::state::StateRegistry;
use lil_platform::{Clock, IdSource};
use lil_protocol::app::{Answer, ConfirmationAnswerParams};
use lil_protocol::codes_meta::FixId;
use lil_protocol::commit_trailers::fixes_in_message;
use lil_protocol::{CallerKind, CodeSpec, ErrorBody, PendingConfirmation, codes};
use lil_testkit::files::write_file;
use lil_testkit::{CoreFixture, FakeClock, RawPipe, SeqIds, TestEnv};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};

/// A workspace id, as a place's subject.
const WS: &str = "0123456789abcdef";
/// How long a confirmation lives (Appendix F).
const LIFETIME: Duration = Duration::from_secs(30 * 60);

/// What the test works of `orphan_put_back` and `orphan_trash` did.
#[derive(Default)]
struct Did {
    put_back: AtomicU64,
    undone: AtomicU64,
    trashed: AtomicU64,
    restarts: AtomicU64,
    installed: AtomicBool,
    /// How many times the core's restart was asked what it interrupts.
    asked_cost: AtomicU64,
    /// Undo calls that began, and whether an undo waits for `release` before it ends.
    undo_calls: AtomicU64,
    hold_undo: AtomicBool,
    release: tokio::sync::Notify,
}

/// `orphan_put_back`'s test work: it "moves" the files back, and its undo moves them again.
struct PutBack(Arc<Did>);

impl FixWork for PutBack {
    fn run<'a>(
        &'a self,
        _d: &'a Diagnostics,
        _finding: &'a Finding,
        _caller: &'a CallerKind,
    ) -> BoxFuture<'a, Result<Ran, String>> {
        Box::pin(async move {
            self.0.put_back.fetch_add(1, Ordering::SeqCst);
            Ok(Ran {
                undo: Some(json!({"moved": ["render.png"]})),
                verified: false,
            })
        })
    }

    fn undo<'a>(&'a self, undo: Option<&'a Value>) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            assert_eq!(undo, Some(&json!({"moved": ["render.png"]})));
            self.0.undo_calls.fetch_add(1, Ordering::SeqCst);
            if self.0.hold_undo.load(Ordering::SeqCst) {
                self.0.release.notified().await;
            }
            self.0.undone.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
    }
}

/// `orphan_trash`'s test work: it counts what it "deletes".
struct Trash(Arc<Did>);

impl FixWork for Trash {
    fn run<'a>(
        &'a self,
        _d: &'a Diagnostics,
        _finding: &'a Finding,
        _caller: &'a CallerKind,
    ) -> BoxFuture<'a, Result<Ran, String>> {
        Box::pin(async move {
            self.0.trashed.fetch_add(1, Ordering::SeqCst);
            Ok(Ran::default())
        })
    }
}

/// `pre_commit`'s test work: it "installs" the hook the test check then finds.
struct Install(Arc<Did>);

impl FixWork for Install {
    fn run<'a>(
        &'a self,
        _d: &'a Diagnostics,
        _finding: &'a Finding,
        _caller: &'a CallerKind,
    ) -> BoxFuture<'a, Result<Ran, String>> {
        Box::pin(async move {
            self.0.installed.store(true, Ordering::SeqCst);
            Ok(Ran::default())
        })
    }
}

/// The core's restart, counted.
struct Restarts(Arc<Did>);

impl CoreRestart for Restarts {
    fn interrupts(&self) -> String {
        let n = self.0.asked_cost.fetch_add(1, Ordering::SeqCst) + 1;
        format!("running job number {n}")
    }

    fn restart(&self) {
        self.0.restarts.fetch_add(1, Ordering::SeqCst);
    }
}

struct Fx {
    d: Arc<Diagnostics>,
    confirm: Arc<Confirm>,
    clock: Arc<FakeClock>,
    did: Arc<Did>,
    _states: Arc<StateRegistry>,
    /// Last: everything above keeps files in it.
    env: TestEnv,
}

fn store_path(env: &TestEnv) -> PathBuf {
    env.env.local_dir().join(STORE_FILE)
}

/// Diagnostics over `env`'s store, its bus's events kept there too.
fn diagnostics(env: &TestEnv, clock: &Arc<FakeClock>) -> (Arc<Diagnostics>, Arc<EventBus>) {
    let dyn_clock: Arc<dyn Clock> = clock.clone();
    let bus = Arc::new(EventBus::new(dyn_clock.clone()));
    let d = Diagnostics::new(
        env.env.clone(),
        dyn_clock.clone(),
        bus.clone(),
        DiagnosticsSources::default(),
        Store::open(&store_path(env), dyn_clock),
    );
    bus.set_sink(d.store().event_sink());
    (d, bus)
}

/// Diagnostics with the registry's fixes, `orphan_put_back`, `orphan_trash` and `pre_commit`
/// doing test work when `test_works`, asking through confirmations an app can answer.
fn fixture(test_works: bool) -> Fx {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics(&env, &clock);
    let dyn_clock: Arc<dyn Clock> = clock.clone();
    let states = Arc::new(
        StateRegistry::open(
            &env.env,
            Arc::new(|what: &str| panic!("unexpected fatal report: {what}")),
        )
        .expect("the suite state.db"),
    );
    let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new());
    let confirm = Confirm::new(
        states.clone(),
        bus,
        dyn_clock,
        ids.clone(),
        UiPresence::new(),
        Arc::new(NoNotificationPath),
        LIFETIME,
        McpConfirmation::Core,
        lil_core::store::FailPoints::none(),
    );
    confirm.presence().opened();
    let did = Arc::new(Did::default());
    let mut fixes = Fixes::new(&confirm, ids, Arc::new(Restarts(did.clone())));
    if test_works {
        fixes = fixes
            .with_work(FixId::OrphanPutBack, Arc::new(PutBack(did.clone())))
            .with_work(FixId::OrphanTrash, Arc::new(Trash(did.clone())))
            .with_work(FixId::PreCommit, Arc::new(Install(did.clone())));
    }
    d.set_fixes(fixes);
    Fx {
        d,
        confirm,
        clock,
        did,
        _states: states,
        env,
    }
}

fn session(caller: CallerKind, id: &str, non_interactive: bool) -> Session {
    Session {
        id: id.into(),
        caller,
        non_interactive,
        workspace: None,
        capabilities: lil_protocol::CAPABILITIES
            .iter()
            .map(|c| (*c).to_string())
            .collect(),
        client_pid: 1,
        profile_id: None,
    }
}

/// Your app's session.
fn app() -> Session {
    session(CallerKind::Ui("test".into()), "s_app", false)
}

impl Fx {
    /// Opens a finding of `code` at `place`, and gives its id.
    fn open(&self, code: &CodeSpec, place: &Place) -> String {
        self.d
            .report(code, place.clone(), "it went wrong", Value::Null);
        self.finding(&lil_core::diagnostics::finding_id(code.code, place))
    }

    /// Finding `id`'s id, checked to be there.
    fn finding(&self, id: &str) -> String {
        self.detail(id).0.id
    }

    /// Finding `id` and its fix runs.
    fn detail(&self, id: &str) -> (Finding, Vec<lil_core::diagnostics::FixRun>) {
        let detail = self.d.finding(id).expect("the finding is there");
        (detail.finding, detail.fix_runs)
    }

    async fn fix(
        &self,
        s: &Session,
        finding: &str,
        fix: &str,
    ) -> Result<FixAnswer, Box<ErrorBody>> {
        self.d
            .fix(finding, fix, s, "t_test")
            .await
            .map_err(Box::new)
    }

    async fn asked(&self, s: &Session, finding: &str, fix: &str) -> PendingConfirmation {
        match self.fix(s, finding, fix).await {
            Ok(FixAnswer::Asked {
                pending_confirmation,
            }) => pending_confirmation,
            other => panic!("{fix} didn't ask first: {other:?}"),
        }
    }

    async fn answer(&self, p: &PendingConfirmation, answer: Answer) {
        self.confirm
            .answer(
                &app(),
                ConfirmationAnswerParams {
                    confirmation_id: p.confirmation_id.clone(),
                    answer,
                    toast_token: None,
                    cap: None,
                },
            )
            .await
            .unwrap_or_else(|e| panic!("the answer was refused: {e:?}"));
    }

    /// The `diagnostics` events of `kind` the store kept, oldest first.
    fn events(&self, kind: &str) -> Vec<Value> {
        kept_events(&self.d, &self.env, kind)
    }
}

/// The `diagnostics` events of `kind` that `d`'s store in `env` kept, oldest first.
fn kept_events(d: &Diagnostics, env: &TestEnv, kind: &str) -> Vec<Value> {
    d.store().flush();
    let path: &Path = &store_path(env);
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let mut stmt = conn
        .prepare(&format!(
            "SELECT data FROM events WHERE topic = '{DIAGNOSTICS_TOPIC}' AND kind = '{kind}' \
             ORDER BY seq"
        ))
        .unwrap();
    stmt.query_map([], |r| r.get::<_, String>(0))
        .unwrap()
        .map(|line| {
            // The column holds the event's `lil/event` line.
            let line: Value = serde_json::from_str(&line.unwrap()).unwrap();
            line["params"]["data"].clone()
        })
        .collect()
}

/// Waits until `done`, failing past a deadline (never a measurement, QA-031).
async fn wait_for(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(60);
    while !done() {
        assert!(Instant::now() < deadline, "never: {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn orphan_place() -> Place {
    Place::new(Component::Workspace, WS)
}

/// QA-003, QA-112: a fix that changes something you can undo runs at once on its button, its
/// run is kept and published, its finding is claimed by the button; undone, the run is
/// `undone`, the claim is taken back and the finding is kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-003, QA-112
async fn a_safe_fix_runs_and_can_be_undone() {
    let fx = fixture(true);
    let id = fx.open(&codes::STORE_ORPHAN, &orphan_place());
    let Ok(FixAnswer::Ran(run)) = fx.fix(&app(), &id, "orphan_put_back").await else {
        panic!("the safe fix ran at once");
    };
    assert_eq!(
        (run.fix.as_str(), run.result, run.finding.as_str()),
        ("orphan_put_back", FixResult::Done, id.as_str())
    );
    assert_eq!(run.undo, Some(json!({"moved": ["render.png"]})));
    assert_eq!(fx.did.put_back.load(Ordering::SeqCst), 1);
    assert!(
        fx.confirm
            .list(ListState::Pending, 50)
            .await
            .unwrap()
            .is_empty(),
        "nothing was asked"
    );
    let (finding, runs) = fx.detail(&id);
    assert_eq!(finding.state, State::Verifying);
    let claim = finding.claim.expect("claimed by the button");
    assert_eq!(
        (&claim["by"], &claim["fix"]),
        (&json!("button"), &json!("orphan_put_back"))
    );
    assert_eq!(runs, std::slice::from_ref(&run));

    let undone =
        fx.d.undo(&run.id, "t_undo")
            .await
            .expect("it can be undone");
    assert_eq!(
        (undone.id.as_str(), undone.result),
        (run.id.as_str(), FixResult::Undone)
    );
    assert_eq!(fx.did.undone.load(Ordering::SeqCst), 1);
    let (finding, runs) = fx.detail(&id);
    assert_eq!(finding.state, State::Ongoing, "the claim is taken back");
    assert_eq!(finding.claim, None);
    assert_eq!(runs, std::slice::from_ref(&undone));
    // An undone run is not undone again, and a run Diagnostics doesn't hold is unknown.
    let again = fx.d.undo(&run.id, "t_again").await.unwrap_err();
    assert_eq!(again.code, "params.invalid", "{again:?}");
    let unknown =
        fx.d.undo("fr_0000000000000099", "t_unknown")
            .await
            .unwrap_err();
    assert_eq!(unknown.code, "diagnostics.finding_unknown", "{unknown:?}");
    let results: Vec<Value> = fx
        .events("fix_ran")
        .iter()
        .map(|e| json!([e["fix_run"], e["finding"], e["fix"], e["result"]]))
        .collect();
    assert_eq!(
        results,
        [
            json!([run.id, id, "orphan_put_back", "done"]),
            json!([run.id, id, "orphan_put_back", "undone"]),
        ]
    );
    // The run is kept in the store: a Diagnostics opened on it again holds it.
    let path = store_path(&fx.env);
    fx.d.store().flush();
    let conn = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let kept: (String, String) = conn
        .query_row("SELECT fix, result FROM fix_runs", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(kept, ("orphan_put_back".to_string(), "undone".to_string()));
}

/// QA-112: a fix that deletes asks first; nothing runs until you approve, a deny runs
/// nothing, and one approval runs it once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-112
async fn a_fix_that_deletes_asks_first() {
    let fx = fixture(true);
    let id = fx.open(&codes::STORE_ORPHAN, &orphan_place());
    let denied = fx.asked(&app(), &id, "orphan_trash").await;
    let pending = fx.confirm.list(ListState::Pending, 50).await.unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    assert_eq!(pending[0].tool, "diagnostics.fix");
    assert_eq!(pending[0].arguments["fix"], "orphan_trash");
    assert_eq!(pending[0].arguments["finding"], id.as_str());
    assert!(
        pending[0].arguments["will"]
            .as_str()
            .unwrap()
            .starts_with("Move the orphan to the trash for finding"),
        "{:?}",
        pending[0].arguments
    );
    // Asked again while it waits: the same confirmation.
    let same = fx.asked(&app(), &id, "orphan_trash").await;
    assert_eq!(same.confirmation_id, denied.confirmation_id);
    assert_eq!(fx.did.trashed.load(Ordering::SeqCst), 0, "nothing ran yet");

    fx.answer(&denied, Answer::Deny).await;
    let approved = fx.asked(&app(), &id, "orphan_trash").await;
    assert_ne!(approved.confirmation_id, denied.confirmation_id);
    assert_eq!(
        fx.did.trashed.load(Ordering::SeqCst),
        0,
        "a deny runs nothing"
    );
    fx.answer(&approved, Answer::Approve).await;
    wait_for("the approved fix ran", || {
        fx.did.trashed.load(Ordering::SeqCst) == 1
    })
    .await;
    wait_for("its run is kept", || fx.events("fix_ran").len() == 1).await;
    let (finding, runs) = fx.detail(&id);
    assert_eq!(runs.len(), 1, "{runs:?}");
    assert_eq!(runs[0].result, FixResult::Done);
    assert_eq!(finding.state, State::Verifying);
    assert_eq!(fx.did.trashed.load(Ordering::SeqCst), 1, "once");

    // A session that can't be asked, and a core no app can answer, can't run it.
    let quiet = fx
        .fix(&session(CallerKind::Cli, "s_np", true), &id, "orphan_trash")
        .await
        .unwrap_err();
    assert_eq!(quiet.code, "confirm.unavailable", "{quiet:?}");
    fx.confirm.presence().closed();
    let alone = fx.fix(&app(), &id, "orphan_trash").await.unwrap_err();
    assert_eq!(alone.code, "confirm.unavailable", "{alone:?}");
}

/// QA-112, APP-034: a fix that can't be undone asks first, naming its cost (`restart_core`:
/// what it interrupts); it runs on your approval, and its run has no undo.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-112, APP-034
async fn a_fix_that_cant_be_undone_asks_first() {
    let fx = fixture(false);
    let place = Place::new(Component::Process, "lil-core");
    let id = fx.open(&codes::DIAGNOSTICS_STORE_UNAVAILABLE, &place);
    let asked = fx.asked(&app(), &id, "restart_core").await;
    let pending = fx.confirm.list(ListState::Pending, 50).await.unwrap();
    let will = pending[0].arguments["will"].as_str().unwrap().to_string();
    assert!(will.starts_with("Restart the core for finding"), "{will}");
    assert!(
        will.ends_with(
            "What the core is running is interrupted and not run again: running job number 1."
        ),
        "{will}"
    );
    assert_eq!(
        fx.did.restarts.load(Ordering::SeqCst),
        0,
        "not before you answer"
    );
    // Asked again while it waits, its cost now reads otherwise: the same confirmation, its
    // first text.
    let again = fx.asked(&app(), &id, "restart_core").await;
    assert_eq!(again.confirmation_id, asked.confirmation_id);
    assert_eq!(fx.did.asked_cost.load(Ordering::SeqCst), 2);
    let pending = fx.confirm.list(ListState::Pending, 50).await.unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    assert_eq!(pending[0].arguments["will"], will.as_str());
    fx.answer(&asked, Answer::Approve).await;
    wait_for("the core restarted", || {
        fx.did.restarts.load(Ordering::SeqCst) == 1
    })
    .await;
    wait_for("its run is kept", || fx.events("fix_ran").len() == 1).await;
    let (finding, runs) = fx.detail(&id);
    assert_eq!(finding.state, State::Verifying);
    assert_eq!(finding.claim.unwrap()["fix"], "restart_core");
    assert_eq!((runs[0].result, &runs[0].undo), (FixResult::Done, &None));
    let refused = fx.d.undo(&runs[0].id, "t_undo").await.unwrap_err();
    assert_eq!(refused.code, "params.invalid", "{refused:?}");
    assert!(refused.message.contains("can't be undone"), "{refused:?}");
}

/// QA-114: a fix button that changed something claims the finding (`verifying`); its check
/// passing again verifies it, the claim kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-114
async fn claim_by_button_then_detector_pass_verifies() {
    let fx = fixture(true);
    let did = fx.did.clone();
    let run = CheckRun::Own(Arc::new(move || -> CheckFuture {
        let installed = did.installed.load(Ordering::SeqCst);
        Box::pin(async move {
            if installed {
                (CheckState::Ok, "the hook is installed".to_string())
            } else {
                (CheckState::Problem, "no hook — install it".to_string())
            }
        })
    }));
    let check = Check::new("git.pre_commit", Runs::Start, run).expect("its code");
    fx.d.set_checks(vec![check], CheckSources::default());
    let ran = fx.d.run_check("git.pre_commit").await.unwrap();
    let id = ran.finding.expect("the problem opened its finding").id;
    // An agent can't run an offer; you can, after you approve it.
    let agent = fx
        .fix(&session(CallerKind::Mcp, "s_mcp", false), &id, "pre_commit")
        .await
        .unwrap_err();
    assert_eq!(agent.code, "caller.not_allowed", "{agent:?}");
    // You, in a session that can't be asked: it can't ask you, so it can't run.
    let quiet = fx
        .fix(&session(CallerKind::Cli, "s_np", true), &id, "pre_commit")
        .await
        .unwrap_err();
    assert_eq!(quiet.code, "confirm.unavailable", "{quiet:?}");
    let asked = fx.asked(&app(), &id, "pre_commit").await;
    fx.answer(&asked, Answer::Approve).await;
    wait_for("the hook is installed", || {
        fx.did.installed.load(Ordering::SeqCst)
    })
    .await;
    wait_for("its run is kept", || fx.events("fix_ran").len() == 1).await;
    let (finding, _) = fx.detail(&id);
    assert_eq!(finding.state, State::Verifying);
    let claim = finding.claim.expect("claimed by the button");
    assert_eq!(
        (&claim["by"], &claim["fix"]),
        (&json!("button"), &json!("pre_commit"))
    );

    let ran = fx.d.run_check("git.pre_commit").await.unwrap();
    assert_eq!(ran.check.state, CheckState::Ok);
    let (finding, _) = fx.detail(&id);
    assert_eq!(finding.state, State::VerifiedFixed);
    assert_eq!(
        finding.claim,
        Some(claim),
        "the claim stays, for a later come-back"
    );
}

/// PDF-R12, QA-114: a `Fixes: F-<id>` line anywhere in a commit message is read as the bug-fix
/// check reads it; the build's list pairs each id with its newest commit's time, and claims
/// each open, unclaimed finding it names whose newest occurrence is older than that commit
/// (`verifying`, by the build).
#[test] // spec: QA-114
fn claim_by_trailer_from_build_claims() {
    let message = "Mend the thumbnail cache\n\nThe cache dropped its index.\nfixes: F-0a1b2c\n\
                   It is read anywhere, any case.\n  Fixes: F-111111\nFixes: not-a-finding\n\
                   Fixes: F-ABCDEF\n\nCo-Authored-By: a helper\n";
    assert_eq!(fixes_in_message(message), ["F-0a1b2c"]);
    assert_eq!(
        claims_of("F-0a1b2c@1700000000,F-222222,F-ABCDEF@1,F-333333@later,F-444444@1700000001"),
        [
            ("F-0a1b2c".to_string(), 1_700_000_000_000),
            ("F-444444".to_string(), 1_700_000_001_000)
        ],
        "LIL_FIX_CLAIMS"
    );
    // This crate's build ran its script: whatever the commits say, the list is finding ids.
    assert!(
        build_claims()
            .iter()
            .all(|(id, at)| id.starts_with("F-") && id.len() == 8 && *at > 0)
    );

    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, _bus) = diagnostics(&env, &clock);
    let place = Place::new(Component::Workspace, WS);
    d.report(&codes::USAGE_PENDING, place.clone(), "pending", Value::Null);
    let id = lil_core::diagnostics::finding_id(codes::USAGE_PENDING.code, &place);
    let happened = ms(clock.utc_now());
    // A commit from before the problem last happened fixes nothing it knew of.
    let before = (id.clone(), happened - 1);
    assert!(d.claim_from_build(&[before], "0.1.0+local").is_empty());
    let fix = (id.clone(), happened + 1);
    let claimed = d.claim_from_build(
        &[fix.clone(), ("F-ffffff".into(), happened + 1)],
        "0.1.0+local",
    );
    assert_eq!(claimed.len(), 1, "{claimed:?}");
    assert_eq!(claimed[0].state, State::Verifying);
    let claim = claimed[0].claim.clone().unwrap();
    assert_eq!(
        (&claim["by"], &claim["build"]),
        (&json!("build"), &json!("0.1.0+local"))
    );
    // Claimed already: the next start doesn't claim it again.
    assert!(
        d.claim_from_build(std::slice::from_ref(&fix), "0.1.0+local")
            .is_empty()
    );

    // It happens again after that commit: it came back, and the same commit doesn't claim it
    // again, even in a build of a later version.
    clock.advance(Duration::from_secs(1));
    d.report(&codes::USAGE_PENDING, place.clone(), "pending", Value::Null);
    let back = d.finding(&id).unwrap().finding;
    assert_eq!(back.state, State::CameBack);
    assert_eq!(back.came_back_after, Some(json!({"build": "0.1.0+local"})));
    assert!(
        d.claim_from_build(std::slice::from_ref(&fix), "0.1.0+local")
            .is_empty()
    );
    assert!(
        d.claim_from_build(std::slice::from_ref(&fix), "0.2.0+local")
            .is_empty(),
        "a version bump with no new commit"
    );
    // A later commit naming it claims it.
    let later = (id.clone(), ms(clock.utc_now()) + 1);
    assert_eq!(
        d.claim_from_build(&[later], "0.2.0+local").len(),
        1,
        "a second fix"
    );
}

/// QA-114: a claimed finding no detector or check can test is verified by 5 good runs of what
/// failed, counted only after the claim and across core starts.
#[test] // spec: QA-114
fn finding_without_a_detector_verifies_after_5_good_runs() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let place = Place::new(Component::Process, "lil-core");
    let code = &codes::CAP_RESERVATIONS_HELD;
    let id = {
        let (d, _bus) = diagnostics(&env, &clock);
        d.report(code, place.clone(), "reservations held", Value::Null);
        let id = lil_core::diagnostics::finding_id(code.code, &place);
        // A run before the claim doesn't count.
        assert!(d.good_run(code, &place).is_none());
        let marked = d.mark_fixed(&id).unwrap();
        assert_eq!(marked[0].state, State::Verifying);
        assert_eq!(marked[0].claim.as_ref().unwrap()["by"], "you");
        for n in 1..GOOD_RUNS {
            let f = d.good_run(code, &place).unwrap();
            assert_eq!(
                (f.state, &f.claim.unwrap()["good_runs"]),
                (State::Verifying, &json!(n))
            );
        }
        d.store().close();
        id
    };
    // The count lasts across a restart: the fifth run verifies it.
    let (d, _bus) = diagnostics(&env, &clock);
    let f = d.good_run(code, &place).unwrap();
    assert_eq!(f.state, State::VerifiedFixed);
    assert_eq!(f.claim.unwrap()["good_runs"], GOOD_RUNS);
    assert_eq!(d.finding(&id).unwrap().finding.state, State::VerifiedFixed);
    // A closed finding can't be marked as fixed.
    assert_eq!(d.mark_fixed(&id), Err(Refused::Closed(id.clone())));
}

/// QA-114: the finding a fix button claimed occurs again: it came back after that fix.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-114
async fn occurrence_after_claim_is_came_back_after_that_fix() {
    let fx = fixture(true);
    let place = orphan_place();
    let id = fx.open(&codes::STORE_ORPHAN, &place);
    let Ok(FixAnswer::Ran(_)) = fx.fix(&app(), &id, "orphan_put_back").await else {
        panic!("the fix ran");
    };
    fx.clock.advance(Duration::from_secs(1));
    fx.d.report(&codes::STORE_ORPHAN, place, "an orphan again", Value::Null);
    let (finding, _) = fx.detail(&id);
    assert_eq!(finding.state, State::CameBack);
    assert_eq!(
        finding.came_back_after,
        Some(json!({"fix": "orphan_put_back"}))
    );
    assert_eq!(finding.claim, None);
    let changes: Vec<(Value, Value)> = fx
        .events("finding_changed")
        .into_iter()
        .map(|e| (e["state"].clone(), e["was"].clone()))
        .collect();
    assert_eq!(
        changes[1..],
        [
            (json!("verifying"), json!("new")),
            (json!("came_back"), json!("verifying"))
        ]
    );
}

/// QA-114: nothing is verified by time alone: findings claimed by you, by a fix button and by a
/// build stay `verifying` through a year with no run, whatever reads them, and after the store
/// is opened again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-114
async fn nothing_verifies_by_time_alone() {
    let fx = fixture(true);
    let yours = fx.open(
        &codes::USAGE_PENDING,
        &Place::new(Component::Process, "lil-core"),
    );
    fx.d.mark_fixed(&yours).unwrap();
    let button = fx.open(&codes::STORE_ORPHAN, &orphan_place());
    let Ok(FixAnswer::Ran(_)) = fx.fix(&app(), &button, "orphan_put_back").await else {
        panic!("the fix ran");
    };
    let built = fx.open(
        &codes::CAP_RESERVATIONS_HELD,
        &Place::new(Component::Process, "lil-core"),
    );
    let commit = (built.clone(), ms(fx.clock.utc_now()) + 1);
    assert_eq!(fx.d.claim_from_build(&[commit], "0.1.0+local").len(), 1);
    let ids = [yours, button, built];
    let states = |d: &Diagnostics| -> Vec<State> {
        ids.iter()
            .map(|id| d.finding(id).unwrap().finding.state)
            .collect()
    };
    for _ in 0..365 {
        fx.clock.advance(Duration::from_secs(24 * 60 * 60));
        fx.d.clock_moved();
        assert!(
            fx.d.findings(None, None)
                .findings
                .iter()
                .all(|f| f.state == State::Verifying)
        );
    }
    assert_eq!(states(&fx.d), [State::Verifying; 3]);
    assert_eq!(fx.d.store().failed_writes(), 0);
    fx.d.store().close();
    let (d, _bus) = diagnostics(&fx.env, &fx.clock);
    assert_eq!(
        states(&d),
        [State::Verifying; 3],
        "after the store is opened again"
    );
    let claims: Vec<Value> = ids
        .iter()
        .map(|id| d.finding(id).unwrap().finding.claim.unwrap()["by"].clone())
        .collect();
    assert_eq!(claims, [json!("you"), json!("button"), json!("build")]);
}

/// QA-114: an occurrence between good runs makes the finding come back, its claim and count
/// gone; claimed again, it needs all 5 good runs from the start.
#[test] // spec: QA-114
fn an_occurrence_between_good_runs_resets_the_count() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, _bus) = diagnostics(&env, &clock);
    let place = Place::new(Component::Process, "lil-core");
    let code = &codes::CAP_RESERVATIONS_HELD;
    d.report(code, place.clone(), "reservations held", Value::Null);
    let id = lil_core::diagnostics::finding_id(code.code, &place);
    d.mark_fixed(&id).unwrap();
    for _ in 0..3 {
        d.good_run(code, &place).unwrap();
    }
    clock.advance(Duration::from_secs(1));
    d.report(code, place.clone(), "reservations held", Value::Null);
    let back = d.finding(&id).unwrap().finding;
    assert_eq!((back.state, back.claim), (State::CameBack, None));
    assert!(d.good_run(code, &place).is_none(), "no claim, no count");
    d.mark_fixed(&id).unwrap();
    for n in 1..GOOD_RUNS {
        let f = d.good_run(code, &place).unwrap();
        assert_eq!(
            (f.state, &f.claim.unwrap()["good_runs"]),
            (State::Verifying, &json!(n))
        );
    }
    assert_eq!(
        d.good_run(code, &place).unwrap().state,
        State::VerifiedFixed
    );
}

/// QA-112: two undos of one run at once: one undoes it, the other is refused, and the work's
/// undo runs once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-112
async fn an_undo_in_flight_is_not_run_twice() {
    let fx = fixture(true);
    let id = fx.open(&codes::STORE_ORPHAN, &orphan_place());
    let Ok(FixAnswer::Ran(run)) = fx.fix(&app(), &id, "orphan_put_back").await else {
        panic!("the fix ran");
    };
    fx.did.hold_undo.store(true, Ordering::SeqCst);
    let first = {
        let (d, run) = (fx.d.clone(), run.id.clone());
        tokio::spawn(async move { d.undo(&run, "t_first").await })
    };
    wait_for("the first undo began", || {
        fx.did.undo_calls.load(Ordering::SeqCst) == 1
    })
    .await;
    let second = fx.d.undo(&run.id, "t_second").await.unwrap_err();
    assert_eq!(second.code, "params.invalid", "{second:?}");
    assert!(
        second.message.contains("being undone already"),
        "{second:?}"
    );
    fx.did.release.notify_one();
    let undone = first.await.unwrap().expect("the first undo");
    assert_eq!(undone.result, FixResult::Undone);
    assert_eq!(fx.did.undo_calls.load(Ordering::SeqCst), 1);
    assert_eq!(fx.did.undone.load(Ordering::SeqCst), 1);
    let third = fx.d.undo(&run.id, "t_third").await.unwrap_err();
    assert!(third.message.contains("is undone"), "{third:?}");
}

/// QA-112, QA-114: an undo takes back the claim its own run made, whatever the finding's state
/// now (verified by its check, or snoozed); a claim a later run made stays.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-112, QA-114
async fn an_undo_takes_back_only_its_own_runs_claim() {
    let fx = fixture(true);
    let place = orphan_place();
    let id = fx.open(&codes::STORE_ORPHAN, &place);
    let put_back = |fx: &Fx| {
        let id = id.clone();
        let d = fx.d.clone();
        async move {
            match d.fix(&id, "orphan_put_back", &app(), "t").await {
                Ok(FixAnswer::Ran(run)) => run,
                other => panic!("the fix ran: {other:?}"),
            }
        }
    };
    // Run A, then run B: B's claim holds; undoing A leaves it.
    let a = put_back(&fx).await;
    let b = put_back(&fx).await;
    fx.d.undo(&a.id, "t_a").await.unwrap();
    let (finding, _) = fx.detail(&id);
    assert_eq!(finding.state, State::Verifying);
    assert_eq!(finding.claim.unwrap()["fix_run"], b.id.as_str());

    // Verified since (5 good runs): undoing B still takes its claim back.
    for _ in 0..GOOD_RUNS {
        fx.d.good_run(&codes::STORE_ORPHAN, &place);
    }
    assert_eq!(fx.detail(&id).0.state, State::VerifiedFixed);
    fx.d.undo(&b.id, "t_b").await.unwrap();
    let (finding, _) = fx.detail(&id);
    assert_eq!((finding.state, finding.claim), (State::VerifiedFixed, None));

    // Snoozed since: the same.
    fx.clock.advance(Duration::from_secs(1));
    fx.d.report(&codes::STORE_ORPHAN, place.clone(), "again", Value::Null);
    let c = put_back(&fx).await;
    let until = fx.clock.utc_now() + Duration::from_secs(3600);
    fx.d.snooze(&id, ms(until)).unwrap();
    assert_eq!(fx.detail(&id).0.state, State::Snoozed);
    fx.d.undo(&c.id, "t_c").await.unwrap();
    let (finding, _) = fx.detail(&id);
    assert_eq!((finding.state, finding.claim), (State::Snoozed, None));
}

/// QA-112: a fix that can't run changes nothing: one another task builds says so, one that isn't
/// the finding's is refused, and a closed finding is fixed by none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-112
async fn fixes_that_cant_run_change_nothing() {
    let fx = fixture(false);
    let lock = fx.open(
        &codes::GIT_LOCK_STALE,
        &Place::new(Component::Workspace, WS),
    );
    let orphan = fx.open(&codes::STORE_ORPHAN, &orphan_place());
    for (id, fix, task) in [
        (&lock, "remove_stale_lock", "plan DF Task 28"),
        (&orphan, "orphan_put_back", "plan DF Task 29"),
        (&orphan, "orphan_trash", "plan DF Task 29"),
    ] {
        let refused = fx.fix(&app(), id, fix).await.unwrap_err();
        assert_eq!(refused.code, "diagnostics.fix_failed", "{fix}: {refused:?}");
        assert!(
            refused
                .message
                .contains(&format!("is not built yet ({task})")),
            "{fix}: {refused:?}"
        );
    }
    assert!(
        fx.confirm
            .list(ListState::Pending, 50)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(fx.events("fix_ran").is_empty());

    let other = fx.fix(&app(), &orphan, "restart_core").await.unwrap_err();
    assert_eq!(other.code, "params.invalid", "{other:?}");
    let none = fx.fix(&app(), &orphan, "no_such_fix").await.unwrap_err();
    assert_eq!(none.code, "params.invalid", "{none:?}");
    let unknown = fx.fix(&app(), "F-000000", "show_job").await.unwrap_err();
    assert_eq!(unknown.code, "diagnostics.finding_unknown", "{unknown:?}");
    fx.d.dismiss(&lock).unwrap();
    let closed = fx
        .fix(&app(), &lock, "remove_stale_lock")
        .await
        .unwrap_err();
    assert_eq!(
        closed.code, "diagnostics.fix_failed",
        "not built comes first"
    );
}

/// The fix tools through a real core (Appendix M "Tools"): its one finding (a store it can't
/// write), `restart_core` with no app to ask, a fix that isn't the finding's, "Mark as fixed"
/// and an unknown fix run.
#[test] // spec: QA-112, QA-114
fn the_fix_tools_run_through_a_core() {
    let env = TestEnv::new();
    let path = store_path(&env);
    write_file(&path, b"");
    set_readonly(&path, true);
    {
        let _core = CoreFixture::start(&env);
        let mut pipe = RawPipe::connect(&env);
        let hello = pipe.hello(json!({ "workspace": "none" }));
        assert_eq!(hello["result"]["status"], "ok", "hello: {hello}");
        let listed = pipe.tool_ok("diagnostics.findings", json!({}), None);
        let id = listed["findings"][0]["id"].as_str().unwrap().to_string();
        assert_eq!(
            listed["findings"][0]["code"],
            "diagnostics.store_unavailable"
        );

        let alone = pipe.tool(
            "diagnostics.fix",
            json!({"finding": id, "fix": "restart_core"}),
            Some("k-restart"),
        );
        assert_eq!(alone["error"]["code"], "confirm.unavailable", "{alone}");
        let other = pipe.tool(
            "diagnostics.fix",
            json!({"finding": id, "fix": "show_job"}),
            Some("k-show"),
        );
        assert_eq!(other["error"]["code"], "params.invalid", "{other}");
        let marked = pipe.tool_ok("diagnostics.mark_fixed", json!({"id": id}), Some("k-mark"));
        assert_eq!(marked["findings"][0]["state"], "verifying", "{marked}");
        assert_eq!(marked["findings"][0]["claim"]["by"], "you", "{marked}");
        let unknown = pipe.tool(
            "diagnostics.undo",
            json!({"fix_run": "fr_0000000000000001"}),
            Some("k-undo"),
        );
        assert_eq!(
            unknown["error"]["code"], "diagnostics.finding_unknown",
            "{unknown}"
        );
    }
    set_readonly(&path, false);
}

/// Makes `path` read-only, or writable again.
#[allow(
    clippy::disallowed_methods,
    reason = "a test makes the store read-only"
)]
fn set_readonly(path: &Path, readonly: bool) {
    let mut perms = std::fs::metadata(path).unwrap().permissions();
    perms.set_readonly(readonly);
    std::fs::set_permissions(path, perms).unwrap();
}
