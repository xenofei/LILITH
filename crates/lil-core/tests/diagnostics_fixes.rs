//! Fixes as buttons and the fix lifecycle (QA-003, QA-112, QA-114; PDF-R11, PDF-R12; Appendix
//! M "Fixes", "Claims from commits", "A finding"): `Diagnostics` in process with a fake clock,
//! the confirmations built directly (an app "connects" by `UiPresence::opened` and answers
//! through `Confirm::answer`), and the fix tools through a real test-channel core.
//!
//! The tests that need a fix that can be undone, or one that deletes, give `orphan_put_back` and
//! `orphan_trash` a test work of their own (`Fixes::with_work`), with Appendix M's label, asking
//! and undo (their own work is `tests/orphans.rs`'s); a fix not built yet is pinned with
//! `NotBuilt` the same way. `remove_stale_lock` runs its own work on a fake `index.lock` in a
//! temporary folder, never a real repository's. Wall-clock durations are failure deadlines only
//! (QA-031).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use futures_util::future::BoxFuture;
use lil_core::confirm::{Confirm, ListState, McpConfirmation, NoNotificationPath, UiPresence};
use lil_core::desktop::DesktopSettingsStore;
use lil_core::diagnostics::checks::{CheckFuture, CheckRun, Runs};
use lil_core::diagnostics::detectors::{WorkspaceGit, registry as detectors};
use lil_core::diagnostics::fixes::{build_claims, claims_of};
use lil_core::diagnostics::store::ms;
use lil_core::diagnostics::{
    Check, CheckSources, CheckState, Component, CoreRestart, DIAGNOSTICS_TOPIC, DetectorSources,
    Diagnostics, DiagnosticsSources, Finding, FixAnswer, FixResult, FixWork, Fixes, GOOD_RUNS,
    NotBuilt, Place, Ran, Refused, STORE_FILE, State, Store, finding_id, fixes_at,
};
use lil_core::events::{CORE_PROCESS, EventBus, Op, Reporter, panics};
use lil_core::index::{Index, Scope};
use lil_core::interchange::load_registrations;
use lil_core::session::Session;
use lil_core::state::{StateDb, StateRegistry, StateScope};
use lil_core::store::{FailPoints, GitGate};
use lil_core::telemetry::PowerSettings;
use lil_core::transport::ConnObserver as _;
use lil_core::{CoreConfig, start_in_thread};
use lil_platform::desktop_fake::FakeDesktop;
use lil_platform::fs::SystemProbe;
use lil_platform::{Clock, IdSource};
use lil_protocol::app::{Answer, AppSessionRun, ConfirmationAnswerParams};
use lil_protocol::codes_meta::FixId;
use lil_protocol::commit_trailers::fixes_in_message;
use lil_protocol::{CallerKind, CodeSpec, ErrorBody, PendingConfirmation, codes};
use lil_testkit::files::write_file;
use lil_testkit::{CoreFixture, FakeClock, RawPipe, SeqIds, TestEnv};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};

/// A workspace id, as a place's subject.
const WS: &str = "0123456789abcdef";
/// The operation the tests' background failures and good runs are met by.
const OP: Op<'static> = Op::of("test.op");
/// How long a confirmation lives (Appendix F).
const LIFETIME: Duration = Duration::from_secs(30 * 60);

/// What the test works of `orphan_put_back` and `orphan_trash` did.
#[derive(Default)]
struct Did {
    put_back: AtomicU64,
    undone: AtomicU64,
    trashed: AtomicU64,
    /// The trash's test work fails.
    trash_fails: AtomicBool,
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

    fn undo<'a>(
        &'a self,
        _d: &'a Diagnostics,
        undo: Option<&'a Value>,
    ) -> BoxFuture<'a, Result<(), String>> {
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
            if self.0.trash_fails.load(Ordering::SeqCst) {
                return Err("the trash can't be reached".to_string());
            }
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
    fixture_with(test_works, |fixes| fixes)
}

/// [`fixture`], its fixes changed by `edit` before they are set.
fn fixture_with(test_works: bool, edit: impl FnOnce(Fixes) -> Fixes) -> Fx {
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
    d.set_fixes(edit(fixes));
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
            .starts_with("Move the orphan to the trash."),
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

/// QA-112: an approval that comes when the problem is over runs nothing, and says so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-112
async fn an_approval_that_runs_nothing_says_so() {
    let fx = fixture(true);
    let id = fx.open(&codes::STORE_ORPHAN, &orphan_place());
    let asked = fx.asked(&app(), &id, "orphan_trash").await;
    fx.d.dismiss(&id).expect("dismissed while it waits");
    fx.answer(&asked, Answer::Approve).await;
    wait_for("the answer to the approval", || {
        fx.events("fix_ran").len() == 1
    })
    .await;
    let ran = fx.events("fix_ran").remove(0);
    assert_eq!(
        (&ran["finding"], &ran["fix"], &ran["result"]),
        (&json!(id), &json!("orphan_trash"), &json!("failed")),
        "{ran}"
    );
    let why = ran["error"]["message"].as_str().expect("why");
    assert!(why.contains("the problem was over"), "{ran}");
    assert_eq!(fx.did.trashed.load(Ordering::SeqCst), 0, "nothing ran");
    assert_eq!(fx.detail(&id).0.state, State::Dismissed);
}

/// QA-112, QA-111: a fix you approved that then fails has no call to fail, so its `fix_ran`
/// says why (`error`, `diagnostics.fix_failed`), for the panel to show with its page.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-112, QA-111
async fn an_approved_fix_that_fails_says_why() {
    let fx = fixture(true);
    fx.did.trash_fails.store(true, Ordering::SeqCst);
    let id = fx.open(&codes::STORE_ORPHAN, &orphan_place());
    let asked = fx.asked(&app(), &id, "orphan_trash").await;
    fx.answer(&asked, Answer::Approve).await;
    wait_for("its run is kept", || fx.events("fix_ran").len() == 1).await;
    let ran = fx.events("fix_ran").remove(0);
    assert_eq!(ran["result"], "failed", "{ran}");
    assert_eq!(
        ran["error"],
        json!({"code": "diagnostics.fix_failed", "message": "the trash can't be reached"}),
        "{ran}"
    );
    let (finding, runs) = fx.detail(&id);
    assert_eq!(runs[0].result, FixResult::Failed);
    assert_eq!(finding.claim, None, "a failed run claims nothing");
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
    assert!(will.starts_with("Restart the core."), "{will}");
    // It says plainly what a restart interrupts and what it leaves alone.
    assert!(
        will.ends_with(
            "What the core is running is interrupted and not run again: running job number 1. \
             Open documents keep working and keep autosaving; AI and workspace actions wait \
             until the core is back."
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

/// A late heartbeat at an app's place (`process:lil-<app>`) offers no fix: restarting the core
/// can't restart the app's detector and would end the core's work, so `restart_core` is no fix
/// of it there; at the core's place it is, and asks first.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-112, QA-117
async fn a_late_app_heartbeat_offers_no_core_restart() {
    let fx = fixture(false);
    let at_app = fx.open(
        &codes::DIAGNOSTICS_HEARTBEAT_MISSED,
        &Place::new(Component::Process, "lil-image"),
    );
    let refused = fx.fix(&app(), &at_app, "restart_core").await.unwrap_err();
    assert_eq!(refused.code, "params.invalid", "{refused:?}");
    assert!(refused.message.ends_with("its fixes: none"), "{refused:?}");
    assert_eq!(fx.did.asked_cost.load(Ordering::SeqCst), 0);
    assert!(
        fx.confirm
            .list(ListState::Pending, 50)
            .await
            .unwrap()
            .is_empty()
    );

    let at_core = fx.open(
        &codes::DIAGNOSTICS_HEARTBEAT_MISSED,
        &Place::new(Component::Process, "lil-core"),
    );
    fx.asked(&app(), &at_core, "restart_core").await;
}

/// The fixes a finding offers (`diagnostics.finding`'s `fixes`, the app's buttons) are
/// `fixes_at`'s for its code and place, in order, each with the registry's label, asking and
/// undo: a late heartbeat at an app's place offers no "Restart the core", and a core that runs no
/// fixes offers none.
#[test] // spec: QA-003, QA-112
fn a_findings_offered_fixes_are_fixes_at_with_the_registrys_words() {
    let fx = fixture(false);
    let image = Place::new(Component::Process, "lil-image");
    let core = Place::new(Component::Process, "lil-core");
    let cases = [
        (&codes::DIAGNOSTICS_HEARTBEAT_MISSED, image.clone()),
        (&codes::DIAGNOSTICS_HEARTBEAT_MISSED, core.clone()),
        (&codes::STORE_ORPHAN, orphan_place()),
        (
            &codes::CHECK_GIT_FLOOR,
            Place::new(Component::Check, "git_floor"),
        ),
        (&codes::JOB_HELD, core.clone()),
        (&codes::UI_FROZEN, image.clone()),
        (&codes::CORE_NOT_ANSWERING, image.clone()),
    ];
    for (code, place) in &cases {
        let offered = fx.d.fix_offers(code.code, place.as_str());
        let ids: Vec<&str> = offered.iter().map(|o| o.id).collect();
        let wanted: Vec<&str> = fixes_at(code.code, place.as_str())
            .iter()
            .map(|f| f.id())
            .collect();
        assert_eq!(ids, wanted, "{} at {place}", code.code);
        for offer in &offered {
            let label = offer.label;
            assert!(
                !label.is_empty() && !label.contains('_') && !label.contains('.'),
                "{label:?} is plain words"
            );
        }
    }
    let heartbeat_at = |place: &Place| {
        fx.d.fix_offers(codes::DIAGNOSTICS_HEARTBEAT_MISSED.code, place.as_str())
    };
    assert!(heartbeat_at(&image).is_empty(), "no fix at an app's place");
    let restart = &heartbeat_at(&core)[0];
    assert_eq!(
        serde_json::to_value(restart).unwrap(),
        json!({"id": "restart_core", "label": "Restart the core", "asks": true, "undo": "none"})
    );
    let orphan =
        fx.d.fix_offers(codes::STORE_ORPHAN.code, orphan_place().as_str());
    assert_eq!(
        serde_json::to_value(&orphan).unwrap(),
        json!([
            {"id": "orphan_put_back", "label": "Put the orphan back", "asks": false,
             "undo": "undoable"},
            {"id": "orphan_trash", "label": "Move the orphan to the trash", "asks": true,
             "undo": "undoable"},
        ])
    );
    let check =
        fx.d.fix_offers(codes::CHECK_GIT_FLOOR.code, "check:git_floor");
    assert_eq!(
        serde_json::to_value(&check).unwrap(),
        json!([{"id": "run_check_again", "label": "Run the check again", "asks": false,
                "undo": "nothing"}])
    );

    let env = TestEnv::new();
    let (bare, _bus) = diagnostics(&env, &FakeClock::new());
    assert!(
        bare.fix_offers(codes::STORE_ORPHAN.code, orphan_place().as_str())
            .is_empty(),
        "a core that runs no fixes offers none"
    );
}

/// A setup suggestion (owner decision 2026-12-20): `diagnostics.checks` lists one only while
/// its check's last result is `info`; an agent, a non-interactive session, a fix the check
/// doesn't suggest and an unknown check are refused before anything is asked.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-112
async fn a_setup_suggestion_is_offered_only_while_info_and_never_to_an_agent() {
    let fx = fixture(false);
    let state = Arc::new(std::sync::Mutex::new(CheckState::Info));
    let now = state.clone();
    let run = CheckRun::Own(Arc::new(move || -> CheckFuture {
        let state = *now.lock().unwrap();
        Box::pin(async move { (state, "the rules".to_string()) })
    }));
    let check = Check::new("claude.rules", Runs::Start, run).expect("a check code");
    fx.d.set_checks(vec![check], CheckSources::default());
    let row = |d: &Diagnostics| {
        let checks = d.checks();
        serde_json::to_value(&checks[0]).unwrap()
    };
    assert!(row(&fx.d).get("suggestion").is_none(), "not before it ran");
    fx.d.run_check("claude.rules").await.expect("it runs");
    let listed = row(&fx.d);
    assert_eq!(
        listed["suggestion"]["fix"],
        json!({"id": "claude_rules", "label": "Add the Claude Code rules", "asks": true,
               "undo": "none"}),
        "{listed}"
    );
    let refused = |s: Session, check: &'static str, fix: &'static str| {
        let d = fx.d.clone();
        async move {
            d.suggested_fix(check, fix, &s, "t_test")
                .await
                .expect_err("refused")
                .code
        }
    };
    assert_eq!(
        refused(
            session(CallerKind::Mcp, "s_mcp", false),
            "claude.rules",
            "claude_rules"
        )
        .await,
        "caller.not_allowed"
    );
    assert_eq!(
        refused(
            session(CallerKind::Ui("test".into()), "s_q", true),
            "claude.rules",
            "claude_rules"
        )
        .await,
        "confirm.unavailable"
    );
    assert_eq!(
        refused(app(), "claude.rules", "pre_commit").await,
        "params.invalid"
    );
    assert_eq!(
        refused(app(), "no.such", "claude_rules").await,
        "diagnostics.finding_unknown"
    );
    assert!(
        fx.confirm
            .list(ListState::Pending, 50)
            .await
            .unwrap()
            .is_empty(),
        "nothing was asked"
    );

    // Once the check is ok, it suggests nothing.
    *state.lock().unwrap() = CheckState::Ok;
    fx.d.run_check("claude.rules").await.expect("it runs");
    assert!(row(&fx.d).get("suggestion").is_none(), "{}", row(&fx.d));
    assert_eq!(
        refused(app(), "claude.rules", "claude_rules").await,
        "params.invalid"
    );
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
/// check reads it; the build's list gives each id its newest commit's time and its number of
/// fix commits, and claims
/// each open, unclaimed finding it names whose newest occurrence is older than that commit
/// (`verifying`, by the build).
#[test] // spec: QA-114
fn claim_by_trailer_from_build_claims() {
    let message = "Mend the thumbnail cache\n\nThe cache dropped its index.\nfixes: F-0a1b2c\n\
                   It is read anywhere, any case.\n  Fixes: F-111111\nFixes: not-a-finding\n\
                   Fixes: F-ABCDEF\n\nCo-Authored-By: a helper\n";
    assert_eq!(fixes_in_message(message), ["F-0a1b2c"]);
    assert_eq!(
        claims_of(
            "F-0a1b2c@1700000000@1,F-222222,F-ABCDEF@1@1,F-333333@later@1,F-444444@1700000001@2,\
             F-555555@1700000002"
        ),
        [
            ("F-0a1b2c".to_string(), 1_700_000_000_000, 1),
            ("F-444444".to_string(), 1_700_000_001_000, 2)
        ],
        "LIL_FIX_CLAIMS"
    );
    // This crate's build ran its script: whatever the commits say, the list is finding ids.
    assert!(
        build_claims()
            .iter()
            .all(|(id, at, n)| id.starts_with("F-") && id.len() == 8 && *at > 0 && *n > 0)
    );

    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, _bus) = diagnostics(&env, &clock);
    let place = Place::new(Component::Workspace, WS);
    d.report(&codes::USAGE_PENDING, place.clone(), "pending", Value::Null);
    let id = lil_core::diagnostics::finding_id(codes::USAGE_PENDING.code, &place);
    let happened = ms(clock.utc_now());
    // A commit from before the problem last happened fixes nothing it knew of.
    let before = (id.clone(), happened - 1, 1);
    assert!(d.claim_from_build(&[before], "0.1.0+local").is_empty());
    let fix = (id.clone(), happened + 1, 1);
    let claimed = d.claim_from_build(
        &[fix.clone(), ("F-ffffff".into(), happened + 1, 1)],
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
    let later = (id.clone(), ms(clock.utc_now()) + 1, 2);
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
    let good_run = |d: &Diagnostics| d.good_run(code, Component::Process, "lil-core", OP);
    let id = {
        let (d, _bus) = diagnostics(&env, &clock);
        Reporter::report(
            &*d,
            code,
            Component::Process,
            "lil-core",
            OP,
            "reservations held",
            Value::Null,
        );
        let id = lil_core::diagnostics::finding_id(code.code, &place);
        // A run before the claim doesn't count.
        assert!(good_run(&d).is_none());
        let marked = d.mark_fixed(&id).unwrap();
        assert_eq!(marked[0].state, State::Verifying);
        assert_eq!(marked[0].claim.as_ref().unwrap()["by"], "you");
        for n in 1..GOOD_RUNS {
            let f = good_run(&d).unwrap();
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
    let f = good_run(&d).unwrap();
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
    let commit = (built.clone(), ms(fx.clock.utc_now()) + 1, 1);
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
    let report = || {
        let message = "reservations held";
        Reporter::report(
            &*d,
            code,
            Component::Process,
            "lil-core",
            OP,
            message,
            Value::Null,
        );
    };
    let good_run = || d.good_run(code, Component::Process, "lil-core", OP);
    report();
    let id = lil_core::diagnostics::finding_id(code.code, &place);
    d.mark_fixed(&id).unwrap();
    for _ in 0..3 {
        good_run().unwrap();
    }
    clock.advance(Duration::from_secs(1));
    report();
    let back = d.finding(&id).unwrap().finding;
    assert_eq!((back.state, back.claim), (State::CameBack, None));
    assert!(good_run().is_none(), "no claim, no count");
    d.mark_fixed(&id).unwrap();
    for n in 1..GOOD_RUNS {
        let f = good_run().unwrap();
        assert_eq!(
            (f.state, &f.claim.unwrap()["good_runs"]),
            (State::Verifying, &json!(n))
        );
    }
    assert_eq!(good_run().unwrap().state, State::VerifiedFixed);
}

/// QA-114 through the core's reporting route: a background failure's `passed` (no detector,
/// check or alert's clear tests it) is a good run of the operation that failed, so it verifies
/// a claimed finding at the 5th and leaves an unclaimed one as it is; an alert's clear
/// (`cap.alert`) verifies its finding at its first `passed`.
#[test] // spec: QA-114
fn the_routes_pass_is_a_good_run_for_a_background_failure() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics(&env, &clock);
    bus.set_reporter(&(d.clone() as Arc<dyn Reporter>));
    let sink = bus.diagnostics_sink().at(Component::Process, CORE_PROCESS);
    let code = &codes::CORE_RECORD_FAILED;
    sink.report(code, OP, "a record was lost", Value::Null);
    let id =
        lil_core::diagnostics::finding_id(code.code, &Place::new(Component::Process, CORE_PROCESS));
    let state = |id: &str| d.finding(id).unwrap().finding;
    sink.passed(code, OP);
    assert_eq!(
        state(&id).state,
        State::New,
        "a run before a claim doesn't count"
    );
    d.mark_fixed(&id).unwrap();
    for n in 1..GOOD_RUNS {
        sink.passed(code, OP);
        let f = state(&id);
        assert_eq!(
            (f.state, &f.claim.unwrap()["good_runs"]),
            (State::Verifying, &json!(n))
        );
    }
    sink.passed(code, OP);
    assert_eq!(state(&id).state, State::VerifiedFixed);

    let cap = bus.diagnostics_sink().at(Component::Cap, "suite");
    cap.report(&codes::CAP_ALERT, OP, "a cap alert", Value::Null);
    let cap_id =
        lil_core::diagnostics::finding_id("cap.alert", &Place::new(Component::Cap, "suite"));
    assert_eq!(state(&cap_id).state, State::New);
    cap.passed(&codes::CAP_ALERT, OP);
    assert_eq!(state(&cap_id).state, State::VerifiedFixed);
}

/// The route's pass is a good run, of a background code or not: it closes neither an unclaimed
/// finding nor what the operation met on another subject.
#[test] // spec: QA-114
fn the_routes_pass_never_closes_what_another_operation_met() {
    for code in [&codes::CORE_UPKEEP_FAILED, &codes::MANIFEST_NEEDS_REPAIR] {
        never_closes_what_another_operation_met(code);
    }
}

fn never_closes_what_another_operation_met(code: &'static CodeSpec) {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics(&env, &clock);
    bus.set_reporter(&(d.clone() as Arc<dyn Reporter>));
    let sink = bus.diagnostics_sink().at(Component::Process, CORE_PROCESS);
    let (one, other) = (
        Op::new("tools.dispatch", "a"),
        Op::new("tools.dispatch", "b"),
    );
    sink.report(code, one, "a fault", Value::Null);
    clock.advance(Duration::from_secs(1));
    sink.report(code, other, "a fault", Value::Null);
    let place = Place::new(Component::Process, CORE_PROCESS);
    let id = lil_core::diagnostics::finding_id(code.code, &place);
    let state = || d.finding(&id).unwrap().finding.state;
    sink.passed(code, one);
    assert_eq!(state(), State::New, "nobody claimed it");
    d.mark_fixed(&id).unwrap();
    for _ in 0..GOOD_RUNS {
        sink.passed(code, one);
    }
    assert_eq!(state(), State::Verifying, "the other one hasn't run");
    for _ in 0..GOOD_RUNS {
        sink.passed(code, other);
    }
    assert_eq!(state(), State::VerifiedFixed);
}

/// A fault in the core's own code is the operation's, whatever it ran on: its good runs on other
/// files verify the finding, once it is claimed and only in a build that holds the fix. The claim
/// says whether a subject that failed was among them.
#[test] // spec: QA-114
fn a_core_faults_good_runs_count_on_any_subject() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let code = &codes::CORE_BUG;
    let on = |file: &'static str| Op::new("thumbs.render", file);
    let place = Place::met_by(Component::Process, CORE_PROCESS, "thumbs.render");
    let id = lil_core::diagnostics::finding_id(code.code, &place);
    let start = || {
        let (d, bus) = diagnostics(&env, &clock);
        bus.set_reporter(&(d.clone() as Arc<dyn Reporter>));
        let sink = bus.diagnostics_sink().at(Component::Process, CORE_PROCESS);
        (d, sink)
    };
    let others = ["b", "c", "d", "e", "f"];
    let fix = (id.clone(), ms(clock.utc_now()) + 60_000, 1);

    let (d, sink) = start();
    sink.report(code, on("a"), "a fault", Value::Null);
    for file in others {
        sink.passed(code, on(file));
    }
    assert_eq!(d.finding(&id).unwrap().finding.state, State::New);
    clock.advance(Duration::from_secs(120));
    assert_eq!(
        d.claim_from_build(std::slice::from_ref(&fix), "0.2.0+fix")
            .len(),
        1
    );
    d.store().flush();
    drop((d, sink));

    // A core whose build doesn't hold the fix, over the same store.
    let (d, sink) = start();
    d.claim_from_build(&[], "0.1.0+before");
    for file in others {
        sink.passed(code, on(file));
    }
    assert_eq!(d.finding(&id).unwrap().finding.state, State::Verifying);
    drop((d, sink));

    let (d, sink) = start();
    d.claim_from_build(&[fix], "0.2.0+fix");
    for file in &others[1..] {
        sink.passed(code, on(file));
    }
    let finding = d.finding(&id).unwrap().finding;
    assert_eq!(finding.state, State::Verifying);
    assert_eq!(finding.claim.unwrap().get("failed_ran"), None);
    sink.passed(code, on("a"));
    let finding = d.finding(&id).unwrap().finding;
    assert_eq!(finding.state, State::VerifiedFixed);
    assert_eq!(finding.claim.unwrap()["failed_ran"], true);
}

/// An operation that runs only while the core starts is a good run for a build's claim too, made
/// before the reporting route is there (`telemetry.open_db`) or after it
/// (`server.load_confirmations`), but only in a core whose build holds the fix.
#[test] // spec: QA-106, QA-114
fn a_start_only_operations_good_runs_count_for_a_builds_claim() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let start = |claims: &[(String, i64, u32)]| {
        drop(start_in_thread(CoreConfig {
            clock: clock.clone(),
            test_parent_pid: None,
            git_env: env.git_env(),
            fix_claims: Some(claims.to_vec()),
            ..CoreConfig::for_env(env.env.clone()).unwrap()
        }));
    };
    // `telemetry.db` is there from now on, so each later start opens it.
    start(&[]);
    let met = [
        (
            &codes::STORE_FILE_UNUSABLE,
            Component::File,
            "telemetry.db",
            Op::of("telemetry.open_db"),
        ),
        (
            &codes::CORE_UPKEEP_FAILED,
            Component::Process,
            CORE_PROCESS,
            Op::of("server.load_confirmations"),
        ),
    ];
    let fixes = met.map(|(code, component, subject, _)| {
        let id = finding_id(code.code, &Place::new(component, subject));
        (id, ms(clock.utc_now()) + 60_000, 1)
    });
    {
        let (d, bus) = diagnostics(&env, &clock);
        bus.set_reporter(&(d.clone() as Arc<dyn Reporter>));
        for (code, component, subject, op) in met {
            let sink = bus.diagnostics_sink().at(component, subject);
            sink.report(code, op, "a fault", Value::Null);
        }
        clock.advance(Duration::from_secs(120));
        assert_eq!(d.claim_from_build(&fixes, "0.2.0+fix").len(), 2);
        d.store().flush();
    }
    let states = || {
        let (d, _bus) = diagnostics(&env, &clock);
        fixes
            .each_ref()
            .map(|(id, ..)| d.finding(id).unwrap().finding.state)
    };
    for _ in 0..GOOD_RUNS {
        start(&[]);
    }
    assert_eq!(states(), [State::Verifying; 2], "builds without the fix");
    for _ in 0..GOOD_RUNS {
        start(&fixes);
    }
    assert_eq!(states(), [State::VerifiedFixed; 2]);
}

/// Two apps share the QML files of the kit, so a warning's place is one finding: a session counts
/// only toward what its own app met there.
#[test] // spec: QA-114, QA-118
fn another_apps_sessions_never_count() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics(&env, &clock);
    bus.set_reporter(&(d.clone() as Arc<dyn Reporter>));
    let code = &codes::UI_QT_WARNING;
    let sink = bus.diagnostics_sink().at(Component::Qml, "Main.qml:3");
    let met = Op::new("app.report", "ui:image\nMain.qml:3");
    sink.report(code, met, "a warning", Value::Null);
    let place = Place::new(Component::Qml, "Main.qml:3");
    let id = lil_core::diagnostics::finding_id(code.code, &place);
    d.mark_fixed(&id).unwrap();
    let five_of = |app: &str| {
        for _ in 0..GOOD_RUNS {
            clock.advance(Duration::from_secs(60));
            let run = AppSessionRun {
                build: lil_protocol::BUILD_ID.into(),
                began_ms: ms(clock.utc_now()),
                core_answered: true,
                files: vec!["Main.qml".into()],
                met: Vec::new(),
            };
            d.app_session(&app.parse().unwrap(), &run);
        }
        d.finding(&id).unwrap().finding.state
    };
    assert_eq!(five_of("ui:other"), State::Verifying);
    assert_eq!(five_of("ui:image"), State::VerifiedFixed);
}

/// Two operations of the core that meet a fault in its code are two findings, each closed by its
/// own good runs; one that meets it again is an occurrence of its own finding.
#[test] // spec: QA-113, QA-114
fn a_core_fault_is_a_finding_of_its_operation() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics(&env, &clock);
    bus.set_reporter(&(d.clone() as Arc<dyn Reporter>));
    let code = &codes::CORE_BUG;
    let core = bus.diagnostics_sink().at(Component::Process, CORE_PROCESS);
    let workspaces = ["0123456789abcdef", "fedcba9876543210"]
        .map(|ws| bus.diagnostics_sink().at(Component::Workspace, ws));
    let (read, post) = (Op::of("desktop.read_state"), Op::of("notify.post_toast"));
    for _ in 0..2 {
        core.report(code, read, "a fault", Value::Null);
        clock.advance(Duration::from_secs(1));
    }
    core.report(code, post, "a fault", Value::Null);
    for ws in &workspaces {
        ws.report(code, Op::of("index.actor"), "a fault", Value::Null);
    }
    let found = |d: &Diagnostics| -> Vec<(String, u64, State)> {
        let listed = d.findings(None, None).findings;
        listed
            .into_iter()
            .map(|f| (f.place, f.occurrences, f.state))
            .collect()
    };
    let new = |place: &str, n: u64| (place.to_string(), n, State::New);
    assert_eq!(
        found(&d),
        [
            new("process:lil-core:desktop.read_state", 2),
            new("process:lil-core:notify.post_toast", 1),
            new("workspace:0123456789abcdef:index.actor", 1),
            new("workspace:fedcba9876543210:index.actor", 1),
        ]
    );
    for f in d.findings(None, None).findings {
        d.mark_fixed(&f.id).unwrap();
    }
    for _ in 0..GOOD_RUNS {
        core.passed(code, read);
        workspaces[0].passed(code, Op::of("index.actor"));
    }
    let states: Vec<State> = found(&d).into_iter().map(|(_, _, state)| state).collect();
    assert_eq!(
        states,
        [
            State::VerifiedFixed,
            State::Verifying,
            State::VerifiedFixed,
            State::Verifying
        ]
    );
}

/// What each of two tasks that panicked said, and where, is in its own finding's data, whichever
/// is reported first; a path in it is cut, the profile folder's too.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-113, QA-120
async fn a_panics_message_and_place_are_in_its_findings_data() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics(&env, &clock);
    bus.set_reporter(&(d.clone() as Arc<dyn Reporter>));
    panics::install();
    let core = bus.diagnostics_sink().at(Component::Process, CORE_PROCESS);
    let profile = std::env::var("USERPROFILE").unwrap();
    let said = format!("no such file: {profile}\\Sample\\a.png");
    let line = line!() + 1;
    let first = tokio::task::spawn_blocking(move || panic!("{said}")).await;
    let second = tokio::spawn(async { panic!("the second") }).await;
    let caught = panics::catch(|| panic!("the third"));

    let data = |op: &'static str, data: Value| {
        core.report(&codes::CORE_BUG, Op::of(op), "a fault", data);
        let place = Place::met_by(Component::Process, CORE_PROCESS, op);
        let id = lil_core::diagnostics::finding_id("core.bug", &place);
        d.finding(&id).unwrap().occurrences[0].data.clone().unwrap()
    };
    let second = data(
        "notify.post_toast",
        panics::joined(&second.unwrap_err(), json!({"thread": "toast"})),
    );
    assert_eq!(second["panic"], "the second");
    assert_eq!(second["thread"], "toast");
    let first = data(
        "desktop.read_state",
        panics::joined(&first.unwrap_err(), Value::Null),
    );
    assert_eq!(first["panic"], "no such file: <path>");
    assert_eq!(
        first["location"],
        format!("{}:{line}", file!().replace('\\', "/"))
    );
    let third = data(
        "index.actor",
        panics::with(caught.unwrap_err(), Value::Null),
    );
    assert_eq!(third["panic"], "the third");

    // A task that was cancelled panicked nowhere.
    let cancelled = tokio::spawn(std::future::pending::<()>());
    cancelled.abort();
    let e = cancelled.await.unwrap_err();
    assert_eq!(panics::joined(&e, Value::Null), Value::Null);
}

/// How many `diagnostics` events `d`'s store in `env` kept.
fn kept_count(d: &Diagnostics, env: &TestEnv) -> usize {
    d.store().flush();
    let conn =
        Connection::open_with_flags(store_path(env), OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    conn.query_row(
        &format!("SELECT COUNT(*) FROM events WHERE topic = '{DIAGNOSTICS_TOPIC}'"),
        [],
        |r| r.get::<_, i64>(0),
    )
    .map(|n| usize::try_from(n).unwrap())
    .unwrap()
}

/// The route's reporter in front of Diagnostics, counting the passes it handed on.
struct Counted {
    d: Arc<Diagnostics>,
    passes: AtomicU64,
}

impl Reporter for Counted {
    fn report(
        &self,
        code: &CodeSpec,
        component: Component,
        subject: &str,
        op: Op<'_>,
        message: &str,
        data: Value,
    ) {
        Reporter::report(&*self.d, code, component, subject, op, message, data);
    }

    fn pass(&self, code: &CodeSpec, component: Component, subject: &str, op: Op<'_>) {
        Reporter::pass(&*self.d, code, component, subject, op);
        self.passes.fetch_add(1, Ordering::SeqCst);
    }
}

/// QA-114 at a real latched loop: the workspace's index tick. Its verification fails (the
/// index's `expected` table is renamed away), so `core.upkeep_failed` is reported once; its
/// successes then publish nothing while the finding has no claim; claimed with "Mark as
/// fixed", it is `verifying` through 4 good ticks and `verified_fixed` at the 5th: each tick
/// passes the verification's own operation, the one that failed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-114
async fn a_failed_index_tick_claimed_is_verified_by_its_5th_good_tick() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics(&env, &clock);
    let counted = Arc::new(Counted {
        d: d.clone(),
        passes: AtomicU64::new(0),
    });
    bus.set_reporter(&(counted.clone() as Arc<dyn Reporter>));
    let passes = || counted.passes.load(Ordering::SeqCst);
    let root = env.root().join("ws-ticks");
    write_file(&root.join("note.txt"), b"a file to verify");
    let db = env.root().join("local-ticks").join("index.db");
    let index = Arc::new(Index::open(&db, &root, Arc::new(SystemProbe)).unwrap());
    index.reconcile(Scope::All).await.unwrap();
    let shut = Arc::new(AtomicBool::new(false));
    lil_core::workspace::spawn_index_ticks(
        &index,
        None,
        shut.clone(),
        root.clone(),
        bus.diagnostics_sink().at(Component::Workspace, WS),
    );
    let rename = |from: &str, to: &str| {
        Connection::open(&db)
            .unwrap()
            .execute_batch(&format!("ALTER TABLE {from} RENAME TO {to}"))
            .unwrap();
    };
    let code = &codes::CORE_UPKEEP_FAILED;
    let id = lil_core::diagnostics::finding_id(code.code, &Place::new(Component::Workspace, WS));
    let state = |id: &str| d.finding(id).map(|detail| detail.finding);

    // Healthy ticks pass with nothing open: nothing is published.
    wait_for("a good tick", || passes() >= 1).await;
    assert_eq!(kept_count(&d, &env), 0);
    rename("expected", "expected_away");
    wait_for("the failed tick's finding", || state(&id).is_some()).await;
    rename("expected_away", "expected");
    let reported = kept_count(&d, &env);
    let found = state(&id).unwrap();
    assert_eq!(found.state, State::New);

    // Good ticks with nothing claimed: no event, no change.
    let before = passes();
    wait_for("two good ticks", || passes() >= before + 2).await;
    assert_eq!(kept_count(&d, &env), reported);
    assert_eq!(state(&id).unwrap(), found);

    d.mark_fixed(&id).unwrap();
    let seen = std::sync::Mutex::new(Vec::new());
    wait_for("the 5th good tick", || {
        let mut seen = seen.lock().unwrap();
        let f = state(&id).unwrap();
        let runs = f.claim.as_ref().map(|c| c["good_runs"].clone());
        if seen.last() != Some(&(f.state, runs.clone())) {
            seen.push((f.state, runs));
        }
        f.state == State::VerifiedFixed
    })
    .await;
    shut.store(true, Ordering::SeqCst);
    let want: Vec<(State, Option<Value>)> = (0..GOOD_RUNS)
        // A fresh claim has no count yet.
        .map(|n| {
            (
                State::Verifying,
                Some(if n == 0 { Value::Null } else { json!(n) }),
            )
        })
        .chain([(State::VerifiedFixed, Some(json!(GOOD_RUNS)))])
        .collect();
    assert_eq!(seen.into_inner().unwrap(), want);
}

/// The ruling that a good run counts only toward the operations that failed (QA-114,
/// Appendix M): `suite.toml` is read by the desktop settings, the caps, the money settings
/// and `[power]`, each reporting its own problems at `file:suite.toml`. A claimed finding a
/// bad `[power]` value raised stays `verifying` through clean reads of the desktop settings,
/// which pass the same place with another operation; 5 clean `[power]` reads verify it.
#[test] // spec: QA-114, QA-113
fn clean_desktop_settings_reads_never_verify_a_claimed_suite_toml_finding() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics(&env, &clock);
    bus.set_reporter(&(d.clone() as Arc<dyn Reporter>));
    let power = |efficiency: &str| {
        let toml = lil_schema::PowerToml {
            psu_efficiency: Some(efficiency.to_string()),
            ..Default::default()
        };
        PowerSettings::from_toml(&toml, &bus.diagnostics_sink());
    };
    let dyn_clock: Arc<dyn Clock> = clock.clone();
    let load = || {
        DesktopSettingsStore::load(
            env.env.clone(),
            Arc::new(FakeDesktop::new()),
            env.root().join("lil-image.exe"),
            dyn_clock.clone(),
            Arc::new(SeqIds::new()),
            bus.clone(),
            lil_core::store::FailPoints::none(),
        )
    };
    write_file(&env.env.suite_toml(), b"[desktop]\n");
    power("not a number");
    let id = lil_core::diagnostics::finding_id(
        codes::STORE_FILE_UNUSABLE.code,
        &Place::new(Component::File, "suite.toml"),
    );
    assert_eq!(d.finding(&id).unwrap().finding.state, State::New);
    d.mark_fixed(&id).unwrap();
    let kept = kept_count(&d, &env);
    for _ in 0..GOOD_RUNS {
        load();
    }
    let f = d.finding(&id).unwrap().finding;
    assert_eq!(f.state, State::Verifying);
    assert_eq!(
        f.claim.unwrap().get("good_runs"),
        None,
        "no good run counted"
    );
    assert_eq!(kept_count(&d, &env), kept, "nothing published");
    // The operation that failed, now clean: its 5th run verifies the finding.
    for _ in 0..GOOD_RUNS {
        power("0.9");
    }
    assert_eq!(d.finding(&id).unwrap().finding.state, State::VerifiedFixed);
}

/// QA-114, Appendix M: one place, two operations. `core.upkeep_failed` at a workspace is
/// reported by many operations; a claim on operation A's failure stays `verifying` through
/// any number of operation B's successes there, and A's 5th good run verifies it.
#[test] // spec: QA-114
fn another_operations_good_runs_at_the_same_place_never_verify() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics(&env, &clock);
    bus.set_reporter(&(d.clone() as Arc<dyn Reporter>));
    let ws = bus.diagnostics_sink().at(Component::Workspace, WS);
    let code = &codes::CORE_UPKEEP_FAILED;
    let (a, b) = (Op::of("test.op_a"), Op::of("test.op_b"));
    ws.report(code, a, "operation A failed", Value::Null);
    ws.passed(code, b);
    let id = lil_core::diagnostics::finding_id(code.code, &Place::new(Component::Workspace, WS));
    d.mark_fixed(&id).unwrap();
    for _ in 0..2 * GOOD_RUNS {
        ws.passed(code, b);
    }
    let f = d.finding(&id).unwrap().finding;
    assert_eq!(f.state, State::Verifying);
    assert_eq!(f.claim.unwrap().get("good_runs"), None);
    for _ in 0..GOOD_RUNS {
        ws.passed(code, a);
    }
    assert_eq!(d.finding(&id).unwrap().finding.state, State::VerifiedFixed);
}

/// QA-114, Appendix M: one place, two subjects. Registrations of one file name in the core's
/// `apps` folder and in the data folder's share the place `file:<name>`; a claim on the
/// external one's failure stays `verifying` through the installed one's clean reads once the
/// broken file is gone, and its own 5 clean reads verify it.
#[test] // spec: QA-114, APP-061
#[allow(
    clippy::disallowed_methods,
    reason = "a test removes a registration file, as you would"
)]
fn another_subjects_good_runs_under_the_same_place_never_verify() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics(&env, &clock);
    bus.set_reporter(&(d.clone() as Arc<dyn Reporter>));
    let core_dir = env.root().join("core");
    let data_dir = env.env.data_dir();
    let (installed, external) = (
        core_dir.join("apps").join("page.toml"),
        data_dir.join("apps").join("page.toml"),
    );
    write_file(&installed, b"app = \"page\"\nexe = 'page.exe'\n");
    write_file(&external, b"app = [not toml");
    let sink = bus.diagnostics_sink().at(Component::Process, CORE_PROCESS);
    let load = || load_registrations(&core_dir, &data_dir, false, &sink).len();
    assert_eq!(load(), 1);
    let id = lil_core::diagnostics::finding_id(
        codes::STORE_FILE_UNUSABLE.code,
        &Place::new(Component::File, "page.toml"),
    );
    assert_eq!(d.finding(&id).unwrap().finding.state, State::New);
    d.mark_fixed(&id).unwrap();
    std::fs::remove_file(&external).unwrap();
    for _ in 0..GOOD_RUNS {
        assert_eq!(load(), 1);
    }
    let f = d.finding(&id).unwrap().finding;
    assert_eq!(f.state, State::Verifying, "the installed file's reads");
    assert_eq!(f.claim.unwrap().get("good_runs"), None);
    write_file(
        &external,
        b"app = \"viewer\"\nexe = 'C:\\Tools\\viewer.exe'\n",
    );
    for _ in 0..GOOD_RUNS {
        assert_eq!(load(), 2);
    }
    assert_eq!(d.finding(&id).unwrap().finding.state, State::VerifiedFixed);
}

/// QA-114, Appendix M: a claim on a finding two operations failed at needs 5 good runs of
/// each; its `good_runs` shows the fewest.
#[test] // spec: QA-114
fn every_operation_a_claim_holds_needs_its_own_5_good_runs() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics(&env, &clock);
    bus.set_reporter(&(d.clone() as Arc<dyn Reporter>));
    let ws = bus.diagnostics_sink().at(Component::Workspace, WS);
    let code = &codes::CORE_UPKEEP_FAILED;
    let (a, b) = (Op::of("test.op_a"), Op::of("test.op_b"));
    ws.report(code, a, "operation A failed", Value::Null);
    clock.advance(Duration::from_secs(1));
    ws.report(code, b, "operation B failed", Value::Null);
    let id = lil_core::diagnostics::finding_id(code.code, &Place::new(Component::Workspace, WS));
    d.mark_fixed(&id).unwrap();
    let runs = |d: &Diagnostics| {
        let f = d.finding(&id).unwrap().finding;
        (f.state, f.claim.unwrap()["good_runs"].clone())
    };
    for _ in 0..GOOD_RUNS {
        ws.passed(code, a);
    }
    assert_eq!(runs(&d), (State::Verifying, json!(0)), "B has none yet");
    for n in 1..GOOD_RUNS {
        ws.passed(code, b);
        assert_eq!(runs(&d), (State::Verifying, json!(n)));
    }
    ws.passed(code, b);
    assert_eq!(d.finding(&id).unwrap().finding.state, State::VerifiedFixed);
}

/// The rows of the finding of `code` at `place` in the store's file: its occurrences, and the
/// operations it holds.
fn rows_of(d: &Diagnostics, env: &TestEnv, code: &CodeSpec, place: &Place) -> (i64, i64) {
    let finding = lil_core::diagnostics::finding_key(code.code, place);
    d.store().flush();
    let conn =
        Connection::open_with_flags(store_path(env), OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
    let count = |table: &str| {
        conn.query_row(
            &format!("SELECT COUNT(*) FROM {table} WHERE finding = ?1"),
            [&finding],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
    };
    (count("occurrences"), count("finding_keys"))
}

/// QA-114, Appendix M: two workspaces fail the same read of their `lilith.yaml`, one place
/// `file:lilith.yaml`; the claim on workspace A's failure stays `verifying` through B's clean
/// opens, and A's own 5 verify it.
#[test] // spec: QA-114
fn another_workspaces_good_runs_of_the_same_file_never_verify() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics(&env, &clock);
    bus.set_reporter(&(d.clone() as Arc<dyn Reporter>));
    let file = |ws: &str| {
        bus.diagnostics_sink()
            .at(Component::Workspace, ws)
            .file("lilith.yaml")
    };
    let (a, b) = (file(WS), file("fedcba9876543210"));
    let code = &codes::STORE_FILE_UNUSABLE;
    let read = Op::of("workspace.read_id");
    a.report(code, read, "lilith.yaml can't be read", Value::Null);
    let id =
        lil_core::diagnostics::finding_id(code.code, &Place::new(Component::File, "lilith.yaml"));
    d.mark_fixed(&id).unwrap();
    for _ in 0..GOOD_RUNS {
        b.passed(code, read);
    }
    let f = d.finding(&id).unwrap().finding;
    assert_eq!(f.state, State::Verifying, "the other workspace's opens");
    assert_eq!(f.claim.unwrap().get("good_runs"), None);
    for _ in 0..GOOD_RUNS {
        a.passed(code, read);
    }
    assert_eq!(d.finding(&id).unwrap().finding.state, State::VerifiedFixed);
}

/// QA-114, Appendix M: a claim holds the operations of its finding's episode only. The
/// operation that failed first is verified with its finding; a new failure of another
/// operation, claimed after a restart, needs that operation's 5 good runs and no more.
#[test] // spec: QA-114
fn a_verified_episodes_operations_are_not_held_by_the_next_claim() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let code = &codes::CORE_UPKEEP_FAILED;
    let place = Place::new(Component::Workspace, WS);
    let id = lil_core::diagnostics::finding_id(code.code, &place);
    let (a, b) = (Op::of("test.op_a"), Op::of("test.op_b"));
    {
        let (d, bus) = diagnostics(&env, &clock);
        bus.set_reporter(&(d.clone() as Arc<dyn Reporter>));
        let ws = bus.diagnostics_sink().at(Component::Workspace, WS);
        ws.report(code, a, "operation A failed", Value::Null);
        d.mark_fixed(&id).unwrap();
        for _ in 0..GOOD_RUNS {
            ws.passed(code, a);
        }
        assert_eq!(d.finding(&id).unwrap().finding.state, State::VerifiedFixed);
        assert_eq!(
            rows_of(&d, &env, code, &place),
            (1, 0),
            "its keys go with it"
        );
        clock.advance(Duration::from_secs(60));
        ws.report(code, b, "operation B failed", Value::Null);
        d.store().close();
    }
    let (d, bus) = diagnostics(&env, &clock);
    bus.set_reporter(&(d.clone() as Arc<dyn Reporter>));
    let ws = bus.diagnostics_sink().at(Component::Workspace, WS);
    assert_eq!(rows_of(&d, &env, code, &place), (2, 1), "B's key only");
    d.mark_fixed(&id).unwrap();
    for _ in 0..GOOD_RUNS {
        ws.passed(code, b);
    }
    assert_eq!(d.finding(&id).unwrap().finding.state, State::VerifiedFixed);
}

/// QA-114, Appendix M: a burst of reports of one finding within the occurrence window, each of
/// another subject, is one occurrence row, and the finding holds at most `MAX_KEYS`
/// operations; a claim on it verifies on the ones it kept.
#[test] // spec: QA-114
fn a_burst_of_subjects_is_one_occurrence_and_keeps_256_operations() {
    use lil_core::diagnostics::findings::MAX_KEYS;
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics(&env, &clock);
    bus.set_reporter(&(d.clone() as Arc<dyn Reporter>));
    let ws = bus.diagnostics_sink().at(Component::Workspace, WS);
    let code = &codes::THUMBS_FAILED;
    let subjects: Vec<String> = (0..1000).map(|n| format!("images/{n}.png")).collect();
    for subject in &subjects {
        ws.report(
            code,
            Op::new("thumbs.make", subject),
            "no preview",
            Value::Null,
        );
    }
    let place = Place::new(Component::Workspace, WS);
    let id = lil_core::diagnostics::finding_id(code.code, &place);
    let kept = i64::try_from(MAX_KEYS).unwrap();
    assert_eq!(rows_of(&d, &env, code, &place), (1, kept));
    d.mark_fixed(&id).unwrap();
    for subject in &subjects[..MAX_KEYS] {
        for _ in 0..GOOD_RUNS {
            ws.passed(code, Op::new("thumbs.make", subject));
        }
    }
    assert_eq!(d.finding(&id).unwrap().finding.state, State::VerifiedFixed);
}

/// QA-114, Appendix M, the three kinds of operation a claim can wait on:
/// - one that runs again and finds nothing to do on a healthy subject passes: the index's
///   read of a file it has read before, unchanged since, is a good run of that read;
/// - a one-shot whose one success is conclusive settles its operation at once: a restore's
///   re-seal of the path it restored;
/// - one that never runs on its subject again leaves its claim `verifying` until it is
///   dismissed: a file the inbox gave up on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-114
async fn reruns_pass_one_shots_settle_and_given_up_subjects_wait() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics(&env, &clock);
    bus.set_reporter(&(d.clone() as Arc<dyn Reporter>));
    let ws = bus.diagnostics_sink().at(Component::Workspace, WS);

    // A rerun: the index reads `note.txt`, then its later runs find it unchanged.
    let root = env.root().join("ws-reruns");
    write_file(&root.join("note.txt"), b"a file to read");
    let db = env.root().join("local-reruns").join("index.db");
    let index = Index::open(&db, &root, Arc::new(SystemProbe))
        .unwrap()
        .with_diagnostics(ws.clone());
    index.reconcile(Scope::All).await.unwrap();
    let unusable = &codes::STORE_FILE_UNUSABLE;
    ws.file("note.txt").report(
        unusable,
        Op::of("index.read_file"),
        "the index couldn't read note.txt",
        Value::Null,
    );
    let read_id =
        lil_core::diagnostics::finding_id(unusable.code, &Place::new(Component::File, "note.txt"));
    d.mark_fixed(&read_id).unwrap();
    for _ in 0..GOOD_RUNS {
        index.reconcile(Scope::All).await.unwrap();
    }
    assert_eq!(
        d.finding(&read_id).unwrap().finding.state,
        State::VerifiedFixed
    );

    // A one-shot: the re-seal of one restored path, settled by its one success.
    let seal = &codes::STORE_SEAL_FAILED;
    let restored = "projects/p/assets/a";
    ws.report(
        seal,
        Op::new("trash.restore.reseal", restored),
        "a restored file wasn't sealed again",
        Value::Null,
    );
    let seal_id =
        lil_core::diagnostics::finding_id(seal.code, &Place::new(Component::Workspace, WS));
    d.mark_fixed(&seal_id).unwrap();
    ws.settled(seal, Op::new("trash.restore.reseal", "projects/p/assets/b"));
    assert_eq!(
        d.finding(&seal_id).unwrap().finding.state,
        State::Verifying,
        "another path's re-seal"
    );
    ws.settled(seal, Op::new("trash.restore.reseal", restored));
    assert_eq!(
        d.finding(&seal_id).unwrap().finding.state,
        State::VerifiedFixed
    );

    // Never again: the inbox takes other files, never the one it gave up on.
    let inbox = |name: &str| ws.file(name);
    let take = Op::of("inbox.take_output");
    inbox("given-up.png").report(unusable, take, "an output wasn't taken", Value::Null);
    let take_id = lil_core::diagnostics::finding_id(
        unusable.code,
        &Place::new(Component::File, "given-up.png"),
    );
    d.mark_fixed(&take_id).unwrap();
    for n in 0..GOOD_RUNS {
        inbox(&format!("taken-{n}.png")).settled(unusable, take);
    }
    assert_eq!(d.finding(&take_id).unwrap().finding.state, State::Verifying);
    d.dismiss(&take_id).unwrap();
}

/// QA-114, Appendix M: a failed write's removal of its temp file is keyed on that temp's path.
/// A claim on one temp's failure stays `verifying` through clean removals of other temps;
/// recovery's removal of that temp settles it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-114
async fn a_temps_claim_waits_for_its_own_path() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics(&env, &clock);
    bus.set_reporter(&(d.clone() as Arc<dyn Reporter>));
    let ws = bus.diagnostics_sink().at(Component::Workspace, WS);
    let root = env.make_workspace("temps");
    let state = Arc::new(
        StateDb::open(
            &env.root().join("local-temps").join("state.db"),
            StateScope::Workspace,
            Arc::new(|what: &str| panic!("unexpected fatal report: {what}")),
        )
        .unwrap(),
    );
    let store = lil_core::store::Store::new(
        root.clone(),
        state,
        FailPoints::none(),
        clock.clone(),
        Arc::new(SeqIds::new()),
        Arc::new(SystemProbe),
    )
    .with_diagnostics(ws.clone());
    // A temp a stopped write of an exited process couldn't remove.
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "no_such_test_runs_here", "--quiet"])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    child.wait().unwrap();
    let stale = format!("notes/.a.txt.lil-tmp-{}-1", child.id());
    write_file(&root.join("notes").join(&stale[6..]), b"half");
    let code = &codes::CORE_UPKEEP_FAILED;
    ws.report(
        code,
        Op::new("write.remove_temp", &stale),
        "a temp file could not be removed",
        Value::Null,
    );
    let id = lil_core::diagnostics::finding_id(code.code, &Place::new(Component::Workspace, WS));
    d.mark_fixed(&id).unwrap();
    for n in 0..GOOD_RUNS {
        let other = format!("notes/.b.txt.lil-tmp-1-{n}");
        ws.passed(code, Op::new("write.remove_temp", &other));
    }
    assert_eq!(d.finding(&id).unwrap().finding.state, State::Verifying);
    let report = store.recover().await.unwrap();
    assert_eq!(report.temps_removed.len(), 1, "{report:?}");
    assert_eq!(d.finding(&id).unwrap().finding.state, State::VerifiedFixed);
}

/// QA-114: `passed` costs nothing visible when nothing is claimed at its place: with no claim
/// anywhere, and with an open finding there unclaimed while another place's is claimed, a
/// second-by-second loop's worth of passes publishes no event and changes no finding. The run
/// prints the passes' time, for the record; it is never asserted (QA-031).
#[test] // spec: QA-114
fn a_pass_with_nothing_claimed_does_nothing_visible() {
    const PASSES: u32 = 100_000;
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, bus) = diagnostics(&env, &clock);
    bus.set_reporter(&(d.clone() as Arc<dyn Reporter>));
    let here = bus.diagnostics_sink().at(Component::Process, CORE_PROCESS);
    let code = &codes::CORE_RECORD_FAILED;
    let timed = || {
        let start = Instant::now();
        for _ in 0..PASSES {
            here.passed(code, OP);
        }
        start.elapsed()
    };

    let nothing_claimed = timed();
    assert_eq!(kept_count(&d, &env), 0);

    here.report(code, OP, "a record was lost", Value::Null);
    let elsewhere = bus.diagnostics_sink().at(Component::Workspace, WS);
    elsewhere.report(
        &codes::CORE_UPKEEP_FAILED,
        OP,
        "an upkeep failed",
        Value::Null,
    );
    let id =
        lil_core::diagnostics::finding_id(code.code, &Place::new(Component::Process, CORE_PROCESS));
    let claimed_id = lil_core::diagnostics::finding_id(
        codes::CORE_UPKEEP_FAILED.code,
        &Place::new(Component::Workspace, WS),
    );
    d.mark_fixed(&claimed_id).unwrap();
    let (open, claimed) = (
        d.finding(&id).unwrap().finding,
        d.finding(&claimed_id).unwrap().finding,
    );
    let kept = kept_count(&d, &env);
    let claimed_elsewhere = timed();
    assert_eq!(kept_count(&d, &env), kept);
    assert_eq!(d.finding(&id).unwrap().finding, open);
    assert_eq!(d.finding(&claimed_id).unwrap().finding, claimed);
    eprintln!(
        "{PASSES} passes: {nothing_claimed:?} with nothing claimed, \
         {claimed_elsewhere:?} with a claim at another place"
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
    // Through the route, so its occurrence has the key its good runs below count toward.
    Reporter::report(
        &*fx.d,
        &codes::STORE_ORPHAN,
        Component::Workspace,
        WS,
        OP,
        "it went wrong",
        Value::Null,
    );
    let id = lil_core::diagnostics::finding_id(codes::STORE_ORPHAN.code, &place);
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
        fx.d.good_run(&codes::STORE_ORPHAN, Component::Workspace, WS, OP);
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

/// QA-112: a fix that can't run changes nothing: one a later task builds says so, one that isn't
/// the finding's is refused, and a closed finding is fixed by none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-112
async fn fixes_that_cant_run_change_nothing() {
    let fx = fixture_with(false, |fixes| {
        fixes.with_work(FixId::RemoveStaleLock, Arc::new(NotBuilt("a later task")))
    });
    let lock = fx.open(
        &codes::GIT_LOCK_STALE,
        &Place::new(Component::Workspace, WS),
    );
    let orphan = fx.open(&codes::STORE_ORPHAN, &orphan_place());
    for (id, fix, task) in [(&lock, "remove_stale_lock", "a later task")] {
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

// ---------------------------------------------------------------------------------------------
// remove_stale_lock (ARCH-083).
// ---------------------------------------------------------------------------------------------

/// Git doesn't run.
const NO_GIT: u8 = 0;
/// Git runs.
const GIT_RUNS: u8 = 1;
/// Git doesn't run at the next read, and runs from then on: it starts meanwhile.
const GIT_STARTS: u8 = 2;
/// The running processes can't be read.
const GIT_UNKNOWN: u8 = 3;

/// The name of the git lock tests' workspace, as its `lilith.yaml` gives it.
const GIT_WS_NAME: &str = "Lock test workspace";

/// The git lock tests' workspace folder.
fn git_ws_root(env: &TestEnv) -> PathBuf {
    env.root().join("ws-git")
}

/// A workspace folder named [`GIT_WS_NAME`] whose git folder holds a fake `index.lock` last
/// written 2 minutes ago, beside git's `HEAD` and `index`; never a real repository. Its git
/// folder and its gate.
fn fake_lock(env: &TestEnv) -> (PathBuf, Arc<GitGate>) {
    let root = git_ws_root(env);
    write_file(
        &root.join("lilith.yaml"),
        format!("name: {GIT_WS_NAME}\n").as_bytes(),
    );
    let git = root.join(".git");
    write_file(&git.join("HEAD"), b"ref: refs/heads/main\n");
    write_file(&git.join("index"), b"DIRC index");
    write_file(&git.join("index.lock"), b"DIRC lock");
    written_ago(&git.join("index.lock"), Duration::from_secs(120));
    (git, Arc::new(GitGate::new(&root)))
}

/// Sets `path`'s last write to `ago` before now.
#[allow(clippy::disallowed_methods)] // it only sets a test file's time
fn written_ago(path: &Path, ago: Duration) {
    std::fs::OpenOptions::new()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(SystemTime::now() - ago)
        .unwrap();
}

/// Gives `fx` the detectors over `gate`'s lock at workspace [`WS`], git running as `git` says
/// ([`NO_GIT`], [`GIT_RUNS`], [`GIT_STARTS`], [`GIT_UNKNOWN`]); runs `git_lock` once and gives
/// the stale lock's finding.
async fn stale_lock_finding(fx: &Fx, gate: &Arc<GitGate>, git: &Arc<AtomicU8>) -> String {
    let (root, gate, reads) = (git_ws_root(&fx.env), gate.clone(), git.clone());
    fx.d.set_detectors(
        detectors(),
        DetectorSources {
            git_locks: Arc::new(move || {
                vec![WorkspaceGit {
                    id: WS.to_string(),
                    root: root.clone(),
                    gate: gate.clone(),
                }]
            }),
            git_running: Arc::new(move || match reads.load(Ordering::SeqCst) {
                NO_GIT => Ok(false),
                GIT_STARTS => {
                    reads.store(GIT_RUNS, Ordering::SeqCst);
                    Ok(false)
                }
                GIT_UNKNOWN => Err("the process list was cut short".to_string()),
                _ => Ok(true),
            }),
            ..DetectorSources::default()
        },
    );
    assert!(fx.d.run_detector("git_lock").await);
    fx.finding(&lil_core::diagnostics::finding_id(
        codes::GIT_LOCK_STALE.code,
        &Place::new(Component::Workspace, WS),
    ))
}

/// Waits until finding `id` has `n` fix runs, and gives the newest.
async fn nth_run(fx: &Fx, id: &str, n: usize) -> lil_core::diagnostics::FixRun {
    wait_for("the fix ran", || fx.detail(id).1.len() == n).await;
    fx.detail(id).1.pop().unwrap()
}

/// ARCH-083, QA-112: "Remove the stale lock" asks first, naming the workspace by its name and
/// folder, the lock, its age, what was checked and what can't be seen from this PC, and that it
/// can't be undone, and removes nothing while it waits. On your approval it checks again: a
/// process that opened the lock meanwhile fails the run, and the lock stays. Asked and approved
/// again, it removes `index.lock` and nothing else of the git folder; the run is done, claims
/// the finding, can't be undone, and `git_lock`'s next run verifies the finding.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-083, QA-112, QA-114
async fn fix_asks_rechecks_and_removes_only_the_lock() {
    let fx = fixture(false);
    let (git_dir, gate) = fake_lock(&fx.env);
    let lock = git_dir.join("index.lock");
    let git = Arc::new(AtomicU8::new(NO_GIT));
    let id = stale_lock_finding(&fx, &gate, &git).await;

    let first = fx.asked(&app(), &id, "remove_stale_lock").await;
    let pending = fx.confirm.list(ListState::Pending, 50).await.unwrap();
    assert_eq!(pending.len(), 1, "{pending:?}");
    let will = pending[0].arguments["will"].as_str().unwrap();
    assert!(
        will.starts_with("Remove the stale lock. It deletes the Git lock file"),
        "{will}"
    );
    let root = git_ws_root(&fx.env);
    let names = format!(
        "It deletes the Git lock file {} of the workspace \"{GIT_WS_NAME}\" in the folder {}, \
         and nothing else.",
        r".git\index.lock",
        root.display()
    );
    assert!(will.contains(&names), "{will}");
    assert!(
        will.contains(
            "On this PC, no Git program is running and no program has the lock open. Git \
             working elsewhere can't be seen from here: on another PC through a shared folder, \
             or in a Linux environment on this PC. Remove the lock only if you know no Git is \
             working on this repository."
        ),
        "{will}"
    );
    assert!(
        will.contains("The lock hasn't changed for 2 min."),
        "{will}"
    );
    assert!(will.contains("can't be put back"), "{will}");
    assert!(lock.exists(), "nothing is removed while it waits");

    // A process opens the lock before you approve: the run checks again and removes nothing.
    let held = std::fs::File::open(&lock).unwrap();
    fx.answer(&first, Answer::Approve).await;
    let failed = nth_run(&fx, &id, 1).await;
    assert_eq!((failed.result, failed.undo), (FixResult::Failed, None));
    assert!(lock.exists());
    let (finding, _) = fx.detail(&id);
    assert!(finding.claim.is_none(), "{finding:?}");
    drop(held);

    let second = fx.asked(&app(), &id, "remove_stale_lock").await;
    fx.answer(&second, Answer::Approve).await;
    let done = nth_run(&fx, &id, 2).await;
    assert_eq!((done.result, done.undo), (FixResult::Done, None));
    assert!(!lock.exists(), "the lock is removed");
    assert_eq!(std::fs::read(git_dir.join("index")).unwrap(), b"DIRC index");
    assert_eq!(
        std::fs::read(git_dir.join("HEAD")).unwrap(),
        b"ref: refs/heads/main\n"
    );
    let mut left: Vec<String> = std::fs::read_dir(&git_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    assert_eq!(left, ["HEAD", "index"], "only the lock went");
    let (finding, _) = fx.detail(&id);
    assert_eq!(finding.state, State::Verifying);
    assert_eq!(finding.claim.as_ref().unwrap()["fix"], "remove_stale_lock");
    let undo = fx.d.undo(&done.id, "t_undo").await.unwrap_err();
    assert_eq!(undo.code, "params.invalid", "{undo:?}");
    let results: Vec<Value> = fx
        .events("fix_ran")
        .iter()
        .map(|e| e["result"].clone())
        .collect();
    assert_eq!(results, [json!("failed"), json!("done")]);
    // The failed run's reason names the lock last, so the store's path cut keeps its words
    // (Appendix M "App reports").
    let ran = fx.events("fix_ran").remove(0);
    let message = ran["error"]["message"].as_str().unwrap();
    assert!(
        message.contains("a process")
            && message.contains("Git's lock file")
            && message.ends_with(": <path>"),
        "{message}"
    );

    assert!(fx.d.run_detector("git_lock").await);
    assert_eq!(fx.detail(&id).0.state, State::VerifiedFixed);
}

/// ARCH-083: a git that started after you were asked fails the approved run, and so does one
/// that starts between the fix's look and its delete; the lock stays, and the finding stays
/// open and unclaimed. A git running when you press the button, or running processes that
/// can't be read then, asks nothing; running processes that can't be read at the run fail it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-083, QA-112
async fn fix_refuses_when_git_started_meanwhile() {
    let fx = fixture(false);
    let (git_dir, gate) = fake_lock(&fx.env);
    let lock = git_dir.join("index.lock");
    let git = Arc::new(AtomicU8::new(NO_GIT));
    let id = stale_lock_finding(&fx, &gate, &git).await;

    // Git starts while the confirmation waits.
    let asked = fx.asked(&app(), &id, "remove_stale_lock").await;
    git.store(GIT_RUNS, Ordering::SeqCst);
    fx.answer(&asked, Answer::Approve).await;
    let run = nth_run(&fx, &id, 1).await;
    assert_eq!(run.result, FixResult::Failed);
    assert!(lock.exists());

    // Git runs when the button is pressed: nothing is asked.
    let refused = fx.fix(&app(), &id, "remove_stale_lock").await.unwrap_err();
    assert_eq!(refused.code, "diagnostics.fix_failed", "{refused:?}");
    assert!(
        refused.message.contains("a git process runs now"),
        "{refused:?}"
    );
    git.store(GIT_UNKNOWN, Ordering::SeqCst);
    let refused = fx.fix(&app(), &id, "remove_stale_lock").await.unwrap_err();
    assert_eq!(refused.code, "diagnostics.fix_failed", "{refused:?}");
    assert!(
        refused
            .message
            .contains("the programs running on this PC couldn't be read"),
        "{refused:?}"
    );
    assert!(
        fx.confirm
            .list(ListState::Pending, 50)
            .await
            .unwrap()
            .is_empty()
    );

    // Git starts between the run's look and its delete: the check through the lock's handle
    // finds it.
    git.store(NO_GIT, Ordering::SeqCst);
    let asked = fx.asked(&app(), &id, "remove_stale_lock").await;
    git.store(GIT_STARTS, Ordering::SeqCst);
    fx.answer(&asked, Answer::Approve).await;
    let run = nth_run(&fx, &id, 2).await;
    assert_eq!(run.result, FixResult::Failed);
    assert_eq!(
        git.load(Ordering::SeqCst),
        GIT_RUNS,
        "git started meanwhile"
    );
    assert!(lock.exists());

    // The running processes can't be read when the approved run looks again.
    git.store(NO_GIT, Ordering::SeqCst);
    let asked = fx.asked(&app(), &id, "remove_stale_lock").await;
    git.store(GIT_UNKNOWN, Ordering::SeqCst);
    fx.answer(&asked, Answer::Approve).await;
    let run = nth_run(&fx, &id, 3).await;
    assert_eq!(run.result, FixResult::Failed);
    assert!(lock.exists());
    assert_eq!(std::fs::read(&lock).unwrap(), b"DIRC lock");
    let (finding, _) = fx.detail(&id);
    assert!(
        finding.state.is_open() && finding.claim.is_none(),
        "{finding:?}"
    );
}

/// Appendix M "Asking": the text every fix that asks puts before you is in plain words: its
/// label first, and no code name, no place and no finding id, whatever its finding. The
/// orphans' trash runs a test work here; its own text is `tests/orphans.rs`'s.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-112
async fn no_ask_names_a_code_a_place_or_an_id() {
    let fx = fixture_with(false, |fixes| {
        fixes.with_work(FixId::OrphanTrash, Arc::new(Trash(Arc::default())))
    });
    let (_git_dir, gate) = fake_lock(&fx.env);
    let stale = stale_lock_finding(&fx, &gate, &Arc::new(AtomicU8::new(NO_GIT))).await;
    let asking = [
        FixId::RemoveStaleLock,
        FixId::OrphanTrash,
        FixId::RestartCore,
        FixId::LfsBaseline,
        FixId::PreCommit,
        FixId::LegacyNames,
        FixId::ClaudeRules,
    ];
    let labels: Vec<(String, &str)> =
        lil_core::diagnostics::fixes::registry(Arc::new(Restarts(Arc::default())))
            .iter()
            .filter(|f| f.asks)
            .map(|f| (f.id.id().to_string(), f.label))
            .collect();
    assert_eq!(labels.len(), asking.len(), "the fixes that ask: {labels:?}");
    for fix in asking {
        let id = if fix == FixId::RemoveStaleLock {
            stale.clone()
        } else {
            let Some(code) = code_offering(fix) else {
                // No code offers `claude_rules` (its check's finding offers "Run the check
                // again"), so nothing asks it; its text is the other offers' own.
                assert_eq!(fix, FixId::ClaudeRules, "no code offers {}", fix.id());
                continue;
            };
            let place = match fix {
                FixId::OrphanTrash => orphan_place(),
                FixId::RestartCore => Place::new(Component::Process, "lil-core"),
                _ => Place::new(Component::Check, code.code.trim_start_matches("check.")),
            };
            fx.open(code, &place)
        };
        let asked = fx.asked(&app(), &id, fix.id()).await;
        let pending = fx.confirm.list(ListState::Pending, 50).await.unwrap();
        let row = pending
            .iter()
            .find(|p| p.id == asked.confirmation_id)
            .unwrap();
        let will = row.arguments["will"].as_str().unwrap();
        let label = labels.iter().find(|(f, _)| f == fix.id()).unwrap().1;
        assert_plain(will, label, &fx.detail(&id).0);
    }
}

/// `will` is in plain words (Appendix M "Asking"): its fix's `label` first, then no code name,
/// no place and not `finding`'s id.
fn assert_plain(will: &str, label: &str, finding: &Finding) {
    assert!(will.starts_with(&format!("{label}.")), "{will}");
    assert!(!will.contains(&finding.id), "{will}");
    assert!(!will.contains(&finding.place), "{will}");
    for raw in ["workspace:", "process:", "check:", "engine:", "volume:"] {
        assert!(!will.contains(raw), "{raw} in {will}");
    }
    for code in codes::ALL {
        assert!(!will.contains(code.code), "{} in {will}", code.code);
    }
}

/// The first code whose findings offer `fix`, if any.
fn code_offering(fix: FixId) -> Option<&'static CodeSpec> {
    codes::ALL
        .iter()
        .copied()
        .find(|c| lil_protocol::codes_meta::meta(c.code).is_some_and(|m| m.fixes.contains(&fix)))
}

/// Appendix M "Asking": with a default workspace, `workspace.doctor`'s offers name it by its
/// name and folder, in plain words, as the other fixes that ask name theirs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-112
async fn the_offers_name_the_default_workspace() {
    let fx = fixture(false);
    let ws = fx.env.make_workspace("doctor");
    fx.env.register_workspace(&ws, true);
    let clock: Arc<dyn Clock> = fx.clock.clone();
    let hub = lil_core::workspace::WorkspaceHub::new(
        fx.env.env.clone(),
        fx._states.clone(),
        Arc::new(EventBus::new(clock.clone())),
        clock,
        Arc::new(SeqIds::new()),
        FailPoints::none(),
        Arc::new(SystemProbe),
        lil_core::watch::WatchConfig::default(),
    );
    let doctor = lil_core::tools::DoctorChecks::new(
        hub,
        Arc::new(SystemProbe),
        &[],
        Arc::new(OnceLock::new()),
    );
    fx.d.set_checks(
        Vec::new(),
        CheckSources {
            doctor: Some(doctor),
            ..CheckSources::default()
        },
    );
    let labels = lil_core::diagnostics::fixes::registry(Arc::new(Restarts(Arc::default())));
    for fix in [FixId::LfsBaseline, FixId::PreCommit, FixId::LegacyNames] {
        let code = code_offering(fix).unwrap();
        let place = Place::new(Component::Check, code.code.trim_start_matches("check."));
        let id = fx.open(code, &place);
        let asked = fx.asked(&app(), &id, fix.id()).await;
        let pending = fx.confirm.list(ListState::Pending, 50).await.unwrap();
        let row = pending
            .iter()
            .find(|p| p.id == asked.confirmation_id)
            .unwrap();
        let will = row.arguments["will"].as_str().unwrap();
        let label = labels.iter().find(|f| f.id == fix).unwrap().label;
        assert_plain(will, label, &fx.detail(&id).0);
        let named = will
            .strip_prefix(&format!(
                "{label}. It does this in the default workspace \"doctor\" in the folder "
            ))
            .unwrap_or_else(|| panic!("{will}"));
        assert!(named.ends_with(r"ws-doctor."), "{will}");
    }
}

/// ARCH-083: the fix removes only the lock you were shown. A lock written within the 60 s since
/// you were asked fails the approved run; so does one written again, still stale, with another
/// last write than the one you were shown. Either way the lock stays and the finding stays open
/// and unclaimed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: ARCH-083, QA-112
async fn fix_refuses_a_lock_written_since_you_were_asked() {
    let fx = fixture(false);
    let (git_dir, gate) = fake_lock(&fx.env);
    let lock = git_dir.join("index.lock");
    let git = Arc::new(AtomicU8::new(NO_GIT));
    let id = stale_lock_finding(&fx, &gate, &git).await;

    // Written meanwhile: young again.
    let asked = fx.asked(&app(), &id, "remove_stale_lock").await;
    written_ago(&lock, Duration::from_secs(10));
    fx.answer(&asked, Answer::Approve).await;
    assert_eq!(nth_run(&fx, &id, 1).await.result, FixResult::Failed);
    assert!(lock.exists());

    // Written again, and stale again, but not the last write you were shown.
    written_ago(&lock, Duration::from_secs(120));
    let asked = fx.asked(&app(), &id, "remove_stale_lock").await;
    written_ago(&lock, Duration::from_secs(300));
    fx.answer(&asked, Answer::Approve).await;
    assert_eq!(nth_run(&fx, &id, 2).await.result, FixResult::Failed);
    assert!(lock.exists());
    assert_eq!(std::fs::read(&lock).unwrap(), b"DIRC lock");
    let (finding, _) = fx.detail(&id);
    assert!(
        finding.state.is_open() && finding.claim.is_none(),
        "{finding:?}"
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

        // Its buttons, as the running core offers them (`fixes_at`).
        let detail = pipe.tool_ok("diagnostics.finding", json!({"id": id}), None);
        assert_eq!(
            detail["fixes"],
            json!([{"id": "restart_core", "label": "Restart the core", "asks": true,
                    "undo": "none"}]),
            "{detail}"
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
