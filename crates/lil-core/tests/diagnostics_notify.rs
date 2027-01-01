//! Notifications only for what needs you (QA-115, APP-146; Appendix M "Notifications"; Review
//! Focus 3): only a finding that needs you, as it becomes `new` or `came_back`, once per change
//! of state; a caused finding held back, listed under its cause and counted with it, and
//! notifying once its cause closes; the rate cap, the findings it holds back posting once when
//! it ends, and the work about to be lost that passes it; and the notifier's own rules (a suite
//! window in front, fullscreen, the category off) for Diagnostics' toasts.
//!
//! Diagnostics runs in process with a fake clock. Most tests post through a recording
//! [`PostToast`] that always posts; the notifier's rules run through a real notifier over a fake
//! desktop. A test that expects nothing reports an `imminent_loss` finding after it (a fence,
//! which passes the rate cap): the notifications are handled in order, so once the fence's toast
//! is there, everything reported before it was decided (posted, or held back by the cap). The
//! recovery's put-back runs through
//! an in-process core on a test channel, whose fake desktop records each toast. No real toast
//! is posted (QA-038). Wall-clock durations are failure deadlines only.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use lil_core::desktop::{DesktopSettingsStore, DesktopWatch, UiApps};
use lil_core::diagnostics::detectors::{MODEL_FOLDER, VolumeRead, WORKSPACE_FOLDER, registry};
use lil_core::diagnostics::notify::{
    CAME_BACK_TITLE, NEW_TITLE, RATE_CAP, RemoveToast, SUMMARY_TAG, summary_title,
};
use lil_core::diagnostics::{
    Component, DetectorSources, Diagnostics, DiagnosticsSources, DiagnosticsToast, Place,
    PostToast, STORE_FILE, State, Store,
};
use lil_core::events::EventBus;
use lil_core::identity::TrustedDirs;
use lil_core::interchange::notify::OPEN_LILITH;
use lil_core::interchange::{Notifier, NotifierParts, NotifyOutcome};
use lil_core::session::Session;
use lil_core::store::FailPoints;
use lil_core::transport::ConnObserver;
use lil_core::{CoreConfig, start_in_thread};
use lil_platform::desktop::{Fullscreen, HandlerState};
use lil_platform::desktop_fake::{FakeDesktop, ToastOp};
use lil_platform::{Clock, IdSource};
use lil_protocol::{CallerKind, CodeSpec, codes};
use lil_testkit::files::write_file;
use lil_testkit::{FakeClock, RawPipe, SeqIds, TestEnv, ensure_built};
use serde_json::{Value, json};
use tokio::sync::mpsc;

/// Failure deadline for anything a test waits on.
const DEADLINE: Duration = Duration::from_secs(30);
/// Two workspace ids, as places' subjects.
const WS: &str = "0123456789abcdef";
const WS2: &str = "fedcba9876543210";

/// Diagnostics over `env`'s store, on `clock`.
fn diagnostics(env: &TestEnv, clock: &Arc<FakeClock>) -> Arc<Diagnostics> {
    diagnostics_on(env, clock, DiagnosticsSources::default())
}

/// The workspaces the core looks at, as a test sets them.
type LookedAt = Arc<Mutex<Option<BTreeSet<String>>>>;

/// Diagnostics whose core looks at the workspaces `ids` at first.
fn looking_at(env: &TestEnv, clock: &Arc<FakeClock>, ids: &[&str]) -> (Arc<Diagnostics>, LookedAt) {
    let looked_at: LookedAt = Arc::new(Mutex::new(set(ids)));
    let now = looked_at.clone();
    let sources = DiagnosticsSources {
        workspaces: Some(Arc::new(move || now.lock().unwrap().clone())),
        ..DiagnosticsSources::default()
    };
    (diagnostics_on(env, clock, sources), looked_at)
}

fn set(ids: &[&str]) -> Option<BTreeSet<String>> {
    Some(ids.iter().map(ToString::to_string).collect())
}

fn diagnostics_on(
    env: &TestEnv,
    clock: &Arc<FakeClock>,
    sources: DiagnosticsSources,
) -> Arc<Diagnostics> {
    let clock: Arc<dyn Clock> = clock.clone();
    let bus = Arc::new(EventBus::new(clock.clone()));
    let d = Diagnostics::new(
        env.env.clone(),
        clock.clone(),
        bus.clone(),
        sources,
        Store::open(&env.env.local_dir().join(STORE_FILE), clock),
    );
    bus.set_sink(d.store().event_sink());
    d
}

/// Diagnostics' notifications, each posted (`true`) and sent to the receiver.
fn recording(d: &Arc<Diagnostics>) -> mpsc::UnboundedReceiver<DiagnosticsToast> {
    let (tx, rx) = mpsc::unbounded_channel();
    let post: PostToast = Arc::new(move |toast| {
        let _ = tx.send(toast);
        Box::pin(async { true })
    });
    d.set_toasts(post, Arc::new(|_| Box::pin(async {})));
    rx
}

fn report(d: &Diagnostics, code: &CodeSpec, place: &Place) {
    d.report(code, place.clone(), "it happened", Value::Null);
}

fn id_of(d: &Diagnostics, code: &CodeSpec, place: &Place) -> String {
    finding(d, code, place).id
}

fn finding(d: &Diagnostics, code: &CodeSpec, place: &Place) -> lil_core::diagnostics::Finding {
    d.findings(None, None)
        .findings
        .into_iter()
        .find(|f| f.code == code.code && f.place == place.to_string())
        .unwrap_or_else(|| panic!("no {} finding at {place}", code.code))
}

/// The next toast, waited for.
async fn next<T>(rx: &mut mpsc::UnboundedReceiver<T>) -> T {
    tokio::time::timeout(DEADLINE, rx.recv())
        .await
        .expect("a toast within the deadline")
        .expect("the notifications go on")
}

/// A fence (module docs): reports `disk.filling`, which passes the rate cap, at a place of its
/// own, and returns every toast posted before its own.
async fn fence(
    d: &Diagnostics,
    rx: &mut mpsc::UnboundedReceiver<DiagnosticsToast>,
) -> Vec<DiagnosticsToast> {
    static N: AtomicU64 = AtomicU64::new(0);
    let place = Place::new(
        Component::Process,
        &format!("fence-{}", N.fetch_add(1, Ordering::SeqCst)),
    );
    report(d, &codes::DISK_FILLING, &place);
    let id = id_of(d, &codes::DISK_FILLING, &place);
    let mut before = Vec::new();
    loop {
        let toast = next(rx).await;
        if toast.finding == id {
            return before;
        }
        before.push(toast);
    }
}

/// QA-115: only a finding whose code needs you notifies, and only as it becomes `new` or
/// `came_back`: a finding that doesn't need you, a Qt warning, a repeat, an ongoing or snoozed
/// finding post nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-115, QA-118
async fn only_needs_you_new_or_came_back_notifies() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    let mut rx = recording(&d);

    // Neither needs you.
    report(
        &d,
        &codes::UI_QT_WARNING,
        &Place::new(Component::Qml, "Main.qml:12"),
    );
    report(
        &d,
        &codes::CAP_ALERT,
        &Place::new(Component::Cap, "monthly"),
    );
    assert_eq!(fence(&d, &mut rx).await, Vec::new());

    // New, needing you: one toast, saying what happened.
    clock.advance(RATE_CAP);
    let place = Place::new(Component::Workspace, WS);
    report(&d, &codes::GIT_LOCK_STALE, &place);
    let toast = next(&mut rx).await;
    let id = id_of(&d, &codes::GIT_LOCK_STALE, &place);
    assert_eq!(toast.finding, id);
    assert_eq!(toast.title, NEW_TITLE);
    let page = lil_protocol::explanations::page(codes::GIT_LOCK_STALE.code).unwrap();
    assert_eq!(toast.body, page.happened);

    // Ongoing and snoozed: nothing, however often it happens.
    clock.advance(RATE_CAP);
    d.seen(std::slice::from_ref(&id)).unwrap();
    report(&d, &codes::GIT_LOCK_STALE, &place);
    let until = lil_core::diagnostics::store::ms(clock.utc_now()) + 60_000;
    d.snooze(&id, until).unwrap();
    report(&d, &codes::GIT_LOCK_STALE, &place);
    assert_eq!(
        finding(&d, &codes::GIT_LOCK_STALE, &place).state,
        State::Snoozed
    );
    assert_eq!(fence(&d, &mut rx).await, Vec::new());

    // Closed, then happening again: it came back, and notifies.
    clock.advance(RATE_CAP);
    d.dismiss(&id).unwrap();
    report(&d, &codes::GIT_LOCK_STALE, &place);
    let toast = next(&mut rx).await;
    assert_eq!(
        (toast.finding.as_str(), toast.title.as_str()),
        (id.as_str(), CAME_BACK_TITLE)
    );
}

/// QA-118: a Qt or QML warning never notifies: not as it becomes new, not however often it
/// happens, not as it comes back after it was dismissed, whether at a QML file and line or at a
/// Qt category; and it isn't counted among what needs you.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-118, QA-115
async fn qt_warning_never_notifies() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    let mut rx = recording(&d);
    let places = [
        Place::new(
            Component::Qml,
            "apps/lil-ui-kit/qml/shell/ShellWindow.qml:40",
        ),
        Place::new(Component::Qt, "qt.qpa.fonts"),
    ];
    for place in &places {
        for _ in 0..3 {
            clock.advance(RATE_CAP);
            report(&d, &codes::UI_QT_WARNING, place);
        }
        assert_eq!(finding(&d, &codes::UI_QT_WARNING, place).state, State::New);
    }
    assert_eq!(d.needs_you(), 0);
    assert_eq!(fence(&d, &mut rx).await, Vec::new());

    for place in &places {
        d.dismiss(&id_of(&d, &codes::UI_QT_WARNING, place)).unwrap();
        clock.advance(RATE_CAP);
        report(&d, &codes::UI_QT_WARNING, place);
        assert_eq!(
            finding(&d, &codes::UI_QT_WARNING, place).state,
            State::CameBack
        );
    }
    assert_eq!(fence(&d, &mut rx).await, Vec::new());
}

/// QA-115: one notification per finding and change of state, never one per occurrence; a
/// change seen before its turn came (here, claimed) posts nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-115
async fn one_notification_per_state_change() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    let place = Place::new(Component::Workspace, WS);
    // A thousand occurrences, some in one row, some each in their own.
    for i in 0..1000 {
        if i % 10 == 0 {
            clock.advance(Duration::from_millis(150));
        }
        report(&d, &codes::GIT_LOCK_STALE, &place);
    }
    let id = id_of(&d, &codes::GIT_LOCK_STALE, &place);
    // Started after the reports: the change queued since is posted once.
    let mut rx = recording(&d);
    let toast = next(&mut rx).await;
    assert_eq!(
        (toast.finding.as_str(), toast.title.as_str()),
        (id.as_str(), NEW_TITLE)
    );
    // Another occurrence, out of the cap's way: nothing.
    clock.advance(RATE_CAP);
    report(&d, &codes::GIT_LOCK_STALE, &place);
    assert_eq!(
        fence(&d, &mut rx).await,
        Vec::new(),
        "one toast for 1,001 occurrences"
    );

    // Claimed ("Mark as fixed"), then happening again: it came back, once.
    clock.advance(RATE_CAP);
    d.mark_fixed(&id).unwrap();
    for _ in 0..50 {
        clock.advance(Duration::from_millis(150));
        report(&d, &codes::GIT_LOCK_STALE, &place);
    }
    let toast = next(&mut rx).await;
    assert_eq!(
        (toast.finding.as_str(), toast.title.as_str()),
        (id.as_str(), CAME_BACK_TITLE)
    );
    clock.advance(RATE_CAP);
    report(&d, &codes::GIT_LOCK_STALE, &place);
    assert_eq!(
        fence(&d, &mut rx).await,
        Vec::new(),
        "one toast for its change"
    );

    // A change claimed before the notifications got to it posts nothing.
    let other = Place::new(Component::Workspace, WS2);
    let quiet_env = TestEnv::new();
    let quiet = diagnostics(&quiet_env, &clock);
    report(&quiet, &codes::GIT_LOCK_STALE, &other);
    let other_id = id_of(&quiet, &codes::GIT_LOCK_STALE, &other);
    quiet.mark_fixed(&other_id).unwrap();
    let mut rx = recording(&quiet);
    assert_eq!(fence(&quiet, &mut rx).await, Vec::new());
}

/// QA-115 inhibition: a finding an open finding caused is held back from notifying, names its
/// cause (`caused_by`) and is listed under it (`causes`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-115
async fn caused_findings_are_held_back_and_listed() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    let mut rx = recording(&d);
    let orphans = Place::new(Component::Workspace, WS);
    let check = Place::new(Component::Check, "workspace.orphans");

    report(&d, &codes::STORE_ORPHAN, &orphans);
    let cause = id_of(&d, &codes::STORE_ORPHAN, &orphans);
    assert_eq!(next(&mut rx).await.finding, cause);
    // The check's finding comes later, out of the cap's way: held back all the same.
    clock.advance(RATE_CAP);
    report(&d, &codes::CHECK_WORKSPACE_ORPHANS, &check);
    let caused = id_of(&d, &codes::CHECK_WORKSPACE_ORPHANS, &check);
    assert_eq!(
        fence(&d, &mut rx).await,
        Vec::new(),
        "held back by its cause"
    );

    let listed = d.findings(None, None).findings;
    let of = |id: &str| listed.iter().find(|f| f.id == id).unwrap().clone();
    assert_eq!(of(&cause).causes, vec![caused.clone()]);
    assert_eq!(of(&cause).caused_by, None);
    assert_eq!(of(&caused).caused_by.as_deref(), Some(cause.as_str()));
    assert!(of(&caused).causes.is_empty());
    let detail = d.finding(&caused).unwrap();
    assert_eq!(detail.finding.caused_by.as_deref(), Some(cause.as_str()));
}

/// QA-115 inhibition, its own example: a drive about to fill holds back what the suite then
/// can't write, also what passes the rate cap by itself, so a full disk is one problem.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-115
async fn a_full_disk_holds_back_what_it_causes() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    let mut rx = recording(&d);
    let disk = Place::new(Component::Volume, "0a1b2c3d-0000-4000-8000-00000000000a");
    report(&d, &codes::DISK_FILLING, &disk);
    let cause = id_of(&d, &codes::DISK_FILLING, &disk);
    assert_eq!(next(&mut rx).await.finding, cause);
    clock.advance(RATE_CAP);
    let core = Place::new(Component::Process, "lil-core");
    let mut caused = Vec::new();
    for code in [
        &codes::CORE_RECORD_FAILED,
        &codes::DIAGNOSTICS_STORE_UNAVAILABLE,
    ] {
        report(&d, code, &core);
        caused.push(id_of(&d, code, &core));
    }
    assert_eq!(d.needs_you(), 1, "one problem");
    assert_eq!(fence(&d, &mut rx).await, Vec::new(), "held back");
    caused.sort();
    assert_eq!(finding(&d, &codes::DISK_FILLING, &disk).causes, caused);
}

/// QA-115 inhibition: a full drive that holds only the model folder keeps the suite from writing
/// none of its records, so it causes nothing: what it held back before the first look at the
/// drives notifies then, and what fails later at once.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-109, QA-115
async fn a_full_drive_of_models_alone_causes_nothing() {
    const LOW: &str = "0a1b2c3d-0000-4000-8000-00000000000a";
    const ROOMY: &str = "0a1b2c3d-0000-4000-8000-00000000000b";
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    let models_on = Arc::new(Mutex::new(LOW));
    let on = models_on.clone();
    let workspace_read = Arc::new(AtomicBool::new(false));
    let read = workspace_read.clone();
    d.set_detectors(
        registry(),
        DetectorSources {
            folders: Arc::new(|| {
                vec![
                    ("the workspace", PathBuf::from(r"D:\ws")),
                    (MODEL_FOLDER, PathBuf::from(r"E:\models")),
                ]
            }),
            volume: Arc::new(move |path: &Path| {
                let models = *on.lock().unwrap();
                if !path.starts_with(r"E:\") && !read.load(Ordering::SeqCst) {
                    return Err("the drive didn't answer".to_string());
                }
                let id = if path.starts_with(r"E:\") {
                    models
                } else if models == LOW {
                    ROOMY
                } else {
                    LOW
                };
                Ok(VolumeRead {
                    id: format!(r"\\?\Volume{{{id}}}\"),
                    network: false,
                    free_bytes: if id == LOW { 1000 } else { 1 << 40 },
                })
            }),
            ..DetectorSources::default()
        },
    );
    let mut rx = recording(&d);
    let disk = Place::new(Component::Volume, LOW);
    report(&d, &codes::DISK_FILLING, &disk);
    let cause = id_of(&d, &codes::DISK_FILLING, &disk);
    assert_eq!(next(&mut rx).await.finding, cause);
    clock.advance(RATE_CAP);
    let core = Place::new(Component::Process, "lil-core");
    report(&d, &codes::CORE_RECORD_FAILED, &core);
    assert_eq!(d.needs_you(), 1, "nobody has looked at the drives yet");

    assert!(d.run_detector("disk_filling").await);
    assert_eq!(d.needs_you(), 1, "where the workspace is isn't known yet");
    workspace_read.store(true, Ordering::SeqCst);
    assert!(d.run_detector("disk_filling").await);
    let failed = id_of(&d, &codes::CORE_RECORD_FAILED, &core);
    assert_eq!(next(&mut rx).await.finding, failed);
    assert_eq!(d.needs_you(), 2, "two things");
    clock.advance(RATE_CAP);
    let app = Place::new(Component::Process, "lil-image");
    report(&d, &codes::APP_STATE_UNUSABLE, &app);
    let failed = id_of(&d, &codes::APP_STATE_UNUSABLE, &app);
    assert_eq!(next(&mut rx).await.finding, failed);
    assert_eq!(finding(&d, &codes::DISK_FILLING, &disk).causes, [""; 0]);

    // The same drive, once it holds the workspace, is why both failed.
    *models_on.lock().unwrap() = ROOMY;
    assert!(d.run_detector("disk_filling").await);
    assert_eq!(d.needs_you(), 1);
}

/// QA-113, QA-116: an open problem at a workspace the core doesn't look at any more keeps its
/// state, but isn't counted, holds nothing back and doesn't notify; dismissed it closes. Where
/// that can't be told it is as any other, and so it is once the core looks there again: only a
/// notification it never had is due then.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-113, QA-115, QA-116
async fn a_problem_not_checked_any_more_is_quiet_and_holds_nothing_back() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, looked_at) = looking_at(&env, &clock, &[WS, WS2]);
    let mut rx = recording(&d);
    let left = Place::new(Component::Workspace, WS2);
    let check = Place::new(Component::Check, "workspace.orphans");
    report(&d, &codes::STORE_ORPHAN, &left);
    let orphan = id_of(&d, &codes::STORE_ORPHAN, &left);
    assert_eq!(next(&mut rx).await.finding, orphan);
    clock.advance(RATE_CAP);
    report(&d, &codes::CHECK_WORKSPACE_ORPHANS, &check);
    assert_eq!(fence(&d, &mut rx).await, Vec::new(), "held back");
    let fences = d.needs_you() - 1;

    clock.advance(RATE_CAP);
    *looked_at.lock().unwrap() = set(&[WS]);
    assert_eq!(d.needs_you() - fences, 1, "the check's alone");
    let caused = id_of(&d, &codes::CHECK_WORKSPACE_ORPHANS, &check);
    assert_eq!(next(&mut rx).await.finding, caused, "nothing holds it back");
    let away = finding(&d, &codes::STORE_ORPHAN, &left);
    assert!(away.not_checked && away.state == State::New, "{away:?}");
    assert!(away.causes.is_empty(), "{away:?}");
    assert_eq!(
        d.findings(None, None).findings.last().map(|f| &f.id),
        Some(&orphan),
        "listed last"
    );
    clock.advance(RATE_CAP);
    report(&d, &codes::GIT_LOCK_STALE, &left);
    let lock = id_of(&d, &codes::GIT_LOCK_STALE, &left);
    assert_eq!(fence(&d, &mut rx).await, Vec::new(), "quiet there");
    let fences = fences + 1;
    d.dismiss(&orphan).unwrap();
    let closed = finding(&d, &codes::STORE_ORPHAN, &left);
    assert!(!closed.not_checked && closed.state == State::Dismissed);

    // It can't be told: as any other.
    clock.advance(RATE_CAP);
    *looked_at.lock().unwrap() = None;
    let told = finding(&d, &codes::GIT_LOCK_STALE, &left);
    assert!(!told.not_checked && told.state == State::New, "{told:?}");
    assert_eq!(d.needs_you() - fences, 2);
    assert_eq!(next(&mut rx).await.finding, lock, "it never notified");
    clock.advance(RATE_CAP);
    for ids in [set(&[WS]), set(&[WS, WS2])] {
        *looked_at.lock().unwrap() = ids;
        d.needs_you();
    }
    assert_eq!(finding(&d, &codes::GIT_LOCK_STALE, &left).occurrences, 1);
    assert_eq!(fence(&d, &mut rx).await, Vec::new(), "no second one");
}

/// QA-113: what an open panel follows. A finding that moves into those not checked any more or
/// out of them brings one `health` with the next watch; reads bring none, nor does a change of
/// what the core looks at that moves nothing.
#[test] // spec: QA-113, QA-117
fn a_move_is_published_once() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, looked_at) = looking_at(&env, &clock, &[WS, WS2]);
    report(
        &d,
        &codes::STORE_ORPHAN,
        &Place::new(Component::Workspace, WS2),
    );
    let healths = || {
        let log = d.event_history(None, None, 1000).events;
        log.iter()
            .filter(|e| e.event.data["kind"] == "health")
            .count()
    };
    d.watch_itself();
    let mut expected = healths();
    for (ids, moves) in [
        (set(&[WS, WS2]), false),
        (set(&[WS]), true),
        (set(&[WS, "00000000000000aa"]), false),
        (None, true),
        (set(&[WS2]), false),
        (set(&[WS]), true),
    ] {
        *looked_at.lock().unwrap() = ids.clone();
        for _ in 0..3 {
            d.findings(None, None);
            d.watch_itself();
        }
        expected += usize::from(moves);
        assert_eq!(healths(), expected, "{ids:?}");
    }
}

/// QA-113, QA-116: a full drive none of the watched folders is on any more isn't checked any more
/// and holds nothing back; while the drive of one of them was never read that can't be told, and
/// a drive that is only away is still one of theirs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-109, QA-113, QA-116
async fn a_full_drive_no_folder_is_on_isnt_checked_any_more() {
    const OLD: &str = "0a1b2c3d-0000-4000-8000-00000000000a";
    const NEW: &str = "0a1b2c3d-0000-4000-8000-00000000000b";
    const MODELS: &str = "0a1b2c3d-0000-4000-8000-00000000000c";
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    let workspace = Arc::new(Mutex::new(PathBuf::from(r"D:\ws")));
    let models_there = Arc::new(AtomicBool::new(false));
    let (now, there) = (workspace.clone(), models_there.clone());
    d.set_detectors(
        registry(),
        DetectorSources {
            folders: Arc::new(move || {
                vec![
                    (WORKSPACE_FOLDER, now.lock().unwrap().clone()),
                    (MODEL_FOLDER, PathBuf::from(r"E:\models")),
                ]
            }),
            volume: Arc::new(move |path: &Path| {
                let id = match path.to_str().unwrap().split_once(':').unwrap().0 {
                    "D" => OLD,
                    "C" => NEW,
                    _ if there.load(Ordering::SeqCst) => MODELS,
                    _ => return Err("the drive isn't connected".to_string()),
                };
                Ok(VolumeRead {
                    id: format!(r"\\?\Volume{{{id}}}\"),
                    network: false,
                    free_bytes: if id == NEW { 1 << 40 } else { 1000 },
                })
            }),
            ..DetectorSources::default()
        },
    );
    let [old, models] = [OLD, MODELS].map(|id| Place::new(Component::Volume, id));
    assert!(d.run_detector("disk_filling").await);
    let core = Place::new(Component::Process, "lil-core");
    report(&d, &codes::CORE_RECORD_FAILED, &core);
    assert_eq!(d.needs_you(), 1, "the full drive's");

    *workspace.lock().unwrap() = PathBuf::from(r"C:\ws");
    assert!(d.run_detector("disk_filling").await);
    assert!(!finding(&d, &codes::DISK_FILLING, &old).not_checked);
    assert_eq!(d.needs_you(), 2, "the models may be on it");

    models_there.store(true, Ordering::SeqCst);
    assert!(d.run_detector("disk_filling").await);
    let away = finding(&d, &codes::DISK_FILLING, &old);
    assert!(away.not_checked && away.causes.is_empty(), "{away:?}");
    assert_eq!(d.needs_you(), 2, "the models' drive and the record");
    models_there.store(false, Ordering::SeqCst);
    assert!(d.run_detector("disk_filling").await);
    assert!(!finding(&d, &codes::DISK_FILLING, &models).not_checked);
    assert_eq!(d.needs_you(), 2);

    *workspace.lock().unwrap() = PathBuf::from(r"D:\ws");
    assert!(d.run_detector("disk_filling").await);
    let back = finding(&d, &codes::DISK_FILLING, &old);
    assert!(!back.not_checked && back.state == State::New, "{back:?}");
}

/// QA-116: the core's count and the panel's are of the same findings: this list, as the core
/// gives it, is the one `tst_diagnostics_findings.qml` hands the panel, which must count as many.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-116
async fn the_core_and_the_panel_count_the_same_list() {
    const COUNTED: &str = include_str!("fixtures/findings_counted.json");
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let (d, _looked_at) = looking_at(&env, &clock, &[WS]);
    let disk = Place::new(Component::Volume, "0a1b2c3d-0000-4000-8000-00000000000a");
    let core = Place::new(Component::Process, "lil-core");
    let [here, left] = [WS, WS2].map(|id| Place::new(Component::Workspace, id));
    for (code, place) in [
        (&codes::DISK_FILLING, &disk),
        (&codes::CORE_RECORD_FAILED, &core),
        (&codes::STORE_ORPHAN, &here),
        (&codes::STORE_ORPHAN, &left),
        (&codes::GIT_LOCK_STALE, &left),
        (&codes::CAP_ALERT, &Place::new(Component::Cap, "monthly")),
    ] {
        report(&d, code, place);
    }
    d.seen(&[id_of(&d, &codes::STORE_ORPHAN, &here)]).unwrap();
    let counted: Value = serde_json::from_str(COUNTED).unwrap();
    let listed = serde_json::to_value(d.findings(None, None).findings).unwrap();
    assert_eq!(listed, counted["findings"], "{listed:#}");
    assert_eq!(d.needs_you(), counted["needs_you"]);
}

/// QA-115 inhibition: once the cause closes, the finding it held back stands alone, and, still
/// `new`, notifies then.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-115
async fn a_caused_finding_notifies_once_its_cause_closes() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    let mut rx = recording(&d);
    let orphans = Place::new(Component::Workspace, WS);
    let check = Place::new(Component::Check, "workspace.orphans");
    report(&d, &codes::STORE_ORPHAN, &orphans);
    let cause = id_of(&d, &codes::STORE_ORPHAN, &orphans);
    assert_eq!(next(&mut rx).await.finding, cause);
    clock.advance(RATE_CAP);
    report(&d, &codes::CHECK_WORKSPACE_ORPHANS, &check);
    let caused = id_of(&d, &codes::CHECK_WORKSPACE_ORPHANS, &check);
    assert_eq!(
        fence(&d, &mut rx).await,
        Vec::new(),
        "held back by its cause"
    );

    clock.advance(RATE_CAP);
    d.dismiss(&cause).unwrap();
    let toast = next(&mut rx).await;
    assert_eq!(
        (toast.finding.as_str(), toast.title.as_str()),
        (caused.as_str(), NEW_TITLE)
    );
    let alone = finding(&d, &codes::CHECK_WORKSPACE_ORPHANS, &check);
    assert_eq!(alone.caused_by, None);
    assert!(
        finding(&d, &codes::STORE_ORPHAN, &orphans)
            .causes
            .is_empty()
    );
    assert_eq!(fence(&d, &mut rx).await, Vec::new(), "once");
}

/// QA-115 one notification per change, over the core's restarts: a finding its cause or the rate
/// cap still held back is due after one, and one that notified isn't.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-115
async fn a_restart_keeps_what_was_held_back_due() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let start = || {
        let d = diagnostics(&env, &clock);
        let rx = recording(&d);
        (d, rx)
    };
    let (d, mut rx) = start();
    let orphans = Place::new(Component::Workspace, WS);
    let check = Place::new(Component::Check, "workspace.orphans");
    report(&d, &codes::STORE_ORPHAN, &orphans);
    let cause = id_of(&d, &codes::STORE_ORPHAN, &orphans);
    assert_eq!(next(&mut rx).await.finding, cause);
    report(&d, &codes::CHECK_WORKSPACE_ORPHANS, &check);
    let caused = id_of(&d, &codes::CHECK_WORKSPACE_ORPHANS, &check);
    let lock = Place::new(Component::Workspace, WS2);
    report(&d, &codes::GIT_LOCK_STALE, &lock);
    let capped = id_of(&d, &codes::GIT_LOCK_STALE, &lock);
    assert_eq!(fence(&d, &mut rx).await, Vec::new(), "both held back");
    drop((d, rx));

    let (d, mut rx) = start();
    assert_eq!(next(&mut rx).await.finding, capped, "the cap's, once");
    assert_eq!(fence(&d, &mut rx).await, Vec::new(), "the cause is open");
    clock.advance(RATE_CAP);
    d.dismiss(&cause).unwrap();
    assert_eq!(next(&mut rx).await.finding, caused);
    drop((d, rx));

    let (d, mut rx) = start();
    assert_eq!(fence(&d, &mut rx).await, Vec::new(), "each notified once");
}

/// QA-115 one notification per change: a caused finding that notified before its cause opened
/// doesn't notify again when that cause closes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-115
async fn a_caused_finding_that_notified_first_isnt_notified_again() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    let mut rx = recording(&d);
    let orphans = Place::new(Component::Workspace, WS);
    let check = Place::new(Component::Check, "workspace.orphans");
    report(&d, &codes::CHECK_WORKSPACE_ORPHANS, &check);
    let caused = id_of(&d, &codes::CHECK_WORKSPACE_ORPHANS, &check);
    assert_eq!(next(&mut rx).await.finding, caused);

    clock.advance(RATE_CAP);
    report(&d, &codes::STORE_ORPHAN, &orphans);
    let cause = id_of(&d, &codes::STORE_ORPHAN, &orphans);
    assert_eq!(next(&mut rx).await.finding, cause);
    clock.advance(RATE_CAP);
    d.dismiss(&cause).unwrap();
    assert_eq!(
        finding(&d, &codes::CHECK_WORKSPACE_ORPHANS, &check).state,
        State::New
    );
    assert_eq!(fence(&d, &mut rx).await, Vec::new(), "notified already");
}

/// QA-115 one notification per change: a caused finding released once by its cause closing
/// isn't notified again when a second cause opens and closes while it stays unseen.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-115
async fn a_released_finding_isnt_released_again() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    let mut rx = recording(&d);
    let first = Place::new(Component::Workspace, WS);
    let second = Place::new(Component::Workspace, WS2);
    let check = Place::new(Component::Check, "workspace.orphans");
    report(&d, &codes::STORE_ORPHAN, &first);
    let first_id = id_of(&d, &codes::STORE_ORPHAN, &first);
    assert_eq!(next(&mut rx).await.finding, first_id);
    clock.advance(RATE_CAP);
    report(&d, &codes::CHECK_WORKSPACE_ORPHANS, &check);
    let caused = id_of(&d, &codes::CHECK_WORKSPACE_ORPHANS, &check);
    assert_eq!(
        fence(&d, &mut rx).await,
        Vec::new(),
        "held back by its cause"
    );
    clock.advance(RATE_CAP);
    d.dismiss(&first_id).unwrap();
    assert_eq!(next(&mut rx).await.finding, caused, "released once");

    clock.advance(RATE_CAP);
    report(&d, &codes::STORE_ORPHAN, &second);
    let second_id = id_of(&d, &codes::STORE_ORPHAN, &second);
    assert_eq!(next(&mut rx).await.finding, second_id);
    assert_eq!(
        finding(&d, &codes::CHECK_WORKSPACE_ORPHANS, &check).caused_by,
        Some(second_id.clone())
    );
    clock.advance(RATE_CAP);
    d.dismiss(&second_id).unwrap();
    assert_eq!(fence(&d, &mut rx).await, Vec::new(), "not released again");
}

/// The orphan problem counts once: `store.orphan` causes `check.workspace.orphans`, so the two
/// findings of one orphan problem are one thing that needs you; each counts alone once the
/// other is closed. The count takes new, ongoing, came-back and snoozed findings, not those
/// verifying.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-115, QA-116
async fn one_orphan_problem_counts_once() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    assert_eq!(d.needs_you(), 0);
    let orphans = Place::new(Component::Workspace, WS);
    let check = Place::new(Component::Check, "workspace.orphans");
    report(&d, &codes::STORE_ORPHAN, &orphans);
    report(&d, &codes::CHECK_WORKSPACE_ORPHANS, &check);
    assert_eq!(d.needs_you(), 1, "one orphan problem");
    // Something else that needs you counts apart; something that doesn't, not at all.
    report(
        &d,
        &codes::GIT_LOCK_STALE,
        &Place::new(Component::Workspace, WS2),
    );
    report(
        &d,
        &codes::UI_QT_WARNING,
        &Place::new(Component::Qt, "qt.qpa"),
    );
    assert_eq!(d.needs_you(), 2);
    // A second workspace's orphans are a problem of their own; the check stays under the first.
    clock.advance(Duration::from_secs(1));
    report(
        &d,
        &codes::STORE_ORPHAN,
        &Place::new(Component::Workspace, WS2),
    );
    assert_eq!(d.needs_you(), 3);
    assert_eq!(
        finding(&d, &codes::CHECK_WORKSPACE_ORPHANS, &check).caused_by,
        Some(id_of(&d, &codes::STORE_ORPHAN, &orphans))
    );
    // With every orphan finding closed, the check's counts alone.
    d.dismiss(&id_of(&d, &codes::STORE_ORPHAN, &orphans))
        .unwrap();
    d.dismiss(&id_of(
        &d,
        &codes::STORE_ORPHAN,
        &Place::new(Component::Workspace, WS2),
    ))
    .unwrap();
    assert_eq!(d.needs_you(), 2, "the check and the lock");
    // Snoozed, a finding still needs you; verifying (you acted on it), it doesn't count.
    let lock = id_of(
        &d,
        &codes::GIT_LOCK_STALE,
        &Place::new(Component::Workspace, WS2),
    );
    let until = lil_core::diagnostics::store::ms(clock.utc_now()) + 60_000;
    d.snooze(&lock, until).unwrap();
    assert_eq!(d.needs_you(), 2, "snoozed counts");
    d.mark_fixed(&id_of(&d, &codes::CHECK_WORKSPACE_ORPHANS, &check))
        .unwrap();
    assert_eq!(d.needs_you(), 1, "verifying doesn't");
}

/// QA-115 rate cap: at most one Diagnostics notification in 10 minutes; a needs-you finding
/// that comes inside it is held back and posts when the cap ends, which starts the cap again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-115
async fn rate_cap_one_per_10_minutes() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    let mut rx = recording(&d);
    let first = Place::new(Component::Workspace, WS);
    let second = Place::new(Component::Workspace, WS2);
    let third = Place::new(Component::Check, "git_floor");

    report(&d, &codes::GIT_LOCK_STALE, &first);
    assert_eq!(
        next(&mut rx).await.finding,
        id_of(&d, &codes::GIT_LOCK_STALE, &first)
    );
    clock.advance(RATE_CAP - Duration::from_secs(1));
    report(&d, &codes::GIT_LOCK_STALE, &second);
    // The fence is the latest notification now.
    assert_eq!(fence(&d, &mut rx).await, Vec::new(), "held back by the cap");

    // The cap ends: the held finding posts, on its own.
    clock.advance(RATE_CAP);
    let toast = next(&mut rx).await;
    assert_eq!(
        (toast.finding.as_str(), toast.title.as_str()),
        (
            id_of(&d, &codes::GIT_LOCK_STALE, &second).as_str(),
            NEW_TITLE
        )
    );
    // That starts the cap again.
    report(&d, &codes::CHECK_GIT_FLOOR, &third);
    assert_eq!(fence(&d, &mut rx).await, Vec::new(), "held again");
}

/// QA-115 rate cap: several findings held back post one notification when the cap ends, one that
/// says how many need you.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-115
async fn held_findings_post_one_summary_when_the_cap_ends() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    let mut rx = recording(&d);
    report(
        &d,
        &codes::GIT_LOCK_STALE,
        &Place::new(Component::Workspace, WS),
    );
    next(&mut rx).await;
    report(
        &d,
        &codes::GIT_LOCK_STALE,
        &Place::new(Component::Workspace, WS2),
    );
    report(
        &d,
        &codes::CHECK_GIT_FLOOR,
        &Place::new(Component::Check, "git_floor"),
    );
    assert_eq!(fence(&d, &mut rx).await, Vec::new(), "both held back");

    clock.advance(RATE_CAP);
    let toast = next(&mut rx).await;
    assert_eq!(
        (toast.finding.as_str(), toast.title.as_str()),
        (SUMMARY_TAG, summary_title(2).as_str())
    );
    assert_eq!(
        fence(&d, &mut rx).await,
        Vec::new(),
        "one notification for both"
    );
}

/// QA-115 rate cap: a held finding is looked at again when the cap ends; one closed meanwhile
/// posts nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-115
async fn a_held_finding_closed_meanwhile_posts_nothing() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    let mut rx = recording(&d);
    report(
        &d,
        &codes::GIT_LOCK_STALE,
        &Place::new(Component::Workspace, WS),
    );
    next(&mut rx).await;
    let held = Place::new(Component::Workspace, WS2);
    report(&d, &codes::GIT_LOCK_STALE, &held);
    assert_eq!(fence(&d, &mut rx).await, Vec::new(), "held back");
    d.dismiss(&id_of(&d, &codes::GIT_LOCK_STALE, &held))
        .unwrap();

    clock.advance(RATE_CAP);
    assert_eq!(fence(&d, &mut rx).await, Vec::new(), "closed meanwhile");
}

/// QA-115: a finding that warns of work about to be lost (a disk about to fill, a store that
/// can't write) passes the rate cap. The store fails first here: under an open `disk.filling` it
/// is that one's (`a_full_disk_holds_back_what_it_causes`).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-115
async fn imminent_loss_passes_the_rate_cap() {
    let env = TestEnv::new();
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    let mut rx = recording(&d);
    let lock = Place::new(Component::Workspace, WS);
    report(&d, &codes::GIT_LOCK_STALE, &lock);
    assert_eq!(
        next(&mut rx).await.finding,
        id_of(&d, &codes::GIT_LOCK_STALE, &lock)
    );

    let disk = Place::new(Component::Volume, "c4f1a7e2-0000-4000-8000-00000000000a");
    let store = Place::new(Component::Process, "lil-core");
    report(&d, &codes::DIAGNOSTICS_STORE_UNAVAILABLE, &store);
    assert_eq!(
        next(&mut rx).await.finding,
        id_of(&d, &codes::DIAGNOSTICS_STORE_UNAVAILABLE, &store)
    );
    report(&d, &codes::DISK_FILLING, &disk);
    assert_eq!(
        next(&mut rx).await.finding,
        id_of(&d, &codes::DISK_FILLING, &disk)
    );
    // Anything else is still held.
    report(
        &d,
        &codes::GIT_LOCK_STALE,
        &Place::new(Component::Workspace, WS2),
    );
    assert_eq!(fence(&d, &mut rx).await, Vec::new());
}

// ---------------------------------------------------------------------------------------------
// Through the notifier.
// ---------------------------------------------------------------------------------------------

/// Diagnostics over a real notifier on a fake desktop, posting through it as the server does.
struct Desk {
    d: Arc<Diagnostics>,
    clock: Arc<FakeClock>,
    fake: Arc<FakeDesktop>,
    watch: Arc<DesktopWatch>,
    apps: Arc<UiApps>,
    /// Each toast handed to the notifier, with what became of it.
    outcomes: mpsc::UnboundedReceiver<(String, NotifyOutcome)>,
    _notifier: Arc<Notifier>,
    env: TestEnv,
}

/// [`Desk`] with `suite_toml` (none: no file).
async fn new_desk(suite_toml: Option<&str>) -> Desk {
    let env = TestEnv::new();
    if let Some(text) = suite_toml {
        write_file(&env.env.suite_toml(), text.as_bytes());
    }
    let clock = FakeClock::new();
    let d = diagnostics(&env, &clock);
    let dyn_clock: Arc<dyn Clock> = clock.clone();
    let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new());
    let bus = Arc::new(EventBus::new(dyn_clock.clone()));
    let fake = Arc::new(FakeDesktop::new());
    let settings = DesktopSettingsStore::load(
        env.env.clone(),
        fake.clone(),
        env.root().join("lil-image.exe"),
        dyn_clock.clone(),
        ids.clone(),
        bus.clone(),
        FailPoints::none(),
    );
    let apps = Arc::new(UiApps::default());
    let watch = DesktopWatch::start(
        fake.clone(),
        dyn_clock.clone(),
        Duration::from_millis(10),
        bus.clone(),
        apps.clone(),
    );
    let notifier = Notifier::start(NotifierParts {
        desktop: fake.clone(),
        watch: watch.clone(),
        settings,
        events: bus,
        apps: apps.clone(),
        env: env.env.clone(),
        clock: dyn_clock,
        ids,
    })
    .await;
    let (tx, outcomes) = mpsc::unbounded_channel();
    let weak = Arc::downgrade(&notifier);
    let post: PostToast = Arc::new(move |toast: DiagnosticsToast| {
        let (weak, tx) = (weak.clone(), tx.clone());
        Box::pin(async move {
            let Some(notifier) = weak.upgrade() else {
                return false;
            };
            let outcome = notifier
                .diagnostics(&toast.finding, &toast.title, &toast.body)
                .await;
            let _ = tx.send((toast.finding, outcome));
            outcome == NotifyOutcome::Posted
        })
    });
    let weak = Arc::downgrade(&notifier);
    let remove: RemoveToast = Arc::new(move |tag: String| {
        let weak = weak.clone();
        Box::pin(async move {
            if let Some(notifier) = weak.upgrade() {
                notifier.diagnostics_ended(&tag).await;
            }
        })
    });
    d.set_toasts(post, remove);
    Desk {
        d,
        clock,
        fake,
        watch,
        apps,
        outcomes,
        _notifier: notifier,
        env,
    }
}

impl Desk {
    /// Reports `git.lock_stale` at workspace `ws`: what became of its toast.
    async fn notify(&mut self, ws: &str) -> (String, NotifyOutcome) {
        let place = Place::new(Component::Workspace, ws);
        report(&self.d, &codes::GIT_LOCK_STALE, &place);
        let got = next(&mut self.outcomes).await;
        assert_eq!(got.0, id_of(&self.d, &codes::GIT_LOCK_STALE, &place));
        got
    }

    /// The `diagnostics` toasts the desktop was handed: `(tag, silent)`.
    fn posted(&self) -> Vec<(String, Option<bool>)> {
        self.fake
            .records()
            .into_iter()
            .filter(|r| r.op == ToastOp::Post && r.group == "diagnostics")
            .map(|r| (r.tag, r.silent))
            .collect()
    }
}

/// QA-115: a finding's toast leaves the notification centre when its finding closes, dismissed
/// or verified fixed, and stays while it is open; "<n> things need you" goes once nothing does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-115, APP-146
async fn a_toast_goes_when_its_finding_closes() {
    let mut desk = new_desk(None).await;
    let shown = |desk: &Desk| {
        let mut shown: Vec<String> = Vec::new();
        for r in desk.fake.records() {
            shown.retain(|tag| *tag != r.tag);
            if r.op == ToastOp::Post {
                shown.push(r.tag);
            }
        }
        shown
    };
    let (first, _) = desk.notify(WS).await;
    // Two held back by the cap, then one notification for both.
    let checks = ["git_floor", "store"].map(|c| Place::new(Component::Check, c));
    for place in &checks {
        report(&desk.d, &codes::CHECK_GIT_FLOOR, place);
    }
    let full = Place::new(Component::Process, "fence");
    report(&desk.d, &codes::DISK_FILLING, &full);
    let full = next(&mut desk.outcomes).await.0;
    desk.clock.advance(RATE_CAP);
    assert_eq!(next(&mut desk.outcomes).await.0, SUMMARY_TAG);
    assert_eq!(shown(&desk), [first.as_str(), full.as_str(), SUMMARY_TAG]);

    desk.d.seen(std::slice::from_ref(&first)).unwrap();
    desk.d.dismiss(&full).unwrap();
    let until = |desk: &Desk, left: &[&str]| {
        let end = Instant::now() + DEADLINE;
        while shown(desk) != left {
            assert!(Instant::now() < end, "{:?}, not {left:?}", shown(desk));
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    until(&desk, &[&first, SUMMARY_TAG]);
    for place in &checks {
        let id = id_of(&desk.d, &codes::CHECK_GIT_FLOOR, place);
        desk.d.dismiss(&id).unwrap();
    }
    desk.d.dismiss(&first).unwrap();
    until(&desk, &[]);
}

/// APP-020: a finding's toast launches the link that opens that finding, and "<n> things need
/// you" the one that opens the list, under the channel's own scheme. While the handlers aren't
/// this channel's, a toast goes out with no target and says where to look. A link opens its
/// finding by reading it, which leaves it `new`: happening again, it notifies no more.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-115, APP-020, APP-022
async fn a_toast_launches_the_finding_or_the_list() {
    let mut desk = new_desk(None).await;
    let scheme = desk.env.env.activation_scheme();
    let (id, _) = desk.notify(WS).await;
    // Two held back by the cap, then one notification for both.
    for place in [
        Place::new(Component::Workspace, WS2),
        Place::new(Component::Check, "git_floor"),
    ] {
        report(&desk.d, &codes::CHECK_GIT_FLOOR, &place);
    }
    assert_eq!(desk.d.finding(&id).unwrap().finding.state, State::New);
    report(
        &desk.d,
        &codes::GIT_LOCK_STALE,
        &Place::new(Component::Workspace, WS),
    );
    // One that passes the cap (see `fence`): the reports before it were all looked at.
    let full = Place::new(Component::Process, "fence");
    report(&desk.d, &codes::DISK_FILLING, &full);
    let full = id_of(&desk.d, &codes::DISK_FILLING, &full);
    assert_eq!(next(&mut desk.outcomes).await.0, full);
    desk.clock.advance(RATE_CAP);
    let (tag, _) = next(&mut desk.outcomes).await;
    assert_eq!(tag, SUMMARY_TAG);
    let mut posts = desk.fake.records().into_iter();
    let summary = posts.rfind(|r| r.op == ToastOp::Post).unwrap();
    // The first finding, posted already, isn't counted again.
    assert_eq!(summary.title, Some(summary_title(2)));
    let launches = |desk: &Desk| -> Vec<(String, Option<String>)> {
        let posts = desk.fake.records().into_iter();
        posts
            .filter(|r| r.op == ToastOp::Post)
            .map(|r| (r.tag, r.launch))
            .collect()
    };
    assert_eq!(
        launches(&desk),
        [
            (id.clone(), Some(format!("{scheme}:diagnostics/{id}"))),
            (full.clone(), Some(format!("{scheme}:diagnostics/{full}"))),
            (
                SUMMARY_TAG.into(),
                Some(format!("{scheme}:diagnostics/findings"))
            ),
        ]
    );

    let mut desk = new_desk(None).await;
    desk.fake.set_handlers(HandlerState::Missing);
    // Past the 10 s a reading of the notification path is kept.
    desk.clock.advance(Duration::from_secs(11));
    let (id, outcome) = desk.notify(WS).await;
    assert_eq!(outcome, NotifyOutcome::Posted);
    assert_eq!(launches(&desk), [(id, None)]);
    let body = desk.fake.records()[0].body.clone().unwrap();
    assert!(body.ends_with(OPEN_LILITH), "{body}");
}

/// APP-146 (P4a-R7): while a suite window is in front, no Diagnostics toast is posted, nothing
/// is queued for later, and the rate cap is left as it was.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-115, APP-146
async fn no_toast_while_a_suite_window_is_in_front() {
    let mut desk = new_desk(None).await;
    let app = Session {
        id: "s_1".into(),
        caller: CallerKind::Ui("lil-image".into()),
        non_interactive: false,
        workspace: None,
        capabilities: Vec::new(),
        client_pid: 4242,
        profile_id: None,
    };
    desk.apps.ready(1, &app);
    desk.fake.set_foreground(Some(4242));
    let (held, outcome) = desk.notify(WS).await;
    assert_eq!(outcome, NotifyOutcome::Foreground);
    assert!(desk.posted().is_empty(), "{:?}", desk.fake.records());

    // Another program in front: the next one goes at once, and the held one never comes.
    desk.fake.set_foreground(Some(1));
    let (posted, outcome) = desk.notify(WS2).await;
    assert_eq!(outcome, NotifyOutcome::Posted);
    assert_eq!(desk.posted(), vec![(posted, Some(false))]);
    assert!(!desk.posted().iter().any(|(tag, _)| *tag == held));
}

/// APP-146: while Windows reports a fullscreen state, a Diagnostics toast goes to the
/// notification centre silently, never dropped.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-115, APP-146
async fn quiet_while_fullscreen() {
    let mut desk = new_desk(None).await;
    desk.fake.set_fullscreen(Fullscreen::D3d);
    let mut fullscreen = desk.watch.fullscreen();
    tokio::time::timeout(DEADLINE, fullscreen.wait_for(|on| *on))
        .await
        .expect("the poll sees fullscreen")
        .unwrap();
    let (id, outcome) = desk.notify(WS).await;
    assert_eq!(outcome, NotifyOutcome::Posted);
    assert_eq!(desk.posted(), vec![(id, Some(true))]);
}

/// APP-146: with the `diagnostics` category off, nothing is posted; the other categories and
/// the defaults are the notifier's own tests'.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)] // spec: QA-115, APP-146
async fn category_off_posts_nothing() {
    let mut desk = new_desk(Some("[notifications]\ndiagnostics = false\n")).await;
    let (_, outcome) = desk.notify(WS).await;
    assert_eq!(outcome, NotifyOutcome::CategoryOff);
    let (_, outcome) = desk.notify(WS2).await;
    assert_eq!(outcome, NotifyOutcome::CategoryOff);
    assert!(desk.posted().is_empty(), "{:?}", desk.fake.records());

    // On by default.
    let mut desk = new_desk(None).await;
    let (id, outcome) = desk.notify(WS).await;
    assert_eq!(outcome, NotifyOutcome::Posted);
    assert_eq!(desk.posted(), vec![(id, Some(false))]);
}

// ---------------------------------------------------------------------------------------------
// The recovery's put-back, through a core.
// ---------------------------------------------------------------------------------------------

const RUN: &str = "projects/sketchbook/assets/chr_paper_crane/candidates/r_20261003_1400";
const MOVED: &str = "projects/sketchbook/assets/chr_paper_crane/candidates/r_20261003_1400_moved";
const STRAY: &str = "projects/sketchbook/assets/chr_paper_crane/candidates/r_stray";

/// `rel` under `root`.
fn at(root: &Path, rel: &str) -> PathBuf {
    rel.split('/').fold(root.to_path_buf(), |p, c| p.join(c))
}

/// Moves `from` to `to` under `root`, as a person would in Explorer.
#[allow(
    clippy::disallowed_methods,
    reason = "a test moves a folder as a person would"
)]
fn move_dir(root: &Path, from: &str, to: &str) {
    std::fs::rename(at(root, from), at(root, to)).unwrap();
}

/// A `cli` connection whose hello names `ws`, once the core has opened it (and recovered it).
fn opened(env: &TestEnv, ws: &Path) -> RawPipe {
    let mut pipe = RawPipe::connect(env);
    let hello = pipe.hello(json!({"workspace": env.workspace_id(ws)}));
    assert_eq!(hello["result"]["status"], "ok", "{hello}");
    pipe.tool_ok("trash.list", json!({"scope": "workspace"}), None);
    pipe
}

fn until<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + DEADLINE;
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < deadline, "{what}: not within {DEADLINE:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The `store.orphan` finding at workspace `ws_id`.
fn orphan_finding(pipe: &mut RawPipe, ws_id: &str) -> Value {
    let listed = pipe.tool_ok("diagnostics.findings", json!({}), None);
    listed["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "store.orphan" && f["place"] == format!("workspace:{ws_id}"))
        .cloned()
        .unwrap_or_else(|| panic!("no store.orphan finding of {ws_id}: {listed}"))
}

/// The `diagnostics` toasts the core's fake desktop was handed: `(tag, title)`.
fn diagnostics_posts(pipe: &mut RawPipe) -> Vec<(String, String)> {
    let got = pipe.tool_ok("test.desktop", json!({}), Some(&next_key()));
    got["toasts"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|t| t["op"] == "post" && t["group"] == "diagnostics")
        .map(|t| {
            let text = |k: &str| t[k].as_str().unwrap_or_default().to_string();
            (text("tag"), text("title"))
        })
        .collect()
}

fn next_key() -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    format!("k-dn-{}", N.fetch_add(1, Ordering::SeqCst))
}

/// PDF-R19: what recovery puts back at a workspace's open opens the workspace's `store.orphan`
/// finding and claims it at once: it never needed you, so no toast says it is new. An orphan
/// found later, which recovery didn't put back, brings it back, and that is a toast.
#[test] // spec: QA-115, CORE-038
fn recovery_put_back_posts_no_toast() {
    let env = TestEnv::new();
    let ws = env.copy_fixture_workspace("put-back");
    move_dir(&ws, RUN, MOVED);
    env.register_workspace(&ws, true);
    let base = CoreConfig::for_env(env.env.clone()).expect("core config");
    let _core = start_in_thread(CoreConfig {
        clock: FakeClock::new(),
        ids: Arc::new(SeqIds::new()),
        test_parent_pid: None,
        failpoints: FailPoints::none(),
        trusted: TrustedDirs {
            app_dirs: vec![ensure_built().dir.clone()],
            test_app: true,
            ..base.trusted.clone()
        },
        ..base
    });
    // A test core runs no checks by themselves, so no other toast takes the rate cap's turn.
    let mut pipe = RawPipe::connect(&env);
    assert_eq!(pipe.hello(json!({}))["result"]["status"], "ok");
    pipe.tool_ok(
        "test.desktop",
        json!({"toasts": "ready", "shortcut": true, "handlers": true, "foreground": "other",
               "fullscreen": "no", "clear": true}),
        Some(&next_key()),
    );

    let mut ws_pipe = opened(&env, &ws);
    assert!(!at(&ws, MOVED).exists(), "the orphan went back");
    let ws_id = env.workspace_id(&ws);
    let put_back = orphan_finding(&mut ws_pipe, &ws_id);
    assert_eq!(put_back["state"], "verifying", "{put_back}");
    let id = put_back["id"].as_str().unwrap().to_string();

    // An orphan recovery didn't put back: the finding came back, and that needs you.
    write_file(&at(&ws, &format!("{STRAY}/left.png")), b"left by a crash");
    ws_pipe.tool_ok(
        "diagnostics.check_run",
        json!({"id": "workspace.orphans"}),
        Some(&next_key()),
    );
    assert_eq!(orphan_finding(&mut ws_pipe, &ws_id)["state"], "came_back");
    let posts = until("the came-back toast", || {
        let posts = diagnostics_posts(&mut pipe);
        posts.iter().any(|(tag, _)| *tag == id).then_some(posts)
    });
    let titles: Vec<&str> = posts
        .iter()
        .filter(|(tag, _)| *tag == id)
        .map(|(_, title)| title.as_str())
        .collect();
    assert_eq!(
        titles,
        [CAME_BACK_TITLE],
        "no toast for the put-back: {posts:?}"
    );
}
