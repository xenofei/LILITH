//! The backup tools (CORE-058, CORE-108, CORE-109, OPS-050, OPS-078; Appendix L "Tools",
//! "Words", "The recovery sheet"): who may call what, each tool's answer, `backup_changed` on
//! `backups`, the status states, and that neither the password nor the recovery sheet's words
//! are kept anywhere but the password's own entry.
//!
//! The agent callers (`mcp`, `assistant`) are sessions of a dispatcher built here; everything
//! else runs over the pipe of an in-process core with the `ui:test` app. The drive is a
//! temporary folder posing as a mounted volume, restic is the stand-in (`lil-test-restic`), the
//! secret store is in memory and no test reads this PC's volumes (OPS-090). Wall-clock
//! durations are failure deadlines only (QA-031).

mod common;
#[path = "backup_tools/doctor.rs"]
mod doctor;
#[path = "backup_tools/faults.rs"]
mod faults;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

use lil_core::backup::Shared;
use lil_core::backup::drive::{BACKUPS_FOLDER, Location, MARKER_FILE};
use lil_core::backup::run::{Facts, PauseHook, Phase, Setup};
use lil_core::backup::secret::{MemoryStore, Secret, SecretEnv, Store, StoreError, entry};
use lil_core::confirm::{
    AgentConfirm, Confirm, ListState, McpConfirmation, NoNotificationPath, UiPresence,
};
use lil_core::events::PlacedSink;
use lil_core::identity::{MCP_EXE, TEST_APP_EXE, TrustedDirs};
use lil_core::lifecycle::Lifecycle;
use lil_core::session::Session;
use lil_core::state::{StateDb, StateRegistry, StateScope};
use lil_core::store::FailPoints;
use lil_core::tools::backup_tools::{
    ADD_IN_PANEL, ADD_STATE_NOT_ALLOWED, BackupParts, Backups, NOT_ALLOWED, SHEET_NOT_YOURS,
    SHEET_UNKNOWN, SHEET_WAITING, register_backup_tools,
};
use lil_core::tools::{Dispatcher, PipelineHooks, Registry};
use lil_core::{CoreConfig, CoreThread, start_in_thread};
use lil_platform::process::{ProcessInfo, ProcessInspector, SystemInspector};
use lil_platform::volume::Volume;
use lil_platform::{Clock, IdSource};
use lil_protocol::app::{Answer, ConfirmationAnswerParams};
use lil_protocol::{CallerKind, Outcome, ToolCallParams, ToolOutput};
use lil_testkit::files::write_file;
use lil_testkit::owner_words::assert_owner_words;
use lil_testkit::{FakeClock, RawPipe, SeqIds, TestApp, TestEnv, ensure_built};
use serde_json::{Value, json};

const GUID: &str = "{aaaaaaaa-0000-0000-0000-000000000001}";
/// A second drive, always plugged in.
const GUID2: &str = "{aaaaaaaa-0000-0000-0000-000000000002}";
/// Another volume, mounted where the first drive was ([`Drive::swapped`]).
const GUID3: &str = "{aaaaaaaa-0000-0000-0000-000000000003}";
const REPO_ID: &str = "5f1e00aa";
const FIRST: &str = "1111aaaa";
const SECOND: &str = "2222bbbb";
/// A failure deadline only (QA-031).
const DEADLINE: Duration = Duration::from_secs(60);
const DAY: Duration = Duration::from_secs(24 * 3600);

// ---------------------------------------------------------------------------------------------
// Log capture.
// ---------------------------------------------------------------------------------------------

/// Every log line of this test binary, and every span's fields, as text.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<String>>>);

struct Fields(String);

impl tracing::field::Visit for Fields {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.push_str(&format!(" {}={value:?}", field.name()));
    }
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Captured {
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let mut fields = Fields(String::new());
        event.record(&mut fields);
        self.0.lock().unwrap().push(fields.0);
    }

    fn on_new_span(
        &self,
        attrs: &tracing::span::Attributes<'_>,
        _id: &tracing::span::Id,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let mut fields = Fields(format!("span {}:", attrs.metadata().name()));
        attrs.record(&mut fields);
        self.0.lock().unwrap().push(fields.0);
    }

    fn on_record(
        &self,
        _id: &tracing::span::Id,
        values: &tracing::span::Record<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let mut fields = Fields("span record:".to_string());
        values.record(&mut fields);
        self.0.lock().unwrap().push(fields.0);
    }
}

fn captured() -> &'static Captured {
    static CAPTURED: OnceLock<Captured> = OnceLock::new();
    CAPTURED.get_or_init(|| {
        use tracing_subscriber::layer::SubscriberExt as _;
        let captured = Captured::default();
        tracing::subscriber::set_global_default(
            tracing_subscriber::registry().with(captured.clone()),
        )
        .expect("the only global subscriber of this test binary");
        captured
    })
}

// ---------------------------------------------------------------------------------------------
// The stand-in drive and restic.
// ---------------------------------------------------------------------------------------------

fn row(args: &[&str], stdout: &[String], exit: i32) -> Value {
    json!({"args_contain": args, "stdout": stdout, "exit": exit})
}

fn summary(id: &str, added: u64) -> String {
    json!({"message_type": "summary", "snapshot_id": id, "data_added": added}).to_string()
}

/// Every call succeeds: `init` reports [`REPO_ID`], a run's two passes their backups.
fn ok_rows() -> Vec<Value> {
    vec![
        row(
            &["init"],
            &[
                json!({"message_type": "initialized", "id": REPO_ID, "repository": "x"})
                    .to_string(),
            ],
            0,
        ),
        row(&["backup", "--parent"], &[summary(SECOND, 20)], 0),
        row(&["backup"], &[summary(FIRST, 100)], 0),
        row(&["forget"], &[], 0),
        row(&["prune"], &[], 0),
        row(&["check"], &[], 0),
        row(&["unlock"], &[], 0),
        row(&["snapshots"], &["[]".to_string()], 0),
    ]
}

/// The drive, the stand-in's files and whether the drive is plugged in.
#[derive(Clone)]
struct Drive {
    root: PathBuf,
    /// The second drive's ([`GUID2`]).
    root2: PathBuf,
    script: PathBuf,
    log: PathBuf,
    mounted: Arc<AtomicBool>,
    /// Whether the second drive is a fixed or removable one (cleared: a network drive).
    fixed2: Arc<AtomicBool>,
    /// Set: another volume ([`GUID3`]) is mounted where the first drive was, the first gone.
    swapped: Arc<AtomicBool>,
    /// How many times the core has listed the volumes.
    volume_calls: Arc<AtomicUsize>,
    hold: Arc<Hold>,
    /// Holds a run's stage in its pause, when armed.
    pause: Arc<Pause>,
}

/// Holds the next stage's pause (the state databases parked) until released, after the run
/// reports a phase it moved to from inside it.
#[derive(Default)]
struct Pause {
    armed: AtomicBool,
    paused: AtomicBool,
    released: AtomicBool,
}

impl Pause {
    fn hook(self: &Arc<Pause>) -> PauseHook {
        let pause = self.clone();
        PauseHook(Arc::new(move |on_progress| {
            let pause = pause.clone();
            Box::pin(async move {
                if !pause.armed.swap(false, Ordering::SeqCst) {
                    return;
                }
                on_progress(Phase::Backup, None);
                pause.paused.store(true, Ordering::SeqCst);
                let until = std::time::Instant::now() + DEADLINE;
                while !pause.released.load(Ordering::SeqCst) {
                    assert!(
                        std::time::Instant::now() < until,
                        "the pause was never released"
                    );
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
        }))
    }
}

/// Holds one listing of the volumes, when armed, until released: a test's way to stop a call
/// at a known point.
#[derive(Default)]
struct Hold {
    state: Mutex<HoldState>,
    changed: Condvar,
}

#[derive(Default)]
struct HoldState {
    armed: bool,
    holding: bool,
    released: bool,
}

impl Hold {
    /// The next listing waits for [`Hold::release`]; the ones after it don't.
    fn arm(&self) {
        let mut s = self.state.lock().unwrap();
        *s = HoldState {
            armed: true,
            ..HoldState::default()
        };
    }

    fn pass(&self) {
        let mut s = self.state.lock().unwrap();
        if !s.armed {
            return;
        }
        s.armed = false;
        s.holding = true;
        self.changed.notify_all();
        let (mut s, waited) = self
            .changed
            .wait_timeout_while(s, DEADLINE, |s| !s.released)
            .unwrap();
        assert!(!waited.timed_out(), "the held listing was never released");
        s.holding = false;
    }

    /// Waits until a listing is held.
    fn wait_holding(&self) {
        let s = self.state.lock().unwrap();
        let (_s, waited) = self
            .changed
            .wait_timeout_while(s, DEADLINE, |s| !s.holding)
            .unwrap();
        assert!(!waited.timed_out(), "no listing was held");
    }

    fn release(&self) {
        self.state.lock().unwrap().released = true;
        self.changed.notify_all();
    }
}

impl Drive {
    fn new(env: &TestEnv) -> Drive {
        let root = env.root().join("drive");
        let root2 = env.root().join("drive2");
        lil_core::store::fsops::ensure_dir(&root).unwrap();
        lil_core::store::fsops::ensure_dir(&root2).unwrap();
        let d = Drive {
            root,
            root2,
            script: env.root().join("script.json"),
            log: env.root().join("calls.jsonl"),
            mounted: Arc::new(AtomicBool::new(true)),
            fixed2: Arc::new(AtomicBool::new(true)),
            swapped: Arc::new(AtomicBool::new(false)),
            volume_calls: Arc::new(AtomicUsize::new(0)),
            hold: Arc::new(Hold::default()),
            pause: Arc::new(Pause::default()),
        };
        d.script(&[]);
        d
    }

    /// The stand-in's script: `front`, then [`ok_rows`].
    fn script(&self, front: &[Value]) {
        let mut rows = front.to_vec();
        rows.extend(ok_rows());
        let mut used = self.script.clone().into_os_string();
        used.push(".used");
        #[allow(clippy::disallowed_methods)] // the test's own scratch file
        let _ = std::fs::remove_file(PathBuf::from(used));
        write_file(&self.script, Value::Array(rows).to_string().as_bytes());
    }

    fn setup(&self, env: &TestEnv) -> Setup {
        let (root, root2, mounted) = (self.root.clone(), self.root2.clone(), self.mounted.clone());
        let (fixed2, swapped) = (self.fixed2.clone(), self.swapped.clone());
        let (calls, hold) = (self.volume_calls.clone(), self.hold.clone());
        Setup {
            facts: Facts {
                volumes: Arc::new(move || {
                    calls.fetch_add(1, Ordering::SeqCst);
                    hold.pass();
                    let first = mounted.load(Ordering::SeqCst).then(|| Volume {
                        guid: if swapped.load(Ordering::SeqCst) {
                            GUID3.into()
                        } else {
                            GUID.into()
                        },
                        root: root.clone(),
                        label: "BLUE".into(),
                        disks: vec![9],
                        fixed: true,
                        free_bytes: 1 << 40,
                    });
                    let second = Volume {
                        guid: GUID2.into(),
                        root: root2.clone(),
                        label: "RED".into(),
                        disks: vec![8],
                        fixed: fixed2.load(Ordering::SeqCst),
                        free_bytes: 1 << 40,
                    };
                    first.into_iter().chain([second]).collect()
                }),
                synced_by: Arc::new(|_: &Path| None),
                protected: Arc::new(|_: &Path| (Location::Local, vec![1])),
                free_bytes: Arc::new(|_: &Path| Ok(1 << 40)),
            },
            restic_exe: ensure_built().test_restic.clone(),
            restic_pin: lil_core::backup::pin::Pin::for_tests_of_file(&ensure_built().test_restic),
            lil_exe: env.root().join("bin").join("lil.exe"),
            restic_env: SecretEnv::none()
                .with(
                    "LIL_TEST_RESTIC_SCRIPT",
                    Secret::new(self.script.display().to_string()),
                )
                .with(
                    "LIL_TEST_RESTIC_LOG",
                    Secret::new(self.log.display().to_string()),
                ),
            drain_within: Duration::from_secs(30),
            restic_within: DEADLINE,
            sheet_ack_within: lil_core::backup::run::SHEET_ACK_WITHIN,
            left_retry: lil_core::backup::run::LEFT_RETRY,
            away_poll: lil_core::backup::run::AWAY_POLL,
            while_paused: Some(self.pause.hook()),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// An in-process core.
// ---------------------------------------------------------------------------------------------

/// Says this test process is `lil-mcp.exe` in a trusted MCP folder and its parent (the test
/// runner) is `claude.exe`, so a hello that declares `mcp` is granted it (ARCH-046, ARCH-047);
/// one that declares nothing is `cli`, and every other process is the real one.
/// While `as_app` is set, this test process is the test app instead (`lil-test-app.exe` in the
/// trusted app folder), so a hello that declares `ui:test` is granted it ([`Fx::panel`]).
#[derive(Debug)]
struct McpHere {
    dir: PathBuf,
    as_app: Arc<AtomicBool>,
}

impl ProcessInspector for McpHere {
    fn inspect(&self, pid: u32) -> std::io::Result<ProcessInfo> {
        let mut info = SystemInspector.inspect(pid)?;
        let me = SystemInspector.inspect(std::process::id())?;
        if pid == me.pid && self.as_app.load(Ordering::SeqCst) {
            info.image = ensure_built().dir.join(TEST_APP_EXE.0);
        } else if pid == me.pid {
            info.image = self.dir.join(MCP_EXE);
        } else if Some(pid) == me.parent_pid {
            info.image = self.dir.join("claude.exe");
        }
        Ok(info)
    }

    fn started(&self, pid: u32) -> std::io::Result<u64> {
        SystemInspector.started(pid)
    }
}

/// The core's write gate is one per process, and a run's stage waits for every write under it:
/// every test here takes its turn, the one without a core too (its state writes go under it).
static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The in-memory secret store, which can refuse to save or to remove, and records what it saved.
#[derive(Debug)]
struct Flaky {
    inner: MemoryStore,
    refuse_set: AtomicBool,
    refuse_remove: AtomicBool,
    saved: Mutex<Vec<String>>,
}

impl Store for Flaky {
    fn get(&self, name: &str) -> Result<Option<Secret>, StoreError> {
        self.inner.get(name)
    }

    fn set(&self, name: &str, value: &Secret) -> Result<(), StoreError> {
        if self.refuse_set.load(Ordering::SeqCst) {
            return Err(StoreError("the test store refuses".into()));
        }
        self.saved.lock().unwrap().push(name.to_string());
        self.inner.set(name, value)
    }

    fn remove(&self, name: &str) -> Result<bool, StoreError> {
        if self.refuse_remove.load(Ordering::SeqCst) {
            return Err(StoreError("the test store refuses".into()));
        }
        self.inner.remove(name)
    }
}

struct Fx {
    core: Option<CoreThread>,
    clock: Arc<FakeClock>,
    shared: Shared,
    store: Arc<Flaky>,
    /// Set: every `suite.toml` write fails.
    toml_fails: Arc<AtomicBool>,
    /// The core's fail points, for a test's own hooks.
    fp: Arc<FailPoints>,
    /// One id source for every core started, so a later core's ids never repeat an earlier
    /// one's in the databases they share.
    ids: Arc<SeqIds>,
    /// The next start's `CoreConfig::deliver_within`, when a test shortens it.
    deliver_within: Option<Duration>,
    /// The next start's `Setup::sheet_ack_within`, when a test shortens it.
    sheet_ack_within: Option<Duration>,
    /// The next start's `Setup::left_retry` and `Setup::away_poll`, when a test changes them.
    left_retry: Option<Duration>,
    away_poll: Option<Duration>,
    /// The next start's `CoreConfig::checks_every`: how often the diagnostics checks run by
    /// themselves, `None` for never.
    checks_every: Option<Duration>,
    /// Set while [`Fx::panel`] says hello: this process is the test app then.
    as_app: Arc<AtomicBool>,
    /// Set when a hold at one of the core's fail points ran out (`failpoints.hold_ran_out`)
    /// instead of being released by the test: [`Fx::released_every_hold`].
    hold_ran_out: Arc<AtomicBool>,
    drive: Drive,
    ws: PathBuf,
    env: TestEnv,
    _turn: tokio::sync::MutexGuard<'static, ()>,
}

impl Fx {
    fn new() -> Fx {
        let turn = ONE.blocking_lock();
        let env = TestEnv::new();
        let ws = env.make_workspace("w");
        env.register_workspace(&ws, true);
        write_file(&ws.join("notes").join("a.txt"), b"a note");
        let drive = Drive::new(&env);
        let clock = FakeClock::new();
        let base = CoreConfig::for_env(env.env.clone()).expect("core config");
        let store = Arc::new(Flaky {
            inner: MemoryStore::for_env(&env.env),
            refuse_set: AtomicBool::new(false),
            refuse_remove: AtomicBool::new(false),
            saved: Mutex::new(Vec::new()),
        });
        let shared = Shared {
            secrets: store.clone(),
            ..base.backup.clone()
        };
        let toml_fails = Arc::new(AtomicBool::new(false));
        let fp = FailPoints::none();
        let fails = toml_fails.clone();
        fp.on(
            "store.suite_toml",
            Box::new(move || {
                if fails.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test fails suite.toml writes"))
                } else {
                    Ok(())
                }
            }),
        );
        let hold_ran_out = Arc::new(AtomicBool::new(false));
        let ran_out = hold_ran_out.clone();
        fp.on(
            "failpoints.hold_ran_out",
            Box::new(move || {
                ran_out.store(true, Ordering::SeqCst);
                Ok(())
            }),
        );
        let mut fx = Fx {
            core: None,
            clock,
            shared,
            store,
            toml_fails,
            fp,
            ids: Arc::new(SeqIds::new()),
            deliver_within: None,
            sheet_ack_within: None,
            left_retry: None,
            away_poll: None,
            checks_every: None,
            as_app: Arc::new(AtomicBool::new(false)),
            hold_ran_out,
            drive,
            ws,
            env,
            _turn: turn,
        };
        fx.start();
        fx
    }

    /// Starts a core (another one after [`Fx::stop`]) on the same secret store, fail points,
    /// clock, ids and drives.
    fn start(&mut self) {
        assert!(self.core.is_none());
        let base = CoreConfig::for_env(self.env.env.clone()).expect("core config");
        self.core = Some(start_in_thread(CoreConfig {
            backup: self.shared.clone(),
            failpoints: self.fp.clone(),
            clock: self.clock.clone(),
            ids: self.ids.clone(),
            deliver_within: self.deliver_within.unwrap_or(base.deliver_within),
            test_parent_pid: None,
            checks_every: self.checks_every,
            inspector: Arc::new(McpHere {
                dir: self.env.root().join("mcp"),
                as_app: self.as_app.clone(),
            }),
            trusted: TrustedDirs {
                app_dirs: vec![ensure_built().dir.clone()],
                mcp_dirs: vec![self.env.root().join("mcp")],
                test_app: true,
            },
            backup_setup: Setup {
                sheet_ack_within: self
                    .sheet_ack_within
                    .unwrap_or(lil_core::backup::run::SHEET_ACK_WITHIN),
                left_retry: self.left_retry.unwrap_or(lil_core::backup::run::LEFT_RETRY),
                away_poll: self.away_poll.unwrap_or(lil_core::backup::run::AWAY_POLL),
                ..self.drive.setup(&self.env)
            },
            ..base
        }));
    }

    /// A `ui:test` app that shares `backups.v1`, as the Backups panel's app does, so it can
    /// acknowledge a recovery sheet (`backup/sheet_shown`).
    fn app(&self) -> TestApp {
        self.app_in(&self.ws)
    }

    /// The app, in the workspace `ws`.
    fn app_in(&self, ws: &Path) -> TestApp {
        self.app_at(Some(ws))
    }

    /// The app, in the workspace `ws`, or in none.
    fn app_at(&self, ws: Option<&Path>) -> TestApp {
        TestApp::start_with_capabilities(
            &self.env,
            ws,
            &["backups", "confirmations"],
            &backup_app_capabilities(),
        )
    }

    fn cli(&self) -> RawPipe {
        self.cli_in(&self.ws)
    }

    /// A `ui:test` session in the default workspace that shares `backups.v1`, on a raw pipe:
    /// the app's Backups panel, which alone adds a drive and acknowledges its sheet.
    fn panel(&self) -> RawPipe {
        self.panel_at(Some(&self.ws))
    }

    /// [`Fx::panel`], in the workspace `ws`, or in none.
    fn panel_at(&self, ws: Option<&Path>) -> RawPipe {
        let workspace = ws.map_or_else(
            || lil_protocol::NO_WORKSPACE.to_string(),
            |ws| self.env.workspace_id(ws),
        );
        let mut pipe = RawPipe::connect(&self.env);
        self.as_app.store(true, Ordering::SeqCst);
        let hello = pipe.hello(json!({"workspace": workspace, "caller_kind": "ui:test"}));
        self.as_app.store(false, Ordering::SeqCst);
        assert_eq!(hello["result"]["caller_kind"], "ui:test", "{hello}");
        pipe
    }

    /// A `cli` session in the workspace `ws`.
    fn cli_in(&self, ws: &Path) -> RawPipe {
        self.cli_at(Some(ws))
    }

    /// A `cli` session in the workspace `ws`, or in none.
    fn cli_at(&self, ws: Option<&Path>) -> RawPipe {
        let workspace = ws.map_or_else(
            || lil_protocol::NO_WORKSPACE.to_string(),
            |ws| self.env.workspace_id(ws),
        );
        let mut pipe = RawPipe::connect(&self.env);
        let hello = pipe.hello(json!({"workspace": workspace}));
        assert_eq!(hello["result"]["caller_kind"], "cli", "{hello}");
        pipe
    }

    /// Stops the core, so its databases are closed.
    fn stop(&mut self) {
        drop(self.core.take());
    }

    /// Counts the hits of the fail point `name` from now on (a hook that changes nothing).
    /// An earlier hook that errs stops the point before this one counts.
    fn count(&self, name: &str) -> Arc<AtomicUsize> {
        let hits = Arc::new(AtomicUsize::new(0));
        let counted = hits.clone();
        self.fp.on(
            name,
            Box::new(move || {
                counted.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }),
        );
        hits
    }

    /// Moves the core's clock on by the left drives' retry (`Setup::left_retry`), so the next
    /// look of the retry decides again (QA-031: the retry is due by the clock, never by a
    /// sleep).
    fn retry_due(&self) {
        self.clock
            .advance(self.left_retry.unwrap_or(lil_core::backup::run::LEFT_RETRY));
    }

    /// Waits until `done`, moving the core's clock on by the left drives' retry before each
    /// look at it ([`Fx::retry_due`]), so the retry's looks keep deciding again meanwhile.
    fn retry_until(&self, what: &str, mut done: impl FnMut() -> bool) {
        wait_until(what, || {
            self.retry_due();
            done()
        });
    }

    /// Every hold at a fail point so far ended because the test let it go, never because its
    /// minute ran out: a test can't pass by the core going on alone.
    fn released_every_hold(&self) {
        assert!(
            !self.hold_ran_out.load(Ordering::SeqCst),
            "a hold at a fail point ran out instead of being released by the test"
        );
    }
}

/// Every test checks, once its core is stopped, that no hold of it ran out
/// ([`Fx::released_every_hold`]).
impl Drop for Fx {
    fn drop(&mut self) {
        self.stop();
        if !std::thread::panicking() {
            self.released_every_hold();
        }
    }
}

fn next_key() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("bk-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// How many stand-in calls had `arg` among their arguments.
fn restic_calls(drive: &Drive, arg: &str) -> usize {
    std::fs::read_to_string(&drive.log)
        .unwrap_or_default()
        .lines()
        .filter(|l| {
            serde_json::from_str::<Value>(l).is_ok_and(|v| {
                v["args"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|x| x == arg))
            })
        })
        .count()
}

/// Waits until `done`, failing at the deadline.
fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let until = std::time::Instant::now() + DEADLINE;
    while !done() {
        assert!(std::time::Instant::now() < until, "never: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// A `restic init` row that waits for the file `release` (the stand-in's `wait_for`).
fn held_init(release: &Path) -> Value {
    let mut held = row(
        &["init"],
        &[json!({"message_type": "initialized", "id": REPO_ID, "repository": "x"}).to_string()],
        0,
    );
    held["wait_for"] = json!(release.display().to_string());
    held
}

/// Calls `name` from `app` with a confirmation the app approves: the answer of the retry with
/// the same key, and that key.
fn approved(app: &mut TestApp, name: &str, args: Value) -> (Value, String) {
    let key = next_key();
    let first = app.tool(name, args.clone(), Some(&key));
    assert_eq!(first["status"], "pending_confirmation", "{first}");
    let id = first["confirmation_id"].as_str().unwrap().to_string();
    let answered = app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
    let answer = app.tool(name, args, Some(&key));
    if name == "backup.destination_add" {
        settle(app, &answer);
    }
    (answer, key)
}

/// A connection that can call a core method: the app's, or a raw pipe's.
trait Caller {
    fn method(&mut self, method: &str, params: Value) -> Value;
}

impl Caller for TestApp {
    fn method(&mut self, method: &str, params: Value) -> Value {
        self.call(method, params)
    }
}

impl Caller for RawPipe {
    fn method(&mut self, method: &str, params: Value) -> Value {
        self.call(method, params)
    }
}

/// `backup/sheet_shown` for the destination `added` names, from `caller`: the response.
fn sheet_shown(caller: &mut impl Caller, added: &Value) -> Value {
    let id = added["structured"]["destination"]["id"].as_str().unwrap();
    caller.method("backup/sheet_shown", json!({"destination": id}))
}

/// `caller` says the recovery sheet in `added` is on screen, as the app that asked does once it
/// shows it: the add stands.
fn shown(caller: &mut impl Caller, added: &Value) {
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    let ok = sheet_shown(caller, added);
    assert_eq!(ok["result"]["status"], "ok", "{ok}");
}

/// [`shown`] for an add's answer with a sheet; nothing for any other answer.
fn settle(caller: &mut impl Caller, added: &Value) {
    if added["structured"]["recovery_sheet"].is_object() {
        shown(caller, added);
    }
}

/// The next `backup_changed` on `backups` that `app` gets, every event before it kept in
/// `seen`.
fn next_change(app: &mut TestApp, seen: &mut Vec<Value>) -> Value {
    loop {
        let event = app
            .next_event(DEADLINE)
            .expect("a backup_changed within the deadline");
        seen.push(event.clone());
        if event["topic"] == "backups" && event["data"]["kind"] == "backup_changed" {
            return event["data"].clone();
        }
    }
}

fn add_drive(app: &mut TestApp) -> Value {
    let (added, _) = approved(
        app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID}),
    );
    assert_eq!(added["status"], "ok", "{added}");
    // A new password's destination is listed once its answer is known delivered.
    let id = added["structured"]["destination"]["id"].clone();
    wait_until("the new drive is listed", || {
        status(app)["destinations"]
            .as_array()
            .is_some_and(|d| d.iter().any(|d| d["id"] == id))
    });
    added["structured"].clone()
}

/// Runs a backup from `app` and waits for its job's end: the job.
fn run_backup(app: &mut TestApp) -> Value {
    let submitted = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(submitted["status"], "ok", "{submitted}");
    let id = submitted["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    let waited = app.tool("job.wait", json!({"job_id": id, "timeout_s": 60}), None);
    assert_eq!(waited["status"], "ok", "{waited}");
    waited["structured"]["job"].clone()
}

fn status(app: &mut TestApp) -> Value {
    let out = app.tool("backup.status", json!({}), None);
    assert_eq!(out["status"], "ok", "{out}");
    out["structured"].clone()
}

/// Every file under `dir`, read whole.
fn files_under(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let path = e.path();
        if e.file_type().unwrap().is_dir() {
            files_under(&path, out);
        } else if let Ok(bytes) = std::fs::read(&path) {
            out.push((path, bytes));
        }
    }
}

fn contains(hay: &[u8], needle: &str) -> bool {
    hay.windows(needle.len()).any(|w| w == needle.as_bytes())
}

// ---------------------------------------------------------------------------------------------
// Tests over the pipe.
// ---------------------------------------------------------------------------------------------

/// The first drive: its confirmation's facts, its answer with the recovery sheet once, the
/// repository and marker on the drive, `backup_changed`; then that neither the password nor the
/// sheet's words are in any log line, event, answer kept for a retry, confirmation or job
/// record, or any file the suite keeps (its state databases included): only in the password's
/// entry.
#[test] // spec: OPS-050, OPS-078, CORE-109
fn the_first_drive_gives_the_sheet_once_and_nothing_keeps_the_password() {
    let logs = captured();
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();

    let before = status(&mut app);
    assert_eq!(before["state"], "none", "{before}");
    assert_eq!(
        before["line"],
        "No backups yet: your work exists only on this disk"
    );
    assert_eq!(before["destinations"], json!([]), "{before}");
    assert_eq!(before["running"], Value::Null, "{before}");
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    let drive = &listed["structured"]["candidates"][0];
    assert_eq!(drive["volume_guid"], GUID, "{listed}");
    assert_eq!(drive["label"], "BLUE");
    assert_eq!(drive["why_not"], Value::Null, "{listed}");

    // The confirmation's facts: the drive, the label it gets, a new password, a sheet to the
    // panel.
    let key = next_key();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let first = app.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(first["status"], "pending_confirmation", "{first}");
    let id = first["confirmation_id"].as_str().unwrap().to_string();
    let pending = app.call("app/confirmations.list", json!({"state": "pending"}));
    let facts = &pending["result"]["confirmations"][0]["facts"];
    assert_eq!(facts["volume_guid"], GUID, "{pending}");
    assert_eq!(facts["label"], "BLUE");
    assert_eq!(facts["new_password"], true);
    assert_eq!(facts["sheet_to"], "panel");
    let answered = app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
    let added = app.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(added["status"], "ok", "{added}");
    shown(&mut app, &added);
    let out = &added["structured"];
    let dst = out["destination"]["id"].as_str().unwrap().to_string();
    assert!(dst.starts_with("dst_"), "{out}");
    assert_eq!(out["destination"]["label"], "BLUE");
    assert_eq!(out["destination"]["kind"], "drive");
    assert_eq!(out["destination"]["repo_id"], REPO_ID);
    assert_eq!(out["destination"]["volume_guid"], GUID);
    assert_eq!(
        out["destination"]["path"],
        format!("{BACKUPS_FOLDER}\\{REPO_ID}")
    );
    let grouped = out["recovery_sheet"]["password"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(grouped.len(), 52 + 12, "{grouped}");
    let text = out["recovery_sheet"]["text"].as_str().unwrap().to_string();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "LILITH backup recovery sheet");
    assert!(lines[1].starts_with("Made "), "{text}");
    assert_eq!(lines[2], format!("Password: {grouped}"));
    assert_eq!(lines.len(), 6, "{text}");

    // The password is the entry's, and the repository and marker are on the drive.
    let password = fx
        .shared
        .secrets
        .get(&entry(&dst))
        .unwrap()
        .expect("the entry");
    assert_eq!(password.expose(), grouped.replace(' ', ""));
    let repo = fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID);
    let marker: Value =
        serde_json::from_slice(&std::fs::read(repo.join(MARKER_FILE)).unwrap()).unwrap();
    assert_eq!(marker["id"], dst.as_str());
    assert_eq!(marker["repo_id"], REPO_ID);
    let left: Vec<_> = std::fs::read_dir(fx.drive.root.join(BACKUPS_FOLDER))
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(left, vec![std::ffi::OsString::from(REPO_ID)]);
    let changed = next_change(&mut app, &mut seen);
    assert_eq!(changed["state"], "none", "{changed}");
    let after = status(&mut app);
    let one = &after["destinations"][0];
    assert_eq!(one["id"], dst.as_str(), "{after}");
    assert_eq!(one["seen"], true);
    assert_eq!(one["pending_copies"], 0);
    assert_eq!(one["monthly_cost"], Value::Null);
    assert_eq!(one["protection"], "this PC");

    // A retry with the key gets the stored answer: no sheet.
    let replay = app.tool("backup.destination_add", args, Some(&key));
    assert_eq!(replay["status"], "ok", "{replay}");
    assert_eq!(
        replay["structured"]["recovery_sheet"],
        Value::Null,
        "{replay}"
    );
    assert_eq!(replay["structured"]["destination"], out["destination"]);

    // Nothing keeps the password or the sheet but the entry.
    let words = [
        password.expose().to_string(),
        grouped.clone(),
        lines[2].to_string(),
    ];
    let history = app.call("app/confirmations.list", json!({"state": "history"}));
    let jobs = app.tool("jobs.list", json!({}), None);
    drop(app);
    fx.stop();
    let lines = logs.0.lock().unwrap().clone();
    assert!(
        lines
            .iter()
            .any(|l| l.contains("a backup drive was added") && l.contains(dst.as_str())),
        "the capture holds the add's own log line"
    );
    for line in &lines {
        for w in &words {
            assert!(
                !line.contains(w.as_str()),
                "a log line holds a secret: {line}"
            );
        }
    }
    for text in seen
        .iter()
        .chain([&history, &jobs, &replay])
        .map(Value::to_string)
    {
        for w in &words {
            assert!(!text.contains(w.as_str()), "a secret in {text}");
        }
    }
    let mut files = Vec::new();
    files_under(fx.env.root(), &mut files);
    assert!(
        files.iter().any(|(p, _)| p.ends_with("state.db")),
        "the search covers the state databases"
    );
    for (path, bytes) in &files {
        for w in &words {
            assert!(!contains(bytes, w), "{} holds a secret", path.display());
        }
    }
}

/// What goes wrong beside a call reaches Diagnostics: a backup drive's entry in `suite.toml`
/// that isn't valid is one finding at the file, however often the drives are read.
#[test] // spec: QA-106, OPS-084
fn an_invalid_drive_entry_is_one_finding() {
    let mut fx = Fx::new();
    fx.env
        .suite_toml_set("[backup.destinations.dst_broken]\nkind = \"drive\"\n");
    let mut app = fx.app();
    for _ in 0..3 {
        let listed = app.tool("backup.destinations", json!({}), None);
        assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    }
    let found = app.tool("diagnostics.findings", json!({}), None);
    let found: Vec<_> = found["structured"]["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .filter(|f| f["code"] == "store.file_unusable")
        .map(|f| (f["place"].clone(), f["occurrences"].clone()))
        .collect();
    assert_eq!(found, [(json!("file:suite.toml"), json!(1))]);
    drop(app);
    fx.stop();
}

/// A failed `restic init` leaves nothing: no folder on the drive, no record, no entry.
#[test] // spec: OPS-078
fn a_failed_add_is_undone() {
    let mut fx = Fx::new();
    fx.drive.script(&[row(&["init"], &[], 1)]);
    let mut app = fx.app();
    let (failed, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID, "label": "Blue drive"}),
    );
    assert_eq!(failed["status"], "error", "{failed}");
    assert_eq!(failed["error"]["code"], "backup.tool", "{failed}");
    assert!(!fx.drive.root.join(BACKUPS_FOLDER).exists());
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    assert!(fx.store.saved.lock().unwrap().is_empty(), "no entry saved");

    // A folder that was there stays, empty or not, with what it holds.
    lil_core::store::fsops::ensure_dir(&fx.drive.root.join(BACKUPS_FOLDER)).unwrap();
    let (failed, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID}),
    );
    assert_eq!(failed["error"]["code"], "backup.tool", "{failed}");
    assert!(fx.drive.root.join(BACKUPS_FOLDER).is_dir());
    write_file(
        &fx.drive.root.join(BACKUPS_FOLDER).join("other").join("x"),
        b"kept",
    );
    let (failed, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID}),
    );
    assert_eq!(failed["error"]["code"], "backup.tool", "{failed}");
    let left: Vec<_> = std::fs::read_dir(fx.drive.root.join(BACKUPS_FOLDER))
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(left, vec![std::ffi::OsString::from("other")]);
    drop(app);
    fx.stop();
}

/// The names in `folder`.
fn names_in(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// The later failures undo the earlier steps: a `suite.toml` that can't be written removes the
/// new repository folder and saves no entry; an entry that can't be saved removes the record
/// and the folder; a folder already named for the new repository id is never touched.
#[test] // spec: OPS-078
fn each_later_failure_of_an_add_undoes_the_earlier_steps() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let backups = fx.drive.root.join(BACKUPS_FOLDER);

    // The record can't be saved.
    fx.toml_fails.store(true, Ordering::SeqCst);
    let (failed, _) = approved(&mut app, "backup.destination_add", args.clone());
    assert_eq!(failed["status"], "error", "{failed}");
    fx.toml_fails.store(false, Ordering::SeqCst);
    assert!(!backups.exists(), "the repository folder went");
    assert!(fx.store.saved.lock().unwrap().is_empty(), "no entry saved");

    // The entry can't be saved.
    fx.store.refuse_set.store(true, Ordering::SeqCst);
    let (failed, _) = approved(&mut app, "backup.destination_add", args.clone());
    assert_eq!(failed["error"]["code"], "store.io", "{failed}");
    fx.store.refuse_set.store(false, Ordering::SeqCst);
    assert!(!backups.exists(), "the repository folder went");
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");

    // A folder with the repository id's name is there already: the rename fails, and that
    // folder keeps what it holds.
    write_file(&backups.join(REPO_ID).join("config"), b"another repository");
    let (failed, _) = approved(&mut app, "backup.destination_add", args);
    assert_eq!(failed["status"], "error", "{failed}");
    assert_eq!(names_in(&backups), vec![REPO_ID.to_string()]);
    assert_eq!(names_in(&backups.join(REPO_ID)), vec!["config".to_string()]);
    assert_eq!(
        std::fs::read(backups.join(REPO_ID).join("config")).unwrap(),
        b"another repository"
    );
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    assert!(fx.store.saved.lock().unwrap().is_empty(), "no entry saved");
    drop(app);
    fx.stop();
}

/// Two adds at once, from the app and from `lil`: the app's waits in `restic init` while the
/// cli's, told it makes the password too, is refused once approved: the app's holds the new
/// password, and nothing is added till its sheet is acknowledged. Once the
/// app's stands, the cli's adds its drive normally: one password covers both destinations, and
/// only one add gives a recovery sheet (Appendix L "The password", "The recovery sheet").
#[test] // spec: OPS-050
fn two_adds_at_once_make_one_password() {
    let mut fx = Fx::new();
    let release = fx.env.root().join("release-init");
    fx.drive.script(&[held_init(&release)]);
    let mut app = fx.app();
    let mut cli = fx.panel();
    // Both asked and approved before either runs: each was told it makes the password.
    let first_args = json!({"kind": "drive", "volume_guid": GUID});
    let second_args = json!({"kind": "drive", "volume_guid": GUID2});
    let (app_key, cli_key) = (next_key(), next_key());
    for (pending, key) in [
        (
            app.tool("backup.destination_add", first_args.clone(), Some(&app_key)),
            &app_key,
        ),
        (
            cli.tool(
                "backup.destination_add",
                second_args.clone(),
                Some(&cli_key),
            ),
            &cli_key,
        ),
    ] {
        assert_eq!(
            pending["status"], "pending_confirmation",
            "{key}: {pending}"
        );
        let id = pending["confirmation_id"].as_str().unwrap();
        let listed = app.call("app/confirmations.list", json!({"state": "pending"}));
        let facts = listed["result"]["confirmations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .map(|c| c["facts"].clone())
            .unwrap();
        assert_eq!(facts["new_password"], true, "{facts}");
        let answered = app.call(
            "app/confirmation.answer",
            json!({"confirmation_id": id, "answer": "approve"}),
        );
        assert_eq!(answered["result"]["status"], "ok", "{answered}");
    }
    let (by_app, refused) = std::thread::scope(|scope| {
        // The app shows the sheet its answer has.
        let from_app = scope.spawn(|| {
            let added = app.tool("backup.destination_add", first_args, Some(&app_key));
            settle(&mut app, &added);
            added
        });
        wait_until("the app's add is in restic init", || {
            restic_calls(&fx.drive, "init") == 1
        });
        // The app's add holds the new password: the cli's, approved, is refused at once when
        // its checks run again, before it reads a volume or waits for the lock.
        let listed = fx.drive.volume_calls.load(Ordering::SeqCst);
        let refused = cli.tool(
            "backup.destination_add",
            second_args.clone(),
            Some(&cli_key),
        );
        assert_eq!(fx.drive.volume_calls.load(Ordering::SeqCst), listed);
        write_file(&release, b"");
        (from_app.join().unwrap(), refused)
    });
    assert_eq!(by_app["status"], "ok", "{by_app}");
    // Past its approval, the cli's add finds the app's holding the password: refused, nothing
    // made.
    assert_eq!(refused["error"]["code"], "backup.busy", "{refused}");
    assert_eq!(refused["error"]["message"], SHEET_WAITING, "{refused}");
    assert_owner_words("an add while another waits for its sheet", SHEET_WAITING);
    // Once the app's stands, the cli's adds its drive with the same password, and no sheet.
    let again = next_key();
    approve_from(&mut app, &mut cli, &second_args, &again);
    let by_cli = cli.tool("backup.destination_add", second_args, Some(&again));
    assert_eq!(by_cli["status"], "ok", "{by_cli}");
    let sheets: Vec<&Value> = [&by_app, &by_cli]
        .into_iter()
        .filter(|a| !a["structured"]["recovery_sheet"].is_null())
        .collect();
    assert_eq!(sheets.len(), 1, "one sheet: {by_app} {by_cli}");
    assert!(
        by_app["structured"]["recovery_sheet"].is_object(),
        "{by_app}"
    );
    let shown = sheets[0]["structured"]["recovery_sheet"]["password"]
        .as_str()
        .unwrap()
        .replace(' ', "");
    for added in [&by_app, &by_cli] {
        let id = added["structured"]["destination"]["id"].as_str().unwrap();
        let password = fx
            .shared
            .secrets
            .get(&entry(id))
            .unwrap()
            .expect("the entry");
        assert_eq!(password.expose(), shown, "{id} has the one password");
    }
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(
        listed["structured"]["destinations"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "{listed}"
    );
    drop((app, cli));
    fx.stop();
}

/// `backup.run` is a job: `backup_changed` when it starts and ends, its phases on the job,
/// the status after it `ok` with the backup's age; 7 days on `warning`, a drive unseen for 7
/// days `warning` with its own line, a failed run `failed`.
#[test] // spec: OPS-078, CORE-058
fn a_run_is_a_job_and_the_status_follows_it() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();
    add_drive(&mut app);
    next_change(&mut app, &mut seen);

    let job = run_backup(&mut app);
    assert_eq!(job["status"], "succeeded", "{job}");
    let started = next_change(&mut app, &mut seen);
    assert_eq!(started["state"], "running", "{started}");
    let mut last = started;
    while last["state"] == "running" {
        last = next_change(&mut app, &mut seen);
    }
    assert_eq!(last["state"], "ok", "{last}");
    assert_eq!(last["line"], "Backed up just now", "{last}");
    let s = status(&mut app);
    assert_eq!(s["state"], "ok", "{s}");
    assert_eq!(s["destinations"][0]["last_run"]["outcome"], "ok", "{s}");
    assert!(s["destinations"][0]["last_ok"].is_string(), "{s}");
    assert_eq!(
        job["result"]["structured"]["results"][0]["backup_id"], SECOND,
        "{job}"
    );

    fx.clock.advance(Duration::from_secs(3 * 3_600));
    assert_eq!(status(&mut app)["line"], "Backed up 3 hours ago");
    fx.clock.advance(8 * DAY);
    let s = status(&mut app);
    assert_eq!(s["state"], "warning", "{s}");
    assert_eq!(s["line"], "Not backed up for 8 days", "{s}");
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.clock.advance(7 * DAY);
    let s = status(&mut app);
    assert_eq!(s["line"], "Backup drive not seen for 7 days", "{s}");
    assert_eq!(s["destinations"][0]["seen"], false, "{s}");

    // A failed run.
    fx.drive.mounted.store(true, Ordering::SeqCst);
    fx.drive.script(&[row(&["backup"], &[], 1)]);
    let job = run_backup(&mut app);
    assert_eq!(job["status"], "failed", "{job}");
    let s = status(&mut app);
    assert_eq!(s["state"], "failed", "{s}");
    assert_eq!(
        s["line"],
        "Last backup failed: open the Backups panel to see why"
    );
    drop(app);
    fx.stop();
}

/// The status line, and the doctor's last backup, are the session's workspace's: once w is
/// backed up, w2, never backed up, reads the no-backup words and its doctor "none yet", though
/// the drive's own last backup is w's; a session with no workspace reads the newest backup of
/// any. Once w2 is backed up 3 hours later, w reads its own age, "3 hours ago", while the
/// drive's own last backup is w2's. (A core serves the default workspace only, so each part
/// runs while its workspace is the default.)
#[test] // spec: APP-134, OPS-084, OPS-103
fn the_status_line_is_of_the_sessions_workspace() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    add_drive(&mut app);
    assert_eq!(run_backup(&mut app)["status"], "succeeded");
    let age = |lines: Vec<(String, String, String)>| lines.into_iter().last().unwrap();
    assert_eq!(
        age(backup_lines(&fx)),
        line("backup.age", "ok", "last backup: just now")
    );
    let ours = status(&mut app)["destinations"][0]["last_ok"].clone();
    assert!(ours.is_string(), "{ours}");

    let other = fx.env.make_workspace("w2");
    fx.env.register_workspace(&other, true);
    let mut app2 = fx.app_in(&other);
    let s2 = status(&mut app2);
    assert_eq!(
        (&s2["state"], &s2["line"]),
        (
            &json!("none"),
            &json!("No backups yet: your work exists only on this disk")
        ),
        "{s2}"
    );
    assert_eq!(
        s2["destinations"][0]["last_ok"], ours,
        "the drive's own: {s2}"
    );
    assert_eq!(
        age(backup_lines_in(&fx, &other)),
        line("backup.age", "warning", "last backup: none yet")
    );
    let mut suite = fx.app_at(None);
    assert_eq!(status(&mut suite)["line"], "Backed up just now");

    fx.clock.advance(Duration::from_secs(3 * 3_600));
    assert_eq!(run_backup(&mut app2)["status"], "succeeded");
    assert_eq!(status(&mut app2)["line"], "Backed up just now");

    fx.env.register_workspace(&fx.ws, true);
    let s = status(&mut app);
    assert_eq!(
        (&s["state"], &s["line"]),
        (&json!("ok"), &json!("Backed up 3 hours ago")),
        "{s}"
    );
    assert_ne!(s["destinations"][0]["last_ok"], ours, "w2's is newer: {s}");
    assert_eq!(status(&mut suite)["line"], "Backed up just now");
    drop((app, app2, suite));
    fx.stop();
}

/// `backup_changed` names the destination each change is about, by id, the phase a run is in
/// for it and the run's job: a run of two destinations starts on the first's staging, moves to
/// the second's, and ends about neither. An add names no job. No payload holds a label or a
/// path.
#[test] // spec: OPS-078, ARCH-032
fn each_change_names_its_destination_and_phase() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();
    let first = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let added = next_change(&mut app, &mut seen);
    assert_eq!(added["destination"], first.as_str(), "{added}");
    assert_eq!(added["phase"], Value::Null, "{added}");
    assert_eq!(added["job"], Value::Null, "{added}");
    let (second, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID2}),
    );
    assert_eq!(second["status"], "ok", "{second}");
    let second = second["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        next_change(&mut app, &mut seen)["destination"],
        second.as_str()
    );

    let job = run_backup(&mut app);
    assert_eq!(job["status"], "succeeded", "{job}");
    let job_id = job["job_id"].as_str().unwrap();
    let mut changes = vec![next_change(&mut app, &mut seen)];
    while changes.last().unwrap()["state"] == "running" {
        changes.push(next_change(&mut app, &mut seen));
    }
    let about: Vec<(Value, Value)> = changes
        .iter()
        .map(|c| (c["destination"].clone(), c["phase"].clone()))
        .collect();
    assert_eq!(about[0], (json!(first), json!("staging")), "{about:?}");
    let at_second = about
        .iter()
        .position(|a| *a == (json!(second), json!("staging")))
        .unwrap_or_else(|| panic!("the second destination's staging: {about:?}"));
    assert!(
        about[1..at_second]
            .iter()
            .all(|(d, p)| *d == json!(first) && p.is_string()),
        "{about:?}"
    );
    assert!(
        about[at_second..about.len() - 1]
            .iter()
            .all(|(d, p)| *d == json!(second) && p.is_string()),
        "{about:?}"
    );
    assert_eq!(
        about.last().unwrap(),
        &(Value::Null, Value::Null),
        "{about:?}"
    );
    let roots = [&fx.drive.root, &fx.drive.root2].map(|r| r.display().to_string());
    for change in &changes {
        let keys: Vec<&str> = change
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys.len(),
            6,
            "kind, state, line, destination, phase, job: {change}"
        );
        assert_eq!(change["job"], job_id, "{change}");
        for value in change.as_object().unwrap().values() {
            let text = value.as_str().unwrap_or_default();
            for word in ["BLUE", "RED", roots[0].as_str(), roots[1].as_str()] {
                assert!(!text.contains(word), "{word} in {change}");
            }
        }
    }
    drop(app);
    fx.stop();
}

/// `backup.list` reads the drive's backups, newest first, the workspace from its tag.
#[test] // spec: OPS-078
fn the_list_is_newest_first() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let dst = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let snapshots = json!([
        {"id": "aaaa1111", "time": "2026-12-01T10:00:00.5+01:00", "tags": ["manual", "ws-0123456789abcdef"],
         "summary": {"total_files_processed": 3, "total_bytes_processed": 300}},
        {"id": "bbbb2222", "time": "2026-12-02T10:00:00Z", "tags": ["manual"]}
    ]);
    fx.drive
        .script(&[row(&["snapshots"], &[snapshots.to_string()], 0)]);
    let out = app.tool("backup.list", json!({"destination": dst}), None);
    assert_eq!(out["status"], "ok", "{out}");
    let backups = &out["structured"]["backups"];
    assert_eq!(backups[0]["id"], "bbbb2222", "{out}");
    assert_eq!(backups[1]["id"], "aaaa1111");
    assert_eq!(backups[1]["time"], "2026-12-01T09:00:00Z");
    assert_eq!(backups[1]["workspace"], "0123456789abcdef");
    assert_eq!(backups[1]["files"], 3);
    assert_eq!(backups[1]["bytes"], 300);
    assert_eq!(backups[0]["workspace"], Value::Null);
    let unknown = app.tool("backup.list", json!({"destination": "dst_ffffffff"}), None);
    assert_eq!(unknown["error"]["code"], "params.invalid", "{unknown}");
    fx.drive.mounted.store(false, Ordering::SeqCst);
    let missing = app.tool("backup.list", json!({"destination": dst}), None);
    assert_eq!(
        missing["error"]["code"], "backup.destination_missing",
        "{missing}"
    );
    drop(app);
    fx.stop();
}

/// `lil` (a `cli` caller, which an agent's shell may be) can't add a drive: `caller.not_allowed`
/// pointing to the Backups panel, before any confirmation is asked, and it can't acknowledge a
/// sheet. The panel adds one, its sheet to the panel; the remove asks with the destination's id
/// and label, forgets the record and the entry, keeps the backups and sends `backup_changed`.
#[test] // spec: OPS-078, CORE-109
fn lil_cant_add_a_drive_the_panel_does_and_a_remove_keeps_the_backups() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();
    let args = json!({"kind": "drive", "volume_guid": GUID, "label": "Blue drive"});
    let mut lil = fx.cli();
    let refused = lil.tool("backup.destination_add", args.clone(), Some(&next_key()));
    assert_eq!(refused["error"]["code"], "caller.not_allowed", "{refused}");
    assert_eq!(refused["error"]["message"], ADD_IN_PANEL, "{refused}");
    assert_owner_words("lil's add", ADD_IN_PANEL);
    let none = app.call("app/confirmations.list", json!({"state": "pending"}));
    assert_eq!(
        none["result"]["confirmations"],
        json!([]),
        "no card: {none}"
    );
    let acknowledged = lil.call("backup/sheet_shown", json!({"destination": "dst_00000001"}));
    assert_eq!(
        acknowledged["result"]["error"]["code"], "caller.not_allowed",
        "{acknowledged}"
    );
    drop(lil);

    let mut cli = fx.panel();
    let key = next_key();
    let first = cli.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(first["status"], "pending_confirmation", "{first}");
    let id = first["confirmation_id"].as_str().unwrap();
    let pending = app.call("app/confirmations.list", json!({"state": "pending"}));
    assert_eq!(
        pending["result"]["confirmations"][0]["facts"]["sheet_to"], "panel",
        "{pending}"
    );
    let answered = app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
    let added = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(added["status"], "ok", "{added}");
    assert!(added["structured"]["recovery_sheet"]["text"].is_string());
    shown(&mut cli, &added);
    let dst = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(added["structured"]["destination"]["label"], "Blue drive");
    next_change(&mut app, &mut seen);

    let key = next_key();
    let first = app.tool("backup.destination_remove", json!({"id": dst}), Some(&key));
    let id = first["confirmation_id"].as_str().unwrap().to_string();
    let pending = app.call("app/confirmations.list", json!({"state": "pending"}));
    assert_eq!(
        pending["result"]["confirmations"][0]["facts"],
        json!({"id": dst, "label": "Blue drive"}),
        "{pending}"
    );
    app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    let removed = app.tool("backup.destination_remove", json!({"id": dst}), Some(&key));
    assert_eq!(removed["structured"], json!({"id": dst}), "{removed}");
    let changed = next_change(&mut app, &mut seen);
    assert_eq!(changed["state"], "none", "{changed}");
    assert!(fx.shared.secrets.get(&entry(&dst)).unwrap().is_none());
    assert!(
        fx.drive
            .root
            .join(BACKUPS_FOLDER)
            .join(REPO_ID)
            .join(MARKER_FILE)
            .exists()
    );
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    let run = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(run["error"]["code"], "backup.no_destination", "{run}");
    drop((app, cli));
    fx.stop();
}

// ---------------------------------------------------------------------------------------------
// The agent callers, on a dispatcher built here.
// ---------------------------------------------------------------------------------------------

fn session(caller: CallerKind) -> Arc<Session> {
    Arc::new(Session {
        id: "s_agent".into(),
        caller,
        non_interactive: false,
        workspace: None,
        capabilities: lil_protocol::CAPABILITIES
            .iter()
            .map(|c| (*c).to_string())
            .collect(),
        client_pid: 1,
        profile_id: None,
    })
}

/// A dispatcher with the backup tools, built here, whose sessions are made with [`session`].
struct Bare {
    dispatcher: Dispatcher,
    confirm: Arc<Confirm>,
    store: Arc<Flaky>,
    backups: Arc<Backups>,
    events: Arc<lil_core::events::EventBus>,
}

impl Bare {
    fn new(env: &TestEnv, drive: &Drive) -> Bare {
        let store = Arc::new(Flaky {
            inner: MemoryStore::for_env(&env.env),
            refuse_set: AtomicBool::new(false),
            refuse_remove: AtomicBool::new(false),
            saved: Mutex::new(Vec::new()),
        });
        let states = Arc::new(
            StateRegistry::open(&env.env, Arc::new(|what: &str| panic!("fatal: {what}"))).unwrap(),
        );
        let clock = FakeClock::new();
        let dyn_clock: Arc<dyn Clock> = clock.clone();
        let events = Arc::new(lil_core::events::EventBus::new(dyn_clock.clone()));
        let ids: Arc<dyn IdSource> = Arc::new(SeqIds::new());
        let hub = lil_core::workspace::WorkspaceHub::new(
            env.env.clone(),
            states.clone(),
            events.clone(),
            dyn_clock.clone(),
            ids.clone(),
            lil_core::store::FailPoints::none(),
            Arc::new(lil_platform::fs::SystemProbe),
            lil_core::watch::WatchConfig::default(),
        );
        let mut reg = Registry::new();
        let backups = Backups::new(BackupParts {
            env: env.env.clone(),
            shared: Shared {
                secrets: store.clone(),
                ..Shared::for_env(&env.env)
            },
            setup: drive.setup(env),
            states: states.clone(),
            clock: dyn_clock.clone(),
            events: events.clone(),
            fp: lil_core::store::FailPoints::none(),
        });
        register_backup_tools(&mut reg, &backups);
        let confirm = Confirm::new(
            states.clone(),
            events.clone(),
            dyn_clock.clone(),
            ids.clone(),
            UiPresence::new(),
            Arc::new(NoNotificationPath),
            Duration::from_secs(30 * 60),
            McpConfirmation::Core,
            lil_core::store::FailPoints::none(),
        );
        confirm.presence().opened();
        let hooks = PipelineHooks {
            confirm: AgentConfirm::new(confirm.clone()),
            ..PipelineHooks::plan2()
        };
        let lifecycle = Lifecycle::new(dyn_clock.clone(), lil_core::lifecycle::IDLE_EXIT_AFTER);
        let dispatcher = Dispatcher::new(
            reg,
            hooks,
            states,
            events.clone(),
            hub,
            ids,
            dyn_clock,
            lifecycle,
        );
        Bare {
            dispatcher,
            confirm,
            store,
            backups,
            events,
        }
    }

    async fn call(
        &self,
        s: &Arc<Session>,
        name: &str,
        args: Value,
        key: Option<&str>,
    ) -> Outcome<ToolOutput> {
        let Value::Object(arguments) = args else {
            unreachable!()
        };
        self.dispatcher
            .call(
                s.clone(),
                ToolCallParams {
                    name: name.into(),
                    arguments,
                    idempotency_key: key.map(str::to_string),
                    trace_id: None,
                },
            )
            .await
    }

    async fn approve(&self, by: &Session, pending: &Outcome<ToolOutput>) {
        let Outcome::PendingConfirmation(p) = pending else {
            panic!("expected pending_confirmation, got {pending:?}")
        };
        self.confirm
            .answer(
                by,
                ConfirmationAnswerParams {
                    confirmation_id: p.confirmation_id.clone(),
                    answer: Answer::Approve,
                    cap: None,
                    toast_token: None,
                },
            )
            .await
            .unwrap();
    }
}

/// The error `(code, message)` of a tool's outcome; its message names nothing internal (OPS-103).
fn code(out: &Outcome<ToolOutput>) -> (String, String) {
    match out {
        Outcome::Error { error } => {
            assert_owner_words(&error.code, &error.message);
            (error.code.clone(), error.message.clone())
        }
        other => panic!("expected an error, got {other:?}"),
    }
}

/// Agents read the backup state and never start a backup or a restore or change the
/// destinations: `caller.not_allowed` with Appendix L's words, before anything runs or is asked.
/// `lil` (`cli`) can't add a drive either: its own words point to the Backups panel, and no
/// confirmation is made for it.
#[tokio::test] // spec: CORE-108, OPS-078
async fn agents_read_but_never_start_or_change_backups() {
    let _turn = ONE.lock().await;
    let env = TestEnv::new();
    let drive = Drive::new(&env);
    let Bare {
        dispatcher,
        confirm,
        ..
    } = Bare::new(&env, &drive);
    let call = |s: Arc<Session>, name: &str, args: Value| {
        let Value::Object(arguments) = args else {
            unreachable!()
        };
        dispatcher.call(
            s,
            ToolCallParams {
                name: name.into(),
                arguments,
                idempotency_key: Some(next_key()),
                trace_id: None,
            },
        )
    };
    for caller in [CallerKind::Mcp, CallerKind::Assistant] {
        let s = session(caller.clone());
        let read = call(s.clone(), "backup.status", json!({})).await;
        let Outcome::Ok(out) = read else {
            panic!("{caller}: {read:?}")
        };
        assert_eq!(out.structured["state"], "none");
        let read = call(s.clone(), "backup.destinations", json!({})).await;
        assert!(matches!(read, Outcome::Ok(_)), "{caller}: {read:?}");
        for (name, args) in [
            ("backup.run", json!({})),
            (
                "backup.destination_add",
                json!({"kind": "drive", "volume_guid": GUID}),
            ),
            ("backup.destination_remove", json!({"id": "dst_00000001"})),
            (
                "backup.restore",
                json!({
                    "destination": "dst_00000001",
                    "backup_id": "abcd1234",
                    "what": {"kind": "workspace"},
                    "to": "restored",
                }),
            ),
        ] {
            let refused = call(s.clone(), name, args).await;
            assert_eq!(
                code(&refused),
                ("caller.not_allowed".to_string(), NOT_ALLOWED.to_string()),
                "{caller} {name}"
            );
        }
    }
    assert!(
        confirm
            .list(ListState::Pending, 50)
            .await
            .unwrap()
            .is_empty(),
        "no confirmation was made for an agent"
    );
    let refused = call(
        session(CallerKind::Cli),
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID}),
    )
    .await;
    assert_eq!(
        code(&refused),
        ("caller.not_allowed".to_string(), ADD_IN_PANEL.to_string())
    );
    assert!(
        confirm
            .list(ListState::Pending, 50)
            .await
            .unwrap()
            .is_empty(),
        "no confirmation was made for lil's add"
    );
    assert!(!drive.root.join(BACKUPS_FOLDER).exists());
    // `ui:*` and `cli` get past the caller rule (here to "no destination yet").
    for caller in [CallerKind::Cli, CallerKind::Ui("test".into())] {
        let out = call(session(caller), "backup.run", json!({})).await;
        assert_eq!(code(&out).0, "backup.no_destination");
    }
}

/// While a run is out: its status `running` with its phase and percent, another run or a remove
/// `backup.busy`; a cancelled run ends cancelled, lets the lock go, and the next run starts.
#[test] // spec: OPS-078, CORE-058
fn a_run_holds_the_lock_until_it_ends_or_is_cancelled() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();
    let dst = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    next_change(&mut app, &mut seen);
    let status_line = json!({"message_type": "status", "percent_done": 0.4}).to_string();
    let mut slow = row(
        &["backup"],
        &[
            status_line.clone(),
            status_line.clone(),
            status_line.clone(),
            status_line,
            summary(FIRST, 100),
        ],
        0,
    );
    slow["line_ms"] = json!(1_500);
    slow["times"] = json!(1);
    fx.drive.script(&[slow]);

    let submitted = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(submitted["status"], "ok", "{submitted}");
    let job = submitted["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    // Wait for restic's percent.
    let mut running = Value::Null;
    wait_until("restic's percent", || {
        running = status(&mut app);
        running["running"]["percent"] == 40
    });
    assert_eq!(running["state"], "running", "{running}");
    assert_eq!(running["line"], "Backing up… 40%", "{running}");
    assert_eq!(running["running"]["phase"], "backup", "{running}");
    assert_eq!(running["running"]["destination"], dst.as_str());
    let again = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(again["error"]["code"], "backup.busy", "{again}");
    let remove = app.tool(
        "backup.destination_remove",
        json!({"id": dst}),
        Some(&next_key()),
    );
    assert_eq!(remove["error"]["code"], "backup.busy", "{remove}");

    let cancelled = app.tool("job.cancel", json!({"job_id": job}), Some(&next_key()));
    assert_eq!(cancelled["status"], "ok", "{cancelled}");
    let waited = app.tool("job.wait", json!({"job_id": job, "timeout_s": 60}), None);
    assert_eq!(
        waited["structured"]["job"]["status"], "cancelled",
        "{waited}"
    );
    let after = status(&mut app);
    assert_eq!(after["running"], Value::Null, "{after}");
    assert_ne!(after["state"], "running", "{after}");
    let job = run_backup(&mut app);
    assert_eq!(job["status"], "succeeded", "{job}");
    drop(app);
    fx.stop();
}

/// Makes every state database refuse to finish the idempotency row of `key`, as a full disk or
/// a failing database would: the call runs, and its answer can't be stored. `false`: stops
/// refusing.
fn refuse_to_store(env: &TestEnv, key: &str, refuse: bool) {
    let mut files = Vec::new();
    files_under(env.root(), &mut files);
    let mut armed = 0;
    for (path, _) in files.iter().filter(|(p, _)| p.ends_with("state.db")) {
        let db = rusqlite::Connection::open(path).unwrap();
        db.busy_timeout(DEADLINE).unwrap();
        let has_table: bool = db
            .query_row(
                "SELECT count(*) > 0 FROM sqlite_master WHERE name = 'idempotency'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        if has_table && !refuse {
            db.execute_batch(&format!("DROP TRIGGER \"refuse {key}\";"))
                .unwrap();
            armed += 1;
        } else if has_table {
            db.execute_batch(&format!(
                "CREATE TRIGGER \"refuse {key}\" BEFORE UPDATE ON idempotency \
                 WHEN NEW.key = '{key}' AND NEW.state = 'done' \
                 BEGIN SELECT RAISE(ABORT, 'the test refuses to store this outcome'); END;"
            ))
            .unwrap();
            armed += 1;
        }
    }
    assert!(armed > 0, "no state database to arm");
}

/// An add that made the password, whose answer can't be stored, would leave a password whose
/// recovery sheet nobody saw: it is undone (no record, no folder, no entry) and the caller is
/// told to add the drive again, with no sheet. An add that took the existing password made no
/// sheet: it is kept, and the answer is the usual "ran but not saved".
#[test] // spec: OPS-050
fn an_add_whose_sheet_cant_be_kept_is_undone() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    let pending = app.tool("backup.destination_add", args.clone(), Some(&key));
    let id = pending["confirmation_id"].as_str().unwrap().to_string();
    let answered = app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
    refuse_to_store(&fx.env, &key, true);
    let out = app.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(out["status"], "error", "{out}");
    assert_eq!(out["error"]["code"], "state.unavailable", "{out}");
    assert_eq!(
        out["error"]["message"],
        "Nothing was added. Add BLUE as a backup drive again."
    );
    assert!(out.get("structured").is_none(), "no sheet: {out}");
    assert!(!out.to_string().contains("recovery"), "{out}");
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    assert!(
        !fx.drive.root.join(BACKUPS_FOLDER).exists(),
        "no folder left"
    );
    let saved = fx.store.saved.lock().unwrap().clone();
    assert_eq!(saved.len(), 1, "the add had saved its entry: {saved:?}");
    let dst = saved[0].rsplit('/').next().unwrap().to_string();
    assert!(
        fx.shared.secrets.get(&entry(&dst)).unwrap().is_none(),
        "no entry left"
    );

    // The key was released: a retry with it, stored this time, adds the drive as a new call.
    refuse_to_store(&fx.env, &key, false);
    let again = app.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(again["status"], "pending_confirmation", "{again}");
    let id = again["confirmation_id"].as_str().unwrap().to_string();
    app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    let first = app.tool("backup.destination_add", args, Some(&key));
    assert_eq!(first["status"], "ok", "{first}");
    assert!(first["structured"]["recovery_sheet"].is_object(), "{first}");
    shown(&mut app, &first);

    // A second drive whose answer can't be stored: it took the first's password, so it is
    // kept.
    let args = json!({"kind": "drive", "volume_guid": GUID2});
    let key = next_key();
    let pending = app.tool("backup.destination_add", args.clone(), Some(&key));
    let id = pending["confirmation_id"].as_str().unwrap().to_string();
    app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    refuse_to_store(&fx.env, &key, true);
    let out = app.tool("backup.destination_add", args, Some(&key));
    assert_eq!(out["error"]["code"], "state.unavailable", "{out}");
    assert_eq!(out["error"]["data"]["ran"], true, "{out}");
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(
        listed["structured"]["destinations"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "{listed}"
    );
    drop(app);
    fx.stop();
}

/// While an add that made the password waits for its answer to be stored, another call of
/// `backup.destination_add` (a fresh ask from you, an agent's refused add) ends without
/// touching it: when that answer then can't be stored, the add is still the one undone, and its
/// caller is told so.
#[tokio::test(flavor = "multi_thread")] // spec: OPS-050
async fn other_adds_meanwhile_leave_an_unsaved_add_alone() {
    let _turn = ONE.lock().await;
    let env = TestEnv::new();
    let drive = Drive::new(&env);
    let release = env.root().join("release-init");
    drive.script(&[held_init(&release)]);
    let bare = Bare::new(&env, &drive);
    let you = session(CallerKind::Ui("test".into()));
    let agent = session(CallerKind::Mcp);
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let other = json!({"kind": "drive", "volume_guid": GUID2});
    let key = next_key();
    let asked = bare
        .call(&you, "backup.destination_add", args.clone(), Some(&key))
        .await;
    bare.approve(&you, &asked).await;
    refuse_to_store(&env, &key, true);

    let add = bare.call(&you, "backup.destination_add", args, Some(&key));
    let meanwhile = async {
        let log = drive.clone();
        tokio::task::spawn_blocking(move || {
            wait_until("the add is in restic init", || {
                restic_calls(&log, "init") == 1
            });
        })
        .await
        .unwrap();
        // The add's next listing of the volumes is its `backup_changed`, after its body.
        drive.hold.arm();
        write_file(&release, b"");
        let hold = drive.hold.clone();
        tokio::task::spawn_blocking(move || hold.wait_holding())
            .await
            .unwrap();
        let asked = bare
            .call(
                &you,
                "backup.destination_add",
                other.clone(),
                Some(&next_key()),
            )
            .await;
        assert!(
            matches!(asked, Outcome::PendingConfirmation(_)),
            "{asked:?}"
        );
        let refused = bare
            .call(&agent, "backup.destination_add", other, Some(&next_key()))
            .await;
        assert_eq!(code(&refused).0, "caller.not_allowed");
        drive.hold.release();
    };
    let (added, ()) = tokio::join!(add, meanwhile);
    assert_eq!(
        code(&added),
        (
            "state.unavailable".to_string(),
            "Nothing was added. Add BLUE as a backup drive again.".to_string()
        )
    );
    let listed = bare
        .call(&you, "backup.destinations", json!({}), None)
        .await;
    let Outcome::Ok(listed) = listed else {
        panic!("{listed:?}")
    };
    assert_eq!(listed.structured["destinations"], json!([]));
    assert!(!drive.root.join(BACKUPS_FOLDER).exists(), "no folder left");
    let saved = bare.store.saved.lock().unwrap().clone();
    assert_eq!(saved.len(), 1, "the add had saved its entry: {saved:?}");
    assert!(
        bare.store.get(&saved[0]).unwrap().is_none(),
        "no entry left"
    );
}

/// An add with no idempotency key (the dispatcher refuses a write without one first; the tool
/// is reached here directly) is refused before it takes the lock or writes anything: an add
/// with a key runs right after it.
#[tokio::test(flavor = "multi_thread")] // spec: OPS-050
async fn an_add_without_a_key_is_refused_before_it_starts() {
    let _turn = ONE.lock().await;
    let env = TestEnv::new();
    let drive = Drive::new(&env);
    let bare = Bare::new(&env, &drive);
    let mut reg = Registry::new();
    register_backup_tools(&mut reg, &bare.backups);
    reg.seal();
    let ctx = common::ctx(&env, CallerKind::Ui("test".into()), &bare.events);
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let refused = common::call(&reg, &ctx, "backup.destination_add", args.clone())
        .await
        .unwrap_err();
    assert_eq!(refused.code, "idempotency.key_required", "{refused:?}");
    assert!(!drive.root.join(BACKUPS_FOLDER).exists());
    assert_eq!(restic_calls(&drive, "init"), 0);
    let you = session(CallerKind::Ui("test".into()));
    let key = next_key();
    let asked = bare
        .call(&you, "backup.destination_add", args.clone(), Some(&key))
        .await;
    bare.approve(&you, &asked).await;
    let added = tokio::time::timeout(
        DEADLINE,
        bare.call(&you, "backup.destination_add", args, Some(&key)),
    )
    .await
    .expect("the add isn't kept waiting");
    let Outcome::Ok(added) = added else {
        panic!("{added:?}")
    };
    assert!(added.structured["recovery_sheet"].is_object());
}

/// An add whose answer was cut (too large to send whole) lost its sheet: it is undone, and its
/// stored answer goes with it, so its key runs again as a new call rather than replaying an
/// `ok` for a drive that is no destination.
#[test] // spec: OPS-050
fn an_add_whose_answer_was_cut_is_undone_and_its_key_runs_again() {
    let mut fx = Fx::new();
    let cut = Arc::new(AtomicBool::new(false));
    {
        let cut = cut.clone();
        fx.fp.on(
            "tools.result_too_large",
            Box::new(move || {
                if cut.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test cuts the answer"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    let pending = app.tool("backup.destination_add", args.clone(), Some(&key));
    let id = pending["confirmation_id"].as_str().unwrap().to_string();
    app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    cut.store(true, Ordering::SeqCst);
    let out = app.tool("backup.destination_add", args.clone(), Some(&key));
    cut.store(false, Ordering::SeqCst);
    assert_eq!(out["error"]["code"], "state.unavailable", "{out}");
    assert_eq!(
        out["error"]["message"],
        "Nothing was added. Add BLUE as a backup drive again."
    );
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    assert!(
        !fx.drive.root.join(BACKUPS_FOLDER).exists(),
        "no folder left"
    );
    let again = app.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(again["status"], "pending_confirmation", "{again}");
    let id = again["confirmation_id"].as_str().unwrap().to_string();
    app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    let added = app.tool("backup.destination_add", args, Some(&key));
    assert_eq!(added["status"], "ok", "{added}");
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    drop(app);
    fx.stop();
}

/// A call that panics after its add made the password, before the dispatcher's hook: the add
/// is undone by the drop of what it held, its key is released, and the lock goes once that is
/// done, so the same drive is added again within the deadline.
#[test] // spec: OPS-050
fn a_call_that_ends_before_its_hook_still_undoes_its_add() {
    let mut fx = Fx::new();
    let panics = Arc::new(AtomicBool::new(false));
    {
        let panics = panics.clone();
        fx.fp.on(
            "tools.before_finished",
            Box::new(move || {
                assert!(
                    !panics.swap(false, Ordering::SeqCst),
                    "the test panics before the finished hook"
                );
                Ok(())
            }),
        );
    }
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    let pending = app.tool("backup.destination_add", args.clone(), Some(&key));
    let id = pending["confirmation_id"].as_str().unwrap().to_string();
    app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    panics.store(true, Ordering::SeqCst);
    let out = app.call(
        "tools/call",
        json!({"name": "backup.destination_add", "arguments": args, "idempotency_key": key}),
    );
    assert_eq!(out["result"]["error"]["code"], "core.bug", "{out}");
    assert!(!out.to_string().contains("recovery"), "{out}");
    let (done, heard) = std::sync::mpsc::channel();
    let (env, root) = (fx.env.env.clone(), fx.drive.root.clone());
    std::thread::spawn(move || {
        // The undo's end, not the list (a new password's drive is hidden till its answer is
        // settled): its record and its folder gone; then an ask, refused only while the undo
        // lets go of the drive.
        wait_until("the add is undone", || {
            lil_core::backup::records::load(&env).unwrap().is_empty()
                && !root.join(BACKUPS_FOLDER).exists()
        });
        let again = asked_once_undone(&mut app, &args, &key);
        let id = again["confirmation_id"].as_str().unwrap().to_string();
        app.call(
            "app/confirmation.answer",
            json!({"confirmation_id": id, "answer": "approve"}),
        );
        let added = app.tool("backup.destination_add", args, Some(&key));
        let _ = done.send((added, app));
    });
    let (added, app) = heard
        .recv_timeout(DEADLINE)
        .expect("the add after the panic isn't kept waiting");
    assert_eq!(added["status"], "ok", "{added}");
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    drop(app);
    fx.stop();
}

/// `backup.destination_add` asked with `key` once the last add of its drive is undone: it is
/// refused with [`ADD_UNDOING`] only, till the undo lets go of the drive.
fn asked_once_undone(app: &mut TestApp, args: &Value, key: &str) -> Value {
    let mut asked = Value::Null;
    wait_until("the undo lets go of the drive", || {
        asked = app.tool("backup.destination_add", args.clone(), Some(key));
        if asked["status"] == "pending_confirmation" {
            return true;
        }
        assert_eq!(asked["error"]["code"], "backup.busy", "{asked}");
        assert_eq!(asked["error"]["message"], ADD_UNDOING, "{asked}");
        false
    });
    asked
}

/// The words for an add of a drive whose last add is being undone, and for a retry of that add.
const ADD_UNDOING: &str =
    "LILITH is still undoing the last add on that drive. Try again in a moment.";

/// A call that panics after its add made the password, held before its stored row is released:
/// a retry with its key is refused, never answered with the stored `ok` of an add being undone,
/// and an add of the same drive with another key is refused in the same words, not as a drive
/// that holds a destination; once the undo is done, the drive is added again.
#[test] // spec: OPS-050
fn an_add_being_undone_is_never_replayed_and_its_drive_waits() {
    let mut fx = Fx::new();
    let (panics, holding) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(true)),
    );
    {
        let panics = panics.clone();
        fx.fp.on(
            "tools.before_finished",
            Box::new(move || {
                assert!(
                    !panics.swap(false, Ordering::SeqCst),
                    "the test panics before the finished hook"
                );
                Ok(())
            }),
        );
        let holding = holding.clone();
        fx.fp.on(
            "tools.before_unsettled_release",
            Box::new(move || {
                if holding.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test holds the release"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    let pending = app.tool("backup.destination_add", args.clone(), Some(&key));
    let id = pending["confirmation_id"].as_str().unwrap().to_string();
    app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    panics.store(true, Ordering::SeqCst);
    let out = app.call(
        "tools/call",
        json!({"name": "backup.destination_add", "arguments": args, "idempotency_key": key}),
    );
    assert_eq!(out["result"]["error"]["code"], "core.bug", "{out}");
    // Held: the add's `ok` is still stored for its key, and its record is still there.
    assert_eq!(
        lil_core::backup::records::load(&fx.env.env).unwrap().len(),
        1
    );
    let replay = app.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(replay["error"]["code"], "backup.busy", "{replay}");
    assert_eq!(replay["error"]["message"], ADD_UNDOING, "{replay}");
    assert_owner_words("the retry of an add being undone", ADD_UNDOING);
    let other = app.tool("backup.destination_add", args.clone(), Some(&next_key()));
    assert_eq!(other["error"]["code"], "backup.busy", "{other}");
    assert_eq!(other["error"]["message"], ADD_UNDOING, "{other}");
    assert_eq!(
        lil_core::backup::records::load(&fx.env.env).unwrap().len(),
        1,
        "the undo is still held"
    );
    holding.store(false, Ordering::SeqCst);
    wait_until("the add is undone", || {
        lil_core::backup::records::load(&fx.env.env)
            .unwrap()
            .is_empty()
            && !fx.drive.root.join(BACKUPS_FOLDER).exists()
    });
    let again = asked_once_undone(&mut app, &args, &key);
    let id = again["confirmation_id"].as_str().unwrap().to_string();
    app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    let added = app.tool("backup.destination_add", args, Some(&key));
    assert_eq!(added["status"], "ok", "{added}");
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    drop(app);
    fx.stop();
}

/// The words for a retry of an add whose answer isn't settled yet.
const ADD_SETTLING: &str = "A backup drive is still being added. Try again in a moment.";

/// Approves an add of the drive from `app` with `key`; the call's answer.
fn add_approved(app: &mut TestApp, args: &Value, key: &str) -> Value {
    let pending = app.tool("backup.destination_add", args.clone(), Some(key));
    let id = pending["confirmation_id"].as_str().unwrap().to_string();
    app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    app.tool("backup.destination_add", args.clone(), Some(key))
}

/// A call that panics before its add's hook, whose key can't be released: the add is undone,
/// and a retry with the key is refused (never its stored `ok`) till a start releases the key
/// and drops the add's mark, recorded as removed, without touching the drive.
#[test] // spec: OPS-050
fn an_undone_adds_key_that_cant_be_released_stays_refused() {
    let mut fx = Fx::new();
    let (panics, kept) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(true)),
    );
    {
        let panics = panics.clone();
        fx.fp.on(
            "tools.before_finished",
            Box::new(move || {
                assert!(
                    !panics.swap(false, Ordering::SeqCst),
                    "the test panics before the finished hook"
                );
                Ok(())
            }),
        );
        let kept = kept.clone();
        fx.fp.on(
            "tools.row_release",
            Box::new(move || {
                if kept.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test fails the release"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    let pending = app.tool("backup.destination_add", args.clone(), Some(&key));
    let confirmation = pending["confirmation_id"].as_str().unwrap().to_string();
    app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": confirmation, "answer": "approve"}),
    );
    panics.store(true, Ordering::SeqCst);
    let out = app.call(
        "tools/call",
        json!({"name": "backup.destination_add", "arguments": args, "idempotency_key": key}),
    );
    assert_eq!(out["result"]["error"]["code"], "core.bug", "{out}");
    let id = fx.store.saved.lock().unwrap()[0].clone();
    let mut retry = Value::Null;
    wait_until("the undo keeps the key refused", || {
        retry = app.tool("backup.destination_add", args.clone(), Some(&key));
        if retry["error"]["code"] == "state.unavailable" {
            return true;
        }
        assert_eq!(retry["error"]["message"], ADD_UNDOING, "{retry}");
        false
    });
    let message = retry["error"]["message"].as_str().unwrap();
    assert_eq!(
        message,
        "Nothing was added. Add BLUE as a backup drive again."
    );
    assert_owner_words("the retry of an undone add whose key stays", message);
    assert!(
        lil_core::backup::records::load(&fx.env.env)
            .unwrap()
            .is_empty()
    );
    assert!(!fx.drive.root.join(BACKUPS_FOLDER).exists());
    let mark = id.trim_start_matches(&*entry(""));
    assert_eq!(unseen_removed(&fx.env), [(mark.to_string(), true)]);
    assert_eq!(unseen_released(&fx.env), [(mark.to_string(), false)]);
    drop(app);
    fx.stop();
    kept.store(false, Ordering::SeqCst);
    fx.start();
    wait_unmarked(&fx.env);
    let mut app = fx.app();
    let again = app.tool("backup.destination_add", args, Some(&key));
    assert_eq!(again["status"], "pending_confirmation", "{again}");
    drop(app);
    fx.stop();
}

/// A retry with an add's key while the add waits to know its answer reached the app, and then
/// for its sheet's acknowledgement: refused in plain words, never its stored `ok`, till the add
/// stands; then it replays the stored answer, which holds no sheet.
#[test] // spec: OPS-050
fn a_retry_while_an_adds_answer_is_unsettled_is_refused() {
    let mut fx = Fx::new();
    let (holding, reached) = (
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(false)),
    );
    {
        let (holding, reached) = (holding.clone(), reached.clone());
        fx.fp.on(
            "backup.before_delivery_wait",
            Box::new(move || {
                reached.store(true, Ordering::SeqCst);
                if holding.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test holds the add"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    let added = add_approved(&mut app, &args, &key);
    assert_eq!(added["status"], "ok", "{added}");
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    wait_until("the add waits for its delivery", || {
        reached.load(Ordering::SeqCst)
    });
    let retry = app.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(retry["error"]["code"], "backup.busy", "{retry}");
    assert_eq!(retry["error"]["message"], ADD_SETTLING, "{retry}");
    assert_owner_words("the retry of an add not settled yet", ADD_SETTLING);
    holding.store(false, Ordering::SeqCst);
    // In the pipe, it waits for the sheet's acknowledgement: still refused.
    let retry = app.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(retry["error"]["message"], ADD_SETTLING, "{retry}");
    shown(&mut app, &added);
    let mut replayed = Value::Null;
    wait_until("the add stands", || {
        replayed = app.tool("backup.destination_add", args.clone(), Some(&key));
        if replayed["status"] == "ok" {
            return true;
        }
        assert_eq!(replayed["error"]["message"], ADD_SETTLING, "{replayed}");
        false
    });
    assert_eq!(
        replayed["structured"]["recovery_sheet"],
        Value::Null,
        "{replayed}"
    );
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    drop(app);
    fx.stop();
}

/// A fault in an add's hook after it took the add, before its sheet is acknowledged (here, a
/// panic before it waits for its delivery): the add is still undone, its key first, so the
/// same key adds the drive again.
#[test] // spec: OPS-050
fn a_fault_while_an_add_is_settled_still_undoes_it() {
    let mut fx = Fx::new();
    let panics = Arc::new(AtomicBool::new(true));
    {
        let panics = panics.clone();
        fx.fp.on(
            "backup.before_delivery_wait",
            Box::new(move || {
                assert!(
                    !panics.swap(false, Ordering::SeqCst),
                    "the test panics while the add is settled"
                );
                Ok(())
            }),
        );
    }
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    let added = add_approved(&mut app, &args, &key);
    assert_eq!(added["status"], "ok", "{added}");
    wait_until("the add is undone", || {
        lil_core::backup::records::load(&fx.env.env)
            .unwrap()
            .is_empty()
            && !fx.drive.root.join(BACKUPS_FOLDER).exists()
    });
    wait_unmarked(&fx.env);
    let again = asked_once_undone(&mut app, &args, &key);
    assert_eq!(again["status"], "pending_confirmation", "{again}");
    drop(app);
    fx.stop();
}

/// A fault in an add's hook once the app acknowledged its sheet (here, a panic before the add
/// lets go of its lock): the sheet was seen, so the add stands and the drive is listed.
#[test] // spec: OPS-050
fn a_fault_after_the_sheet_was_seen_keeps_the_add() {
    let mut fx = Fx::new();
    let panics = Arc::new(AtomicBool::new(true));
    {
        let panics = panics.clone();
        fx.fp.on(
            "backup.before_unseen_clear",
            Box::new(move || {
                assert!(
                    !panics.swap(false, Ordering::SeqCst),
                    "the test panics before the drive is listed"
                );
                Ok(())
            }),
        );
    }
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    let added = add_approved(&mut app, &args, &key);
    assert_eq!(added["status"], "ok", "{added}");
    shown(&mut app, &added);
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_until("the drive is listed", || {
        let listed = app.tool("backup.destinations", json!({}), None);
        listed["structured"]["destinations"]
            .as_array()
            .is_some_and(|all| {
                all.iter()
                    .any(|d| d["id"] == id.as_str() && d["checking"] == false)
            })
    });
    wait_unmarked(&fx.env);
    assert!(!panics.load(Ordering::SeqCst), "the fault happened");
    assert_eq!(
        lil_core::backup::records::load(&fx.env.env).unwrap().len(),
        1
    );
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    drop(app);
    fx.stop();
}

/// The test app's capabilities and `backups.v1`.
fn backup_app_capabilities() -> Vec<&'static str> {
    let mut caps = lil_testkit::TEST_APP_CAPABILITIES.to_vec();
    caps.push(lil_protocol::backup::BACKUPS_CAPABILITY);
    caps
}

/// Whether the add is undone: no record, no folder, no mark.
fn undone(fx: &Fx) -> bool {
    lil_core::backup::records::load(&fx.env.env)
        .unwrap()
        .is_empty()
        && !fx.drive.root.join(BACKUPS_FOLDER).exists()
        && unseen_marks(&fx.env).is_empty()
}

/// An add whose sheet isn't acknowledged within the wait is undone, its key first; an
/// acknowledgement that comes after is refused with `state.unavailable`, in words that say
/// nothing was added. The key then adds the drive again.
#[test] // spec: OPS-050
fn a_late_acknowledgement_is_refused_and_the_add_undone() {
    let mut fx = Fx::new();
    fx.stop();
    fx.sheet_ack_within = Some(Duration::from_millis(300));
    fx.start();
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    let added = add_approved(&mut app, &args, &key);
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    wait_until("the add is undone", || undone(&fx));
    let late = sheet_shown(&mut app, &added);
    assert_eq!(
        late["result"]["error"]["code"], "state.unavailable",
        "{late}"
    );
    assert_eq!(
        late["result"]["error"]["message"], "Nothing was added. Add BLUE as a backup drive again.",
        "{late}"
    );
    assert!(undone(&fx));
    let again = asked_once_undone(&mut app, &args, &key);
    assert_eq!(again["status"], "pending_confirmation", "{again}");
    drop(app);
    fx.stop();
}

/// With no drive away and none due, the left drives' retry reads nothing at its looks:
/// no volume list (and no marks). Here the one left drive's backups couldn't be read, and its
/// retry is an hour away.
#[test] // spec: OPS-050
fn an_idle_left_retry_reads_nothing() {
    let mut fx = Fx::new();
    leave_unseen(&mut fx);
    fx.drive.script(&[row(&["snapshots"], &[], 1)]);
    fx.left_retry = Some(Duration::from_secs(3600));
    fx.away_poll = Some(Duration::from_millis(50));
    let looks = fx.count("backup.left_look");
    fx.start();
    let mut app = fx.app();
    wait_until("the read has failed", || {
        add_refused(&mut app, GUID) == FAILED_BLUE
    });
    let before = fx.drive.volume_calls.load(Ordering::SeqCst);
    // A look starts only once the one before it is done: two whole looks, with nothing due.
    let seen = looks.load(Ordering::SeqCst);
    wait_until("two more looks are done", || {
        looks.load(Ordering::SeqCst) >= seen + 3
    });
    assert_eq!(
        fx.drive.volume_calls.load(Ordering::SeqCst),
        before,
        "the retry listed the volumes while nothing was due"
    );
    drop(app);
    fx.stop();
}

/// Marks a start can't read refuse every add till the next start, in words that say
/// so; a later read that works (the workspaces' key retries read them again) doesn't lift the
/// refusal, and the next start does.
#[test] // spec: OPS-050
fn marks_a_start_couldnt_read_refuse_an_add_till_the_next_start() {
    let mut fx = Fx::new();
    fx.stop();
    let fails = Arc::new(AtomicBool::new(true));
    erring_while(&fx, "backup.unseen_read", &fails);
    // Counts only the reads that work: the hook before it errs while `fails` is set.
    let reads = fx.count("backup.unseen_read");
    fx.left_retry = Some(Duration::from_millis(200));
    fx.start();
    let mut app = fx.app();
    assert_eq!(add_refused(&mut app, GUID), MARKS_UNREAD_WORDS);
    fails.store(false, Ordering::SeqCst);
    // A read that works again: the workspace's key retry, which then stops reading them.
    let seen = reads.load(Ordering::SeqCst);
    wait_until("a read of the marks works", || {
        reads.load(Ordering::SeqCst) > seen
    });
    assert_eq!(add_refused(&mut app, GUID), MARKS_UNREAD_WORDS);
    drop(app);
    fx.stop();
    fx.start();
    let mut app = fx.app();
    let asked = app.tool(
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID}),
        Some(&next_key()),
    );
    assert_eq!(asked["status"], "pending_confirmation", "{asked}");
    drop(app);
    fx.stop();
}

/// A live undo (the sheet never acknowledged) whose record can't be removed
/// (`suite.toml` can't be written) leaves the drive hidden and marked, as a start's failed undo
/// does: an add of another drive gets that undo's words, from the moment the undo
/// failed, never a read failure's, and the left drives' retry undoes it with no restart once
/// the record can be removed.
#[test] // spec: OPS-050
fn a_live_undo_whose_record_stays_is_finished_by_the_retry() {
    let mut fx = Fx::new();
    fx.stop();
    fx.sheet_ack_within = Some(Duration::from_millis(500));
    fx.left_retry = Some(Duration::from_secs(2));
    fx.away_poll = Some(Duration::from_millis(100));
    fx.start();
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let added = add_approved(&mut app, &args, &next_key());
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    fx.toml_fails.store(true, Ordering::SeqCst);
    let other = json!({"kind": "drive", "volume_guid": GUID2});
    wait_until("the failed undo leaves the drive", || {
        let asked = app.tool("backup.destination_add", other.clone(), Some(&next_key()));
        assert_ne!(asked["error"]["message"], FAILED_BLUE, "{asked}");
        asked["error"]["message"] == UNREMOVED_BLUE
    });
    assert_owner_words("the add's refusal", UNREMOVED_BLUE);
    // Left as a start's undo is: `undoing`, with no reason a waiting sheet could act on.
    assert_eq!(add_state_read(&mut app, &id), ("undoing".to_string(), None));
    assert!(!undone(&fx), "its record stays");
    fx.toml_fails.store(false, Ordering::SeqCst);
    fx.retry_due();
    wait_until("the retry undoes it", || {
        add_state_read(&mut app, &id) == ("undone".to_string(), None)
    });
    wait_until("nothing is left", || undone(&fx));
    let asked = app.tool("backup.destination_add", other, Some(&next_key()));
    assert_eq!(
        asked["status"], "pending_confirmation",
        "the words are gone: {asked}"
    );
    drop(app);
    fx.stop();
}

/// An acknowledgement that comes while the add is being undone (the fail point makes it count
/// as late): refused with `backup.busy` and the words that say the add is being undone; the
/// add is undone, and the same acknowledgement is then refused with `state.unavailable`.
#[test] // spec: OPS-050
fn an_acknowledgement_while_the_add_is_undone_is_refused() {
    let mut fx = Fx::new();
    fx.fp.on(
        "backup.sheet_late",
        Box::new(|| Err(std::io::Error::other("late"))),
    );
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let added = add_approved(&mut app, &args, &next_key());
    let late = sheet_shown(&mut app, &added);
    assert_eq!(late["result"]["error"]["code"], "backup.busy", "{late}");
    assert_eq!(late["result"]["error"]["message"], ADD_UNDOING, "{late}");
    wait_until("the add is undone", || undone(&fx));
    wait_until("the refusal says nothing was added", || {
        sheet_shown(&mut app, &added)["result"]["error"]["code"] == "state.unavailable"
    });
    drop(app);
    fx.stop();
}

/// An acknowledgement in time whose add's mark can't be cleared (`backup.unseen_clear` errs)
/// isn't `ok`: the add would stand with its mark, and the next start would undo a drive its
/// owner was told stands. It is refused with `state.unavailable`, in words that say nothing was
/// added, and the add is undone as an unacknowledged one is.
#[test] // spec: OPS-050
fn an_acknowledgement_whose_mark_cant_be_cleared_undoes_the_add() {
    let mut fx = Fx::new();
    let fails = Arc::new(AtomicBool::new(true));
    erring_while(&fx, "backup.unseen_clear", &fails);
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let added = add_approved(&mut app, &args, &next_key());
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    let refused = sheet_shown(&mut app, &added);
    let words = "Nothing was added. Add BLUE as a backup drive again.";
    assert_eq!(
        refused["result"]["error"]["code"], "state.unavailable",
        "{refused}"
    );
    assert_eq!(refused["result"]["error"]["message"], words, "{refused}");
    assert_owner_words("the refused acknowledgement", words);
    fails.store(false, Ordering::SeqCst);
    wait_until("the add is undone", || undone(&fx));
    let again = sheet_shown(&mut app, &added);
    assert_eq!(
        again["result"]["error"]["code"], "state.unavailable",
        "{again}"
    );
    drop(app);
    fx.stop();
}

/// `backup/add_state` for `id`, read by `caller`: its state.
fn add_state(caller: &mut impl Caller, id: &str) -> String {
    add_state_read(caller, id).0
}

/// `backup/add_state` for `id`, read by `caller`: its state and its reason, if any.
fn add_state_read(caller: &mut impl Caller, id: &str) -> (String, Option<String>) {
    let read = caller.method("backup/add_state", json!({"destination": id}));
    let state = read["result"]["state"]
        .as_str()
        .unwrap_or_else(|| panic!("{read}"))
        .to_string();
    let reason = read["result"]
        .get("reason")
        .map(|r| r.as_str().unwrap_or_else(|| panic!("{read}")).to_string());
    (state, reason)
}

/// Holds `backup/sheet_shown` before it is weighed (`backup.before_sheet_decision`) while the
/// returned flag is set; the second flag says an acknowledgement reached the hold.
fn hold_decisions(fx: &mut Fx) -> (Arc<AtomicBool>, Arc<AtomicBool>) {
    let (hold, reached) = (
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(false)),
    );
    {
        let (hold, reached) = (hold.clone(), reached.clone());
        fx.fp.on(
            "backup.before_sheet_decision",
            Box::new(move || {
                reached.store(true, Ordering::SeqCst);
                if hold.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test holds the decision"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    (hold, reached)
}

/// The core is slow to settle: the acknowledgement is held before it is weighed, and
/// `backup/add_state`, read by another session, says `waiting`. Weighed and answered `ok`, the
/// add still says `waiting` while its entry is there (held at `backup.before_unseen_clear`),
/// and `stood` once it is gone. Reading it changes nothing: the add waits on, and stands only
/// through its acknowledgement.
#[test] // spec: OPS-050
fn an_add_slow_to_settle_reads_waiting_then_stood() {
    let mut fx = Fx::new();
    let (hold, reached) = hold_decisions(&mut fx);
    let clearing = Arc::new(AtomicBool::new(true));
    {
        let clearing = clearing.clone();
        fx.fp.on(
            "backup.before_unseen_clear",
            Box::new(move || {
                if clearing.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test holds the entry"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    let mut app = fx.app();
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut cli, &args, &key);
    let added = cli.tool("backup.destination_add", args, Some(&key));
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    for _ in 0..3 {
        assert_eq!(add_state(&mut app, &id), "waiting");
    }
    assert_eq!(destination_ids(&mut app), Vec::<String>::new(), "unchanged");
    let ok = std::thread::scope(|scope| {
        let ack = scope.spawn(|| sheet_shown(&mut cli, &added));
        wait_until("the acknowledgement is held", || {
            reached.load(Ordering::SeqCst)
        });
        assert_eq!(add_state(&mut app, &id), "waiting");
        hold.store(false, Ordering::SeqCst);
        ack.join().unwrap()
    });
    assert_eq!(ok["result"]["status"], "ok", "{ok}");
    // Its mark is cleared before the `ok`; its entry is still there.
    assert!(unseen_marks(&fx.env).is_empty());
    for _ in 0..3 {
        assert_eq!(add_state(&mut app, &id), "waiting");
    }
    clearing.store(false, Ordering::SeqCst);
    wait_until("the add reads stood", || {
        add_state(&mut app, &id) == "stood"
    });
    assert_eq!(add_state(&mut cli, &id), "stood");
    assert_eq!(destination_ids(&mut app), vec![id]);
    drop((app, cli));
    fx.stop();
}

/// The same, but the caller's connection closes while its acknowledgement is held: the add's
/// wait ends first, so it is undone, and `backup/add_state` goes from `waiting` (through
/// `undoing`) to `undone`; the held acknowledgement is then refused.
#[test] // spec: OPS-050
fn an_add_slow_to_settle_whose_caller_left_reads_undone() {
    let mut fx = Fx::new();
    let (hold, reached) = hold_decisions(&mut fx);
    let mut app = fx.app();
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut cli, &args, &key);
    let added = cli.tool("backup.destination_add", args, Some(&key));
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let request = json!({"jsonrpc": "2.0", "id": 901, "method": "backup/sheet_shown",
                         "params": {"destination": id}});
    cli.send_line(&request.to_string());
    wait_until("the acknowledgement is held", || {
        reached.load(Ordering::SeqCst)
    });
    assert_eq!(add_state(&mut app, &id), "waiting");
    drop(cli);
    let mut seen = Vec::new();
    wait_until("the add is undone", || {
        let now = add_state(&mut app, &id);
        if seen.last() != Some(&now) {
            seen.push(now.clone());
        }
        now == "undone"
    });
    assert!(
        seen.iter()
            .all(|s| ["waiting", "undoing", "undone"].contains(&s.as_str())),
        "{seen:?}"
    );
    hold.store(false, Ordering::SeqCst);
    wait_until("the add is undone", || undone(&fx));
    assert_eq!(add_state(&mut app, &id), "undone");
    drop(app);
    fx.stop();
}

/// A core that stops before it decides (its undo skipped, as by a stop): at the next start the
/// drive's add is `undoing` while the start's pass hasn't reached it, which isn't decided at
/// serve, and `undone` once the pass undid it.
#[test] // spec: OPS-050
fn after_a_restart_an_unsettled_add_reads_undoing_then_undone() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    let pass = Arc::new(AtomicBool::new(true));
    {
        let pass = pass.clone();
        fx.fp.on(
            "backup.before_unseen_pass",
            Box::new(move || {
                if pass.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test holds the pass"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    fx.start();
    let mut app = fx.app();
    assert_eq!(add_state(&mut app, &id), "undoing");
    pass.store(false, Ordering::SeqCst);
    wait_unmarked(&fx.env);
    assert_eq!(add_state(&mut app, &id), "undone");
    drop(app);
    fx.stop();
}

/// An id no add ever had is `undone`: after a restart the core can't tell it from an add it
/// undid, and either way nothing stands. One that isn't a destination id is `params.invalid`,
/// and a session that doesn't share `backups.v1` is refused, both in plain words.
#[test] // spec: OPS-050, OPS-103
fn add_state_of_an_id_never_added_is_undone() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut cli = fx.cli();
    assert_eq!(add_state(&mut app, "dst_0000abcd"), "undone");
    assert_eq!(add_state(&mut cli, "dst_0000abcd"), "undone");
    let bad = app.call("backup/add_state", json!({"destination": "x"}));
    assert_eq!(bad["result"]["error"]["code"], "params.invalid", "{bad}");
    assert_eq!(bad["result"]["error"]["message"], SHEET_UNKNOWN, "{bad}");
    let mut plain = TestApp::start_with_capabilities(
        &fx.env,
        Some(&fx.ws),
        &[],
        lil_testkit::TEST_APP_CAPABILITIES,
    );
    let refused = plain.call("backup/add_state", json!({"destination": "dst_0000abcd"}));
    assert_eq!(
        refused["result"]["error"]["code"], "caller.not_allowed",
        "{refused}"
    );
    assert_eq!(
        refused["result"]["error"]["message"], ADD_STATE_NOT_ALLOWED,
        "{refused}"
    );
    assert_owner_words("backup/add_state's refusal", ADD_STATE_NOT_ALLOWED);
    drop((app, cli, plain));
    fx.stop();
}

/// A left add whose drive is away at the next start (Appendix L "The recovery sheet"):
/// `undoing` with no reason while the start's pass hasn't reached it, then `undoing` with
/// `drive_away` once the pass found its drive away; `undone` once the drive is back and the
/// pass undid it.
#[test] // spec: OPS-050
fn a_left_add_whose_drive_is_away_reads_drive_away() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.drive.mounted.store(false, Ordering::SeqCst);
    let pass = Arc::new(AtomicBool::new(true));
    {
        let pass = pass.clone();
        fx.fp.on(
            "backup.before_unseen_pass",
            Box::new(move || {
                if pass.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test holds the pass"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    fx.start();
    let mut app = fx.app();
    assert_eq!(add_state_read(&mut app, &id), ("undoing".to_string(), None));
    pass.store(false, Ordering::SeqCst);
    wait_until("the pass finds the drive away", || {
        add_state_read(&mut app, &id).1.is_some()
    });
    let away = ("undoing".to_string(), Some("drive_away".to_string()));
    assert_eq!(add_state_read(&mut app, &id), away);
    assert_eq!(add_state_read(&mut fx.cli(), &id), away);
    drop(app);
    fx.stop();

    fx.drive.mounted.store(true, Ordering::SeqCst);
    fx.start();
    wait_unmarked(&fx.env);
    let mut app = fx.app();
    assert_eq!(add_state_read(&mut app, &id), ("undone".to_string(), None));
    drop(app);
    fx.stop();
}

/// A left add whose undo can't remove its record at the next start (here `suite.toml` can't
/// be written): `undoing`, with no reason a waiting sheet could act on (it is decided,
/// only its record stays), and an add of another drive gets that undo's words.
#[test] // spec: OPS-050
fn a_left_add_whose_record_stays_reads_undoing() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.toml_fails.store(true, Ordering::SeqCst);
    fx.start();
    let mut app = fx.app();
    wait_until("the undo has failed", || {
        add_refused(&mut app, GUID2) == UNREMOVED_BLUE
    });
    assert_eq!(add_state_read(&mut app, &id), ("undoing".to_string(), None));
    drop(app);
    fx.stop();
    fx.toml_fails.store(false, Ordering::SeqCst);
}

/// A left add whose drive is away at the start is decided once its drive is connected
/// again, with no restart (the core looks every `Setup::away_poll`): `drive_away` and the words
/// for a drive away while it is away, then `undone`, its drive undone and its mark cleared.
#[test] // spec: OPS-050
fn a_left_add_is_decided_once_its_drive_is_back_with_no_restart() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.away_poll = Some(Duration::from_millis(200));
    let looks = fx.count("backup.left_look");
    fx.start();
    let mut app = fx.app();
    wait_until("the pass finds the drive away", || {
        add_state_read(&mut app, &id).1.is_some()
    });
    let away = ("undoing".to_string(), Some("drive_away".to_string()));
    assert_eq!(add_state_read(&mut app, &id), away);
    assert_eq!(add_refused(&mut app, GUID2), AWAY_BLUE);
    // Looked at again and again while it is away (two whole looks): nothing is decided.
    let seen = looks.load(Ordering::SeqCst);
    wait_until("two more looks are done", || {
        looks.load(Ordering::SeqCst) >= seen + 3
    });
    assert_eq!(add_state_read(&mut app, &id), away);
    assert_eq!(unseen_marks(&fx.env), std::slice::from_ref(&id));
    fx.drive.mounted.store(true, Ordering::SeqCst);
    wait_until("the retry decides the add", || {
        add_state_read(&mut app, &id) == ("undone".to_string(), None)
    });
    wait_unmarked(&fx.env);
    assert!(!fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).exists());
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    assert!(checking(&mut app).is_empty());
    drop(app);
    fx.stop();
}

/// `drive_away` only while the drive is away now. Connected again, before a retry has
/// decided the add (here none comes within the test), it reads `undoing` with no reason;
/// away again, `drive_away` again.
#[test] // spec: OPS-050
fn a_left_drive_connected_again_has_no_reason_before_it_is_decided() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.away_poll = Some(Duration::from_secs(3600));
    fx.start();
    let mut app = fx.app();
    wait_until("the pass finds the drive away", || {
        add_state_read(&mut app, &id).1.is_some()
    });
    let away = ("undoing".to_string(), Some("drive_away".to_string()));
    assert_eq!(add_state_read(&mut app, &id), away);
    fx.drive.mounted.store(true, Ordering::SeqCst);
    assert_eq!(add_state_read(&mut app, &id), ("undoing".to_string(), None));
    assert_eq!(
        add_state_read(&mut fx.cli(), &id),
        ("undoing".to_string(), None)
    );
    fx.drive.mounted.store(false, Ordering::SeqCst);
    assert_eq!(add_state_read(&mut app, &id), away);
    assert_eq!(unseen_marks(&fx.env), std::slice::from_ref(&id));
    drop(app);
    fx.stop();
}

/// A left add whose undo failed (here `suite.toml` can't be written) is decided again
/// every `Setup::left_retry`, not at each look for an away drive, with no restart: once the
/// failure is gone, the next retry undoes it. Counted, not timed: looks with no retry due decide
/// nothing, and the one retry the clock makes due decides it.
#[test] // spec: OPS-050
fn a_left_add_whose_undo_failed_is_decided_again_by_the_retry() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.toml_fails.store(true, Ordering::SeqCst);
    fx.left_retry = Some(Duration::from_secs(60));
    fx.away_poll = Some(Duration::from_millis(50));
    let looks = fx.count("backup.left_look");
    let retries = fx.count("backup.before_left_retry");
    fx.start();
    let mut app = fx.app();
    wait_until("the undo has failed", || {
        add_refused(&mut app, GUID2) == UNREMOVED_BLUE
    });
    let unreadable = ("undoing".to_string(), None);
    assert_eq!(add_state_read(&mut app, &id), unreadable);
    fx.toml_fails.store(false, Ordering::SeqCst);
    let (seen, tried) = (looks.load(Ordering::SeqCst), retries.load(Ordering::SeqCst));
    wait_until("two more looks are done", || {
        looks.load(Ordering::SeqCst) >= seen + 3
    });
    assert_eq!(
        retries.load(Ordering::SeqCst),
        tried,
        "a look decided again before its retry was due"
    );
    assert_eq!(
        add_state_read(&mut app, &id),
        unreadable,
        "not decided again before its retry"
    );
    fx.retry_due();
    wait_until("the retry decides the add", || {
        add_state_read(&mut app, &id) == ("undone".to_string(), None)
    });
    assert_eq!(
        retries.load(Ordering::SeqCst),
        tried + 1,
        "decided by the one retry that was due"
    );
    wait_unmarked(&fx.env);
    assert!(!fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).exists());
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    drop(app);
    fx.stop();
}

/// A left add whose key (in the suite `state.db`, which the core releases at once) the
/// start couldn't release is tried again every `Setup::left_retry` with no restart: held while
/// the release fails, then released, and its drive decided.
#[test] // spec: OPS-050
fn a_left_add_whose_key_was_held_is_decided_once_the_key_is_released() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen_at(&mut fx, None);
    // Every release tried, counted before the hook that fails it.
    let releases = fx.count("backup.key_release");
    let fails = Arc::new(AtomicBool::new(true));
    {
        let fails = fails.clone();
        fx.fp.on(
            "backup.key_release",
            Box::new(move || {
                if fails.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test fails the release"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    fx.left_retry = Some(Duration::from_secs(60));
    fx.away_poll = Some(Duration::from_millis(50));
    fx.start();
    let mut app = fx.app();
    assert_eq!(add_refused(&mut app, GUID2), HELD_BLUE);
    // Two retries, each failing to release the key: held all the while.
    for n in 0..2 {
        let tried = releases.load(Ordering::SeqCst);
        fx.retry_due();
        wait_until("a retry tries the release again", || {
            releases.load(Ordering::SeqCst) > tried
        });
        assert_eq!(unseen_released(&fx.env), [(id.clone(), false)], "retry {n}");
        assert_eq!(checking(&mut app), std::slice::from_ref(&id), "retry {n}");
    }
    fails.store(false, Ordering::SeqCst);
    fx.retry_due();
    wait_until("the retry decides the add", || {
        add_state_read(&mut app, &id) == ("undone".to_string(), None)
    });
    wait_unmarked(&fx.env);
    assert!(!fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).exists());
    drop(app);
    fx.stop();
}

/// A retry decides under the destinations' lock, as the start's pass does: a remove
/// of the same drive, sent while a retry holds it (at `backup.before_left_retry`), is answered
/// only once that retry has decided.
#[test] // spec: OPS-050
fn a_retry_and_a_remove_never_decide_one_drive_at_once() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    let (hold, entered) = (
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(false)),
    );
    // Let go however the test ends, a failed assertion included, so the core can stop.
    let _let_go = ClearOnDrop(hold.clone());
    {
        let (hold, entered) = (hold.clone(), entered.clone());
        fx.fp.on(
            "backup.before_left_retry",
            Box::new(move || {
                entered.store(true, Ordering::SeqCst);
                tokio::task::block_in_place(|| {
                    while hold.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                });
                Ok(())
            }),
        );
    }
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.away_poll = Some(Duration::from_millis(100));
    fx.start();
    let mut app = fx.app();
    wait_until("the pass finds the drive away", || {
        add_state_read(&mut app, &id).1.is_some()
    });
    // The remove's confirmation first; its answer is sent while the retry holds the lock.
    let key = next_key();
    let args = json!({"id": id});
    let first = app.tool("backup.destination_remove", args.clone(), Some(&key));
    assert_eq!(first["status"], "pending_confirmation", "{first}");
    let answered = app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": first["confirmation_id"], "answer": "approve"}),
    );
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
    fx.drive.mounted.store(true, Ordering::SeqCst);
    wait_until("a retry holds the lock", || entered.load(Ordering::SeqCst));
    let at_lock = fx.count("backup.before_remove_lock");
    let done = Arc::new(AtomicBool::new(false));
    let remover = {
        let done = done.clone();
        std::thread::spawn(move || {
            let removed = app.tool("backup.destination_remove", args, Some(&key));
            done.store(true, Ordering::SeqCst);
            (app, removed)
        })
    };
    // The remove is at the destinations' lock, which the held retry has: it can't have
    // decided anything yet, and once the retry goes on it finds the add undone (below).
    wait_until("the remove reaches the lock", || {
        at_lock.load(Ordering::SeqCst) == 1
    });
    assert!(
        !done.load(Ordering::SeqCst),
        "the remove waits for the retry"
    );
    hold.store(false, Ordering::SeqCst);
    let (mut app, removed) = remover.join().unwrap();
    // The retry undid the add first: nothing is left for the remove.
    assert_ne!(removed["status"], "ok", "{removed}");
    assert_eq!(add_state_read(&mut app, &id), ("undone".to_string(), None));
    wait_unmarked(&fx.env);
    drop(app);
    fx.stop();
}

/// The words for a drive found away are said only while the core's last look
/// at it (every `Setup::away_poll`) found it away. Connected again, the next look finds it
/// (the retry that then decides it is held at `backup.before_left_retry`): an add, a run and a
/// list are told it is being checked, never to connect it. Away again when that retry decides,
/// the next look finds it away: told to connect it.
#[test] // spec: OPS-050
fn a_connected_drive_is_never_told_to_be_connected() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    let (hold, entered) = (
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(false)),
    );
    // Let go however the test ends, a failed assertion included, so the core can stop.
    let _let_go = ClearOnDrop(hold.clone());
    {
        let (hold, entered) = (hold.clone(), entered.clone());
        fx.fp.on(
            "backup.before_left_retry",
            Box::new(move || {
                entered.store(true, Ordering::SeqCst);
                tokio::task::block_in_place(|| {
                    while hold.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                });
                Ok(())
            }),
        );
    }
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.away_poll = Some(Duration::from_millis(100));
    let looks = fx.count("backup.left_look");
    fx.start();
    let mut app = fx.app();
    wait_until("the pass finds the drive away", || {
        add_state_read(&mut app, &id).1.is_some()
    });
    let words = |app: &mut TestApp| {
        let run = app.tool("backup.run", json!({"destination": id}), Some(&next_key()));
        let list = app.tool("backup.list", json!({"destination": id}), None);
        (
            add_refused(app, GUID2),
            checking_words(&run),
            checking_words(&list),
        )
    };
    let away = (
        AWAY_BLUE.to_string(),
        AWAY_BLUE_USE.to_string(),
        AWAY_BLUE_USE.to_string(),
    );
    // A whole look of the retry since the pass: it found the drive away.
    let seen = looks.load(Ordering::SeqCst);
    wait_until("a whole look is done", || {
        looks.load(Ordering::SeqCst) >= seen + 2
    });
    assert_eq!(words(&mut app), away);
    fx.drive.mounted.store(true, Ordering::SeqCst);
    wait_until("a look finds the drive and its retry holds", || {
        entered.load(Ordering::SeqCst)
    });
    let checking = (
        CHECKING_BLUE.to_string(),
        CHECKING_BLUE.to_string(),
        CHECKING_BLUE.to_string(),
    );
    assert_eq!(words(&mut app), checking);
    fx.drive.mounted.store(false, Ordering::SeqCst);
    hold.store(false, Ordering::SeqCst);
    wait_until("the next look finds the drive away", || {
        words(&mut app) == away
    });
    assert_eq!(unseen_marks(&fx.env), std::slice::from_ref(&id));
    drop(app);
    fx.stop();
}

/// A refusal for a drive left checking reads no volume; only the retries' look does,
/// on the blocking pool. With no look due (the away poll an hour), an add, a run and a list
/// refused for a drive found away enumerate no volume.
#[test] // spec: OPS-050
fn a_refusal_for_a_left_drive_reads_no_volume() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.away_poll = Some(Duration::from_secs(3600));
    fx.start();
    let mut app = fx.app();
    wait_until("the pass finds the drive away", || {
        add_state_read(&mut app, &id).1.is_some()
    });
    let before = fx.drive.volume_calls.load(Ordering::SeqCst);
    assert_eq!(add_refused(&mut app, GUID2), AWAY_BLUE);
    let run = app.tool("backup.run", json!({"destination": id}), Some(&next_key()));
    assert_eq!(checking_words(&run), AWAY_BLUE_USE);
    let list = app.tool("backup.list", json!({"destination": id}), None);
    assert_eq!(checking_words(&list), AWAY_BLUE_USE);
    assert_eq!(fx.drive.volume_calls.load(Ordering::SeqCst), before);
    drop(app);
    fx.stop();
}

/// `backup/add_state` reads which drives are hidden before the records: a left add the
/// start's pass undoes between the two reads (run at `backup.before_add_state_records`) reads
/// `undone`, never `stood`. The pass is let finish there, its drive shown again, before the
/// second read: its change for the drive, announced once the drive is shown, is the barrier.
#[test] // spec: OPS-050
fn add_state_reads_the_hidden_drives_before_the_records() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    let pass = Arc::new(AtomicBool::new(true));
    {
        let pass = pass.clone();
        fx.fp.on(
            "backup.before_unseen_pass",
            Box::new(move || {
                if pass.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test holds the pass"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    let between = Arc::new(AtomicBool::new(false));
    // Connected before the pass goes on, so it hears the pass's change for the drive.
    let watcher: Arc<Mutex<Option<TestApp>>> = Arc::new(Mutex::new(None));
    {
        let (between, pass, watcher) = (between.clone(), pass.clone(), watcher.clone());
        let id = id.clone();
        fx.fp.on(
            "backup.before_add_state_records",
            Box::new(move || {
                if between.swap(false, Ordering::SeqCst) {
                    // The pass runs on the core's other worker while this one waits.
                    tokio::task::block_in_place(|| {
                        pass.store(false, Ordering::SeqCst);
                        let mut watcher = watcher.lock().unwrap();
                        let watcher = watcher.as_mut().expect("the watcher is connected");
                        let mut seen = Vec::new();
                        while next_change(watcher, &mut seen)["destination"] != id.as_str() {}
                    });
                }
                Ok(())
            }),
        );
    }
    fx.start();
    let mut app = fx.app();
    assert_eq!(add_state(&mut app, &id), "undoing");
    *watcher.lock().unwrap() = Some(fx.app());
    between.store(true, Ordering::SeqCst);
    assert_eq!(add_state(&mut app, &id), "undone");
    assert!(
        !between.load(Ordering::SeqCst),
        "the pass ran between the reads"
    );
    wait_unmarked(&fx.env);
    drop(watcher);
    drop(app);
    fx.stop();
}

/// A start that couldn't read the marks can't tell a drive whose add is left from one that
/// stands: while it can't, any record reads `undoing`, with no reason.
#[test] // spec: OPS-050
fn while_the_marks_are_unread_any_record_reads_undoing() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let added = add_approved(&mut app, &args, &next_key());
    assert_eq!(added["status"], "ok", "{added}");
    shown(&mut app, &added);
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_until("the add reads stood", || {
        add_state(&mut app, &id) == "stood"
    });
    drop(app);
    fx.stop();
    fx.fp.on(
        "backup.unseen_read",
        Box::new(|| Err(std::io::Error::other("the test fails the read"))),
    );
    fx.start();
    let mut app = fx.app();
    assert_eq!(add_state_read(&mut app, &id), ("undoing".to_string(), None));
    assert_eq!(add_state(&mut app, "dst_0000abcd"), "undone");
    drop(app);
    fx.stop();
}

/// An add the app asked for, its answer delivered, its connection closed before the sheet is
/// acknowledged, and the drive removed meanwhile: the undo looks its drive up by its volume
/// (never the mount path the add saw), so nothing on any drive is removed; its record and entry
/// go, its mark stays, and nothing is listed. Once the drive is back, the left drives' look
/// removes its folders and its mark.
fn caller_leaves_after_the_drive_changes(fx: &mut Fx, change: impl FnOnce(&Fx)) -> String {
    let mut app = fx.app();
    let mut panel = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut panel, &args, &key);
    let added = panel.tool("backup.destination_add", args, Some(&key));
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    change(fx);
    let mut seen = Vec::new();
    drop(panel);
    // The undo announces the destination once it is done.
    while next_change(&mut app, &mut seen)["destination"] != id.as_str() {}
    assert!(
        lil_core::backup::records::load(&fx.env.env)
            .unwrap()
            .is_empty()
    );
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    assert_eq!(
        unseen_marks(&fx.env),
        std::slice::from_ref(&id),
        "its mark stays"
    );
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    id
}

#[test] // spec: OPS-050
fn a_live_undo_whose_drive_is_away_leaves_its_folders_till_it_is_back() {
    let mut fx = Fx::new();
    fx.stop();
    fx.away_poll = Some(Duration::from_millis(50));
    fx.start();
    caller_leaves_after_the_drive_changes(&mut fx, |fx| {
        fx.drive.mounted.store(false, Ordering::SeqCst);
    });
    let repo = fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID);
    assert!(repo.is_dir(), "nothing removed while the drive is away");
    fx.drive.mounted.store(true, Ordering::SeqCst);
    wait_until("the drive's folders and mark go once it is back", || {
        undone(&fx)
    });
    let mut app = fx.app();
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    assert!(checking(&mut app).is_empty(), "nothing left in the panel");
    drop(app);
    fx.stop();
}

/// As above, but another volume has taken the old mount path, and it holds an empty
/// `LILITH-Backups` of its own (here the add's own folders moved off it): the undo never
/// touches it, since its drive is found by its volume.
#[test] // spec: OPS-050
fn a_live_undo_never_removes_folders_at_a_mount_path_another_drive_took() {
    let mut fx = Fx::new();
    let away = fx.env.root().join("first drive, unplugged");
    let moved = away.clone();
    caller_leaves_after_the_drive_changes(&mut fx, move |fx| {
        // The add's own repository goes with its drive; the other drive mounted there holds an
        // empty LILITH-Backups.
        let backups = fx.drive.root.join(BACKUPS_FOLDER);
        lil_core::store::fsops::ensure_dir(&moved).unwrap();
        lil_core::store::fsops::move_new(&backups.join(REPO_ID), &moved.join(REPO_ID)).unwrap();
        fx.drive.swapped.store(true, Ordering::SeqCst);
    });
    let theirs = fx.drive.root.join(BACKUPS_FOLDER);
    assert!(theirs.is_dir(), "the other drive's LILITH-Backups stays");
    assert!(away.join(REPO_ID).is_dir());
    fx.stop();
}

/// An add whose caller's connection closes before it acknowledges the sheet is undone at once,
/// without waiting out the 2 minutes.
#[test] // spec: OPS-050
fn an_add_whose_caller_left_before_the_acknowledgement_is_undone() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut cli, &args, &key);
    let added = cli.tool("backup.destination_add", args, Some(&key));
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    assert_eq!(
        lil_core::backup::records::load(&fx.env.env).unwrap().len(),
        1
    );
    drop(cli);
    wait_until("the add is undone", || undone(&fx));
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    drop(app);
    fx.stop();
}

/// An acknowledgement the core took but whose answer is lost (`backup.sheet_answer_lost`: the
/// connection closes instead) was heard: the add stands, and a new connection reads `stood`.
/// One lost before the core weighs it (`backup.sheet_request_lost`) ends the add's wait as for
/// a caller that left: the add is undone, and a new connection reads `undone`.
#[test] // spec: OPS-050
fn an_acknowledgement_whose_answer_is_lost_stands_and_one_lost_before_it_counts_is_undone() {
    for (point, after) in [
        ("backup.sheet_answer_lost", "stood"),
        ("backup.sheet_request_lost", "undone"),
    ] {
        let mut fx = Fx::new();
        let mut app = fx.app();
        let mut panel = fx.panel();
        let args = json!({"kind": "drive", "volume_guid": GUID});
        let key = next_key();
        approve_from(&mut app, &mut panel, &args, &key);
        let added = panel.tool("backup.destination_add", args, Some(&key));
        let id = added["structured"]["destination"]["id"]
            .as_str()
            .unwrap_or_else(|| panic!("{added}"))
            .to_string();
        fx.fp
            .on(point, Box::new(|| Err(std::io::Error::other("lost"))));
        panel.send_line(
            &json!({"jsonrpc": "2.0", "id": 9999, "method": "backup/sheet_shown",
                "params": {"destination": id}})
            .to_string(),
        );
        assert!(
            panel.wait_closed(Duration::from_secs(30)),
            "{point}: the connection closes"
        );
        let mut reader = fx.panel();
        wait_until(&format!("{point}: the add reads {after}"), || {
            add_state(&mut reader, &id) == after
        });
        let listed = app.tool("backup.destinations", json!({}), None);
        let ids: Vec<&Value> = listed["structured"]["destinations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| &d["id"])
            .collect();
        assert_eq!(
            ids.len(),
            usize::from(after == "stood"),
            "{point}: {listed}"
        );
        drop((app, panel, reader));
        fx.stop();
    }
}

/// Only the session that got the add's answer acknowledges its sheet: another app's
/// acknowledgement is refused with `caller.not_allowed`, one naming no drive being added with
/// `params.invalid`, both in plain words, and neither settles the add; the add's own then does.
#[test] // spec: OPS-050
fn an_acknowledgement_from_another_session_is_refused() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut cli, &args, &key);
    let added = cli.tool("backup.destination_add", args.clone(), Some(&key));
    let other = sheet_shown(&mut app, &added);
    assert_eq!(
        other["result"]["error"]["code"], "caller.not_allowed",
        "{other}"
    );
    assert_eq!(
        other["result"]["error"]["message"], SHEET_NOT_YOURS,
        "{other}"
    );
    assert_owner_words("an acknowledgement from another app", SHEET_NOT_YOURS);
    let unknown = cli.call("backup/sheet_shown", json!({"destination": "dst_00000000"}));
    assert_eq!(
        unknown["result"]["error"]["code"], "params.invalid",
        "{unknown}"
    );
    assert_eq!(
        unknown["result"]["error"]["message"], SHEET_UNKNOWN,
        "{unknown}"
    );
    assert_owner_words("an acknowledgement of no drive being added", SHEET_UNKNOWN);
    let retry = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(
        retry["error"]["message"], ADD_SETTLING,
        "still settling: {retry}"
    );
    shown(&mut cli, &added);
    // Again from its own session: still `ok`; from another: still refused.
    shown(&mut cli, &added);
    let other = sheet_shown(&mut app, &added);
    assert_eq!(
        other["result"]["error"]["code"], "caller.not_allowed",
        "{other}"
    );
    let id = added["structured"]["destination"]["id"].clone();
    wait_until("the drive is listed", || {
        status(&mut app)["destinations"][0]["id"] == id
    });
    drop(cli);
    drop(app);
    fx.stop();
}

/// A core that stops while an add waits for its sheet's acknowledgement: its next start's pass
/// undoes the add (no backup was made to it), and leaves no mark.
#[test] // spec: OPS-050
fn a_core_that_stops_before_the_acknowledgement_undoes_the_add_at_its_next_start() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut cli, &args, &key);
    let added = cli.tool("backup.destination_add", args, Some(&key));
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    fx.stop();
    drop(cli);
    drop(app);
    fx.start();
    wait_until("the next start undoes the add", || undone(&fx));
    let mut app = fx.app();
    assert!(checking(&mut app).is_empty());
    assert_eq!(status(&mut app)["destinations"], json!([]));
    assert!(
        fx.store
            .get(&entry(
                added["structured"]["destination"]["id"].as_str().unwrap()
            ))
            .unwrap()
            .is_none()
    );
    drop(app);
    fx.stop();
}

/// The waiting refusal's words are Appendix L's sentence, character for character (a lost `\`
/// continuation once left a run of spaces in them).
#[test] // spec: OPS-050
fn the_waiting_refusal_is_appendix_ls_sentence() {
    let spec = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/superpowers/specs/2026-10-12-lilith-design.md"),
    )
    .unwrap();
    let sheet = spec
        .lines()
        .find(|l| l.starts_with("- **The recovery sheet**"))
        .expect("Appendix L's recovery sheet bullet");
    assert!(
        sheet.contains(&format!("\"{SHEET_WAITING}\"")),
        "{SHEET_WAITING:?} isn't Appendix L's sentence"
    );
    assert_eq!(
        SHEET_WAITING,
        "LILITH is waiting for the recovery sheet of the drive you just added to be shown. Try \
         again once it's on screen."
    );
}

/// While an add that made the password waits for its sheet to be acknowledged, it holds no
/// lock: an add of another drive (at its ask), `backup/reconnectable` and `backup/reconnect`
/// are refused at once with `backup.busy` in words that say why, and a remove of another drive
/// goes ahead. Once the sheet is acknowledged, an add of another drive asks as usual and takes
/// the one password.
#[test] // spec: OPS-050
fn while_an_add_waits_for_its_sheet_others_are_refused_and_a_remove_goes_ahead() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut cli, &args, &key);
    let added = cli.tool("backup.destination_add", args, Some(&key));
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");

    let second = json!({"kind": "drive", "volume_guid": GUID2});
    let asked = app.tool("backup.destination_add", second.clone(), Some(&next_key()));
    assert_eq!(asked["error"]["code"], "backup.busy", "{asked}");
    assert_eq!(asked["error"]["message"], SHEET_WAITING, "{asked}");
    let listed = reconnectable(&mut fx.cli());
    assert_eq!(listed["error"]["code"], "backup.busy", "{listed}");
    assert_eq!(listed["error"]["message"], SHEET_WAITING, "{listed}");
    let reconnected = reconnect(
        &mut fx.cli(),
        GUID2,
        "cccc3333",
        "ABCD EFGH IJKL MNOP QRST UVWX YZ23 4567 ABCD EFGH IJKL MNOP QRST",
    );
    assert_eq!(reconnected["error"]["code"], "backup.busy", "{reconnected}");
    assert_eq!(
        reconnected["error"]["message"], SHEET_WAITING,
        "{reconnected}"
    );
    assert_owner_words("a refusal while an add waits for its sheet", SHEET_WAITING);

    // Another destination (written here by hand: no add or reconnect can make one now) is
    // removed without waiting for the add.
    let saved = lil_core::backup::records::load(&fx.env.env).unwrap();
    let other = lil_core::backup::records::Record {
        id: "dst_3333cccc".into(),
        label: "Other".into(),
        volume_guid: GUID2.into(),
        ..saved[0].clone()
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    rt.block_on(lil_core::backup::records::add(
        &fx.env.env,
        &other,
        &FailPoints::none(),
    ))
    .unwrap();
    let (removed, _) = approved(
        &mut app,
        "backup.destination_remove",
        json!({"id": "dst_3333cccc"}),
    );
    assert_eq!(removed["status"], "ok", "{removed}");
    let left = lil_core::backup::records::load(&fx.env.env).unwrap();
    assert_eq!(left.len(), 1, "only the add's record: {left:?}");

    // Acknowledged: the add stands, and the next drive takes its password, with no sheet.
    shown(&mut cli, &added);
    let id = added["structured"]["destination"]["id"].as_str().unwrap();
    let (by_app, _) = approved(&mut app, "backup.destination_add", second);
    assert_eq!(by_app["status"], "ok", "{by_app}");
    assert!(by_app["structured"]["recovery_sheet"].is_null(), "{by_app}");
    let next = by_app["structured"]["destination"]["id"].as_str().unwrap();
    let password = |id: &str| {
        fx.shared
            .secrets
            .get(&entry(id))
            .unwrap()
            .expect("the entry")
            .expose()
            .to_string()
    };
    assert_eq!(password(next), password(id), "one password");
    assert_eq!(destination_ids(&mut app).len(), 2);
    drop((app, cli));
    fx.stop();
}

/// A core that stops right after an add's sheet was acknowledged: the add stands at its next
/// start, listed and not checked, with no mark left.
#[test] // spec: OPS-050
fn a_core_that_stops_after_the_acknowledgement_keeps_the_add() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut cli, &args, &key);
    let added = cli.tool("backup.destination_add", args, Some(&key));
    shown(&mut cli, &added);
    fx.stop();
    drop(cli);
    drop(app);
    fx.start();
    let mut app = fx.app();
    let id = added["structured"]["destination"]["id"].clone();
    let now = status(&mut app);
    assert_eq!(now["destinations"][0]["id"], id, "{now}");
    assert_ne!(now["destinations"][0]["checking"], json!(true), "{now}");
    assert!(unseen_marks(&fx.env).is_empty());
    assert!(fx.drive.root.join(BACKUPS_FOLDER).exists());
    drop(app);
    fx.stop();
}

/// A run of one destination that fails its checks at once (its drive is gone) still sends its
/// announcement, (destination, staging, job), before its end.
#[test] // spec: OPS-078, ARCH-032
fn a_run_that_fails_at_once_is_announced_before_its_end() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();
    let dst = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    next_change(&mut app, &mut seen);
    fx.drive.mounted.store(false, Ordering::SeqCst);
    // The call waits, after it submitted the job, until another app has heard the job's end:
    // its own announcement comes late.
    let ended = Arc::new(AtomicBool::new(false));
    let mut watcher = fx.app();
    let watching = {
        let ended = ended.clone();
        std::thread::spawn(move || {
            let mut heard = Vec::new();
            loop {
                let change = next_change(&mut watcher, &mut heard);
                if change["job"].is_string() && change["phase"].is_null() {
                    ended.store(true, Ordering::SeqCst);
                    return watcher;
                }
            }
        })
    };
    {
        let ended = ended.clone();
        fx.fp.on(
            "backup.run_submitted",
            Box::new(move || {
                if ended.load(Ordering::SeqCst) {
                    Ok(())
                } else {
                    Err(std::io::Error::other("the test holds the call"))
                }
            }),
        );
    }
    let job = run_backup(&mut app);
    assert!(
        ended.load(Ordering::SeqCst),
        "the call was held until the end was heard"
    );
    drop(watching.join().unwrap());
    assert_eq!(job["status"], "failed", "{job}");
    let job_id = job["job_id"].as_str().unwrap().to_string();
    let mut changes = vec![next_change(&mut app, &mut seen)];
    while changes.last().unwrap()["phase"] != Value::Null {
        changes.push(next_change(&mut app, &mut seen));
    }
    let about: Vec<(Value, Value, Value)> = changes
        .iter()
        .map(|c| {
            (
                c["destination"].clone(),
                c["phase"].clone(),
                c["job"].clone(),
            )
        })
        .collect();
    assert_eq!(
        about.first().unwrap(),
        &(json!(dst), json!("staging"), json!(job_id)),
        "{about:?}"
    );
    assert_eq!(
        about.last().unwrap(),
        &(json!(dst), Value::Null, json!(job_id)),
        "{about:?}"
    );
    assert_eq!(changes.first().unwrap()["state"], "running", "{changes:?}");
    assert_eq!(changes.last().unwrap()["state"], "failed", "{changes:?}");
    drop(app);
    fx.stop();
}

/// A fail point action that errs (holding the core there) till `go`, after it set `reached`.
fn hold_till(
    reached: &Arc<AtomicBool>,
    go: &Arc<AtomicBool>,
) -> Box<dyn Fn() -> std::io::Result<()> + Send + Sync> {
    let (reached, go) = (reached.clone(), go.clone());
    Box::new(move || {
        reached.store(true, Ordering::SeqCst);
        if go.load(Ordering::SeqCst) {
            Ok(())
        } else {
            Err(std::io::Error::other("the test holds the run here"))
        }
    })
}

/// A run's end change has the state the run left, never that of a run started between its
/// release and its end change: the second run is out while the first's end is sent.
#[test] // spec: OPS-078, ARCH-032
fn a_runs_end_change_has_its_own_state_not_the_next_runs() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();
    add_drive(&mut app);
    next_change(&mut app, &mut seen);
    let (reached, go) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    fx.fp.on("backup.run_ended", hold_till(&reached, &go));
    let first = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(first["status"], "ok", "{first}");
    let first = first["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_until("the first run let go of its slot", || {
        reached.load(Ordering::SeqCst)
    });

    // The second run is out, held in restic, while the first run's end change is queued.
    let release = fx.env.root().join("release-second-run");
    let mut held = row(&["backup"], &[summary(SECOND, 20)], 0);
    held["wait_for"] = json!(release.display().to_string());
    held["times"] = json!(1);
    fx.drive.script(&[held]);
    let second = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(second["status"], "ok", "{second}");
    let second = second["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(status(&mut app)["state"], "running");
    go.store(true, Ordering::SeqCst);
    let end = loop {
        let change = next_change(&mut app, &mut seen);
        if change["job"] == first.as_str() && change["phase"].is_null() {
            break change;
        }
    };
    assert_eq!(end["state"], "ok", "the first run's own end: {end}");
    assert!(
        !end["line"].as_str().unwrap().starts_with("Backing up"),
        "{end}"
    );
    fx.released_every_hold();

    write_file(&release, b"");
    for (job, what) in [(&first, "first"), (&second, "second")] {
        let waited = app.tool("job.wait", json!({"job_id": job, "timeout_s": 60}), None);
        assert_eq!(
            waited["structured"]["job"]["status"], "succeeded",
            "the {what} run: {waited}"
        );
    }
    drop(app);
    fx.stop();
}

/// A run cancelled after its claim and before its first destination reports no phase, yet
/// while its call's announcement comes late (the call is held until the job's end was heard)
/// its first change, (destination, staging, job), still comes before its end, and the job ends
/// cancelled.
#[test] // spec: OPS-078, ARCH-032
fn a_run_cancelled_before_its_first_drive_is_announced_before_its_end() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();
    let dst = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    next_change(&mut app, &mut seen);
    let (claimed, cancelled) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    fx.fp
        .on("backup.run_claimed", hold_till(&claimed, &cancelled));
    let (heard, ended) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    fx.fp.on("backup.run_submitted", hold_till(&heard, &ended));
    let mut watcher = fx.app();
    let watching = {
        let ended = ended.clone();
        std::thread::spawn(move || {
            let mut changes = Vec::new();
            loop {
                let change = next_change(&mut watcher, &mut changes);
                if change["job"].is_string() && change["phase"].is_null() {
                    ended.store(true, Ordering::SeqCst);
                    return watcher;
                }
            }
        })
    };
    let mut jobs = TestApp::start_with_capabilities(
        &fx.env,
        Some(&fx.ws),
        &["jobs"],
        &backup_app_capabilities(),
    );
    let calling = std::thread::spawn(move || {
        let submitted = app.tool("backup.run", json!({}), Some(&next_key()));
        (submitted, app)
    });
    wait_until("the job holds after its claim", || {
        claimed.load(Ordering::SeqCst)
    });
    let job = loop {
        let event = jobs
            .next_event(DEADLINE)
            .expect("the run's job on the jobs topic");
        let job = &event["data"]["job"];
        if event["topic"] == "jobs" && job["kind"] == "backup.run" {
            break job["job_id"].as_str().unwrap().to_string();
        }
    };
    let cancel = jobs.tool("job.cancel", json!({"job_id": job}), Some(&next_key()));
    assert_eq!(cancel["status"], "ok", "{cancel}");
    cancelled.store(true, Ordering::SeqCst);
    let (submitted, mut app) = calling.join().unwrap();
    assert!(
        ended.load(Ordering::SeqCst),
        "the call was held until the end was heard"
    );
    fx.released_every_hold();
    drop(watching.join().unwrap());
    assert_eq!(submitted["status"], "ok", "{submitted}");
    assert_eq!(submitted["structured"]["job"]["job_id"], job.as_str());
    let waited = app.tool("job.wait", json!({"job_id": job, "timeout_s": 60}), None);
    assert_eq!(
        waited["structured"]["job"]["status"], "cancelled",
        "{waited}"
    );
    assert_eq!(
        restic_calls(&fx.drive, "backup"),
        0,
        "no destination was begun"
    );
    let mut changes = vec![next_change(&mut app, &mut seen)];
    while !changes.last().unwrap()["phase"].is_null() {
        changes.push(next_change(&mut app, &mut seen));
    }
    let about: Vec<(Value, Value, Value)> = changes
        .iter()
        .map(|c| {
            (
                c["destination"].clone(),
                c["phase"].clone(),
                c["job"].clone(),
            )
        })
        .collect();
    assert_eq!(
        about,
        [
            (json!(dst), json!("staging"), json!(job)),
            (json!(dst), Value::Null, json!(job)),
        ],
        "{about:?}"
    );
    drop(jobs);
    drop(app);
    fx.stop();
}

/// A run cancelled while its job waits in its lane ends with its own state, never that of a
/// run reserved between its release and its end change: the second run is out while the
/// first's end is sent.
#[test] // spec: OPS-078, ARCH-032
fn a_run_cancelled_in_its_lane_ends_with_its_own_state_not_the_next_runs() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();
    add_drive(&mut app);
    next_change(&mut app, &mut seen);
    // A job holds the lane, so the run's job waits behind it.
    let gate = app.tool(
        "test.job",
        json!({"lane": "cpu", "gated": true}),
        Some(&next_key()),
    );
    assert_eq!(gate["status"], "ok", "{gate}");
    let gate = gate["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    let (reached, go) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    fx.fp.on("backup.run_never_ran", hold_till(&reached, &go));
    let first = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(first["status"], "ok", "{first}");
    assert_eq!(first["structured"]["job"]["status"], "queued", "{first}");
    let first = first["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    let mut jobs = TestApp::start_with_capabilities(
        &fx.env,
        Some(&fx.ws),
        &["jobs"],
        &backup_app_capabilities(),
    );
    let cancelling = {
        let first = first.clone();
        std::thread::spawn(move || {
            let cancel = jobs.tool("job.cancel", json!({"job_id": first}), Some(&next_key()));
            (cancel, jobs)
        })
    };
    wait_until("the cancelled run let go of its slot", || {
        reached.load(Ordering::SeqCst)
    });

    // The second run is out while the first run's end change is queued.
    let second = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(second["status"], "ok", "{second}");
    let second = second["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(status(&mut app)["state"], "running");
    go.store(true, Ordering::SeqCst);
    let (cancel, jobs) = cancelling.join().unwrap();
    assert_eq!(cancel["status"], "ok", "{cancel}");
    fx.released_every_hold();
    let end = loop {
        let change = next_change(&mut app, &mut seen);
        if change["job"] == first.as_str() && change["phase"].is_null() {
            break change;
        }
    };
    assert_ne!(end["state"], "running", "the first run's own end: {end}");
    assert!(
        !end["line"].as_str().unwrap().starts_with("Backing up"),
        "{end}"
    );

    let released = app.tool(
        "test.job_release",
        json!({"job_id": gate}),
        Some(&next_key()),
    );
    assert_eq!(released["status"], "ok", "{released}");
    for (job, what, then) in [
        (&first, "first", "cancelled"),
        (&second, "second", "succeeded"),
    ] {
        let waited = app.tool("job.wait", json!({"job_id": job, "timeout_s": 60}), None);
        assert_eq!(
            waited["structured"]["job"]["status"], then,
            "the {what} run: {waited}"
        );
    }
    drop(jobs);
    drop(app);
    fx.stop();
}

/// A run that reports a phase it moved to while its stage holds the state databases parked:
/// the change is queued and sent once the pause ends, the job ends, and its changes come in
/// order, from its announcement to its end.
#[test] // spec: OPS-078
fn a_phase_reported_in_the_pause_is_sent_in_order() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();
    let dst = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    next_change(&mut app, &mut seen);
    fx.drive.pause.armed.store(true, Ordering::SeqCst);
    let submitted = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(submitted["status"], "ok", "{submitted}");
    let job_id = submitted["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_until("the stage is in its pause", || {
        fx.drive.pause.paused.load(Ordering::SeqCst)
    });
    fx.drive.pause.released.store(true, Ordering::SeqCst);
    let waited = app.tool("job.wait", json!({"job_id": job_id, "timeout_s": 60}), None);
    assert_eq!(
        waited["structured"]["job"]["status"], "succeeded",
        "{waited}"
    );
    let mut changes = vec![next_change(&mut app, &mut seen)];
    while changes.last().unwrap()["phase"] != Value::Null {
        changes.push(next_change(&mut app, &mut seen));
    }
    let phases: Vec<Value> = changes.iter().map(|c| c["phase"].clone()).collect();
    assert_eq!(phases.first().unwrap(), "staging", "{phases:?}");
    assert!(phases.contains(&json!("backup")), "{phases:?}");
    assert!(
        changes
            .iter()
            .all(|c| c["destination"] == dst.as_str() && c["job"] == job_id.as_str()),
        "{changes:?}"
    );
    drop(app);
    fx.stop();
}

/// `backup.run` queues its announcement and answers: it never waits for the changes before it
/// to be sent. Here the sending task is held in the status of an add's change (as a stage's
/// pause would hold it in the state database), and the run is answered meanwhile.
#[test] // spec: OPS-078
fn a_run_is_answered_while_an_earlier_change_waits_to_be_sent() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut cli = fx.panel();
    let mut seen = Vec::new();
    let first = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    next_change(&mut app, &mut seen);
    let release = fx.env.root().join("release-init");
    fx.drive.script(&[held_init(&release)]);
    let args = json!({"kind": "drive", "volume_guid": GUID2});
    let key = next_key();
    let pending = cli.tool("backup.destination_add", args.clone(), Some(&key));
    let id = pending["confirmation_id"].as_str().unwrap().to_string();
    app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    // The run's drive is gone, so its job ends at its checks, before any pause.
    fx.drive.mounted.store(false, Ordering::SeqCst);
    let drive = fx.drive.clone();
    let added = std::thread::spawn(move || {
        let added = cli.tool("backup.destination_add", args, Some(&key));
        settle(&mut cli, &added);
        (added, cli)
    });
    wait_until("the add is in restic init", || {
        restic_calls(&drive, "init") == 2
    });
    // The add's next listing of the volumes is its `backup_changed`'s status, after its body.
    drive.hold.arm();
    write_file(&release, b"");
    drive.hold.wait_holding();
    let (answered, heard) = std::sync::mpsc::channel();
    let run_args = json!({"destination": first});
    let running = std::thread::spawn(move || {
        let submitted = app.tool("backup.run", run_args, Some(&next_key()));
        let _ = answered.send(submitted);
        app
    });
    let submitted = heard.recv_timeout(DEADLINE);
    if submitted.is_err() {
        drive.hold.release();
    }
    let submitted = submitted.expect("backup.run answers while a change waits to be sent");
    assert_eq!(submitted["status"], "ok", "{submitted}");
    let mut app = running.join().unwrap();
    // The run has ended (its drive is gone) while its changes wait behind the add's: they are
    // sent with the run as it was when they were queued.
    wait_until("the run has ended", || {
        let now = status(&mut app);
        now["state"] == "failed" && now["running"].is_null()
    });
    drive.hold.release();
    let (added, _cli) = added.join().unwrap();
    assert_eq!(added["status"], "ok", "{added}");
    let job_id = submitted["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    let waited = app.tool("job.wait", json!({"job_id": job_id, "timeout_s": 60}), None);
    assert_eq!(waited["structured"]["job"]["status"], "failed", "{waited}");
    let mut changes = vec![next_change(&mut app, &mut seen)];
    while changes.last().unwrap()["job"] != job_id.as_str()
        || changes.last().unwrap()["phase"] != Value::Null
    {
        changes.push(next_change(&mut app, &mut seen));
    }
    let of_run: Vec<(Value, Value)> = changes
        .iter()
        .filter(|c| c["job"] == job_id.as_str())
        .map(|c| (c["state"].clone(), c["phase"].clone()))
        .collect();
    assert_eq!(
        of_run.first().unwrap(),
        &(json!("running"), json!("staging")),
        "the announcement: {changes:?}"
    );
    assert_eq!(
        of_run.last().unwrap(),
        &(json!("failed"), Value::Null),
        "the end: {changes:?}"
    );
    drop(app);
    fx.stop();
}

/// `caller` asks for `backup.destination_add` of `args` with `key`, and `app` approves it.
fn approve_from(app: &mut TestApp, caller: &mut RawPipe, args: &Value, key: &str) {
    let pending = caller.tool("backup.destination_add", args.clone(), Some(key));
    assert_eq!(pending["status"], "pending_confirmation", "{pending}");
    let id = pending["confirmation_id"].as_str().unwrap();
    let answered = app.call(
        "app/confirmation.answer",
        json!({"confirmation_id": id, "answer": "approve"}),
    );
    assert_eq!(answered["result"]["status"], "ok", "{answered}");
}

/// Sends `caller`'s approved add of `args` with `key`, without waiting for its answer.
fn send_add(caller: &mut RawPipe, args: &Value, key: &str) {
    let request = json!({
        "jsonrpc": "2.0",
        "id": 900,
        "method": "tools/call",
        "params": {"name": "backup.destination_add", "arguments": args, "idempotency_key": key},
    });
    caller.send_line(&request.to_string());
}

/// An add that made the password, whose caller's connection closed before its answer: the
/// sheet reached nobody, so the add is undone (no record, folder or entry) and its key
/// released. The same key then adds the drive as a new call, from a caller that stays, and
/// that add stands: a later add, which waits for the lock the first holds until its answer
/// is delivered, finds it.
#[test] // spec: OPS-050
fn an_add_whose_caller_left_is_undone_and_its_key_runs_again() {
    let mut fx = Fx::new();
    let release = fx.env.root().join("release-init");
    fx.drive.script(&[held_init(&release)]);
    let mut app = fx.app();
    let mut gone = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut gone, &args, &key);
    send_add(&mut gone, &args, &key);
    wait_until("the add is in restic init", || {
        restic_calls(&fx.drive, "init") == 1
    });
    drop(gone);
    write_file(&release, b"");
    let (store, root) = (fx.store.clone(), fx.drive.root.clone());
    wait_until("the add is undone", || {
        let saved = store.saved.lock().unwrap().clone();
        let listed = app.tool("backup.destinations", json!({}), None);
        saved.len() == 1
            && store.get(&saved[0]).unwrap().is_none()
            && listed["structured"]["destinations"] == json!([])
            && !root.join(BACKUPS_FOLDER).exists()
    });

    let mut cli = fx.panel();
    approve_from(&mut app, &mut cli, &args, &key);
    let added = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(added["status"], "ok", "{added}");
    shown(&mut cli, &added);
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let second = json!({"kind": "drive", "volume_guid": GUID2});
    let second_key = next_key();
    approve_from(&mut app, &mut cli, &second, &second_key);
    let also = cli.tool("backup.destination_add", second, Some(&second_key));
    assert_eq!(also["status"], "ok", "{also}");
    assert!(also["structured"]["recovery_sheet"].is_null(), "{also}");
    let listed = app.tool("backup.destinations", json!({}), None);
    let ids: Vec<&str> = listed["structured"]["destinations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["id"].as_str().unwrap())
        .collect();
    assert!(
        ids.contains(&id.as_str()),
        "the delivered add stands: {listed}"
    );
    assert_eq!(ids.len(), 2, "{listed}");
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    drop(app);
    fx.stop();
}

/// An add that took the existing password made no sheet: when its caller's connection closes
/// before its answer, the add is kept, and its stored answer stays for its key.
#[test] // spec: OPS-050
fn an_add_that_took_the_password_is_kept_when_its_caller_left() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut seen = Vec::new();
    let first = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    next_change(&mut app, &mut seen);
    let release = fx.env.root().join("release-init");
    fx.drive.script(&[held_init(&release)]);
    let mut gone = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID2});
    let key = next_key();
    approve_from(&mut app, &mut gone, &args, &key);
    send_add(&mut gone, &args, &key);
    wait_until("the add is in restic init", || {
        restic_calls(&fx.drive, "init") == 2
    });
    drop(gone);
    write_file(&release, b"");
    let added = next_change(&mut app, &mut seen);
    let second = added["destination"].as_str().unwrap().to_string();
    assert_ne!(second, first, "{added}");
    // A remove takes the lock an add holds while it settles: after it, any undo is done.
    let (removed, _) = approved(&mut app, "backup.destination_remove", json!({"id": first}));
    assert_eq!(removed["status"], "ok", "{removed}");
    let listed = app.tool("backup.destinations", json!({}), None);
    let ids: Vec<&str> = listed["structured"]["destinations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [second.as_str()], "{listed}");
    assert!(
        fx.store.get(&entry(&second)).unwrap().is_some(),
        "the kept add's entry"
    );
    assert!(
        fx.drive.root2.join(BACKUPS_FOLDER).exists(),
        "the kept add's folder"
    );
    let mut cli = fx.panel();
    let replayed = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(replayed["status"], "ok", "the stored answer: {replayed}");
    assert_eq!(
        replayed["structured"]["destination"]["id"],
        second.as_str(),
        "{replayed}"
    );
    drop(app);
    fx.stop();
}

/// The new drives the suite database holds as unseen (read-only: a core may be running).
fn unseen_marks(env: &TestEnv) -> Vec<String> {
    let db = StateDb::open_read_only(
        &env.env.local_dir().join("state.db"),
        StateScope::Suite,
        Arc::new(|what: &str| panic!("fatal: {what}")),
    )
    .unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let marks = rt.block_on(lil_core::backup::records::unseen(&db)).unwrap();
    db.close();
    marks.into_iter().map(|m| m.id).collect()
}

/// Adds the drive from a caller that leaves before its answer, with the fail point
/// `backup.before_unseen_undo` standing in for a core that stops before it undoes the add: the
/// record, its entry and its folder stay, hidden, and so does its mark once the core is
/// stopped. The destination's id and the add's key.
fn leave_unseen(fx: &mut Fx) -> (String, String) {
    let ws = fx.ws.clone();
    leave_unseen_at(fx, Some(&ws))
}

/// [`leave_unseen`], with the add made in the workspace `ws`, or in none: its key is then in
/// the suite `state.db`.
fn leave_unseen_at(fx: &mut Fx, ws: Option<&Path>) -> (String, String) {
    let (id, key) = leave_unseen_running(fx, ws);
    fx.stop();
    assert_eq!(unseen_marks(&fx.env), std::slice::from_ref(&id));
    (id, key)
}

/// [`leave_unseen_at`], the core still running: as a core that stopped right after the add
/// would have left it (hidden, marked, its record, entry and folder there, its key stored).
fn leave_unseen_running(fx: &mut Fx, ws: Option<&Path>) -> (String, String) {
    let skipped = Arc::new(AtomicBool::new(false));
    {
        let skipped = skipped.clone();
        fx.fp.on(
            "backup.before_unseen_undo",
            Box::new(move || {
                skipped.store(true, Ordering::SeqCst);
                Err(std::io::Error::other("the test stops the core first"))
            }),
        );
    }
    let release = fx.env.root().join("release-init");
    fx.drive.script(&[held_init(&release)]);
    let mut app = fx.app_at(ws);
    let mut gone = fx.panel_at(ws);
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut gone, &args, &key);
    send_add(&mut gone, &args, &key);
    wait_until("the add is in restic init", || {
        restic_calls(&fx.drive, "init") == 1
    });
    drop(gone);
    write_file(&release, b"");
    wait_until("the undo is skipped", || skipped.load(Ordering::SeqCst));
    // The add stands till the core stops, hidden while it is marked.
    let saved = lil_core::backup::records::load(&fx.env.env).unwrap();
    assert_eq!(saved.len(), 1, "{saved:?}");
    let id = saved[0].id.clone();
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    drop(app);
    (id, key)
}

/// Each new drive the suite database holds as unseen, with whether its add's key is released.
fn unseen_released(env: &TestEnv) -> Vec<(String, bool)> {
    let db = StateDb::open_read_only(
        &env.env.local_dir().join("state.db"),
        StateScope::Suite,
        Arc::new(|what: &str| panic!("fatal: {what}")),
    )
    .unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let marks = rt.block_on(lil_core::backup::records::unseen(&db)).unwrap();
    db.close();
    marks.into_iter().map(|m| (m.id, m.key_released)).collect()
}

/// Each new drive the suite database holds as unseen, with whether a remove flagged it.
fn unseen_removed(env: &TestEnv) -> Vec<(String, bool)> {
    let db = StateDb::open_read_only(
        &env.env.local_dir().join("state.db"),
        StateScope::Suite,
        Arc::new(|what: &str| panic!("fatal: {what}")),
    )
    .unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let marks = rt.block_on(lil_core::backup::records::unseen(&db)).unwrap();
    db.close();
    marks.into_iter().map(|m| (m.id, m.removed)).collect()
}

/// How many idempotency rows hold the key `key`, in every state database (read-only: a core
/// may be running).
fn key_rows(env: &TestEnv, key: &str) -> usize {
    let mut files = Vec::new();
    files_under(env.root(), &mut files);
    let mut rows = 0;
    for (path, _) in files.iter().filter(|(p, _)| p.ends_with("state.db")) {
        let db =
            rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                .unwrap();
        db.busy_timeout(DEADLINE).unwrap();
        let has_table: bool = db
            .query_row(
                "SELECT count(*) > 0 FROM sqlite_master WHERE name = 'idempotency'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        if has_table {
            let found: i64 = db
                .query_row(
                    "SELECT count(*) FROM idempotency WHERE key = ?1",
                    [key],
                    |r| r.get(0),
                )
                .unwrap();
            rows += usize::try_from(found).unwrap();
        }
    }
    rows
}

/// Waits until the suite database holds no new drive as unseen.
fn wait_unmarked(env: &TestEnv) {
    wait_until("no mark is left", || unseen_marks(env).is_empty());
}

/// The ids `backup.destinations` and `backup.status` show as `checking`, once both agree.
fn checking(app: &mut TestApp) -> Vec<String> {
    let listed = app.tool("backup.destinations", json!({}), None);
    let ids = |all: &Value, flag: bool| -> Vec<String> {
        all.as_array()
            .unwrap()
            .iter()
            .filter(|d| d["checking"] == flag)
            .map(|d| d["id"].as_str().unwrap().to_string())
            .collect()
    };
    let shown = ids(&listed["structured"]["destinations"], true);
    let status = status(app);
    assert_eq!(ids(&status["destinations"], true), shown, "{status}");
    shown
}

/// The words of `backup.destination_add`'s refusal of the drive `guid`, when it asks.
fn add_refused(app: &mut TestApp, guid: &str) -> String {
    let refused = app.tool(
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": guid}),
        Some(&next_key()),
    );
    assert_eq!(
        refused["error"]["code"], "backup.destination_missing",
        "{refused}"
    );
    let message = refused["error"]["message"].as_str().unwrap();
    assert_owner_words("the add's refusal", message);
    message.to_string()
}

const CHECKING_BLUE: &str = "LILITH is checking the backup drive BLUE. Try again in a moment.";
const AWAY_BLUE: &str = "LILITH is still checking the backup drive BLUE. Connect it before adding \
                         another drive, or remove BLUE in the Backups panel.";
/// The words for a drive whose add's key a start couldn't release.
const HELD_BLUE: &str = "LILITH is still checking the backup drive BLUE. It tries again every \
                         minute, or you can remove BLUE in the Backups panel.";
/// The words for a drive away, to a run or a list.
const AWAY_BLUE_USE: &str = "LILITH is still checking the backup drive BLUE. Connect it, or \
                             remove BLUE in the Backups panel.";

/// The words of a refusal for a destination still being checked.
fn checking_words(out: &Value) -> String {
    assert_eq!(out["error"]["code"], "backup.destination_missing", "{out}");
    let message = out["error"]["message"].as_str().unwrap();
    assert_owner_words("a refusal while checking", message);
    message.to_string()
}
const FAILED_BLUE: &str = "LILITH couldn't read the backups on BLUE. It tries again every minute, \
                           or you can remove BLUE in the Backups panel.";
/// An undo whose record couldn't be removed (at a start, a retry or a live undo).
const UNREMOVED_BLUE: &str = "LILITH couldn't finish undoing the add of BLUE. It tries again \
                              every minute, or you can remove BLUE in the Backups panel.";

/// Removes the record and the entry of the destination `id` while no core runs, leaving its
/// mark and its repository.
fn forget_record(fx: &Fx, id: &str) {
    drop_record(fx, id);
    fx.store.remove(&entry(id)).unwrap();
}

/// Removes the destination `id`'s record only, as an undo that removed it and stopped there.
fn drop_record(fx: &Fx, id: &str) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let removed = rt
        .block_on(lil_core::backup::records::remove(
            &fx.env.env,
            id,
            &FailPoints::none(),
        ))
        .unwrap();
    assert!(removed);
}

/// A file in the repository's `snapshots` folder, as a backup leaves one.
fn put_snapshot_file(drive: &Drive) {
    write_file(
        &drive
            .root
            .join(BACKUPS_FOLDER)
            .join(REPO_ID)
            .join("snapshots")
            .join("aaaa1111bbbb2222"),
        b"encrypted",
    );
}

/// An add whose sheet didn't reach the app that asked, with the core stopped before it undid
/// the add: the next start hides it before anything is served and, its repository holding no
/// backup, undoes it (no record, entry or folder left); its key is released, so the same key
/// adds the drive again as a new call.
#[test] // spec: OPS-050
fn an_add_a_stopped_core_left_unseen_is_undone_at_its_next_start() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen(&mut fx);
    fx.start();
    let mut app = fx.app();
    wait_unmarked(&fx.env);
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    assert!(!fx.drive.root.join(BACKUPS_FOLDER).exists());
    assert_eq!(restic_calls(&fx.drive, "snapshots"), 1);

    let args = json!({"kind": "drive", "volume_guid": GUID});
    let mut cli = fx.panel();
    approve_from(&mut app, &mut cli, &args, &key);
    let added = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(added["status"], "ok", "{added}");
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    drop(cli);
    drop(app);
    fx.stop();
}

/// An add left unseen whose drive isn't connected at the next start: it stays as it is,
/// shown as `checking` but never backed up to, listed or restored from, and marked, and a later
/// start with the drive back undoes it and clears the mark.
#[test] // spec: OPS-050
fn an_unseen_add_whose_drive_is_away_is_undone_once_it_is_back() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.start();
    let mut app = fx.app();
    assert_eq!(checking(&mut app), std::slice::from_ref(&id));
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    // No other drive is added meanwhile: refused at once, with no restic call, in the words
    // for a drive away once the pass has found it so.
    let calls = std::fs::read_to_string(&fx.drive.log).unwrap_or_default();
    let other = json!({"kind": "drive", "volume_guid": GUID2});
    wait_until("the pass finds the drive away", || {
        add_refused(&mut app, GUID2) == AWAY_BLUE
    });
    // A run naming it, a run with nothing else to use, and a list of it say so too.
    for args in [json!({"destination": id}), json!({})] {
        let run = app.tool("backup.run", args, Some(&next_key()));
        assert_eq!(checking_words(&run), AWAY_BLUE_USE);
    }
    let list = app.tool("backup.list", json!({"destination": id}), None);
    assert_eq!(checking_words(&list), AWAY_BLUE_USE);
    assert_eq!(
        std::fs::read_to_string(&fx.drive.log).unwrap_or_default(),
        calls
    );
    drop(app);
    fx.stop();
    assert_eq!(
        unseen_marks(&fx.env),
        std::slice::from_ref(&id),
        "still marked"
    );

    fx.drive.mounted.store(true, Ordering::SeqCst);
    fx.start();
    wait_unmarked(&fx.env);
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    assert!(!fx.drive.root.join(BACKUPS_FOLDER).exists());
    // Resolved: an add goes through.
    let mut app = fx.app();
    let (added, _) = approved(&mut app, "backup.destination_add", other);
    assert_eq!(added["status"], "ok", "{added}");
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    drop(app);
    fx.stop();
}

/// An add left unseen whose record the next start can't remove (`suite.toml` can't be
/// written): the record and its entry stay till a later start, and meanwhile it is shown as
/// `checking` only, a run refuses it, and an add is refused in the words for an undo LILITH
/// couldn't finish.
#[test] // spec: OPS-050
fn an_unseen_add_whose_record_stays_is_never_used() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.toml_fails.store(true, Ordering::SeqCst);
    fx.start();
    let mut app = fx.app();
    wait_until("the backups are read", || {
        restic_calls(&fx.drive, "snapshots") == 1
    });
    assert_eq!(checking(&mut app), std::slice::from_ref(&id));
    wait_until("the undo has failed", || {
        add_refused(&mut app, GUID2) == UNREMOVED_BLUE
    });
    let run = app.tool("backup.run", json!({"destination": id}), Some(&next_key()));
    assert_eq!(checking_words(&run), UNREMOVED_BLUE);
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    drop(app);
    fx.stop();
    assert_eq!(
        unseen_marks(&fx.env),
        std::slice::from_ref(&id),
        "still marked"
    );

    fx.toml_fails.store(false, Ordering::SeqCst);
    fx.start();
    wait_unmarked(&fx.env);
    fx.stop();
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    assert!(!fx.drive.root.join(BACKUPS_FOLDER).exists());
}

/// An add left unseen whose record the next start removes, but whose password entry it can't:
/// with no record it has nothing to name, so it is shown nowhere and refuses nothing; an add
/// of another drive goes on. An add of its own drive finishes it first, and while it can't, is
/// refused in words true of it: no read failure, no drive to remove in the Backups panel, only
/// that LILITH is finishing the undo and tries again every minute. Its folders stay meanwhile.
/// The retry finishes it with no restart, and the drive is then added.
#[test] // spec: OPS-050
fn an_unseen_add_whose_entry_stays_is_finished_by_the_retry() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.store.refuse_remove.store(true, Ordering::SeqCst);
    fx.left_retry = Some(Duration::from_millis(300));
    fx.start();
    let mut app = fx.app();
    wait_until("its record is removed", || {
        lil_core::backup::records::load(&fx.env.env)
            .unwrap()
            .is_empty()
    });
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    assert!(checking(&mut app).is_empty());
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    assert_eq!(add_state_read(&mut app, &id), ("undone".to_string(), None));
    let other = app.tool(
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID2}),
        Some(&next_key()),
    );
    assert_eq!(other["status"], "pending_confirmation", "{other}");
    // Refused at the ask, before an approval is asked for.
    let same = json!({"kind": "drive", "volume_guid": GUID});
    let refused = app.tool("backup.destination_add", same.clone(), Some(&next_key()));
    assert_eq!(refused["error"]["code"], "backup.busy", "{refused}");
    assert_eq!(refused["error"]["message"], REMNANTS, "{refused}");
    assert_owner_words("the add's refusal", REMNANTS);
    assert!(!REMNANTS.contains("couldn't read") && !REMNANTS.contains("Backups panel"));
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    fx.store.refuse_remove.store(false, Ordering::SeqCst);
    fx.retry_until("the retry finishes the undo", || undone(&fx));
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    let (added, _) = approved(&mut app, "backup.destination_add", same);
    assert_eq!(added["status"], "ok", "{added}");
    drop(app);
    fx.stop();
}

/// An add left unseen whose record is gone (here never saved), its drive unplugged at the next
/// start: with no record it has nothing to name, so it refuses nothing and no "Backup drive"
/// stands for it anywhere; its password's entry goes at once, and only its folders wait for the
/// drive. Once the drive is back, an add of it removes them first (the retries, set an hour off
/// here, haven't), so no folder of the earlier add is left beside the new destination's.
#[test] // spec: OPS-050
fn a_recordless_mark_whose_drive_is_away_blocks_nothing() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    drop_record(&fx, &id);
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.left_retry = Some(Duration::from_secs(3600));
    fx.away_poll = Some(Duration::from_secs(3600));
    fx.start();
    let mut app = fx.app();
    wait_until("its entry is removed, the drive away", || {
        fx.store.get(&entry(&id)).unwrap().is_none()
    });
    assert!(checking(&mut app).is_empty());
    assert_eq!(add_state_read(&mut app, &id), ("undone".to_string(), None));
    let other = app.tool(
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID2}),
        Some(&next_key()),
    );
    assert_eq!(other["status"], "pending_confirmation", "{other}");
    for (name, args) in [
        ("backup.run", json!({})),
        ("backup.run", json!({"destination": id})),
        ("backup.list", json!({"destination": id})),
    ] {
        let read = app.tool(name, args, Some(&next_key()));
        assert!(!read.to_string().contains("Backup drive"), "{name}: {read}");
    }
    assert_eq!(unseen_marks(&fx.env), std::slice::from_ref(&id));
    fx.drive.mounted.store(true, Ordering::SeqCst);
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    let (added, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID}),
    );
    assert_eq!(added["status"], "ok", "{added}");
    assert!(
        !unseen_marks(&fx.env).contains(&id),
        "the earlier mark is gone"
    );
    let saved = lil_core::backup::records::load(&fx.env.env).unwrap();
    assert_eq!(saved.len(), 1, "{saved:?}");
    assert_ne!(saved[0].id, id);
    drop(app);
    fx.stop();
}

/// A new drive left unseen while `suite.toml` can't be read: whether it has a record isn't
/// known, so an add is refused in words that name no drive and point at nothing to remove,
/// only that LILITH couldn't read its list of backup drives and tries again every minute. Its
/// add reads `undoing` with the reason `unreadable` till the retry decides it, which it does
/// once the list can be read, with no restart; till then, readable again, it keeps those words.
#[test] // spec: OPS-050
fn a_left_drive_whose_list_cant_be_read_names_no_drive() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    // Its backup part damaged (`backup` not a table), the rest (the workspaces) as it was.
    let toml = fx.env.env.suite_toml();
    let kept = std::fs::read_to_string(&toml).unwrap();
    let mut damaged = String::from("backup = \"damaged\"\n");
    let mut in_backup = false;
    for line in kept.lines() {
        if line.starts_with('[') {
            in_backup = line.starts_with("[backup");
        }
        if !in_backup {
            damaged.push_str(line);
            damaged.push('\n');
        }
    }
    write_file(&toml, damaged.as_bytes());
    // The retry waits at its fail point while `hold` is set; `entered` says one has reached
    // it, so the file is restored only once no retry round can read it before the test does.
    let (hold, entered) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    // Let go however the test ends, a failed assertion included, so the core can stop.
    let _let_go = ClearOnDrop(hold.clone());
    {
        let (hold, entered) = (hold.clone(), entered.clone());
        fx.fp.on(
            "backup.before_left_retry",
            Box::new(move || {
                if hold.load(Ordering::SeqCst) {
                    entered.store(true, Ordering::SeqCst);
                }
                tokio::task::block_in_place(|| {
                    while hold.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                });
                Ok(())
            }),
        );
    }
    fx.left_retry = Some(Duration::from_millis(300));
    fx.away_poll = Some(Duration::from_millis(100));
    fx.start();
    let mut app = fx.app();
    wait_until("the list can't be read", || {
        add_refused(&mut app, GUID2) == LEFT_UNREADABLE
    });
    assert!(!LEFT_UNREADABLE.contains("Backup drive") && !LEFT_UNREADABLE.contains("remove"));
    hold.store(true, Ordering::SeqCst);
    fx.retry_until("a retry round waits at the fail point", || {
        entered.load(Ordering::SeqCst)
    });
    write_file(&toml, kept.as_bytes());
    // Readable again, the retry held: its words are still the list's, never a read failure of
    // the drive's backups.
    assert_eq!(add_refused(&mut app, GUID2), LEFT_UNREADABLE);
    assert_eq!(
        add_state_read(&mut app, &id),
        ("undoing".to_string(), Some("unreadable".to_string()))
    );
    assert_eq!(
        unseen_marks(&fx.env),
        std::slice::from_ref(&id),
        "still marked"
    );
    hold.store(false, Ordering::SeqCst);
    wait_until("the retry undoes it", || undone(&fx));
    drop(app);
    fx.stop();
}

/// A left drive whose list of destinations couldn't be read.
const LEFT_UNREADABLE: &str =
    "LILITH couldn't read its list of backup drives. It tries again every minute.";

/// A live undo whose record is removed but whose password entry can't be: its mark stays, so
/// no entry is left with nothing to finish it; it reads `undone` and refuses no other add, and
/// the retry removes the entry with no restart.
#[test] // spec: OPS-050
fn a_live_undo_whose_entry_stays_keeps_its_mark_till_the_retry() {
    let mut fx = Fx::new();
    fx.stop();
    fx.sheet_ack_within = Some(Duration::from_millis(500));
    fx.left_retry = Some(Duration::from_millis(300));
    fx.away_poll = Some(Duration::from_millis(100));
    fx.start();
    let mut app = fx.app();
    fx.store.refuse_remove.store(true, Ordering::SeqCst);
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let added = add_approved(&mut app, &args, &next_key());
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_until("the undo removes its record", || {
        lil_core::backup::records::load(&fx.env.env)
            .unwrap()
            .is_empty()
            && add_state_read(&mut app, &id) == ("undone".to_string(), None)
    });
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    assert_eq!(
        unseen_marks(&fx.env),
        std::slice::from_ref(&id),
        "still marked"
    );
    let other = app.tool(
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID2}),
        Some(&next_key()),
    );
    assert_eq!(other["status"], "pending_confirmation", "{other}");
    fx.store.refuse_remove.store(false, Ordering::SeqCst);
    fx.retry_until("the retry removes the entry", || {
        fx.store.get(&entry(&id)).unwrap().is_none() && undone(&fx)
    });
    assert_eq!(add_state_read(&mut app, &id), ("undone".to_string(), None));
    drop(app);
    fx.stop();
}

/// A live undo whose record stays, which the retry then keeps (its repository holds a backup
/// by then): the add stands, and its state reads `stood`, not its live undo's `undone`.
#[test] // spec: OPS-050
fn a_live_undo_the_retry_keeps_reads_stood() {
    let mut fx = Fx::new();
    fx.stop();
    fx.sheet_ack_within = Some(Duration::from_millis(500));
    fx.left_retry = Some(Duration::from_millis(300));
    fx.away_poll = Some(Duration::from_millis(100));
    fx.start();
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let added = add_approved(&mut app, &args, &next_key());
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    fx.toml_fails.store(true, Ordering::SeqCst);
    let other = json!({"kind": "drive", "volume_guid": GUID2});
    wait_until("the failed undo leaves the drive", || {
        let asked = app.tool("backup.destination_add", other.clone(), Some(&next_key()));
        asked["error"]["message"] == UNREMOVED_BLUE
    });
    assert_eq!(add_state_read(&mut app, &id), ("undoing".to_string(), None));
    put_snapshot_file(&fx.drive);
    fx.toml_fails.store(false, Ordering::SeqCst);
    fx.retry_until("the retry keeps it", || {
        add_state_read(&mut app, &id) == ("stood".to_string(), None)
    });
    assert_eq!(
        lil_core::backup::records::load(&fx.env.env).unwrap()[0].id,
        id
    );
    drop(app);
    fx.stop();
}

/// A retry with its key of an add a stopped core left whose record is gone and whose key the
/// start couldn't release: no record gives its label, so the refusal names no drive.
#[test] // spec: OPS-050
fn a_held_key_with_no_record_is_refused_in_words_naming_no_drive() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen_at(&mut fx, None);
    drop_record(&fx, &id);
    fx.fp.on(
        "backup.key_release",
        Box::new(|| Err(std::io::Error::other("the test fails the release"))),
    );
    fx.start();
    let mut cli = fx.panel_at(None);
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let retried = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(retried["error"]["code"], "state.unavailable", "{retried}");
    assert_eq!(retried["error"]["message"], NOTHING_ADDED, "{retried}");
    assert_owner_words("a held key's refusal", NOTHING_ADDED);
    assert!(!NOTHING_ADDED.contains("Backup drive"));
    drop(cli);
    fx.stop();
}

/// An undone add's refusal when no record gives its label.
const NOTHING_ADDED: &str = "Nothing was added. Add the backup drive again.";

/// An add of a drive whose earlier, undone add left folders that can't be removed first.
const REMNANTS: &str = "LILITH is still finishing undoing an earlier add of a backup drive. It \
                        tries again every minute, so try again in a minute or two. If you \
                        keep seeing this, make sure the drive isn't write-protected, then \
                        restart this PC.";

/// An add left unseen whose repository lists a backup at the next start: it is kept, listed
/// again, with its entry and folder, and its mark cleared.
#[test] // spec: OPS-050
fn an_unseen_add_whose_repository_holds_a_backup_is_kept() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    let one = json!([{"id": "aaaa1111", "time": "2026-12-01T10:00:00Z", "tags": ["manual"]}]);
    fx.drive
        .script(&[row(&["snapshots"], &[one.to_string()], 0)]);
    fx.start();
    wait_unmarked(&fx.env);
    let mut app = fx.app();
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(
        listed["structured"]["destinations"][0]["id"], id,
        "{listed}"
    );
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    drop(app);
    fx.stop();
}

/// An add left unseen whose repository's backups can't be read at the next start: never
/// undone on that, it stays marked and shown as `checking` only, with its entry and folder.
/// While the pass is held before it starts, an add is refused in the words for a check still
/// running; once the read has failed, in the words for a failed check, on its own drive too.
#[test] // spec: OPS-050
fn an_unseen_add_whose_backups_cant_be_read_stays_unused() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.drive.script(&[row(&["snapshots"], &[], 1)]);
    let holding = Arc::new(AtomicBool::new(true));
    {
        let holding = holding.clone();
        fx.fp.on(
            "backup.before_unseen_pass",
            Box::new(move || {
                if holding.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test holds the pass"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    fx.start();
    let mut app = fx.app();
    assert_eq!(checking(&mut app), std::slice::from_ref(&id));
    assert_eq!(add_refused(&mut app, GUID2), CHECKING_BLUE);
    assert_eq!(restic_calls(&fx.drive, "snapshots"), 0);
    holding.store(false, Ordering::SeqCst);
    wait_until("the backups are read", || {
        restic_calls(&fx.drive, "snapshots") == 1
    });
    assert_eq!(checking(&mut app), std::slice::from_ref(&id));
    let run = app.tool("backup.run", json!({"destination": id}), Some(&next_key()));
    checking_words(&run);
    // Unresolved, it holds every add back, on its own drive too.
    wait_until("the read has failed", || {
        add_refused(&mut app, GUID) == FAILED_BLUE
    });
    drop(app);
    fx.stop();
    assert_eq!(
        unseen_marks(&fx.env),
        std::slice::from_ref(&id),
        "still marked"
    );
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
}

/// A new password's drive whose sheet isn't acknowledged yet is hidden from every caller: the
/// caller's `backup.run {}` and named run are refused and touch nothing, its `backup.list` finds
/// no such destination, and `backup.status` lists none; its drive is still taken. Once the app
/// that asked acknowledges the sheet, it is listed, and no mark is left.
#[test] // spec: OPS-050
fn a_drive_being_added_is_hidden_till_its_sheet_is_acknowledged() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut cli, &args, &key);
    let added = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(added["status"], "ok", "{added}");
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();

    for args in [json!({}), json!({"destination": id})] {
        let run = app.tool("backup.run", args, Some(&next_key()));
        assert_eq!(run["error"]["code"], "backup.no_destination", "{run}");
    }
    let list = app.tool("backup.list", json!({"destination": id}), None);
    assert_eq!(list["error"]["code"], "params.invalid", "{list}");
    // Hidden, its drive is still taken: another add there is refused when it asks, as every
    // add is while this one waits for its sheet.
    let again = app.tool(
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID}),
        Some(&next_key()),
    );
    assert_eq!(again["error"]["code"], "backup.busy", "{again}");
    assert_eq!(again["error"]["message"], SHEET_WAITING, "{again}");
    assert_eq!(status(&mut app)["destinations"], json!([]));
    assert_eq!(restic_calls(&fx.drive, "backup"), 0);
    assert_eq!(restic_calls(&fx.drive, "snapshots"), 0);
    assert_eq!(unseen_marks(&fx.env), std::slice::from_ref(&id));

    shown(&mut cli, &added);
    // Listed and unmarked by the time the acknowledgement is answered.
    assert_eq!(status(&mut app)["destinations"][0]["id"], json!(id));
    assert!(unseen_marks(&fx.env).is_empty());
    drop(cli);
    drop(app);
    fx.stop();
    assert!(unseen_marks(&fx.env).is_empty());
}

/// An add whose sheet the app that asked acknowledged leaves no mark: the next start keeps it.
#[test] // spec: OPS-050
fn a_delivered_add_leaves_no_mark() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let id = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    // A second add waits for the lock the first holds till its sheet is acknowledged.
    let (also, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID2}),
    );
    assert_eq!(also["status"], "ok", "{also}");
    drop(app);
    fx.stop();
    assert!(unseen_marks(&fx.env).is_empty());
    fx.start();
    let mut app = fx.app();
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(
        listed["structured"]["destinations"][0]["id"], id,
        "{listed}"
    );
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    drop(app);
    fx.stop();
}

/// A mark a stopped core left for a destination since removed, whose repository's `snapshots`
/// folder holds a file: with no record and no password's entry, the folder alone shows the
/// backup, and the repository is kept (no restic call); the mark is cleared.
#[test] // spec: OPS-050
fn a_stale_mark_whose_repository_holds_a_backup_keeps_it() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    forget_record(&fx, &id);
    put_snapshot_file(&fx.drive);
    fx.start();
    wait_unmarked(&fx.env);
    fx.stop();
    assert!(
        fx.drive
            .root
            .join(BACKUPS_FOLDER)
            .join(REPO_ID)
            .join("snapshots")
            .join("aaaa1111bbbb2222")
            .is_file()
    );
    assert_eq!(restic_calls(&fx.drive, "snapshots"), 0);
}

/// A mark whose repository another destination names: kept as it is (its record, its entry,
/// the repository), with no restic call, and the mark cleared.
#[test] // spec: OPS-050
fn a_mark_whose_repository_another_destination_names_is_kept() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    let saved = lil_core::backup::records::load(&fx.env.env).unwrap();
    let other = lil_core::backup::records::Record {
        id: "dst_3333cccc".into(),
        label: "Other".into(),
        ..saved[0].clone()
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    rt.block_on(lil_core::backup::records::add(
        &fx.env.env,
        &other,
        &FailPoints::none(),
    ))
    .unwrap();
    fx.start();
    wait_unmarked(&fx.env);
    let mut app = fx.app();
    assert!(checking(&mut app).is_empty());
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(
        listed["structured"]["destinations"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "{listed}"
    );
    drop(app);
    fx.stop();
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    assert_eq!(restic_calls(&fx.drive, "snapshots"), 0);
}

/// A mark whose add stopped before it saved its record (and so its password's entry), its
/// repository holding no backup: undone (its folders go, no restic call: there is no password
/// to ask with), the mark cleared, and an add then goes through.
#[test] // spec: OPS-050
fn a_mark_whose_record_was_never_saved_is_undone() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    forget_record(&fx, &id);
    fx.start();
    wait_unmarked(&fx.env);
    assert!(!fx.drive.root.join(BACKUPS_FOLDER).exists());
    assert_eq!(restic_calls(&fx.drive, "snapshots"), 0);
    let mut app = fx.app();
    assert!(checking(&mut app).is_empty());
    let (added, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID}),
    );
    assert_eq!(added["status"], "ok", "{added}");
    drop(app);
    fx.stop();
}

/// A drive a stopped core left marked, its drive away: shown as `checking`, it can be removed
/// with its confirmation, which drops its record, its entry and its mark and leaves the drive
/// as it is; an add then goes through.
#[test] // spec: OPS-050
fn a_drive_left_checking_can_be_removed() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.start();
    let mut app = fx.app();
    assert_eq!(checking(&mut app), std::slice::from_ref(&id));
    let (removed, _) = approved(&mut app, "backup.destination_remove", json!({"id": id}));
    assert_eq!(removed["status"], "ok", "{removed}");
    assert!(unseen_marks(&fx.env).is_empty());
    assert!(
        lil_core::backup::records::load(&fx.env.env)
            .unwrap()
            .is_empty()
    );
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    let (added, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID2}),
    );
    assert_eq!(added["status"], "ok", "{added}");
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    drop(app);
    fx.stop();
}

/// A remove of a drive a stopped core left marked flags the mark first: when even that can't
/// be written, the remove is refused and nothing changes; when the mark then can't be cleared,
/// the remove still stands, and the next start, with the drive back, clears the flagged mark
/// without touching the drive.
#[test] // spec: OPS-050
fn a_removed_drives_mark_is_cleared_without_touching_the_drive() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    let (flag_fails, clear_fails) = (
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(false)),
    );
    for (name, fails) in [
        ("backup.unseen_flag", flag_fails.clone()),
        ("backup.unseen_clear", clear_fails.clone()),
    ] {
        fx.fp.on(
            name,
            Box::new(move || {
                if fails.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test fails the write"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.start();
    let mut app = fx.app();
    assert_eq!(checking(&mut app), std::slice::from_ref(&id));
    let (refused, _) = approved(&mut app, "backup.destination_remove", json!({"id": id}));
    assert_eq!(refused["error"]["code"], "state.unavailable", "{refused}");
    assert_eq!(
        refused["error"]["message"],
        "LILITH couldn't record the remove of BLUE, so nothing was removed. Try again."
    );
    assert_eq!(checking(&mut app), std::slice::from_ref(&id));
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    assert_eq!(unseen_marks(&fx.env), std::slice::from_ref(&id));

    flag_fails.store(false, Ordering::SeqCst);
    clear_fails.store(true, Ordering::SeqCst);
    let (removed, _) = approved(&mut app, "backup.destination_remove", json!({"id": id}));
    assert_eq!(removed["status"], "ok", "{removed}");
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    assert_eq!(unseen_marks(&fx.env), std::slice::from_ref(&id));
    drop(app);
    fx.stop();

    clear_fails.store(false, Ordering::SeqCst);
    fx.drive.mounted.store(true, Ordering::SeqCst);
    fx.start();
    wait_unmarked(&fx.env);
    let mut app = fx.app();
    assert!(checking(&mut app).is_empty());
    assert_eq!(restic_calls(&fx.drive, "snapshots"), 0);
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    drop(app);
    fx.stop();
}

/// A new password's answer that can't reach the pipe in time, its caller subscribed but not
/// reading and lines queued before the answer filling the pipe, counts as not delivered: the
/// connection closes without the answer, and the add is undone.
#[test] // spec: OPS-050
fn an_add_whose_answer_waits_behind_an_unread_backlog_is_undone() {
    let mut fx = Fx::new();
    fx.stop();
    fx.deliver_within = Some(Duration::from_secs(1));
    fx.start();
    let mut app = fx.app();
    let mut slow = fx.panel();
    let subscribed = slow.call("lil/subscribe", json!({"topics": ["backups"]}));
    assert!(subscribed["result"].is_object(), "{subscribed}");
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut slow, &args, &key);
    for id in 0..8 {
        let list = json!({"jsonrpc": "2.0", "id": id, "method": "tools/list", "params": {}});
        slow.send_line(&list.to_string());
    }
    send_add(&mut slow, &args, &key);
    let (store, root) = (fx.store.clone(), fx.drive.root.clone());
    wait_until("the add is undone", || {
        let saved = store.saved.lock().unwrap().clone();
        saved.len() == 1
            && store.get(&saved[0]).unwrap().is_none()
            && !root.join(BACKUPS_FOLDER).exists()
    });
    let mut ids = Vec::new();
    while let Some(line) = slow.read_line(Duration::from_secs(5)) {
        ids.push(serde_json::from_str::<Value>(&line).unwrap()["id"].clone());
    }
    assert!(
        !ids.contains(&json!(900)),
        "the answer is never written: {ids:?}"
    );
    assert!(slow.wait_closed(Duration::from_secs(5)));
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    drop(app);
    fx.stop();
}

/// An add left unseen in the default workspace: the start leaves its key pending, and the
/// workspace's open, as the core starts, releases it before the workspace serves anything, so
/// a retry with it straight after the start runs as a new call (refused while the drive is
/// checked) instead of replaying the stored `ok`.
#[test] // spec: OPS-050
fn a_default_workspace_key_is_released_by_its_open_before_it_serves() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen(&mut fx);
    let holding = Arc::new(AtomicBool::new(true));
    {
        let holding = holding.clone();
        fx.fp.on(
            "backup.before_unseen_pass",
            Box::new(move || {
                if holding.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test holds the pass"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    fx.start();
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let retry = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(checking_words(&retry), CHECKING_BLUE);
    assert_eq!(unseen_released(&fx.env), [(id, true)]);
    drop(cli);
    holding.store(false, Ordering::SeqCst);
    wait_unmarked(&fx.env);
    fx.stop();
}

/// An add left unseen from a session in no workspace keeps its key in the suite
/// `state.db`: the start releases it at once, before the core serves, so a retry with it runs
/// as a new call (refused while the drive is checked).
#[test] // spec: OPS-050
fn a_suite_key_is_released_before_the_core_serves() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen_at(&mut fx, None);
    let holding = Arc::new(AtomicBool::new(true));
    {
        let holding = holding.clone();
        fx.fp.on(
            "backup.before_unseen_pass",
            Box::new(move || {
                if holding.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test holds the pass"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    assert_eq!(key_rows(&fx.env, &key), 1);
    fx.start();
    assert_eq!(unseen_released(&fx.env), [(id, true)]);
    assert_eq!(key_rows(&fx.env, &key), 0);
    let mut cli = fx.panel_at(None);
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let retry = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(checking_words(&retry), CHECKING_BLUE);
    drop(cli);
    holding.store(false, Ordering::SeqCst);
    wait_unmarked(&fx.env);
    fx.stop();
}

/// A drive being checked that is removed once the core serves, before the start's pass takes
/// the lock: the pass, holding marks read at the start, doesn't check it, so its folder stays,
/// and the remove has dropped its mark.
#[test] // spec: OPS-050
fn a_drive_removed_before_the_pass_is_not_checked() {
    let logs = captured();
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    let holding = Arc::new(AtomicBool::new(true));
    {
        let holding = holding.clone();
        fx.fp.on(
            "backup.before_unseen_pass",
            Box::new(move || {
                if holding.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test holds the pass"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    fx.start();
    let mut app = fx.app();
    assert_eq!(checking(&mut app), std::slice::from_ref(&id));
    let (removed, _) = approved(&mut app, "backup.destination_remove", json!({"id": id}));
    assert_eq!(removed["status"], "ok", "{removed}");
    assert!(unseen_marks(&fx.env).is_empty());
    holding.store(false, Ordering::SeqCst);
    wait_until("the pass skips it", || {
        logs.0
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("removed once the core served") && l.contains(&id))
    });
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    assert!(unseen_marks(&fx.env).is_empty());
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(listed["structured"]["destinations"], json!([]), "{listed}");
    drop(app);
    fx.stop();
}

/// A remove that can't read the marks fails closed: it flags the destination's mark as a remove
/// of a marked drive does, and is refused, changing nothing, when even the flag can't be
/// written; once flagged, the mark stays and the next start drops it without touching the drive.
#[test] // spec: OPS-050
fn a_remove_that_cant_read_the_marks_flags_the_mark() {
    let logs = captured();
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    let (holding, unreadable, flag_fails) = (
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    for (name, on) in [
        ("backup.before_unseen_pass", holding.clone()),
        ("backup.unseen_read", unreadable.clone()),
        ("backup.unseen_flag", flag_fails.clone()),
    ] {
        fx.fp.on(
            name,
            Box::new(move || {
                if on.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test fails it"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    fx.start();
    unreadable.store(true, Ordering::SeqCst);
    flag_fails.store(true, Ordering::SeqCst);
    let mut app = fx.app();
    let (refused, _) = approved(&mut app, "backup.destination_remove", json!({"id": id}));
    assert_eq!(refused["error"]["code"], "state.unavailable", "{refused}");
    assert_eq!(
        refused["error"]["message"],
        "LILITH couldn't record the remove of BLUE, so nothing was removed. Try again."
    );
    assert_eq!(checking(&mut app), std::slice::from_ref(&id));
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    assert_eq!(unseen_removed(&fx.env), [(id.clone(), false)]);
    flag_fails.store(false, Ordering::SeqCst);
    let (removed, _) = approved(&mut app, "backup.destination_remove", json!({"id": id}));
    assert_eq!(removed["status"], "ok", "{removed}");
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    assert_eq!(unseen_removed(&fx.env), [(id.clone(), true)]);
    holding.store(false, Ordering::SeqCst);
    wait_until("the pass skips it", || {
        logs.0
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("removed once the core served") && l.contains(&id))
    });
    drop(app);
    fx.stop();
    unreadable.store(false, Ordering::SeqCst);
    fx.start();
    wait_unmarked(&fx.env);
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    fx.stop();
}

/// An add left unseen in the default workspace while another core holds that workspace's
/// locks: its key isn't released, the workspace is served read-only, and a retry with the key
/// is refused as a write there, never answered with the stored `ok`.
#[test] // spec: OPS-050
fn a_retry_while_the_default_workspace_is_read_only_is_refused() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen(&mut fx);
    let locks = lil_core::workspace::take_core_locks(
        &fx.ws,
        &lil_platform::fs::SystemProbe,
        &PlacedSink::default(),
    )
    .unwrap()
    .expect("the workspace's locks");
    fx.start();
    assert_eq!(unseen_released(&fx.env), [(id, false)]);
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let retry = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(retry["error"]["code"], "workspace.read_only", "{retry}");
    assert_eq!(
        retry["error"]["message"],
        "another LILITH core serves this workspace, so it is read-only here"
    );
    drop(cli);
    fx.stop();
    drop(locks);
}

/// An add left unseen whose key (in the suite `state.db`, which a start releases at once) the
/// start can't release: its drive is left as it is, unchecked and shown as `checking`; every
/// add is refused, a retry with its key too (never its stored `ok`), also once it is removed;
/// its mark stays, flagged, till a start releases the key and drops it without touching the
/// drive.
#[test] // spec: OPS-050
fn a_key_that_cant_be_released_leaves_its_drive_for_the_next_start() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen_at(&mut fx, None);
    let (fails, passed) = (
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(false)),
    );
    {
        let fails = fails.clone();
        fx.fp.on(
            "backup.key_release",
            Box::new(move || {
                if fails.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test fails the release"))
                } else {
                    Ok(())
                }
            }),
        );
        let passed = passed.clone();
        fx.fp.on(
            "backup.before_unseen_pass",
            Box::new(move || {
                passed.store(true, Ordering::SeqCst);
                Ok(())
            }),
        );
    }
    fx.start();
    assert_eq!(unseen_released(&fx.env), [(id.clone(), false)]);
    let mut app = fx.app();
    assert_eq!(checking(&mut app), std::slice::from_ref(&id));
    assert_eq!(add_refused(&mut app, GUID2), HELD_BLUE);
    let mut cli = fx.panel_at(None);
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let retry = cli.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(checking_words(&retry), HELD_BLUE);
    // The pass leaves it alone: a remove, which waits for the pass, finds it as it was.
    wait_until("the pass starts", || passed.load(Ordering::SeqCst));
    let (removed, _) = approved(&mut app, "backup.destination_remove", json!({"id": id}));
    assert_eq!(removed["status"], "ok", "{removed}");
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    let retry = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(retry["error"]["code"], "state.unavailable", "{retry}");
    assert_eq!(
        retry["error"]["message"],
        "Nothing was added. Add BLUE as a backup drive again."
    );
    assert_eq!(unseen_marks(&fx.env), std::slice::from_ref(&id));
    drop(cli);
    drop(app);
    fx.stop();

    fails.store(false, Ordering::SeqCst);
    fx.start();
    wait_unmarked(&fx.env);
    assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
    fx.stop();
}

/// An add left unseen in the default workspace while another core holds that
/// workspace's locks: it is opened read-only here, so its key stays pending (its `state.db`
/// untouched) while the drive is undone without it, and `backup/add_state` reads `undone`. A
/// retry with the key is refused as a write there. The next start, with the locks free, opens
/// it read-write, which releases the key and drops the mark before it serves: the same key then
/// runs as a new call.
#[test] // spec: OPS-050
fn a_pending_key_waits_for_a_read_write_open_of_its_workspace() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen(&mut fx);
    let locks = lil_core::workspace::take_core_locks(
        &fx.ws,
        &lil_platform::fs::SystemProbe,
        &PlacedSink::default(),
    )
    .unwrap()
    .expect("the workspace's locks");
    fx.start();
    let mut app = fx.app();
    wait_until("the add is undone", || {
        add_state_read(&mut app, &id) == ("undone".to_string(), None)
    });
    // The mark is flagged once the folders are gone too.
    wait_until("its drive is done with", || {
        unseen_removed(&fx.env) == [(id.clone(), true)]
    });
    assert!(!fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).exists());
    assert_eq!(unseen_released(&fx.env), [(id.clone(), false)]);
    assert_eq!(unseen_removed(&fx.env), [(id.clone(), true)]);
    assert_eq!(key_rows(&fx.env, &key), 1);
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let retry = app.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(retry["error"]["code"], "workspace.read_only", "{retry}");
    drop(app);
    fx.stop();
    assert_eq!(unseen_released(&fx.env), [(id, false)]);
    drop(locks);
    fx.start();
    let mut app = fx.app();
    let again = app.tool("backup.destination_add", args, Some(&key));
    assert_eq!(again["status"], "pending_confirmation", "{again}");
    assert!(unseen_marks(&fx.env).is_empty());
    drop(app);
    fx.stop();
}

/// A remove of a destination with no mark writes nothing to the suite database: it goes
/// through even while the flag can't be written.
#[test] // spec: OPS-050
fn an_ordinary_remove_writes_no_flag() {
    let mut fx = Fx::new();
    fx.fp.on(
        "backup.unseen_flag",
        Box::new(|| Err(std::io::Error::other("the test fails the flag"))),
    );
    let mut app = fx.app();
    let id = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (removed, _) = approved(&mut app, "backup.destination_remove", json!({"id": id}));
    assert_eq!(removed["status"], "ok", "{removed}");
    drop(app);
    fx.stop();
}

/// Marks a start can't read: every add is refused till a start reads them, with no restic
/// call, and the failure is logged.
#[test] // spec: OPS-050
fn marks_that_cant_be_read_hold_every_add_back() {
    let logs = captured();
    let mut fx = Fx::new();
    fx.stop();
    let fails = Arc::new(AtomicBool::new(true));
    {
        let fails = fails.clone();
        fx.fp.on(
            "backup.unseen_read",
            Box::new(move || {
                if fails.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test fails the read"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    fx.start();
    let mut app = fx.app();
    assert_eq!(
        add_refused(&mut app, GUID),
        "LILITH couldn't read which backup drives it is still checking. Start LILITH again \
         before adding a drive."
    );
    assert_eq!(restic_calls(&fx.drive, "init"), 0);
    assert!(
        logs.0
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.contains("the new backup drives whose sheet nobody saw can't be read")),
        "the failure is logged"
    );
    drop(app);
    fx.stop();
    fails.store(false, Ordering::SeqCst);
    fx.start();
    let mut app = fx.app();
    add_drive(&mut app);
    drop(app);
    fx.stop();
}

/// An add left unseen in `w` while `w2` is the default: the core never opens `w` or
/// touches its `state.db` (no lock of it held, its key's row still there), the drive is undone
/// without the key, which stays pending in the mark (flagged as done with), and
/// `backup/add_state` reads `undone`. Made the default again and opened by a call, `w` releases
/// the key and drops the mark before it serves anything (held at
/// `workspace.pending_keys_released`), and that call, the first with the key, runs as a new
/// call.
#[test] // spec: OPS-050
fn a_pending_key_is_released_by_its_workspaces_open_before_it_serves() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen(&mut fx);
    let other = fx.env.make_workspace("w2");
    fx.env.register_workspace(&other, true);
    let (armed, hold, entered) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(true)),
        Arc::new(AtomicBool::new(false)),
    );
    // Let go however the test ends, a failed assertion included, so the core can stop.
    let _let_go = ClearOnDrop(hold.clone());
    // Every open's pass of the point, `w2`'s at the start included.
    let passed = fx.count("workspace.pending_keys_released");
    {
        let (armed, hold, entered) = (armed.clone(), hold.clone(), entered.clone());
        fx.fp.on(
            "workspace.pending_keys_released",
            Box::new(move || {
                if armed.load(Ordering::SeqCst) {
                    entered.store(true, Ordering::SeqCst);
                    tokio::task::block_in_place(|| {
                        while hold.load(Ordering::SeqCst) {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                    });
                }
                Ok(())
            }),
        );
    }
    fx.start();
    let mut app = fx.app_in(&other);
    wait_until("the add is undone", || {
        add_state_read(&mut app, &id) == ("undone".to_string(), None)
    });
    // The mark is flagged once the folders are gone too.
    wait_until("its drive is done with", || {
        unseen_removed(&fx.env) == [(id.clone(), true)]
    });
    drop(app);
    assert!(!fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).exists());
    assert_eq!(unseen_released(&fx.env), [(id.clone(), false)]);
    assert_eq!(unseen_removed(&fx.env), [(id.clone(), true)]);
    assert_eq!(key_rows(&fx.env, &key), 1);
    let locks = lil_core::workspace::take_core_locks(
        &fx.ws,
        &lil_platform::fs::SystemProbe,
        &PlacedSink::default(),
    )
    .unwrap();
    assert!(locks.is_some(), "no lock of w is held here");
    drop(locks);
    // `w2`, the default at the start, opens in the background: armed only once its open has
    // passed the point, so the hold catches `w`'s open and no other.
    wait_until("w2's open passed the point", || {
        passed.load(Ordering::SeqCst) >= 1
    });
    armed.store(true, Ordering::SeqCst);
    fx.env.register_workspace(&fx.ws, true);
    let opener = {
        let mut app = fx.app();
        let key = key.clone();
        std::thread::spawn(move || {
            let args = json!({"kind": "drive", "volume_guid": GUID});
            app.tool("backup.destination_add", args, Some(&key))
        })
    };
    wait_until("w's open is held after its keys", || {
        entered.load(Ordering::SeqCst)
    });
    // Before `w` serves anything: the key is gone and the mark dropped.
    assert_eq!(key_rows(&fx.env, &key), 0);
    assert!(unseen_marks(&fx.env).is_empty());
    hold.store(false, Ordering::SeqCst);
    let again = opener.join().unwrap();
    assert_eq!(
        again["status"], "pending_confirmation",
        "a new call: {again}"
    );
    fx.stop();
}

/// A state database that fails a tool (here the suite `state.db` lost its destinations' table,
/// so SQLite's own error names it): an app's and an agent's `backup.status` get
/// `state.unavailable` in plain words, with no path and none of SQLite's text, and the log lines
/// name only the error's kind (OPS-103): the tool's, and the status's own line for the drive's
/// sighting it couldn't record, a database error that is only logged.
#[test] // spec: OPS-103
fn a_state_error_is_answered_in_plain_words_naming_no_path_or_sqlite_text() {
    let logs = captured();
    let mut fx = Fx::new();
    let mut app = fx.app();
    let dst = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    {
        let db = rusqlite::Connection::open(fx.env.env.suite_state_db()).unwrap();
        db.busy_timeout(DEADLINE).unwrap();
        db.execute_batch("ALTER TABLE backup_destinations RENAME TO destinations_gone;")
            .unwrap();
    }
    let mut agent = RawPipe::connect(&fx.env);
    let hello =
        agent.hello(json!({"workspace": fx.env.workspace_id(&fx.ws), "caller_kind": "mcp"}));
    assert_eq!(hello["result"]["caller_kind"], "mcp", "{hello}");
    let words = lil_core::tools::backup_tools::STATE_UNREAD;
    assert_owner_words("a state database's failure", words);
    let root = fx.env.root().display().to_string();
    for (who, out) in [
        ("the app", app.tool("backup.status", json!({}), None)),
        ("an agent", agent.tool("backup.status", json!({}), None)),
    ] {
        assert_eq!(out["error"]["code"], "state.unavailable", "{who}: {out}");
        assert_eq!(out["error"]["message"], words, "{who}: {out}");
        let text = out.to_string();
        for leak in [
            root.as_str(),
            "backup_destinations",
            "no such table",
            "state.db",
        ] {
            assert!(!text.contains(leak), "{who}: {leak} in {out}");
        }
    }
    let lines: Vec<String> = logs
        .0
        .lock()
        .unwrap()
        .iter()
        .filter(|l| l.contains("a state database failed a backup or integrity tool"))
        .cloned()
        .collect();
    assert!(
        lines.iter().any(|l| l.contains("kind=\"io\"")),
        "{lines:#?}"
    );
    for line in &lines {
        assert!(!line.contains("no such table"), "{line}");
    }
    let sighting: Vec<String> = logs
        .0
        .lock()
        .unwrap()
        .iter()
        .filter(|l| {
            l.contains("the backup drive's last sighting can't be recorded") && l.contains(&dst)
        })
        .cloned()
        .collect();
    assert!(!sighting.is_empty(), "the sighting's line is logged");
    for line in &sighting {
        assert!(line.contains("kind=\"io\""), "{line}");
        for leak in [root.as_str(), "no such table", "backup_destinations"] {
            assert!(!line.contains(leak), "{leak} in {line}");
        }
    }
    drop(agent);
    drop(app);
    fx.stop();
}

/// A fault in `backup/sheet_shown` once it cleared the add's mark, before the add is decided:
/// the committed clear is the decision, so the add stands. The call ends with `core.bug` (no
/// refusal the panel reads as "not added"), the add's task reads the mark (absent) and lists
/// it, `backup/add_state` reads `stood`, and it is still listed after a restart.
#[test] // spec: OPS-050
fn a_fault_after_the_acknowledgements_clear_leaves_the_add_standing() {
    let mut fx = Fx::new();
    fx.fp.on(
        "backup.mark_cleared",
        Box::new(|| panic!("the test faults the acknowledgement once the mark is cleared")),
    );
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let added = add_approved(&mut app, &args, &next_key());
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let faulted = sheet_shown(&mut app, &added);
    assert_eq!(faulted["result"]["error"]["code"], "core.bug", "{faulted}");
    wait_until("the add stands", || add_state(&mut app, &id) == "stood");
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(
        listed["structured"]["destinations"][0]["id"],
        json!(id),
        "{listed}"
    );
    assert_eq!(
        listed["structured"]["destinations"][0]["checking"], false,
        "{listed}"
    );
    assert!(unseen_marks(&fx.env).is_empty());
    drop(app);
    fx.stop();
    fx.start();
    let mut app = fx.app();
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(
        listed["structured"]["destinations"][0]["id"],
        json!(id),
        "{listed}"
    );
    assert_eq!(
        listed["structured"]["destinations"][0]["checking"], false,
        "{listed}"
    );
    assert!(fx.store.get(&entry(&id)).unwrap().is_some());
    drop(app);
    fx.stop();
}

/// A clear that reports an error though it committed (`backup.mark_cleared` errs): the mark,
/// read back, is gone, so the acknowledgement answers `ok` and the add stands.
#[test] // spec: OPS-050
fn a_clear_that_errs_though_it_committed_answers_ok_and_the_add_stands() {
    let mut fx = Fx::new();
    fx.fp.on(
        "backup.mark_cleared",
        Box::new(|| Err(std::io::Error::other("the commit reported an error"))),
    );
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let added = add_approved(&mut app, &args, &next_key());
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    shown(&mut app, &added);
    wait_until("the add stands", || add_state(&mut app, &id) == "stood");
    assert!(unseen_marks(&fx.env).is_empty());
    assert!(!undone(&fx));
    drop(app);
    fx.stop();
}

/// The add flow up to an acknowledgement whose clear's outcome can't be read back (the mark
/// unreadable, `backup.mark_read` errs while `unreadable` is set): sent from the panel's
/// connection, which the core closes instead of answering. `committed`: the clear committed
/// (it reports an error all the same); else it never ran. The add's id.
fn ack_unread(fx: &Fx, app: &mut TestApp, unreadable: &Arc<AtomicBool>, committed: bool) -> String {
    let not_run = Arc::new(AtomicBool::new(!committed));
    erring_while(fx, "backup.unseen_clear", &not_run);
    let reported = Arc::new(AtomicBool::new(committed));
    erring_while(fx, "backup.mark_cleared", &reported);
    erring_while(fx, "backup.mark_read", unreadable);
    let mut panel = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(app, &mut panel, &args, &key);
    let added = panel.tool("backup.destination_add", args, Some(&key));
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap_or_else(|| panic!("{added}"))
        .to_string();
    panel.send_line(
        &json!({"jsonrpc": "2.0", "id": 9999, "method": "backup/sheet_shown",
            "params": {"destination": id}})
        .to_string(),
    );
    // No answer at all, so no code the panel could read as "not added".
    assert!(
        panel.wait_closed(Duration::from_secs(30)),
        "the connection closes"
    );
    not_run.store(false, Ordering::SeqCst);
    reported.store(false, Ordering::SeqCst);
    id
}

/// An acknowledgement whose mark can't be read back: nothing is removed (record, entry,
/// folders), the drive is left checking and `backup/add_state` reads `undoing` with no reason;
/// once the mark can be read, the retry decides it by the mark: present (the clear never ran),
/// it is undone; absent (the clear committed), it stands.
#[test] // spec: OPS-050
fn an_acknowledgement_whose_mark_cant_be_read_is_decided_by_the_retry() {
    for committed in [false, true] {
        let mut fx = Fx::new();
        fx.stop();
        fx.away_poll = Some(Duration::from_millis(50));
        fx.start();
        let mut app = fx.app();
        let unreadable = Arc::new(AtomicBool::new(true));
        let id = ack_unread(&fx, &mut app, &unreadable, committed);
        wait_until("the drive is left checking", || {
            checking(&mut app) == [id.clone()]
        });
        assert_eq!(add_state_read(&mut app, &id), ("undoing".to_string(), None));
        // Another app's acknowledgement is refused as for a settled add, its connection kept;
        // only the session that asked gets no answer.
        let other = app.method("backup/sheet_shown", json!({"destination": id}));
        assert_eq!(
            other["result"]["error"]["code"], "caller.not_allowed",
            "{other}"
        );
        assert_eq!(
            other["result"]["error"]["message"], SHEET_NOT_YOURS,
            "{other}"
        );
        assert_eq!(
            checking(&mut app),
            std::slice::from_ref(&id),
            "the connection is still served"
        );
        assert_eq!(
            lil_core::backup::records::load(&fx.env.env).unwrap().len(),
            1
        );
        assert!(fx.store.get(&entry(&id)).unwrap().is_some());
        assert!(fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir());
        unreadable.store(false, Ordering::SeqCst);
        if committed {
            fx.retry_until("the retry finds the add stood", || {
                add_state(&mut app, &id) == "stood"
            });
            assert!(checking(&mut app).is_empty());
            let listed = app.tool("backup.destinations", json!({}), None);
            assert_eq!(
                listed["structured"]["destinations"][0]["id"],
                json!(id),
                "{listed}"
            );
            assert!(fx.store.get(&entry(&id)).unwrap().is_some());
        } else {
            fx.retry_until("the retry undoes the add", || undone(&fx));
            assert!(fx.store.get(&entry(&id)).unwrap().is_none());
        }
        drop(app);
        fx.stop();
    }
}

/// A core that stops while an acknowledgement's outcome is unknown, the mark still there (the
/// clear never ran): the next start finishes undoing the add, as any drive left marked.
#[test] // spec: OPS-050
fn a_stop_while_an_acknowledgement_is_unknown_is_finished_by_the_next_start() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let unreadable = Arc::new(AtomicBool::new(true));
    let id = ack_unread(&fx, &mut app, &unreadable, false);
    wait_until("the drive is left checking", || {
        checking(&mut app) == [id.clone()]
    });
    drop(app);
    fx.stop();
    unreadable.store(false, Ordering::SeqCst);
    fx.start();
    wait_until("the next start finishes the undo", || undone(&fx));
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    fx.stop();
}

/// The password can't be saved and the record can't be forgotten either: nothing else is
/// removed, so no drive is listed without its repository. The add (a new password) keeps its
/// mark, stays hidden and is left checking; the retry finishes it once the record can be
/// removed, with no password entry and nothing in the repository.
#[test] // spec: OPS-050
fn a_failed_add_whose_record_stays_keeps_its_mark_till_the_retry() {
    let mut fx = Fx::new();
    fx.stop();
    fx.away_poll = Some(Duration::from_millis(50));
    fx.start();
    let mut app = fx.app();
    // The default workspace's open records its id in suite.toml, after the app has connected:
    // that write comes first, so the add's are the only ones counted below.
    wait_id_recorded(&fx);
    fx.store.refuse_set.store(true, Ordering::SeqCst);
    // The add's record is written; the write that would forget it fails.
    let (writes, failing) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicBool::new(true)),
    );
    {
        let (writes, failing) = (writes.clone(), failing.clone());
        fx.fp.on(
            "store.suite_toml",
            Box::new(move || {
                if failing.load(Ordering::SeqCst) && writes.fetch_add(1, Ordering::SeqCst) >= 1 {
                    Err(std::io::Error::other("the test fails the record's removal"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    let (added, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID}),
    );
    assert_eq!(added["error"]["code"], "store.io", "{added}");
    let records = lil_core::backup::records::load(&fx.env.env).unwrap();
    assert_eq!(records.len(), 1, "the record stays");
    let id = records[0].id.clone();
    assert_eq!(
        unseen_marks(&fx.env),
        std::slice::from_ref(&id),
        "the mark stays"
    );
    assert!(
        fx.drive.root.join(BACKUPS_FOLDER).join(REPO_ID).is_dir(),
        "the folders stay"
    );
    assert_eq!(
        checking(&mut app),
        std::slice::from_ref(&id),
        "hidden, left checking"
    );
    assert!(fx.store.get(&entry(&id)).unwrap().is_none());
    failing.store(false, Ordering::SeqCst);
    fx.store.refuse_set.store(false, Ordering::SeqCst);
    fx.retry_until("the retry finishes the undo", || undone(&fx));
    drop(app);
    fx.stop();
}

/// Waits until the default workspace's open has recorded its id in `suite.toml` (a write the
/// open makes once, after the app connected): a test that counts `suite.toml`'s writes starts
/// counting after it.
fn wait_id_recorded(fx: &Fx) {
    let id = fx.env.workspace_id(&fx.ws);
    wait_until("the workspace's open records its id", || {
        fx.env.env.read_suite_toml().is_ok_and(|t| t.contains(&id))
    });
}

/// The stand-in's `init` answers `repo_id` from now on (each add then makes its own folder).
fn init_as(fx: &Fx, repo_id: &str) {
    fx.drive.script(&[row(
        &["init"],
        &[json!({"message_type": "initialized", "id": repo_id, "repository": "x"}).to_string()],
        0,
    )]);
}

/// Removes the suite `state.db` and its side files, as `lil doctor` setting it aside leaves
/// the channel: the core starts with a fresh one.
#[allow(clippy::disallowed_methods)] // the test's own channel, its core stopped
fn fresh_suite_db(env: &TestEnv) {
    let db = env.env.suite_state_db();
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut name = db.clone().into_os_string();
        name.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(name));
    }
}

/// What `lil doctor`'s warning after a suite set-aside says (Appendix L "`lil doctor`'s backup
/// checks"), clause by clause: the marks went with the database, so an add whose sheet wasn't
/// known to be seen is listed as any other; a second drive takes the same password and shows
/// no sheet; removing one drive and adding it again shows none either; only once every drive
/// is removed does an add make a new password and show its sheet, and the old repository on
/// the drive stays as it was.
#[test] // spec: OPS-050, OPS-103
fn a_set_aside_suite_database_lists_an_undecided_add_and_only_removing_every_drive_gives_a_sheet() {
    let mut fx = Fx::new();
    let (first, _) = leave_unseen(&mut fx);
    fresh_suite_db(&fx.env);
    fx.start();
    let mut app = fx.app();
    let listed = app.tool("backup.destinations", json!({}), None);
    assert_eq!(
        listed["structured"]["destinations"][0]["id"],
        json!(first),
        "{listed}"
    );
    assert_eq!(
        listed["structured"]["destinations"][0]["checking"], false,
        "{listed}"
    );
    let old_password = fx.shared.secrets.get(&entry(&first)).unwrap().unwrap();
    let old_marker = fx
        .drive
        .root
        .join(BACKUPS_FOLDER)
        .join(REPO_ID)
        .join(MARKER_FILE);
    let old_marker_text = std::fs::read(&old_marker).unwrap();
    let add = |app: &mut TestApp, guid: &str| {
        let (added, _) = approved(
            app,
            "backup.destination_add",
            json!({"kind": "drive", "volume_guid": guid}),
        );
        assert_eq!(added["status"], "ok", "{added}");
        added["structured"].clone()
    };
    let remove = |app: &mut TestApp, id: &str| {
        let (removed, _) = approved(app, "backup.destination_remove", json!({"id": id}));
        assert_eq!(removed["structured"], json!({"id": id}), "{removed}");
    };
    // A second drive: the same password, no sheet.
    init_as(&fx, "bbbb2222");
    let second = add(&mut app, GUID2);
    assert_eq!(second["recovery_sheet"], Value::Null, "{second}");
    let second = second["destination"]["id"].as_str().unwrap().to_string();
    // Only the first removed and added again: still no sheet.
    remove(&mut app, &first);
    init_as(&fx, "cccc3333");
    let again = add(&mut app, GUID);
    assert_eq!(again["recovery_sheet"], Value::Null, "{again}");
    let again = again["destination"]["id"].as_str().unwrap().to_string();
    // Every drive removed: the next add makes a new password and shows its sheet.
    remove(&mut app, &again);
    remove(&mut app, &second);
    // The drive still holds the old repositories, which no destination names now: the panel
    // says it holds backups, and adding it anyway works.
    assert_eq!(candidate(&mut app, GUID)["has_backups"], true);
    init_as(&fx, "dddd4444");
    let fresh = add(&mut app, GUID);
    assert!(fresh["recovery_sheet"].is_object(), "{fresh}");
    let fresh_id = fresh["destination"]["id"].as_str().unwrap().to_string();
    shown(&mut app, &json!({"structured": fresh}));
    let new_password = fx.shared.secrets.get(&entry(&fresh_id)).unwrap().unwrap();
    assert_ne!(
        new_password.expose(),
        old_password.expose(),
        "a new password"
    );
    // The old repository is untouched.
    assert_eq!(std::fs::read(&old_marker).unwrap(), old_marker_text);
    drop(app);
    fx.stop();
}

/// The password can't be saved for an add that took the existing password, and its record
/// can't be forgotten either: its record and empty repository stay, listed, and the answer says
/// so and what to do; a run says to reconnect it, and `lil backup reconnect` offers it.
#[test] // spec: OPS-050, OPS-103
fn a_failed_add_of_a_second_drive_whose_record_stays_says_how_to_fix_it() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    add_drive(&mut app);
    // As above: the open's write of the workspace id comes before the counted ones.
    wait_id_recorded(&fx);
    fx.store.refuse_set.store(true, Ordering::SeqCst);
    // The second add's record is written; the write that would forget it fails.
    let writes = Arc::new(AtomicUsize::new(0));
    {
        let writes = writes.clone();
        fx.fp.on(
            "store.suite_toml",
            Box::new(move || {
                if writes.fetch_add(1, Ordering::SeqCst) >= 1 {
                    Err(std::io::Error::other("the test fails the record's removal"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    init_as(&fx, "bbbb2222");
    let (added, _) = approved(
        &mut app,
        "backup.destination_add",
        json!({"kind": "drive", "volume_guid": GUID2}),
    );
    assert_eq!(added["error"]["code"], "store.io", "{added}");
    let words = added["error"]["message"].as_str().unwrap().to_string();
    assert!(
        words.starts_with("The backup password can't be saved in Credential Manager: "),
        "{words}"
    );
    assert!(
        words.ends_with(
            ". RED is still listed, but its password isn't on this PC: run lil backup reconnect, \
             or remove RED in the Backups panel."
        ),
        "{words}"
    );
    assert_owner_words("the add's answer", &words);
    // Announced, so the panel shows the card its answer speaks of.
    let mut seen = Vec::new();
    let mut changed = Value::Null;
    while changed["destination"].is_null() {
        let next = next_change(&mut app, &mut seen);
        if lil_core::backup::records::load(&fx.env.env)
            .unwrap()
            .iter()
            .any(|r| next["destination"] == r.id.as_str() && r.volume_guid == GUID2)
        {
            changed = next;
        }
    }
    // Nothing removed: its record and its empty repository, listed as any other.
    let records = lil_core::backup::records::load(&fx.env.env).unwrap();
    assert_eq!(records.len(), 2, "{records:?}");
    let second = records
        .iter()
        .find(|r| r.volume_guid == GUID2)
        .unwrap()
        .id
        .clone();
    assert!(
        fx.drive
            .root2
            .join(BACKUPS_FOLDER)
            .join("bbbb2222")
            .is_dir()
    );
    assert!(checking(&mut app).is_empty());
    assert!(fx.store.get(&entry(&second)).unwrap().is_none());
    // A run of it says to reconnect it.
    let submitted = app.tool(
        "backup.run",
        json!({"destination": second}),
        Some(&next_key()),
    );
    let reconnect_words = lil_core::backup::run::wrong_password_message("RED");
    assert_eq!(submitted["status"], "ok", "{submitted}");
    let job = submitted["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    let waited = app.tool("job.wait", json!({"job_id": job, "timeout_s": 60}), None);
    let ended = &waited["structured"]["job"];
    assert_eq!(ended["status"], "failed", "{waited}");
    assert_eq!(ended["error"]["code"], "backup.wrong_password", "{waited}");
    assert_eq!(ended["error"]["message"], reconnect_words, "{waited}");
    // lil backup reconnect offers it.
    let mut cli = fx.cli();
    let found = reconnectable(&mut cli);
    assert_eq!(found["status"], "ok", "{found}");
    assert!(
        found["drives"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["volume_guid"] == GUID2),
        "{found}"
    );
    drop(cli);
    drop(app);
    fx.stop();
}

/// A fail point that errs while `flag` is set: what a test arms to fail or hold a step.
fn erring_while(fx: &Fx, name: &str, flag: &Arc<AtomicBool>) {
    let flag = flag.clone();
    fx.fp.on(
        name,
        Box::new(move || {
            if flag.load(Ordering::SeqCst) {
                Err(std::io::Error::other("the test holds or fails this step"))
            } else {
                Ok(())
            }
        }),
    );
}

/// The repository's root, for the files this test reads: the core's sources and the spec.
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

/// A file of the repository, as text.
#[allow(clippy::disallowed_methods)] // the repository's own sources and spec, read only
fn repo_text(relative: &str) -> String {
    std::fs::read_to_string(repo_root().join(relative)).unwrap()
}

/// Appendix L of the design spec: from its heading to the next appendix's.
fn appendix_l() -> String {
    let spec = repo_text("docs/superpowers/specs/2026-10-12-lilith-design.md");
    let start = spec
        .find("## Appendix L")
        .expect("the spec has an Appendix L");
    let rest = &spec[start..];
    let end = rest[3..]
        .find("\n## Appendix ")
        .map_or(rest.len(), |e| e + 3);
    rest[..end].to_string()
}

/// A function that builds a 6c error's message, and where its words come from: for each code it
/// gives, the functions and constants (in `files`) whose literals are that code's messages.
struct Builder {
    name: &'static str,
    files: &'static [&'static str],
    messages: &'static [(&'static str, &'static [&'static str])],
}

/// Every builder of a 6c error message that the job error sites and refusals call: each one's
/// literals are checked against its code's Appendix D row
/// ([`every_6c_message_builder_has_appendix_ds_words`]).
const MESSAGE_BUILDERS: &[Builder] = &[
    Builder {
        name: "missing_message",
        files: &["crates/lil-core/src/backup/run.rs"],
        messages: &[("backup.destination_missing", &["missing_message"])],
    },
    Builder {
        name: "wrong_password_message",
        files: &["crates/lil-core/src/backup/run.rs"],
        messages: &[("backup.wrong_password", &["wrong_password_message"])],
    },
    Builder {
        name: "busy",
        files: &[
            "crates/lil-core/src/backup/mod.rs",
            "crates/lil-core/src/backup/run.rs",
        ],
        messages: &[("backup.busy", &["busy_message"])],
    },
    Builder {
        name: "cancelled_error",
        files: &["crates/lil-core/src/jobs/runner.rs"],
        messages: &[("job.cancelled", &["cancelled_error"])],
    },
    Builder {
        name: "folder_refused",
        files: &["crates/lil-core/src/backup/restore.rs"],
        messages: &[
            ("backup.synced_folder", &["synced_message"]),
            ("store.disk_full", &["no_room_message"]),
            ("params.invalid", &["message"]),
        ],
    },
    Builder {
        name: "state_error",
        files: &["crates/lil-core/src/tools/backup_tools.rs"],
        messages: &[("state.unavailable", &["state_error"])],
    },
    // Its message is its caller's (a run's), checked where that is built: it has no words.
    Builder {
        name: "spec_of",
        files: &["crates/lil-core/src/tools/backup_tools.rs"],
        messages: &[],
    },
];

/// Each message builder's words are its code's: every literal of the functions and constants
/// that give a code's messages is a message Appendix D's row for that code quotes, placeholders
/// aside, wherever the row quotes any; one the row leaves to Appendix L (its words "in Appendix
/// L", "are Appendix L's") is quoted there. A builder with no words has no literal, so none is
/// left unchecked; every builder is defined where the table says.
#[test] // spec: OPS-087, OPS-103
fn every_6c_message_builder_has_appendix_ds_words() {
    let spec_l = appendix_l();
    let mut compared = 0;
    for b in MESSAGE_BUILDERS {
        let mut files: Vec<(String, String)> = b
            .files
            .iter()
            .map(|f| (f.to_string(), repo_text(f).replace("\r\n", "\n")))
            .collect();
        files.push((
            "crates/lil-core/src/tools/backup_tools.rs".into(),
            repo_text("crates/lil-core/src/tools/backup_tools.rs").replace("\r\n", "\n"),
        ));
        let own = fn_body(&files, b.name).unwrap_or_else(|| panic!("no fn {}", b.name));
        if b.messages.is_empty() {
            assert!(literals(&own).is_empty(), "{}: words to check", b.name);
            continue;
        }
        // Its own words too, not only its sources': each is a message of one of its codes (a
        // code whose row quotes none can't be compared, as below).
        for m in literals(&own)
            .iter()
            .filter(|m| lil_testkit::owner_words::is_words(m))
        {
            compared += 1;
            assert!(
                b.messages.iter().any(|(code, _)| {
                    let quoted = appendix_d_messages(code);
                    quoted.is_empty()
                        || quoted.iter().any(|q| placeheld(q) == placeheld(m))
                        || appendix_d_row(code).contains("Appendix L")
                            && spec_l
                                .split('"')
                                .skip(1)
                                .step_by(2)
                                .any(|q| placeheld(q) == placeheld(m))
                }),
                "{}: its own words {m:?} aren't a message Appendix D (or, where it defers, \
                 Appendix L) gives for {:?}",
                b.name,
                b.messages.iter().map(|(c, _)| *c).collect::<Vec<_>>()
            );
        }
        for (code, sources) in b.messages {
            let mut messages = Vec::new();
            for s in *sources {
                let body = fn_body(&files, s).unwrap_or_else(|| panic!("no fn {s}"));
                messages.extend(literals(&body));
                let (_, consts) = called(&body);
                messages.extend(consts.iter().filter_map(|c| const_value(&files, c)));
            }
            messages.retain(|m| lil_testkit::owner_words::is_words(m));
            assert!(!messages.is_empty(), "{}: no {code} message read", b.name);
            let quoted = appendix_d_messages(code);
            if quoted.is_empty() {
                continue;
            }
            let deferred = appendix_d_row(code).contains("Appendix L");
            for m in &messages {
                compared += 1;
                let in_d = quoted.iter().any(|q| placeheld(q) == placeheld(m));
                let in_l = deferred
                    && spec_l
                        .split('"')
                        .skip(1)
                        .step_by(2)
                        .any(|q| placeheld(q) == placeheld(m));
                assert!(
                    in_d || in_l,
                    "{}: {code}'s message {m:?} isn't one Appendix D gives ({quoted:?}){}",
                    b.name,
                    if deferred {
                        " or Appendix L quotes"
                    } else {
                        ""
                    }
                );
            }
        }
    }
    eprintln!("builder messages compared with Appendix D: {compared}");
    assert!(compared >= 5, "{compared} messages compared");
}

/// Appendix D's error table row for the code `code`, or "".
fn appendix_d_row(code: &str) -> String {
    let spec = repo_text("docs/superpowers/specs/2026-10-12-lilith-design.md");
    let row = format!("| `{code}` |");
    spec.lines()
        .find(|l| l.trim_start().starts_with(&row))
        .unwrap_or_default()
        .to_string()
}

/// The messages Appendix D's error table gives the code `code`: each quoted string of its row,
/// empty when the row quotes none.
fn appendix_d_messages(code: &str) -> Vec<String> {
    let spec = repo_text("docs/superpowers/specs/2026-10-12-lilith-design.md");
    let row = format!("| `{code}` |");
    let Some(line) = spec.lines().find(|l| l.trim_start().starts_with(&row)) else {
        return Vec::new();
    };
    line.split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_string)
        .collect()
}

/// The code string of the `lil_protocol::codes` constant `name` (`BACKUP_TOOL`).
fn code_of(name: &str) -> String {
    let codes = repo_text("crates/lil-protocol/src/codes.rs");
    let pat = format!("pub const {name}: CodeSpec =");
    let at = codes.find(&pat).unwrap_or_else(|| panic!("no code {name}")) + pat.len();
    literals(&codes[at..at + codes[at..].find(';').unwrap()])
        .first()
        .unwrap()
        .clone()
}

/// `text` with each placeholder, a format's `{…}` or the spec's `<…>`, made one mark, so a
/// message the code formats compares with the spec's.
fn placeheld(text: &str) -> String {
    let mut out = String::new();
    let mut close = None;
    for ch in text.chars() {
        match (close, ch) {
            (Some(c), _) if ch == c => close = None,
            (Some(_), _) => {}
            (None, '{') => (close, out) = (Some('}'), out + "\u{0}"),
            (None, '<') => (close, out) = (Some('>'), out + "\u{0}"),
            (None, _) => out.push(ch),
        }
    }
    out
}

/// The event kinds the core's backup and integrity code publishes, read from its sources: each
/// `.publish(` call there, by the kind its payload names, or `integrity_mismatch` for one built
/// by `mismatch_event`. A call whose kind can't be told is listed as `?` and fails the test.
fn published_kinds() -> Vec<String> {
    let mut files = vec![
        "crates/lil-core/src/tools/backup_tools.rs".to_string(),
        "crates/lil-core/src/tools/integrity_tools.rs".to_string(),
    ];
    #[allow(clippy::disallowed_methods)] // the repository's own sources, read only
    for entry in std::fs::read_dir(repo_root().join("crates/lil-core/src/backup")).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        files.push(format!("crates/lil-core/src/backup/{name}"));
    }
    let mut kinds = Vec::new();
    for file in files {
        let text = repo_text(&file);
        for (at, _) in text.match_indices(".publish(") {
            let call = &text[at..text[at..].find(");").map_or(text.len(), |e| at + e)];
            let kind = if let Some(k) = call.find("\"kind\": \"") {
                let rest = &call[k + 9..];
                rest[..rest.find('"').unwrap()].to_string()
            } else if call.contains("mismatch_event(") {
                "integrity_mismatch".to_string()
            } else {
                format!("? in {file}")
            };
            kinds.push(kind);
        }
    }
    kinds.sort();
    kinds
}

/// Whether `line` is one of Appendix L's status lines (APP-134) a `backup_changed` can carry,
/// with `<when>` and `<n>` filled in; each form is checked to be in `spec` as written.
fn is_status_line(line: &str, spec: &str) -> bool {
    let fixed = [
        "No backups yet: your work exists only on this disk",
        "Last backup failed: open the Backups panel to see why",
        "Backup drive not seen for 7 days",
        "Backing up…",
    ];
    for words in fixed {
        assert!(
            spec.contains(&format!("\"{words}")),
            "{words}: not in Appendix L"
        );
    }
    for form in [
        "\"Backed up <when>\"",
        "\"Backing up… <n>%\"",
        "\"Not backed up for <n> days\"",
    ] {
        assert!(spec.contains(form), "{form}: not in Appendix L");
    }
    let number = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    let when = |s: &str| {
        s == "just now"
            || ["minute", "hour", "day"].iter().any(|unit| {
                s == format!("1 {unit} ago")
                    || s.strip_suffix(&format!(" {unit}s ago")).is_some_and(number)
            })
    };
    fixed.contains(&line)
        || line.strip_prefix("Backed up ").is_some_and(when)
        || line
            .strip_prefix("Backing up… ")
            .and_then(|r| r.strip_suffix('%'))
            .is_some_and(number)
        || line
            .strip_prefix("Not backed up for ")
            .and_then(|r| r.strip_suffix(" days"))
            .is_some_and(number)
}

/// Every event plan 6c's core gives the owner carries owner text, in Appendix L's
/// words. The kinds are read from the code ([`published_kinds`]): `backup_changed` (an add, an
/// undo, a run's start, phases and end, a failed run, a remove) carries its status `line`, and
/// `integrity_mismatch` carries `integrity.mismatch`'s message, for each kind of finding. A
/// kind this test doesn't know fails it, so a new one gets its words checked here. The integrity
/// job's own words (its phases and the line of a job that gave way) are Appendix L's too. The
/// panels show no event's text: on each event they read `backup.status` or `integrity.status`
/// again, whose lines `tst_backups` and `tst_diagnostics` check.
#[test] // spec: APP-134, OPS-109, ARCH-032
fn every_owner_visible_backups_event_carries_its_words() {
    let spec = appendix_l();
    assert_eq!(
        published_kinds(),
        ["backup_changed", "integrity_mismatch"],
        "each kind needs its words checked here"
    );

    // `integrity_mismatch`, for each kind of finding.
    let quoted = "`integrity.mismatch`'s message is \"";
    let at = spec.find(quoted).expect("Appendix L gives the message") + quoted.len();
    let message = &spec[at..at + spec[at..].find('"').unwrap()];
    for kind in ["missing", "changed", "damaged", "database"] {
        let event = lil_core::tools::integrity_tools::mismatch_event(kind, "2026-12-21T10:00:00Z");
        assert_eq!(event["kind"], "integrity_mismatch", "{event}");
        assert_eq!(event["message"], message, "{event}");
        assert_owner_words("an integrity_mismatch event", message);
    }
    use lil_core::tools::integrity_tools::{CHECKING, STOPPED_FOR_BACKUP, WAITING};
    for words in [CHECKING, WAITING, STOPPED_FOR_BACKUP] {
        assert!(spec.contains(words), "{words}: not in Appendix L");
    }

    // `backup_changed`, from each thing that sends one: an undo at the start first.
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    let holding = Arc::new(AtomicBool::new(true));
    erring_while(&fx, "backup.before_unseen_pass", &holding);
    fx.start();
    let mut app = fx.app();
    let mut seen = Vec::new();
    holding.store(false, Ordering::SeqCst);
    let undone = next_change(&mut app, &mut seen);
    assert_eq!(undone["destination"], id.as_str(), "{undone}");
    fx.drive.script(&[]);
    let added = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(run_backup(&mut app)["status"], "succeeded");
    fx.drive.script(&[row(&["backup"], &[], 1)]);
    assert_eq!(run_backup(&mut app)["status"], "failed");
    let (removed, _) = approved(&mut app, "backup.destination_remove", json!({"id": added}));
    assert_eq!(removed["status"], "ok", "{removed}");
    // Every change those sent, each with the state it ends in.
    wait_until("the remove's change", || {
        while let Some(event) = app.next_event(Duration::from_millis(500)) {
            seen.push(event);
        }
        seen.iter().any(|e| {
            e["data"]["kind"] == "backup_changed"
                && e["data"]["state"] == "none"
                && e["data"]["destination"] == added.as_str()
        })
    });
    let changes: Vec<&Value> = seen
        .iter()
        .filter(|e| e["topic"] == "backups")
        .map(|e| &e["data"])
        .collect();
    let states: std::collections::BTreeSet<&str> =
        changes.iter().filter_map(|c| c["state"].as_str()).collect();
    assert_eq!(
        states,
        ["failed", "none", "ok", "running"].into_iter().collect(),
        "{changes:?}"
    );
    for change in &changes {
        assert_eq!(change["kind"], "backup_changed", "{change}");
        let line = change["line"].as_str().unwrap_or_default();
        assert!(!line.is_empty(), "no owner text: {change}");
        assert!(
            is_status_line(line, &spec),
            "not Appendix L's words: {change}"
        );
        assert_owner_words("a backup_changed line", line);
    }
    drop(app);
    fx.stop();
}

/// The `.rs` files under the repository folder `dir`, as repository paths, sorted.
fn rust_files(dir: &str) -> Vec<String> {
    let mut out = Vec::new();
    #[allow(clippy::disallowed_methods)] // the repository's own sources, read only
    for entry in std::fs::read_dir(repo_root().join(dir)).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            out.extend(rust_files(&format!("{dir}/{name}")));
        } else if name.ends_with(".rs") {
            out.push(format!("{dir}/{name}"));
        }
    }
    out.sort();
    out
}

/// Plan 6c's core sources: its two tool modules and the `backup` module.
fn six_c_sources() -> Vec<String> {
    let mut files = vec![
        "crates/lil-core/src/tools/backup_tools.rs".to_string(),
        "crates/lil-core/src/tools/integrity_tools.rs".to_string(),
    ];
    files.extend(rust_files("crates/lil-core/src/backup"));
    files.extend(rust_files("crates/lil-core/src/tools/backup_tools"));
    files
}

/// The end of the bracketed span that opens at `text[open]` (`(` or `{`), string and char
/// literals skipped: the index of its closing bracket.
fn span_end(text: &str, open: usize) -> usize {
    let b = text.as_bytes();
    let (up, down) = (b[open], if b[open] == b'(' { b')' } else { b'}' });
    let (mut depth, mut i) = (0usize, open);
    while i < b.len() {
        match b[i] {
            b'"' => {
                i += 1;
                while b[i] != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
            }
            b'\'' if b.get(i + 2) == Some(&b'\'') => i += 2,
            b'\'' if b.get(i + 1) == Some(&b'\\') => {
                i += 2;
                while b[i] != b'\'' {
                    i += 1;
                }
            }
            c if c == up => depth += 1,
            c if c == down => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
        i += 1;
    }
    panic!("an unclosed span at {open}")
}

/// The string literals of Rust `code`, as their text: escapes read, a `\` line continuation
/// joined. Those inside a `tracing::` macro (the log, never shown) are left out, and so are
/// those of a `core.bug` error, which names the tool for the bug's report.
fn literals(code: &str) -> Vec<String> {
    let mut code = code.to_string();
    while let Some(at) = code.find("tracing::") {
        let open = at + code[at..].find('(').unwrap();
        let end = span_end(&code, open);
        code.replace_range(at..=end, "");
    }
    while let Some(bug) = code.find("codes::CORE_BUG") {
        let at = code[..bug].rfind("ErrorBody::new(").unwrap();
        let end = span_end(&code, at + "ErrorBody::new".len());
        code.replace_range(at..=end, "");
    }
    let (b, mut out, mut i) = (code.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        if b[i] == b'\'' && b.get(i + 2) == Some(&b'\'') {
            i += 3;
            continue;
        }
        if b[i] != b'"' {
            i += 1;
            continue;
        }
        let mut lit = String::new();
        i += 1;
        while b[i] != b'"' {
            assert!(i + 1 < b.len(), "an unclosed literal in {code:?}");
            if b[i] == b'\\' {
                match b[i + 1] {
                    b'\n' | b'\r' => {
                        i += 1;
                        while b[i].is_ascii_whitespace() {
                            i += 1;
                        }
                        continue;
                    }
                    b'n' => lit.push('\n'),
                    other => lit.push(other as char),
                }
                i += 2;
            } else {
                let ch = code[i..].chars().next().unwrap();
                lit.push(ch);
                i += ch.len_utf8();
            }
        }
        out.push(lit);
        i += 1;
    }
    out
}

/// The body of the function `name` defined in one of `files`, or `None`.
fn fn_body(files: &[(String, String)], name: &str) -> Option<String> {
    for (_, text) in files {
        for pat in [format!("fn {name}("), format!("fn {name}<")] {
            if let Some(at) = text.find(&pat) {
                let open = at + text[at..].find('{')?;
                return Some(text[open..=span_end(text, open)].to_string());
            }
        }
    }
    None
}

/// The value of the string constant `name` in `files`.
fn const_value(files: &[(String, String)], name: &str) -> Option<String> {
    let pat = format!("const {name}: &str =");
    files.iter().find_map(|(_, text)| {
        let at = text.find(&pat)? + pat.len();
        let end = at + text[at..].find(";\n")?;
        let joined = literals(&text[at..end]).concat();
        Some(joined)
    })
}

/// The names `code` calls (`name(`, `.name(`, `path::name(`) and the constants it names.
fn called(code: &str) -> (Vec<String>, Vec<String>) {
    let (mut fns, mut consts) = (Vec::new(), Vec::new());
    let mut word = String::new();
    for ch in code.chars().chain([' ']) {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            word.push(ch);
            continue;
        }
        if !word.is_empty() && !word.starts_with(|c: char| c.is_ascii_digit()) {
            if ch == '(' || ch == '<' {
                fns.push(word.clone());
            } else if word.len() > 1 && word.chars().all(|c| c.is_ascii_uppercase() || c == '_') {
                consts.push(word.clone());
            }
        }
        word.clear();
    }
    (fns, consts)
}

/// Every string a job error built at `failure` may carry: its own literals, and those of the
/// functions that it and the lines before it (`site`, which make what it passes on) call, the
/// core's (`all`), then theirs in turn that 6c defines (`six_c`, three calls deep), and of the
/// constants they name. A call whose words are another tool's or the dispatcher's isn't
/// followed.
fn site_words(
    six_c: &[(String, String)],
    all: &[(String, String)],
    site: &str,
    failure: &str,
) -> Vec<String> {
    const NOT_FOLLOWED: &[&str] = &[
        "new",
        "map_err",
        "clone",
        "find",
        "iter",
        "into",
        "from",
        "unwrap_or_default",
        "unwrap_or_else",
        "unwrap_or",
        "as_str",
        "to_string",
        "format",
        "json",
        "Some",
        "Ok",
        "Err",
        "Final",
        "blocking",
        "await",
        "first",
        "all",
        "is_none",
        "spec_of",
        "lock",
        "set_phase",
    ];
    let mut words = literals(failure);
    let (mut todo, mut consts) = called(site);
    let mut seen: Vec<String> = Vec::new();
    for depth in 0..3 {
        let files = if depth == 0 { all } else { six_c };
        let mut next = Vec::new();
        for name in todo.drain(..) {
            if NOT_FOLLOWED.contains(&name.as_str()) || seen.contains(&name) {
                continue;
            }
            seen.push(name.clone());
            if let Some(body) = fn_body(files, &name) {
                words.extend(literals(&body));
                let (f, c) = called(&body);
                next.extend(f);
                consts.extend(c);
            }
        }
        todo = next;
    }
    for name in consts {
        if let Some(value) = const_value(all, &name) {
            words.push(value);
        }
    }
    words
}

/// Every job plan 6c's core runs shows the owner words: its kind, each phase it sets,
/// and each error it can end with, all read from the code, so a new one is checked here too.
/// Kinds and phase keys read through the one map the app and `lil` share
/// (`lil_protocol::words`), in Appendix L's words; a phase that is words already is Appendix
/// L's; each job error's words (from the failure, what it passes on, and the builders it calls)
/// name nothing internal, but `core.bug`'s, which names the tool for the bug's report. Every
/// job kind of the suite is listed on stderr, with those that have no words.
///
/// A site that names its code (`codes::…`) and its message (a literal, a constant, or
/// a 6c function it calls whose words are one literal), where Appendix D's row for that code
/// quotes messages, gives one of them, placeholders aside. Unchecked here: a site whose code
/// comes from a builder it calls (`busy`, `cancelled_error`, `folder_refused`, `state_error`)
/// or from what a run ended with (`spec_of`), and the runtime text in a message (restic's, an
/// io error's), which no spec can quote.
#[test] // spec: APP-114, APP-133, OPS-109
fn every_6c_job_kind_phase_and_error_has_owner_words() {
    let spec = appendix_l();
    let mut core = Vec::new();
    for file in rust_files("crates/lil-core/src") {
        let text = repo_text(&file).replace("\r\n", "\n");
        core.push((file, text));
    }
    let six_c: Vec<(String, String)> = core
        .iter()
        .filter(|(f, _)| six_c_sources().contains(f))
        .cloned()
        .collect();

    // The suite's job kinds: each handler's `fn kind`, and each `JobSpec`'s `kind`.
    let mut kinds: Vec<(String, bool)> = Vec::new();
    for (file, text) in &core {
        for pat in ["fn kind(&self) -> &'static str {", "JobSpec {"] {
            for (at, _) in text.match_indices(pat) {
                // A handler's kind: in an `impl JobHandler for`.
                let impl_line = text[..at].rfind("\nimpl").map_or("", |n| {
                    let rest = &text[n + 1..];
                    &rest[..rest.find('\n').unwrap_or(rest.len())]
                });
                if pat.starts_with("fn") && !impl_line.contains("JobHandler for") {
                    continue;
                }
                let rest = &text[at + pat.len()..];
                let expr = if pat.starts_with("fn") {
                    rest[..rest.find('}').unwrap()].trim().to_string()
                } else {
                    let Some(k) = rest[..rest.find('}').unwrap_or(rest.len())].find("kind:") else {
                        continue;
                    };
                    let after = &rest[k + 5..];
                    after[..after.find([',', '\n']).unwrap()].trim().to_string()
                };
                let kind = if let Some(lit) = literals(&expr).first() {
                    lit.clone()
                } else if let Some(value) = const_value(&[(file.clone(), text.clone())], &expr)
                    .or_else(|| const_value(&core, &expr))
                {
                    value
                } else {
                    continue; // not a job's kind (a match, or another trait's)
                };
                let is_six_c = six_c_sources().contains(file);
                if !kinds.iter().any(|(k, _)| *k == kind) {
                    kinds.push((kind, is_six_c));
                }
            }
        }
    }
    // And each `<NAME>_KIND` string constant (a kind the core submits by name).
    for (file, text) in &core {
        for (at, _) in text.match_indices("_KIND: &str = ") {
            let start = text[..at].rfind(' ').unwrap() + 1;
            let name = &text[start..at + 5];
            if let Some(kind) = const_value(&[(file.clone(), text.clone())], name)
                && !kinds.iter().any(|(k, _)| *k == kind)
            {
                kinds.push((kind, six_c_sources().contains(file)));
            }
        }
    }
    kinds.sort();
    let six_c_kinds: Vec<&str> = kinds.iter().filter(|k| k.1).map(|k| k.0.as_str()).collect();
    assert_eq!(
        six_c_kinds,
        ["backup.restore", "backup.run", "integrity.run"]
    );
    for (kind, is_six_c) in &kinds {
        let word = lil_protocol::words::job_kind_word(kind);
        eprintln!("job kind {kind}: {word:?}");
        if *is_six_c {
            let word = word.unwrap_or_else(|| panic!("{kind} has no words"));
            assert!(
                spec.contains(&format!("`{kind}` \"{word}\"")),
                "{kind} \"{word}\": not Appendix L's"
            );
            assert_owner_words("a job kind's words", word);
        } else if word.is_none() {
            eprintln!("job kind {kind}: not 6c's, and it has no words");
        }
    }

    // Each phase 6c's jobs set: a run's and a restore's are keys (each `Phase::as_str` gives,
    // and each `PHASE_*` constant), which must have words, Appendix L's; any other is words
    // already, a sentence Appendix L quotes.
    let mut phases = Vec::new();
    let mut keys = Vec::new();
    for (_, text) in &six_c {
        for pat in ["set_phase(", "set_phase_if_queued("] {
            for (at, _) in text.match_indices(pat) {
                if text[..at].ends_with("fn ") {
                    continue;
                }
                let open = at + pat.len() - 1;
                let args = &text[open + 1..span_end(text, open)];
                let arg = args.rsplit(',').next().unwrap().trim();
                if arg == "phase.as_str()" {
                    // A run's phase: each key `Phase::as_str` gives.
                    let (file, text) = six_c
                        .iter()
                        .find(|(_, t)| t.contains("\nimpl Phase {"))
                        .unwrap();
                    let from = text.find("\nimpl Phase {").unwrap();
                    let body = fn_body(&[(file.clone(), text[from..].to_string())], "as_str");
                    keys.extend(literals(&body.unwrap()));
                } else if let Some(value) = const_value(&six_c, arg) {
                    if arg.starts_with("PHASE_") {
                        keys.push(value);
                    } else {
                        phases.push(value);
                    }
                } else {
                    panic!("a phase this test can't read: {arg}");
                }
            }
        }
    }
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), 8, "{keys:?}");
    for key in &keys {
        let word = lil_protocol::words::job_phase_word(key)
            .unwrap_or_else(|| panic!("the phase {key} has no words"));
        assert!(
            spec.contains(&format!("`{key}` \"{word}\"")),
            "{key} \"{word}\": not Appendix L's"
        );
        assert_owner_words("a job phase's words", word);
    }
    phases.sort();
    phases.dedup();
    assert!(phases.len() >= 2, "{phases:?}");
    for phase in &phases {
        assert_eq!(
            lil_protocol::words::job_phase_word(phase),
            None,
            "{phase}: words already"
        );
        assert!(
            spec.contains(&format!("\"{phase}\"")),
            "{phase}: not quoted in Appendix L"
        );
        assert_owner_words("a job phase that is words", phase);
    }

    // Each error 6c's jobs can end with. Its builders are looked up in 6c's sources first, then
    // in the rest of the core (the runner's `cancelled_error`).
    let lookup: Vec<(String, String)> = six_c.iter().chain(core.iter()).cloned().collect();
    let mut sites = 0;
    let mut bugs = 0;
    let mut matched = Vec::new();
    for (file, text) in &six_c {
        for pat in [
            "JobFailure::Final",
            "JobFailure::Retryable",
            "JobFailure::Interrupted",
            "JobFailure::Unknown",
            "final_error(",
        ] {
            for (at, _) in text.match_indices(pat) {
                let line_start = text[..at].rfind('\n').map_or(0, |n| n + 1);
                let line = &text[line_start..at];
                if line.trim_start().starts_with("//") || line.trim_end().ends_with("fn") {
                    continue;
                }
                if text[at..].starts_with("JobFailure::Final(ErrorBody::new(spec, message") {
                    continue; // final_error's own body: its callers are the sites
                }
                sites += 1;
                // The failure's statement, and the fourteen lines before it, which make what it
                // passes on.
                let end = at + text[at..].find(";\n").unwrap_or(text.len() - at);
                // From a statement's end, so no literal is cut.
                let back = text[..line_start]
                    .match_indices('\n')
                    .rev()
                    .nth(14)
                    .map_or(0, |(n, _)| n);
                let before = ["{\n", ";\n", "}\n"]
                    .iter()
                    .filter_map(|m| text[back..line_start].find(m).map(|n| back + n + 2))
                    .min()
                    .unwrap_or(line_start);
                let site = &text[before..end];
                if text[at..end].contains("codes::CORE_BUG") {
                    bugs += 1;
                    continue;
                }
                let failure = &text[at..end];
                let (fns, consts) = called(failure);
                // Every 6c function the failure calls, whatever gives its code: one with more
                // than one literal builds messages, and is listed so they are checked
                // ([`every_6c_message_builder_has_appendix_ds_words`]).
                for f in &fns {
                    let Some(body) = fn_body(&six_c, f) else {
                        continue;
                    };
                    let count = literals(&body).len();
                    assert!(
                        count < 2 || MESSAGE_BUILDERS.iter().any(|b| b.name == f.as_str()),
                        "{file}: {f} has {count} literals; list it in MESSAGE_BUILDERS so they \
                         are checked"
                    );
                }
                for name in consts
                    .iter()
                    .filter(|c| failure.contains(&format!("codes::{c}")))
                {
                    let quoted = appendix_d_messages(&code_of(name));
                    if quoted.is_empty() {
                        continue;
                    }
                    let mut messages = literals(failure);
                    messages.extend(
                        consts
                            .iter()
                            .filter(|c| !failure.contains(&format!("codes::{c}")))
                            .filter_map(|c| const_value(&six_c, c)),
                    );
                    for f in &fns {
                        let Some(body) = fn_body(&six_c, f) else {
                            continue;
                        };
                        // More than one: a listed builder, checked on its own (above).
                        if let [one] = literals(&body).as_slice() {
                            messages.push(one.clone());
                        }
                    }
                    assert!(!messages.is_empty(), "{file}: no message read at {failure}");
                    matched.push(name.clone());
                    for message in &messages {
                        assert!(
                            quoted.iter().any(|q| placeheld(q) == placeheld(message)),
                            "{file}: {name}'s message {message:?} isn't one Appendix D gives: \
                             {quoted:?}"
                        );
                    }
                }
                let words = site_words(&six_c, &lookup, site, failure);
                assert!(
                    !words.is_empty(),
                    "{file}: a job error with no words: {site}"
                );
                for word in words
                    .iter()
                    .filter(|w| lil_testkit::owner_words::is_words(w))
                {
                    assert_owner_words(&format!("a job error's words in {file}"), word);
                }
            }
        }
    }
    eprintln!(
        "job error sites: {sites}, of which core.bug: {bugs}; matched to Appendix D: {matched:?}"
    );
    assert!(sites >= 20 && bugs == 3, "{sites} sites, {bugs} core.bug");
    assert!(
        !matched.is_empty(),
        "no job error was matched to Appendix D"
    );

    // One map: the Jobs panel, Home and `lil` all read lil-protocol's.
    let format = repo_text("crates/lil-qt/src/format.rs");
    assert!(format.contains("lil_protocol::words::job_kind_word(kind)"));
    assert!(format.contains("lil_protocol::words::job_phase_word(phase)"));
    let panel = repo_text("apps/lil-ui-kit/qml/panels/jobs/JobsPanel.qml");
    assert!(panel.contains("JobText.phaseWord(phase)"));
    let lil = repo_text("crates/lil-cli/src/user/backup.rs");
    assert!(lil.contains("lil_protocol::words::job_phase_word(phase)"));
}

/// Where the statement or argument that holds `text[at]` ends: its `;`, or the bracket that
/// closes the call or block it is in, string and char literals skipped.
fn statement_end(text: &str, at: usize) -> usize {
    let b = text.as_bytes();
    let (mut depth, mut i) = (0i32, at);
    while i < b.len() {
        match b[i] {
            b'"' => {
                i += 1;
                while b[i] != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
            }
            b'\'' if b.get(i + 2) == Some(&b'\'') => i += 2,
            b'(' | b'{' | b'[' => depth += 1,
            b')' | b'}' | b']' => {
                depth -= 1;
                if depth < 0 {
                    return i;
                }
            }
            b';' if depth == 0 => return i,
            _ => {}
        }
        i += 1;
    }
    b.len()
}

/// Every main line a `backup.tool` error can carry is a plain LILITH line, never
/// restic's text (which is only the error's `detail`, out of scope here). Each way a restic call
/// ends has its line ([`End`], every variant listed, so a new one fails to build here): owner
/// words, quoted in Appendix L, "Details below." after it only when it has a detail. And every
/// `backup.tool` error 6c's core builds is read from the sources: its words (the literals of the
/// statement, of the 6c functions it calls, two calls deep, and of the constants they name) are
/// owner words, each sentence one Appendix L quotes, placeholders aside.
#[test] // spec: OPS-076, OPS-087
fn every_backup_tool_line_is_plain_and_appendix_ls() {
    use lil_core::backup::restic::{End, Failure};
    use lil_core::backup::run::{DETAILS_BELOW, end_line, plain, tool_error, tool_message};
    let spec = appendix_l();
    let quoted = |line: &str| {
        spec.split('"')
            .skip(1)
            .step_by(2)
            .any(|q| placeheld(q) == placeheld(line))
    };
    let ends = [
        End::Fatal,
        End::Interrupted,
        End::Locked,
        End::TimedOut,
        End::DiskFull,
        End::Denied,
        End::Damaged,
        End::CantOpen,
        End::Exe(lil_core::backup::pin::MISSING),
        End::Exe(lil_core::backup::pin::LINKED),
        End::Exe(lil_core::backup::pin::MISMATCH),
        End::Exe(lil_core::backup::pin::UNREADABLE),
        End::NotStarted,
        End::Unexpected,
        End::Other,
    ];
    for end in ends {
        // Every variant: a new one must be added above.
        match end {
            End::Fatal
            | End::Interrupted
            | End::Locked
            | End::TimedOut
            | End::DiskFull
            | End::Denied
            | End::Damaged
            | End::CantOpen
            | End::Exe(_)
            | End::NotStarted
            | End::Unexpected
            | End::Other => {}
        }
        let line = end_line(end, "<label>");
        assert_owner_words("a backup tool line", &line);
        assert!(quoted(&line), "{line:?}: not quoted in Appendix L");
        assert_eq!(
            tool_message(&Failure::new(end, ""), "<label>"),
            line,
            "no detail, nothing below"
        );
        let with = tool_error(&Failure::new(end, "Fatal: it broke"), "<label>", "t");
        assert_eq!(with.message, format!("{line}{DETAILS_BELOW}"));
        assert_eq!(plain(&with.message), line);
        let detail = with.detail.expect("restic's text as the detail");
        assert_eq!(detail.text, "Fatal: it broke");
        assert!(detail.untrusted, "restic's text is untrusted (ARCH-060)");
    }
    assert!(spec.contains("Details below."));
    assert!(quoted("The backup tool stopped with an error."));

    // Every `backup.tool` error the sources build.
    let mut core = Vec::new();
    for file in rust_files("crates/lil-core/src") {
        let text = repo_text(&file).replace("\r\n", "\n");
        core.push((file, text));
    }
    let six_c: Vec<(String, String)> = core
        .iter()
        .filter(|(f, _)| six_c_sources().contains(f))
        .cloned()
        .collect();
    let mut sites = 0;
    for (file, text) in &six_c {
        for (at, _) in text.match_indices("codes::BACKUP_TOOL") {
            let line_start = text[..at].rfind('\n').map_or(0, |n| n + 1);
            let line = text[line_start..at].trim_start();
            if line.starts_with("//") || line.starts_with("use ") {
                continue;
            }
            sites += 1;
            let end = statement_end(text, at);
            let start = ["{\n", ";\n", "}\n", "=>"]
                .iter()
                .filter_map(|m| text[..line_start].rfind(m).map(|n| n + m.len()))
                .max()
                .unwrap_or(0);
            let site = &text[start..end];
            let mut words = literals(site);
            let (mut todo, mut consts) = called(site);
            let mut seen: Vec<String> = Vec::new();
            for _ in 0..2 {
                let mut next = Vec::new();
                for name in todo.drain(..) {
                    if name == "new" || seen.contains(&name) {
                        continue;
                    }
                    seen.push(name.clone());
                    if let Some(body) = fn_body(&six_c, &name) {
                        words.extend(literals(&body));
                        let (f, c) = called(&body);
                        next.extend(f);
                        consts.extend(c);
                    }
                }
                todo = next;
            }
            for name in consts.iter().filter(|c| *c != "BACKUP_TOOL") {
                if let Some(value) = const_value(&six_c, name) {
                    words.push(value);
                }
            }
            for word in words
                .iter()
                .filter(|w| lil_testkit::owner_words::is_words(w))
            {
                assert_owner_words(&format!("a backup tool line in {file}"), word);
                if word.trim() == DETAILS_BELOW.trim() || !word.ends_with('.') {
                    continue; // the suffix, or a log or a detail's own text
                }
                assert!(
                    quoted(word),
                    "{file}: {word:?} isn't a line Appendix L quotes: {site}"
                );
            }
        }
    }
    eprintln!("backup.tool sites: {sites}");
    assert!(sites >= 8, "{sites} sites");
}

/// The six warning lines of `backup.status`, each reached through the status a
/// destination's learned facts give, word for word as Appendix L writes them, its placeholders
/// filled.
#[test] // spec: APP-134
fn every_warning_status_line_is_appendix_ls() {
    use lil_core::backup::records::{LastRun, Learned, Record, RunOutcome, Step};
    use lil_core::backup::status::{Known, State, status};
    let spec = appendix_l();
    const NOW: i64 = 1_900_000_000;
    const DAY: i64 = 86_400;
    let known = |label: &str, ago: i64| Known {
        record: Record {
            id: "dst_aaaaaaaa".into(),
            label: label.into(),
            created: "2026-12-19T10:00:00Z".into(),
            repo_id: "5f1e".into(),
            volume_guid: "{aaaaaaaa-0000-0000-0000-000000000001}".into(),
            marker: "dst_aaaaaaaa".into(),
            path: "LILITH-Backups\\5f1e".into(),
        },
        learned: Learned {
            last_ok: Some(NOW - ago),
            last_seen: Some(NOW - ago),
            last_run: Some(LastRun {
                at: "2026-12-19T10:00:00Z".into(),
                outcome: RunOutcome::Ok,
                code: None,
                message: None,
                detail: None,
                failed_step: None,
                partial_count: 0,
                files_unread: Vec::new(),
            }),
            ..Learned::default()
        },
        seen: true,
        checking: false,
        workspace_ok: Some(NOW - ago),
    };
    let message = "Some backup data on Blue is damaged.";
    let mut check = known("Blue", DAY);
    check.learned.check_failed = true;
    check.learned.check_message = Some(message.into());
    let mut unseen = known("Blue", DAY);
    unseen.learned.last_seen = Some(NOW - 8 * DAY);
    unseen.seen = false;
    let old = known("Blue", 9 * DAY);
    let mut second = known("Blue", 3 * 3_600);
    // A stored message ends in "Details below." over its detail; a line embeds the plain line.
    second.learned.last_run = Some(LastRun {
        message: Some(format!("{message} Details below.")),
        detail: Some("Fatal: repository contains errors".into()),
        failed_step: Some(Step::SecondPass),
        ..check.learned.last_run.clone().unwrap()
    });
    let mut partial = known("Blue", DAY);
    partial.learned.last_run = Some(LastRun {
        outcome: RunOutcome::Partial,
        code: Some("backup.partial".into()),
        partial_count: 3,
        ..check.learned.last_run.clone().unwrap()
    });
    let mut pruned = known("Blue", DAY);
    pruned.learned.last_run = Some(LastRun {
        message: Some(format!("{message} Details below.")),
        detail: Some("Fatal: repository contains errors".into()),
        failed_step: Some(Step::Retention),
        ..check.learned.last_run.clone().unwrap()
    });
    for (k, form, filled) in [
        (
            check,
            "The last check of <label> found a problem: <the error's plain line>",
            format!("The last check of Blue found a problem: {message}"),
        ),
        (
            unseen,
            "Backup drive not seen for 7 days",
            "Backup drive not seen for 7 days".to_string(),
        ),
        (
            old,
            "Not backed up for <n> days",
            "Not backed up for 9 days".to_string(),
        ),
        (
            second,
            "Backed up <when>, but the second pass didn't finish: <the error's plain line>",
            format!("Backed up 3 hours ago, but the second pass didn't finish: {message}"),
        ),
        (
            partial,
            "Partial backup: <n> files could not be read",
            "Partial backup: 3 files could not be read".to_string(),
        ),
        (
            pruned,
            "Old backups on <label> couldn't be removed: <the error's plain line>",
            format!("Old backups on Blue couldn't be removed: {message}"),
        ),
    ] {
        assert!(
            spec.contains(&format!("\"{form}\"")),
            "{form}: not in Appendix L"
        );
        let s = status(std::slice::from_ref(&k), None, NOW, false);
        assert_eq!(
            (s.state, s.line.as_str()),
            (State::Warning, filled.as_str()),
            "{form}"
        );
        assert_owner_words("a warning status line", &s.line);
    }
}

/// Holds every replay whose tool has a `replay` hook at `tools.before_replay_hook` while the
/// first flag is set; the second says one got there.
fn hold_replays(fx: &Fx) -> (Arc<AtomicBool>, Arc<AtomicBool>) {
    let holding = Arc::new(AtomicBool::new(true));
    let reached = Arc::new(AtomicBool::new(false));
    {
        let (holding, reached) = (holding.clone(), reached.clone());
        fx.fp.on(
            "tools.before_replay_hook",
            Box::new(move || {
                reached.store(true, Ordering::SeqCst);
                if holding.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test holds the replay"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    (holding, reached)
}

/// Sends a retry of the add with `key` from `cli` on its own thread: its answer, and `cli`.
fn retry_on_a_thread(cli: RawPipe, key: &str) -> std::thread::JoinHandle<(RawPipe, Value)> {
    let (mut cli, key) = (cli, key.to_string());
    std::thread::spawn(move || {
        let args = json!({"kind": "drive", "volume_guid": GUID});
        let answer = cli.tool("backup.destination_add", args, Some(&key));
        (cli, answer)
    })
}

/// A retry that read its add's stored `ok` while the key was held,
/// and is asked about only once the key is released, the add undone and the same drive added
/// again under a new id (the fail point `tools.before_replay_hook` holds it meanwhile), is
/// refused by what the `ok` says: its destination has no record now, so that add didn't stay.
/// No guard is left by then, so only that check refuses it.
#[test] // spec: OPS-050
fn an_undone_adds_replay_after_a_re_add_is_refused_by_content() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen(&mut fx);
    let fails = Arc::new(AtomicBool::new(true));
    erring_while(&fx, "backup.key_release", &fails);
    let (holding, reached) = hold_replays(&fx);
    fx.left_retry = Some(Duration::from_millis(300));
    fx.start();
    let mut cli = fx.panel();
    let wrote = cli.tool("test.write", json!({"label": "w"}), Some(&next_key()));
    assert_eq!(wrote["status"], "ok", "{wrote}");
    wait_until("its drive is done with", || {
        unseen_removed(&fx.env) == [(id.clone(), true)]
    });
    let retry = retry_on_a_thread(cli, &key);
    wait_until("the retry read its stored ok", || {
        reached.load(Ordering::SeqCst)
    });
    fails.store(false, Ordering::SeqCst);
    // The key goes first, then the record of its release drops the mark: wait for both.
    wait_until("the retry released the key and dropped the mark", || {
        key_rows(&fx.env, &key) == 0 && unseen_marks(&fx.env).is_empty()
    });
    // The same drive, added again: a new id.
    fx.drive.script(&[]);
    let mut app = fx.app();
    let again = add_drive(&mut app);
    assert_ne!(again["destination"]["id"], id, "{again}");
    holding.store(false, Ordering::SeqCst);
    let (cli, answer) = retry.join().unwrap();
    assert_eq!(answer["error"]["code"], "state.unavailable", "{answer}");
    let message = answer["error"]["message"].as_str().unwrap();
    assert_eq!(
        message,
        "That add of BLUE didn't stay. Check the Backups panel, and add it again if it isn't \
         listed."
    );
    assert_owner_words("the replay of an add that didn't stay", message);
    drop(cli);
    drop(app);
    fx.stop();
}

/// A retry that read its add's stored `ok` while the key was held, and is asked
/// about once the key is released while the drive is still left (hidden, its record still
/// there: its backups can't be read), is refused in the still-checking words for that drive,
/// never answered with the `ok`.
#[test] // spec: OPS-050
fn a_replay_of_a_hidden_drives_add_gets_the_still_checking_words() {
    let mut fx = Fx::new();
    let (_, key) = leave_unseen(&mut fx);
    fx.drive.script(&[row(&["snapshots"], &[], 1)]);
    let fails = Arc::new(AtomicBool::new(true));
    erring_while(&fx, "backup.key_release", &fails);
    let (holding, reached) = hold_replays(&fx);
    fx.left_retry = Some(Duration::from_millis(300));
    fx.start();
    let mut app = fx.app();
    wait_until("the read has failed", || {
        add_refused(&mut app, GUID) == FAILED_BLUE
    });
    let cli = fx.panel();
    let retry = retry_on_a_thread(cli, &key);
    wait_until("the retry read its stored ok", || {
        reached.load(Ordering::SeqCst)
    });
    fails.store(false, Ordering::SeqCst);
    wait_until("the retry released the key", || {
        key_rows(&fx.env, &key) == 0
    });
    holding.store(false, Ordering::SeqCst);
    let (cli, answer) = retry.join().unwrap();
    assert_eq!(
        answer["error"]["code"], "backup.destination_missing",
        "{answer}"
    );
    let message = answer["error"]["message"].as_str().unwrap();
    assert!(
        [FAILED_BLUE, CHECKING_BLUE].contains(&message),
        "the still-checking words: {answer}"
    );
    drop(cli);
    drop(app);
    fx.stop();
}

/// A retry that read a live add's stored `ok` (held at `tools.before_replay_hook`) while its
/// sheet was still awaited, asked about once the add is undone with its record gone but its
/// entry kept (hidden, its mark left for the retry): refused by what the `ok` says, the add's
/// own label, "didn't stay". The undo waits for the retry to reach the hold.
#[test] // spec: OPS-050
fn a_replay_read_before_a_live_undo_is_refused_as_an_add_that_didnt_stay() {
    let mut fx = Fx::new();
    fx.stop();
    fx.sheet_ack_within = Some(Duration::from_millis(300));
    let (holding, reached) = hold_replays(&fx);
    {
        let reached = reached.clone();
        fx.fp.on(
            "backup.before_unseen_undo",
            Box::new(move || {
                tokio::task::block_in_place(|| {
                    while !reached.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                });
                Ok(())
            }),
        );
    }
    // However the test ends, the holds let go, so a failure never leaves the core held.
    let _let_go = LetGo {
        set: vec![reached.clone()],
        clear: vec![holding.clone()],
    };
    fx.start();
    let mut app = fx.app();
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut cli, &args, &key);
    let added = cli.tool("backup.destination_add", args, Some(&key));
    assert!(added["structured"]["recovery_sheet"].is_object(), "{added}");
    let id = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    fx.store.refuse_remove.store(true, Ordering::SeqCst);
    let retry = retry_on_a_thread(fx.panel(), &key);
    wait_until("the retry read its stored ok", || {
        reached.load(Ordering::SeqCst)
    });
    wait_until("the add is undone, its entry kept", || {
        lil_core::backup::records::load(&fx.env.env)
            .unwrap()
            .is_empty()
            && add_state_read(&mut app, &id) == ("undone".to_string(), None)
    });
    assert_eq!(
        unseen_marks(&fx.env),
        std::slice::from_ref(&id),
        "its mark is left"
    );
    holding.store(false, Ordering::SeqCst);
    let (retried, answer) = retry.join().unwrap();
    assert_eq!(answer["error"]["code"], "state.unavailable", "{answer}");
    let message = answer["error"]["message"].as_str().unwrap();
    assert_eq!(
        message,
        "That add of BLUE didn't stay. Check the Backups panel, and add it again if it isn't \
         listed."
    );
    assert!(!message.contains("Backup drive"));
    fx.store.refuse_remove.store(false, Ordering::SeqCst);
    drop(retried);
    drop(cli);
    drop(app);
    fx.stop();
}

/// A retry asked about while its drive is still checked (its backups unreadable, hidden),
/// held between `refuse_gone`'s read of the hidden drives and its check by name
/// (`backup.before_gone_check`), while the left drives' retry (held at its fail point till
/// then) keeps the drive: the check by name finds nothing left, reads the hidden drives again,
/// and the kept add's stored `ok` is its answer, never "can't tell yet".
#[test] // spec: OPS-050
fn a_replay_while_its_drive_is_kept_gets_the_stored_ok() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen(&mut fx);
    fx.drive.script(&[row(&["snapshots"], &[], 1)]);
    let fails = Arc::new(AtomicBool::new(true));
    erring_while(&fx, "backup.key_release", &fails);
    let (holding, reached) = hold_replays(&fx);
    let (gate, gated) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    let (gone, gone_held, gone_release) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    {
        let (gate, gated, gone_held) = (gate.clone(), gated.clone(), gone_held.clone());
        fx.fp.on(
            "backup.before_left_retry",
            Box::new(move || {
                if gate.load(Ordering::SeqCst) {
                    gated.store(true, Ordering::SeqCst);
                    tokio::task::block_in_place(|| {
                        while !gone_held.load(Ordering::SeqCst) {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                    });
                }
                Ok(())
            }),
        );
    }
    {
        let (gone, gone_held, gone_release) =
            (gone.clone(), gone_held.clone(), gone_release.clone());
        fx.fp.on(
            "backup.before_gone_check",
            Box::new(move || {
                if gone.load(Ordering::SeqCst) {
                    gone_held.store(true, Ordering::SeqCst);
                    tokio::task::block_in_place(|| {
                        while !gone_release.load(Ordering::SeqCst) {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                    });
                }
                Ok(())
            }),
        );
    }
    // However the test ends, the holds let go, so a failure never leaves the core held.
    let _let_go = LetGo {
        set: vec![reached.clone(), gone_held.clone(), gone_release.clone()],
        clear: vec![holding.clone()],
    };
    // The replay is let go only once its key is released and no longer held, by whichever path
    // released it: a retry round (`Backups::decide_left`, on `Release::Done`) or the workspace's
    // key retry (`Backups::release_pending`). Each drops the held key after it records the key
    // released, then hits `backup.key_unheld`. Else the replay would be refused as a held key's,
    // never reaching the check by content this test is about.
    let unheld = Arc::new(AtomicBool::new(false));
    {
        let unheld = unheld.clone();
        fx.fp.on(
            "backup.key_unheld",
            Box::new(move || {
                unheld.store(true, Ordering::SeqCst);
                Ok(())
            }),
        );
    }
    fx.left_retry = Some(Duration::from_millis(300));
    fx.start();
    let mut app = fx.app();
    wait_until("the read has failed", || {
        add_refused(&mut app, GUID) == FAILED_BLUE
    });
    let retry = retry_on_a_thread(fx.panel(), &key);
    wait_until("the retry read its stored ok", || {
        reached.load(Ordering::SeqCst)
    });
    fails.store(false, Ordering::SeqCst);
    wait_until("the key is released and no longer held", || {
        unheld.load(Ordering::SeqCst) && unseen_released(&fx.env) == [(id.clone(), true)]
    });
    // A retry round waits, with the lock, till the replay is held; then it keeps the drive.
    gate.store(true, Ordering::SeqCst);
    fx.retry_until("a retry round waits at its fail point", || {
        gated.load(Ordering::SeqCst)
    });
    put_snapshot_file(&fx.drive);
    gone.store(true, Ordering::SeqCst);
    holding.store(false, Ordering::SeqCst);
    wait_until("the round keeps the drive", || {
        unseen_marks(&fx.env).is_empty() && checking(&mut app).is_empty()
    });
    gone_release.store(true, Ordering::SeqCst);
    let (cli, answer) = retry.join().unwrap();
    assert_eq!(answer["status"], "ok", "{answer}");
    assert_eq!(answer["structured"]["destination"]["id"], id, "{answer}");
    drop(cli);
    drop(app);
    fx.stop();
}

/// A retry with the key of an add left as a core that stopped right after it would leave it
/// (its undo skipped by `backup.before_unseen_undo`: hidden, marked, its record there, never
/// checked by this core): nothing can tell yet whether it was added, and the refusal says so.
#[test] // spec: OPS-050
fn a_replay_of_an_add_left_unchecked_cant_be_told_yet() {
    let mut fx = Fx::new();
    let ws = fx.ws.clone();
    let (id, key) = leave_unseen_running(&mut fx, Some(&ws));
    let (holding, reached) = hold_replays(&fx);
    let retry = retry_on_a_thread(fx.panel(), &key);
    wait_until("the retry read its stored ok", || {
        reached.load(Ordering::SeqCst)
    });
    holding.store(false, Ordering::SeqCst);
    let (cli, answer) = retry.join().unwrap();
    assert_eq!(answer["error"]["code"], "state.unavailable", "{answer}");
    assert_eq!(
        answer["error"]["message"],
        "LILITH can't tell yet whether that backup drive was added. Check the Backups panel \
         before you add it again.",
        "{answer}"
    );
    assert_eq!(
        lil_core::backup::records::load(&fx.env.env).unwrap()[0].id,
        id
    );
    drop(cli);
    fx.stop();
}

/// An ask to add drive B never waits for the destinations' lock over a mark whose record is
/// gone on drive A: here a retry round holds the lock (at `backup.before_left_retry`) while the
/// ask runs on its own thread, and it is answered.
#[test] // spec: OPS-050
fn an_ask_for_another_drive_never_waits_for_a_remnants_lock() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.store.refuse_remove.store(true, Ordering::SeqCst);
    let (gate, gated) = (
        Arc::new(AtomicBool::new(false)),
        Arc::new(AtomicBool::new(false)),
    );
    {
        let (gate, gated) = (gate.clone(), gated.clone());
        fx.fp.on(
            "backup.before_left_retry",
            Box::new(move || {
                if gate.load(Ordering::SeqCst) {
                    gated.store(true, Ordering::SeqCst);
                    tokio::task::block_in_place(|| {
                        while gate.load(Ordering::SeqCst) {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                    });
                }
                Ok(())
            }),
        );
    }
    fx.left_retry = Some(Duration::from_millis(300));
    fx.start();
    wait_until("its record is removed, its entry kept", || {
        lil_core::backup::records::load(&fx.env.env)
            .unwrap()
            .is_empty()
    });
    assert_eq!(unseen_marks(&fx.env), std::slice::from_ref(&id));
    gate.store(true, Ordering::SeqCst);
    // Lets the round go however the test ends, so a failure here never leaves the core held.
    let _let_go = ClearOnDrop(gate.clone());
    fx.retry_until("a retry round holds the lock", || {
        gated.load(Ordering::SeqCst)
    });
    let mut asker = fx.app();
    let asked = Arc::new(Mutex::new(None));
    let ask = {
        let asked = asked.clone();
        std::thread::spawn(move || {
            let answer = asker.tool(
                "backup.destination_add",
                json!({"kind": "drive", "volume_guid": GUID2}),
                Some(&next_key()),
            );
            *asked.lock().unwrap() = Some(answer);
            asker
        })
    };
    wait_until("the ask is answered while the lock is held", || {
        asked.lock().unwrap().is_some()
    });
    let answer = asked.lock().unwrap().take().unwrap();
    assert_eq!(answer["status"], "pending_confirmation", "{answer}");
    gate.store(false, Ordering::SeqCst);
    drop(ask.join().unwrap());
    fx.store.refuse_remove.store(false, Ordering::SeqCst);
    fx.stop();
}

/// When dropped, a panic's unwinding included, sets each flag of `set` and clears each of
/// `clear`: the release flags of a test's holds, so a failure never leaves the core held.
struct LetGo {
    set: Vec<Arc<AtomicBool>>,
    clear: Vec<Arc<AtomicBool>>,
}

impl Drop for LetGo {
    fn drop(&mut self) {
        for flag in &self.set {
            flag.store(true, Ordering::SeqCst);
        }
        for flag in &self.clear {
            flag.store(false, Ordering::SeqCst);
        }
    }
}

/// Clears its flag when dropped, a panic's unwinding included.
struct ClearOnDrop(Arc<AtomicBool>);

impl Drop for ClearOnDrop {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// A key its workspace's open couldn't release is held, then the start's pass
/// keeps the drive (its repository holds a backup): the kept add's stored `ok` is right, so a
/// retry with its key gets it, the held entry dropped.
#[test] // spec: OPS-050
fn a_held_key_whose_drive_is_kept_replays_its_stored_ok() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen(&mut fx);
    let one = json!([{"id": "aaaa1111", "time": "2026-12-01T10:00:00Z", "tags": ["manual"]}]);
    fx.drive
        .script(&[row(&["snapshots"], &[one.to_string()], 0)]);
    let fails = Arc::new(AtomicBool::new(true));
    erring_while(&fx, "backup.key_release", &fails);
    let holding = Arc::new(AtomicBool::new(true));
    erring_while(&fx, "backup.before_unseen_pass", &holding);
    fx.start();
    let mut cli = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    // The open of `w` couldn't release the key: it is held, and its replay refused in the
    // words for its drive still being checked.
    let refused = cli.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(refused["status"], "error", "{refused}");
    holding.store(false, Ordering::SeqCst);
    wait_unmarked(&fx.env);
    let replay = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(replay["status"], "ok", "{replay}");
    assert_eq!(replay["structured"]["destination"]["id"], id, "{replay}");
    assert_eq!(key_rows(&fx.env, &key), 1, "the kept add's key stays");
    drop(cli);
    fx.stop();
}

/// A read-write open whose release of a pending key fails (the fail point
/// `backup.key_release`) opens as usual: the workspace stays writable for other calls, a retry
/// with that key is refused in the words for an undone add's key that can't be released, and
/// the retry every `Setup::left_retry` releases it, so the same key then runs as a new call.
#[test] // spec: OPS-050
fn a_pending_key_that_cant_be_released_is_refused_till_a_retry_releases_it() {
    let mut fx = Fx::new();
    let (id, key) = leave_unseen(&mut fx);
    let fails = Arc::new(AtomicBool::new(true));
    let tried = fx.count("backup.key_release");
    {
        let fails = fails.clone();
        fx.fp.on(
            "backup.key_release",
            Box::new(move || {
                if fails.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test fails the release"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    // The start's pass and the workspace's open run side by side: the pass waits till the
    // open has tried the key, so the key is held while the add's record still gives its label.
    let pass_held = Arc::new(AtomicBool::new(true));
    erring_while(&fx, "backup.before_unseen_pass", &pass_held);
    fx.left_retry = Some(Duration::from_millis(300));
    fx.start();
    let mut cli = fx.panel();
    wait_until("the open tries the key", || {
        tried.load(Ordering::SeqCst) > 0
    });
    pass_held.store(false, Ordering::SeqCst);
    let wrote = cli.tool("test.write", json!({"label": "w"}), Some(&next_key()));
    assert_eq!(
        wrote["status"], "ok",
        "the workspace stays writable: {wrote}"
    );
    wait_until("its drive is done with", || {
        unseen_removed(&fx.env) == [(id.clone(), true)]
    });
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let retry = cli.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(retry["error"]["code"], "state.unavailable", "{retry}");
    let message = retry["error"]["message"].as_str().unwrap();
    assert_eq!(
        message,
        "Nothing was added. Add BLUE as a backup drive again."
    );
    assert_owner_words(
        "the retry of a key its workspace's open couldn't release",
        message,
    );
    assert_eq!(key_rows(&fx.env, &key), 1);
    fails.store(false, Ordering::SeqCst);
    wait_unmarked(&fx.env);
    assert_eq!(key_rows(&fx.env, &key), 0);
    // An app to ask, so the new call stops at its confirmation.
    let app = fx.app();
    let again = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(
        again["status"], "pending_confirmation",
        "a new call: {again}"
    );
    drop(cli);
    drop(app);
    fx.stop();
}

/// A read-write open that can't read the new drives' marks at all (the fail point
/// `backup.unseen_read`) opens as usual: a write goes through and another tool's retry is
/// replayed as usual, but a retry of a stored `backup.destination_add` is refused in its own
/// words. Once the marks can be read, the retry every `Setup::left_retry` releases the key and
/// lifts the refusal: the same key then runs as a new call.
#[test] // spec: OPS-050
fn while_the_marks_are_unreadable_an_adds_replay_is_refused() {
    let mut fx = Fx::new();
    let (_, key) = leave_unseen(&mut fx);
    let fails = Arc::new(AtomicBool::new(true));
    {
        let fails = fails.clone();
        fx.fp.on(
            "backup.unseen_read",
            Box::new(move || {
                if fails.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test fails the read"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    fx.left_retry = Some(Duration::from_millis(300));
    fx.start();
    let mut cli = fx.panel();
    let write_key = next_key();
    let wrote = cli.tool("test.write", json!({"label": "w"}), Some(&write_key));
    assert_eq!(
        wrote["status"], "ok",
        "the workspace stays writable: {wrote}"
    );
    let again = cli.tool("test.write", json!({"label": "w"}), Some(&write_key));
    assert_eq!(again, wrote, "another tool's retry is replayed");
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let retry = cli.tool("backup.destination_add", args.clone(), Some(&key));
    assert_eq!(retry["error"]["code"], "state.unavailable", "{retry}");
    let message = retry["error"]["message"].as_str().unwrap();
    assert_eq!(
        message,
        "LILITH can't tell yet whether that backup drive was added. Check the Backups panel \
         before you add it again."
    );
    assert_owner_words(
        "the retry of an add while the marks are unreadable",
        message,
    );
    assert_eq!(key_rows(&fx.env, &key), 1);
    fails.store(false, Ordering::SeqCst);
    wait_until("the retry releases the key", || {
        key_rows(&fx.env, &key) == 0
    });
    // A new call: this start couldn't read the marks, so its add is refused at its ask.
    let again = cli.tool("backup.destination_add", args, Some(&key));
    assert_eq!(
        again["error"]["message"],
        "LILITH couldn't read which backup drives it is still checking. Start LILITH again \
         before adding a drive.",
        "{again}"
    );
    drop(cli);
    fx.stop();
}

/// A key left pending (its add undone in `w` while `w2` is the default) stays pending
/// across a restart with `w2` still the default: the next start neither drops the mark nor
/// touches `w`'s `state.db`. Made the default again, `w`'s open by a call releases it, and that
/// call runs as a new one.
#[test] // spec: OPS-050
fn a_pending_key_stays_pending_across_a_restart_till_its_workspace_opens() {
    let logs = captured();
    let mut fx = Fx::new();
    let (id, key) = leave_unseen(&mut fx);
    let other = fx.env.make_workspace("w2");
    fx.env.register_workspace(&other, true);
    fx.start();
    let mut app = fx.app_in(&other);
    wait_until("the add is undone", || {
        add_state_read(&mut app, &id) == ("undone".to_string(), None)
    });
    // The mark is flagged once the folders are gone too.
    wait_until("its drive is done with", || {
        unseen_removed(&fx.env) == [(id.clone(), true)]
    });
    drop(app);
    fx.stop();
    assert_eq!(unseen_released(&fx.env), [(id.clone(), false)]);
    let before = logs.0.lock().unwrap().len();
    fx.start();
    wait_until("the start's pass keeps the mark", || {
        logs.0.lock().unwrap()[before..]
            .iter()
            .any(|l| l.contains("keeps its mark till its add's key is released") && l.contains(&id))
    });
    assert_eq!(unseen_released(&fx.env), [(id.clone(), false)]);
    assert_eq!(unseen_removed(&fx.env), [(id.clone(), true)]);
    assert_eq!(key_rows(&fx.env, &key), 1);
    let mut app = fx.app_in(&other);
    assert_eq!(add_state_read(&mut app, &id), ("undone".to_string(), None));
    drop(app);
    fx.env.register_workspace(&fx.ws, true);
    let mut app = fx.app();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let again = app.tool("backup.destination_add", args, Some(&key));
    assert_eq!(
        again["status"], "pending_confirmation",
        "a new call: {again}"
    );
    assert!(unseen_marks(&fx.env).is_empty());
    drop(app);
    fx.stop();
}

// ---------------------------------------------------------------------------------------------
// lil backup reconnect: backup/reconnectable and backup/reconnect.
// ---------------------------------------------------------------------------------------------

/// A repository folder with its marker under `root`, as another PC's LILITH left it.
fn put_repository(root: &Path, repo_id: &str, made: &str) {
    write_file(
        &root.join(BACKUPS_FOLDER).join(repo_id).join(MARKER_FILE),
        json!({"id": "dst_9999eeee", "repo_id": repo_id, "created": made})
            .to_string()
            .as_bytes(),
    );
}

/// `backup.destinations`' candidate for the volume `guid`.
fn candidate(app: &mut TestApp, guid: &str) -> Value {
    let listed = app.tool("backup.destinations", json!({}), None);
    listed["structured"]["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["volume_guid"] == guid)
        .unwrap_or_else(|| panic!("no candidate {guid}: {listed}"))
        .clone()
}

/// A candidate says whether it holds LILITH backups no destination here names, as `lil backup
/// reconnect` would offer them: a plain drive doesn't, nor does a copy of a destination's own
/// folder (its marker names that destination); a repository no destination names does. It is
/// always there, and reading it changes nothing on the drive.
#[test] // spec: OPS-084, OPS-103
fn a_candidate_says_whether_it_holds_backups_no_destination_names() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    add_drive(&mut app);
    let plain = candidate(&mut app, GUID2);
    assert_eq!(plain["has_backups"], false, "{plain}");
    // A copy of the destination's own folder on the other drive.
    let marker = fx
        .drive
        .root
        .join(BACKUPS_FOLDER)
        .join(REPO_ID)
        .join(MARKER_FILE);
    let copy = fx
        .drive
        .root2
        .join(BACKUPS_FOLDER)
        .join(REPO_ID)
        .join(MARKER_FILE);
    write_file(&copy, &std::fs::read(&marker).unwrap());
    let copied = candidate(&mut app, GUID2);
    assert_eq!(copied["has_backups"], false, "{copied}");
    // A repository no destination here names.
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    let held = candidate(&mut app, GUID2);
    assert_eq!(held["has_backups"], true, "{held}");
    let mut cli = fx.cli();
    let found = reconnectable(&mut cli);
    assert_eq!(found["status"], "ok", "{found}");
    assert_eq!(found["drives"].as_array().unwrap().len(), 1, "{found}");
    // A drive that can't hold backups (a network drive) is never read for them: neither here
    // nor by lil backup reconnect, which offers it no more.
    fx.drive.fixed2.store(false, Ordering::SeqCst);
    let network = candidate(&mut app, GUID2);
    assert_eq!(network["why_not"], "not_fixed_or_removable", "{network}");
    assert_eq!(network["has_backups"], false, "{network}");
    let found = reconnectable(&mut cli);
    assert_eq!(found["status"], "ok", "{found}");
    assert!(
        found["drives"].as_array().is_none_or(Vec::is_empty),
        "{found}"
    );
    drop(cli);
    drop(app);
    fx.stop();
}

/// `backup/reconnectable`'s result; a refusal's words name nothing internal (OPS-103).
fn reconnectable(cli: &mut RawPipe) -> Value {
    let response = cli.call("backup/reconnectable", json!({}));
    if let Some(message) = response["result"]["error"]["message"].as_str() {
        assert_owner_words("backup/reconnectable", message);
    }
    response["result"].clone()
}

/// `backup/reconnect`'s result; a refusal's words name nothing internal (OPS-103).
fn reconnect(cli: &mut RawPipe, guid: &str, repo_id: &str, password: &str) -> Value {
    let response = cli.call(
        "backup/reconnect",
        json!({"volume_guid": guid, "repo_id": repo_id, "password": password}),
    );
    if let Some(message) = response["result"]["error"]["message"].as_str() {
        assert_owner_words("backup/reconnect", message);
    }
    response["result"].clone()
}

/// The destination ids `backup.destinations` lists.
fn destination_ids(app: &mut TestApp) -> Vec<String> {
    let listed = app.tool("backup.destinations", json!({}), None);
    listed["structured"]["destinations"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["id"].as_str().unwrap().to_string())
        .collect()
}

/// Two repositories on one volume are two entries, newest first, each with that volume; a
/// volume with none lists nothing. A non-interactive session, or one that doesn't share
/// `backups.v1`, is refused.
#[test] // spec: OPS-103, OPS-051
fn reconnectable_lists_each_repository_on_a_volume() {
    let mut fx = Fx::new();
    put_repository(&fx.drive.root, "aaaa1111", "2026-11-01T10:00:00Z");
    put_repository(&fx.drive.root, "bbbb2222", "2026-12-01T10:00:00Z");
    let mut cli = fx.cli();
    let found = reconnectable(&mut cli);
    assert_eq!(found["status"], "ok", "{found}");
    let root = fx.drive.root.display().to_string();
    assert_eq!(
        found["drives"],
        json!([
            {"volume_guid": GUID, "repo_id": "bbbb2222", "label": "BLUE", "root": root,
             "made": "2026-12-01T10:00:00Z"},
            {"volume_guid": GUID, "repo_id": "aaaa1111", "label": "BLUE", "root": root,
             "made": "2026-11-01T10:00:00Z"},
        ]),
        "{found}"
    );
    drop(cli);

    // (A caller this test process can't be resolved as is left to the router's own checks.)
    for hello in [
        json!({"non_interactive": true}),
        json!({"capabilities": ["events.v1", "tools.v1"]}),
    ] {
        let mut pipe = RawPipe::connect(&fx.env);
        let answered = pipe.hello(hello.clone());
        assert_eq!(answered["result"]["status"], "ok", "{answered}");
        let refused = reconnectable(&mut pipe);
        assert_eq!(
            refused["error"]["code"], "caller.not_allowed",
            "{hello}: {refused}"
        );
        assert_eq!(
            refused["error"]["message"],
            "lil backup reconnect asks for your recovery sheet's password, so it needs a terminal."
        );
    }
    fx.stop();
}

/// A recovery sheet's password as a person might type it: in groups, in lower case.
const SHEET: &str = "abcd efgh ijkl mnop qrst uvwx yz23 4567 abcd efgh ijkl mnop qrst";
/// [`SHEET`] as restic takes it.
const SHEET_RESTIC: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567ABCDEFGHIJKLMNOPQRST";

/// The password from the sheet, typed with spaces in lower case, opens the repository: the
/// destination is added with the volume's label, its marker's id and its repository, the
/// password goes to its entry as restic takes it, and no log line holds it.
#[test] // spec: OPS-103, OPS-050
fn reconnect_adds_the_drive_with_the_sheets_password() {
    let logs = captured();
    let mut fx = Fx::new();
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    let mut cli = fx.cli();
    let done = reconnect(&mut cli, GUID2, "cccc3333", SHEET);
    assert_eq!(done["status"], "ok", "{done}");
    assert_eq!(done["label"], "RED", "{done}");
    assert_eq!(done["added"], true, "{done}");
    let id = done["destination"].as_str().unwrap().to_string();
    assert_eq!(
        fx.store.get(&entry(&id)).unwrap().unwrap().expose(),
        SHEET_RESTIC
    );
    assert!(restic_calls(&fx.drive, "snapshots") >= 1);
    let mut app = fx.app();
    assert_eq!(destination_ids(&mut app), std::slice::from_ref(&id));
    let toml = std::fs::read_to_string(fx.env.env.suite_toml()).unwrap();
    assert!(toml.contains("marker = \"dst_9999eeee\""), "{toml}");
    assert!(toml.contains("repo_id = \"cccc3333\""), "{toml}");
    assert!(!toml.contains("ABCDEFGH"), "{toml}");
    let lines = logs.0.lock().unwrap().clone();
    assert!(
        !lines
            .iter()
            .any(|l| l.contains("ABCDEFGH") || l.contains("abcd efgh")),
        "the password was logged"
    );
    drop(app);
    drop(cli);
    fx.stop();
}

/// A drive whose add is left hidden (its undo skipped by `backup.before_unseen_undo`, as by a
/// core that stops first) holds a password that may never stand: a reconnect isn't held to it,
/// and adds its drive with the sheet's password.
#[test] // spec: OPS-050
fn a_reconnect_isnt_held_to_a_hidden_adds_password() {
    let mut fx = Fx::new();
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    let skipped = Arc::new(AtomicBool::new(false));
    {
        let skipped = skipped.clone();
        fx.fp.on(
            "backup.before_unseen_undo",
            Box::new(move || {
                skipped.store(true, Ordering::SeqCst);
                Err(std::io::Error::other("the test skips the undo"))
            }),
        );
    }
    let mut app = fx.app();
    let mut gone = fx.panel();
    let args = json!({"kind": "drive", "volume_guid": GUID});
    let key = next_key();
    approve_from(&mut app, &mut gone, &args, &key);
    let added = gone.tool("backup.destination_add", args, Some(&key));
    let hidden = added["structured"]["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    drop(gone);
    wait_until("the undo is skipped", || skipped.load(Ordering::SeqCst));
    let held = fx.store.get(&entry(&hidden)).unwrap().expect("its entry");
    assert_ne!(held.expose(), SHEET_RESTIC);
    assert_eq!(destination_ids(&mut app), Vec::<String>::new());

    let mut cli = fx.cli();
    let done = reconnect(&mut cli, GUID2, "cccc3333", SHEET);
    assert_eq!(done["status"], "ok", "{done}");
    let id = done["destination"].as_str().unwrap().to_string();
    assert_eq!(
        fx.store.get(&entry(&id)).unwrap().unwrap().expose(),
        SHEET_RESTIC
    );
    assert_eq!(destination_ids(&mut app), vec![id]);
    drop((app, cli));
    fx.stop();
}

/// Nothing on the drive, in `suite.toml` or in Credential Manager changes (no file, record or
/// entry is left).
fn assert_nothing_left(fx: &Fx, before: &[(PathBuf, Vec<u8>)], ids: &[String]) {
    let mut after = Vec::new();
    files_under(&fx.drive.root2, &mut after);
    assert_eq!(after, before, "the drive changed");
    let mut app = fx.app();
    assert_eq!(destination_ids(&mut app), ids);
    let saved = fx.store.saved.lock().unwrap().clone();
    let expected: Vec<String> = ids.iter().map(|id| entry(id)).collect();
    assert_eq!(saved, expected, "an entry was saved");
}

/// A password that doesn't open the repository (restic's exit code 12): Appendix L's words,
/// and nothing is left.
#[test] // spec: OPS-103, OPS-050
fn reconnect_with_a_wrong_password_leaves_nothing() {
    let mut fx = Fx::new();
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    fx.drive.script(&[row(&["snapshots"], &[], 12)]);
    let mut before = Vec::new();
    files_under(&fx.drive.root2, &mut before);
    let mut cli = fx.cli();
    let refused = reconnect(&mut cli, GUID2, "cccc3333", SHEET);
    assert_eq!(
        refused["error"]["code"], "backup.wrong_password",
        "{refused}"
    );
    assert_eq!(
        refused["error"]["message"],
        "That password doesn't open these backups. Nothing was changed."
    );
    drop(cli);
    assert_nothing_left(&fx, &before, &[]);
    fx.stop();
}

/// With a destination already here, a password that opens the repository but isn't that one's
/// is `backup.password_differs`, and nothing is left.
#[test] // spec: OPS-103, OPS-050
fn reconnect_with_another_password_than_the_others_leaves_nothing() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let blue = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    drop(app);
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    let mut before = Vec::new();
    files_under(&fx.drive.root2, &mut before);
    let mut cli = fx.cli();
    let refused = reconnect(&mut cli, GUID2, "cccc3333", SHEET);
    assert_eq!(
        refused["error"]["code"], "backup.password_differs",
        "{refused}"
    );
    assert_eq!(
        refused["error"]["message"],
        "These backups use another password than LILITH's other backups on this PC, and \
         LILITH keeps one password for all of them. Nothing was changed."
    );
    drop(cli);
    assert_nothing_left(&fx, &before, &[blue]);
    fx.stop();
}

/// While a drive a stopped core left is still checked, both methods are refused before
/// anything is read, as an add is, and nothing is left.
#[test] // spec: OPS-103, OPS-050
fn reconnect_while_a_drive_is_still_checked_leaves_nothing() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.start();
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    let mut before = Vec::new();
    files_under(&fx.drive.root2, &mut before);
    let calls = {
        let mut app = fx.app();
        assert_eq!(checking(&mut app), std::slice::from_ref(&id));
        wait_until("the pass finds the drive away", || {
            add_refused(&mut app, GUID2) == AWAY_BLUE
        });
        std::fs::read_to_string(&fx.drive.log).unwrap_or_default()
    };
    fx.store.saved.lock().unwrap().clear();
    let mut cli = fx.cli();
    let listed = reconnectable(&mut cli);
    assert_eq!(checking_words(&listed), AWAY_BLUE);
    let refused = reconnect(&mut cli, GUID2, "cccc3333", "ABCD");
    assert_eq!(checking_words(&refused), AWAY_BLUE);
    drop(cli);
    assert_eq!(
        std::fs::read_to_string(&fx.drive.log).unwrap_or_default(),
        calls,
        "restic ran"
    );
    let mut after = Vec::new();
    files_under(&fx.drive.root2, &mut after);
    assert_eq!(after, before);
    assert!(fx.store.saved.lock().unwrap().is_empty());
    let mut app = fx.app();
    assert_eq!(destination_ids(&mut app), [id]);
    drop(app);
    fx.stop();
}

/// A password without a recovery sheet's shape once its spaces are gone (52 characters of `A`
/// to `Z` and `2` to `7`), empty or blank too, is `backup.wrong_password` before restic runs,
/// and nothing is left.
#[test] // spec: OPS-103, OPS-050
fn reconnect_refuses_a_password_without_a_sheets_shape_before_restic_runs() {
    let mut fx = Fx::new();
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    let mut before = Vec::new();
    files_under(&fx.drive.root2, &mut before);
    let mut cli = fx.cli();
    let one = SHEET.replacen('a', "1", 1);
    let long = format!("{SHEET} a");
    for typed in ["", "   ", "abcd efgh", one.as_str(), long.as_str()] {
        let refused = reconnect(&mut cli, GUID2, "cccc3333", typed);
        assert_eq!(
            refused["error"]["code"], "backup.wrong_password",
            "{typed:?}: {refused}"
        );
        assert_eq!(
            refused["error"]["message"],
            "That isn't a recovery sheet's password, which has 52 letters and digits in groups \
             of four. Nothing was changed."
        );
    }
    assert_eq!(restic_calls(&fx.drive, "snapshots"), 0);
    drop(cli);
    assert_nothing_left(&fx, &before, &[]);
    fx.stop();
}

/// A password entry that can't be saved: `store.io`, and the new record is removed again, so
/// nothing is left. A `suite.toml` that can't be written: the call fails before any entry is
/// saved, and nothing is left either.
#[test] // spec: OPS-103, OPS-050
fn reconnect_that_cant_save_its_entry_or_record_leaves_nothing() {
    let mut fx = Fx::new();
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    let mut before = Vec::new();
    files_under(&fx.drive.root2, &mut before);
    let mut cli = fx.cli();
    fx.store.refuse_set.store(true, Ordering::SeqCst);
    let refused = reconnect(&mut cli, GUID2, "cccc3333", SHEET);
    fx.store.refuse_set.store(false, Ordering::SeqCst);
    assert_eq!(refused["error"]["code"], "store.io", "{refused}");
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .starts_with("The backup password can't be saved in Credential Manager:"),
        "{refused}"
    );
    assert_nothing_left(&fx, &before, &[]);

    fx.toml_fails.store(true, Ordering::SeqCst);
    let refused = reconnect(&mut cli, GUID2, "cccc3333", SHEET);
    fx.toml_fails.store(false, Ordering::SeqCst);
    assert_eq!(refused["status"], "error", "{refused}");
    assert_eq!(refused["error"]["code"], "store.io", "{refused}");
    drop(cli);
    assert_nothing_left(&fx, &before, &[]);
    fx.stop();
}

/// A destination here whose entry is gone is offered on its own drive; reconnecting it keeps
/// its record (`added: false`) and gives its entry the password typed.
#[test] // spec: OPS-103, OPS-050
fn reconnect_of_a_destination_here_keeps_its_record_and_replaces_its_entry() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let blue = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let password = fx.store.get(&entry(&blue)).unwrap().unwrap();
    fx.store.remove(&entry(&blue)).unwrap();
    let toml = std::fs::read_to_string(fx.env.env.suite_toml()).unwrap();
    let mut cli = fx.cli();
    let found = reconnectable(&mut cli);
    let drives = found["drives"].as_array().unwrap();
    assert_eq!(drives.len(), 1, "{found}");
    assert_eq!(drives[0]["volume_guid"], GUID, "{found}");
    assert_eq!(drives[0]["repo_id"], REPO_ID, "{found}");
    assert_eq!(drives[0]["label"], "BLUE", "{found}");
    fx.store.saved.lock().unwrap().clear();
    let typed = password.grouped().to_lowercase();
    let done = reconnect(&mut cli, GUID, REPO_ID, &typed);
    assert_eq!(done["status"], "ok", "{done}");
    assert_eq!(done["destination"], blue.as_str(), "{done}");
    assert_eq!(done["label"], "BLUE", "{done}");
    assert_eq!(done["added"], false, "{done}");
    assert_eq!(fx.store.get(&entry(&blue)).unwrap().unwrap(), password);
    assert_eq!(*fx.store.saved.lock().unwrap(), [entry(&blue)]);
    assert_eq!(
        std::fs::read_to_string(fx.env.env.suite_toml()).unwrap(),
        toml
    );
    assert_eq!(destination_ids(&mut app), std::slice::from_ref(&blue));
    drop(cli);
    drop(app);
    fx.stop();
}

/// A drive that holds a destination here offers no other repository on it, as an add refuses
/// that drive, and a reconnect of one is refused in the add's words. The destination's own
/// repository is offered when its password's probe meets a lock (exit code 11), and that
/// probe never runs `unlock`, so listing writes nothing.
#[test] // spec: OPS-103, OPS-051
fn a_drive_that_holds_a_destination_offers_only_its_own_repository() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    add_drive(&mut app);
    put_repository(&fx.drive.root, "dddd4444", "2026-12-01T10:00:00Z");
    let mut cli = fx.cli();
    let found = reconnectable(&mut cli);
    assert_eq!(found["drives"], json!([]), "{found}");
    let refused = reconnect(&mut cli, GUID, "dddd4444", SHEET);
    assert_eq!(refused["error"]["code"], "params.invalid", "{refused}");
    assert_eq!(
        refused["error"]["message"],
        "That drive already holds a backup destination."
    );

    fx.drive.script(&[row(&["snapshots"], &[], 11)]);
    let unlocks = restic_calls(&fx.drive, "unlock");
    let found = reconnectable(&mut cli);
    let drives = found["drives"].as_array().unwrap();
    assert_eq!(drives.len(), 1, "{found}");
    assert_eq!(drives[0]["repo_id"], REPO_ID, "{found}");
    assert_eq!(
        restic_calls(&fx.drive, "unlock"),
        unlocks,
        "listing unlocked"
    );
    drop(cli);
    drop(app);
    fx.stop();
}

/// A reconnect whose `snapshots` meets a stale lock (exit code 11) runs `unlock`, never with
/// `--remove-all`, and tries once more.
#[test] // spec: OPS-103, OPS-081
fn reconnect_meets_a_stale_lock_unlocks_and_tries_once_more() {
    let mut fx = Fx::new();
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    let mut locked = row(&["snapshots"], &[], 11);
    locked["times"] = json!(1);
    fx.drive.script(&[locked]);
    let mut cli = fx.cli();
    let done = reconnect(&mut cli, GUID2, "cccc3333", SHEET);
    assert_eq!(done["status"], "ok", "{done}");
    assert_eq!(restic_calls(&fx.drive, "snapshots"), 2);
    assert_eq!(restic_calls(&fx.drive, "unlock"), 1);
    assert_eq!(restic_calls(&fx.drive, "--remove-all"), 0);
    drop(cli);
    fx.stop();
}

/// A reconnect holds the backup lock to its end, as a restore does: a run, a restore and
/// another reconnect asked for while its restic runs are `backup.busy` in a reconnect's words,
/// and the doctor's drive line says a reconnect leaves the drive's backups unopened. A core
/// that drains meanwhile refuses a new reconnect call with `core.draining`, and the reconnect
/// in flight still ends.
#[test] // spec: OPS-103, OPS-075, ARCH-023
fn reconnect_holds_the_backup_lock_and_a_draining_core_refuses_new_ones() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let blue = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let typed = fx.store.get(&entry(&blue)).unwrap().unwrap().grouped();
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    let release = fx.env.root().join("release-snapshots");
    let mut held = row(&["snapshots"], &["[]".to_string()], 0);
    held["wait_for"] = json!(release.display().to_string());
    fx.drive.script(&[held]);
    let mut other = fx.cli();
    let mut cli = fx.cli();
    let reconnecting = std::thread::spawn(move || {
        let done = reconnect(&mut cli, GUID2, "cccc3333", &typed);
        (done, cli)
    });
    wait_until("the reconnect's restic runs", || {
        restic_calls(&fx.drive, "snapshots") == 1
    });
    let busy_words = "LILITH is reconnecting a backup drive. Wait for it to finish.";
    let run = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(run["error"]["code"], "backup.busy", "{run}");
    assert_eq!(run["error"]["message"], busy_words, "{run}");
    let restore = other.tool(
        "backup.restore",
        json!({
            "destination": blue,
            "backup_id": FIRST,
            "what": {"kind": "file", "path": "notes/a.txt"},
            "to": fx.env.root().join("restored").display().to_string(),
        }),
        Some(&next_key()),
    );
    assert_eq!(restore["error"]["code"], "backup.busy", "{restore}");
    assert_eq!(restore["error"]["message"], busy_words, "{restore}");
    for refused in [
        reconnectable(&mut other),
        reconnect(&mut other, GUID2, "cccc3333", SHEET),
    ] {
        assert_eq!(refused["error"]["code"], "backup.busy", "{refused}");
        assert_eq!(refused["error"]["message"], busy_words, "{refused}");
    }
    assert_eq!(
        drive_line(&fx, &blue),
        line(
            &format!("backup.drive.{blue}"),
            "skipped",
            "backup drive BLUE: connected; its backups aren't opened while LILITH reconnects \
             a backup drive"
        )
    );
    assert_eq!(
        restic_calls(&fx.drive, "snapshots"),
        1,
        "a probe ran meanwhile"
    );
    let drain = app.call("core/drain", json!({}));
    assert_eq!(drain["result"]["draining"], true, "{drain}");
    let refused = other.call("backup/reconnectable", json!({}));
    assert_eq!(
        refused["result"]["error"]["code"], "core.draining",
        "{refused}"
    );
    assert_eq!(
        refused["result"]["error"]["message"],
        "The core is shutting down, so this was not done. Call it again once a core runs."
    );
    write_file(&release, b"");
    let (done, cli) = reconnecting.join().unwrap();
    assert_eq!(done["status"], "ok", "{done}");
    assert_eq!(done["added"], true, "{done}");
    drop(cli);
    drop(other);
    drop(app);
    fx.stop();
}

/// While a run is out both methods are `backup.busy` in the run's words; while the marks of
/// the drives a stopped core left can't be read they are refused in the add's words.
#[test] // spec: OPS-103, OPS-050
fn reconnect_is_refused_while_a_run_is_out_or_the_marks_cant_be_read() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    add_drive(&mut app);
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    let release = fx.env.root().join("release-backup");
    let mut held = row(&["backup"], &[summary(FIRST, 100)], 0);
    held["wait_for"] = json!(release.display().to_string());
    held["times"] = json!(1);
    fx.drive.script(&[held]);
    let submitted = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(submitted["status"], "ok", "{submitted}");
    let job = submitted["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_until("the run's restic runs", || {
        restic_calls(&fx.drive, "backup") == 1
    });
    let mut cli = fx.cli();
    for refused in [
        reconnectable(&mut cli),
        reconnect(&mut cli, GUID2, "cccc3333", SHEET),
    ] {
        assert_eq!(refused["error"]["code"], "backup.busy", "{refused}");
        assert_eq!(
            refused["error"]["message"],
            "A backup is already running. Wait for it to finish."
        );
    }
    drop(cli);
    write_file(&release, b"");
    let waited = app.tool("job.wait", json!({"job_id": job, "timeout_s": 60}), None);
    assert_eq!(
        waited["structured"]["job"]["status"], "succeeded",
        "{waited}"
    );
    drop(app);
    fx.stop();

    let fails = Arc::new(AtomicBool::new(true));
    {
        let fails = fails.clone();
        fx.fp.on(
            "backup.unseen_read",
            Box::new(move || {
                if fails.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test fails the read"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    fx.start();
    let mut cli = fx.cli();
    for refused in [
        reconnectable(&mut cli),
        reconnect(&mut cli, GUID2, "cccc3333", SHEET),
    ] {
        assert_eq!(checking_words(&refused), MARKS_UNREAD_WORDS);
    }
    drop(cli);
    fx.stop();
    fails.store(false, Ordering::SeqCst);
}

const MARKS_UNREAD_WORDS: &str = "LILITH couldn't read which backup drives it is still checking. \
                                  Start LILITH again before adding a drive.";

/// A failed run's detail (restic's own text) reaches only a caller that may see paths: an
/// `mcp` caller's `backup.status` has neither the detail nor the " Details below." that points
/// at it, only the plain line; the app's has both.
#[test] // spec: OPS-076, APP-134
fn an_mcp_callers_status_has_the_plain_line_and_no_detail() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    add_drive(&mut app);
    fx.drive
        .script(&[row(&["backup"], &[restic_failure("it broke")], 1)]);
    run_backup(&mut app);
    let line = "The backup tool couldn't finish its work on BLUE.";
    let shown = status(&mut app);
    let run = &shown["destinations"][0]["last_run"];
    assert_eq!(run["message"], format!("{line} Details below."), "{shown}");
    assert_eq!(run["detail"], "it broke", "{shown}");
    let mut agent = RawPipe::connect(&fx.env);
    let hello =
        agent.hello(json!({"workspace": fx.env.workspace_id(&fx.ws), "caller_kind": "mcp"}));
    assert_eq!(hello["result"]["caller_kind"], "mcp", "{hello}");
    let out = agent.tool("backup.status", json!({}), None);
    assert_eq!(out["status"], "ok", "{out}");
    let run = out["structured"]["destinations"][0]["last_run"]
        .as_object()
        .unwrap();
    assert_eq!(run["message"], line, "{run:?}");
    assert!(!run.contains_key("detail"), "{run:?}");
    drop(agent);
    drop(app);
    fx.stop();
}

/// A failed backup job's error reaches a caller that may not see paths as its plain line, with
/// no detail and no " Details below.", wherever jobs are read: `job.wait`, `jobs.list`, and the
/// `jobs` and `job:<id>` events (replayed from the start here), and a `job:<id>` snapshot. The
/// app gets both, in its `job.wait` and its snapshot.
#[test] // spec: OPS-076, APP-134
fn an_mcp_callers_jobs_have_the_plain_line_and_no_detail() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    add_drive(&mut app);
    fx.drive
        .script(&[row(&["backup"], &[restic_failure("it broke")], 1)]);
    let job = run_backup(&mut app);
    let line = "The backup tool couldn't finish its work on BLUE.";
    assert_eq!(job["status"], "failed", "{job}");
    assert_eq!(
        job["error"]["message"],
        format!("{line} Details below."),
        "{job}"
    );
    assert_eq!(job["error"]["detail"]["text"], "it broke", "{job}");
    let id = job["job_id"].as_str().unwrap().to_string();

    let mut agent = RawPipe::connect(&fx.env);
    let hello =
        agent.hello(json!({"workspace": fx.env.workspace_id(&fx.ws), "caller_kind": "mcp"}));
    assert_eq!(hello["result"]["caller_kind"], "mcp", "{hello}");
    let plain = |job: &Value, what: &str| {
        assert_eq!(job["job_id"], id.as_str(), "{what}: {job}");
        assert_eq!(job["error"]["message"], line, "{what}: {job}");
        assert!(job["error"].get("detail").is_none(), "{what}: {job}");
    };
    let waited = agent.tool_ok("job.wait", json!({"job_id": id, "timeout_s": 5}), None);
    plain(&waited["job"], "job.wait");
    let listed = agent.tool_ok("jobs.list", json!({"ids": [id]}), None);
    plain(&listed["jobs"][0], "jobs.list");
    let topic = format!("job:{id}");
    let subscribed = agent.call(
        "lil/subscribe",
        json!({"topics": ["jobs", topic], "since_seq": {"jobs": 0, topic.clone(): 0}}),
    );
    assert!(subscribed.get("result").is_some(), "{subscribed}");
    let (mut on_jobs, mut on_job) = (false, false);
    while !(on_jobs && on_job) {
        let event = agent
            .next_event(Duration::from_secs(10))
            .unwrap_or_else(|| panic!("the failed job's events (jobs {on_jobs}, job {on_job})"));
        let job = &event["data"]["job"];
        if job["job_id"] != id.as_str() || job["status"] != "failed" {
            continue;
        }
        plain(job, &format!("the {} event", event["topic"]));
        if event["topic"] == "jobs" {
            on_jobs = true;
        } else {
            on_job = true;
        }
    }
    drop(agent);
    // A cursor past the topic's seq always gets a snapshot, a bare job summary: plain for an
    // mcp caller, with the detail for the app.
    let beyond = json!({"topics": [topic.clone()], "since_seq": {topic.clone(): 1_000_000}});
    let snapshot = |events: &mut dyn FnMut() -> Option<Value>| loop {
        let event = events().expect("the job's snapshot");
        if event["topic"] == topic.as_str() && event["kind"] == "snapshot" {
            return event["data"].clone();
        }
    };
    let mut late = RawPipe::connect(&fx.env);
    late.hello(json!({"workspace": fx.env.workspace_id(&fx.ws), "caller_kind": "mcp"}));
    let subscribed = late.call("lil/subscribe", beyond.clone());
    assert!(subscribed.get("result").is_some(), "{subscribed}");
    plain(
        &snapshot(&mut || late.next_event(Duration::from_secs(10))),
        "the snapshot",
    );
    drop(late);
    let subscribed = app.call("lil/subscribe", beyond);
    assert!(subscribed.get("result").is_some(), "{subscribed}");
    let shown = snapshot(&mut || app.next_event(Duration::from_secs(10)));
    assert_eq!(
        shown["error"]["message"],
        format!("{line} Details below."),
        "{shown}"
    );
    assert_eq!(shown["error"]["detail"]["text"], "it broke", "{shown}");
    drop(app);
    fx.stop();
}

/// An `mcp` session is refused both methods with the terminal sentence, before anything is
/// read.
#[test] // spec: OPS-103, ARCH-031
fn reconnect_methods_refuse_an_mcp_session() {
    let mut fx = Fx::new();
    put_repository(&fx.drive.root2, "cccc3333", "2026-12-01T10:00:00Z");
    let mut agent = RawPipe::connect(&fx.env);
    let hello =
        agent.hello(json!({"workspace": fx.env.workspace_id(&fx.ws), "caller_kind": "mcp"}));
    assert_eq!(hello["result"]["caller_kind"], "mcp", "{hello}");
    for refused in [
        reconnectable(&mut agent),
        reconnect(&mut agent, GUID2, "cccc3333", SHEET),
    ] {
        assert_eq!(refused["error"]["code"], "caller.not_allowed", "{refused}");
        assert_eq!(
            refused["error"]["message"],
            "lil backup reconnect asks for your recovery sheet's password, so it needs a \
             terminal."
        );
    }
    assert_eq!(restic_calls(&fx.drive, "snapshots"), 0);
    drop(agent);
    fx.stop();
}

// ---------------------------------------------------------------------------------------------
// lil doctor's backup checks (workspace.doctor).
// ---------------------------------------------------------------------------------------------

/// `workspace.doctor`'s backup lines, `(id, state, detail)`; no detail names anything internal
/// (OPS-103).
fn backup_lines(fx: &Fx) -> Vec<(String, String, String)> {
    backup_lines_in(fx, &fx.ws)
}

/// [`backup_lines`] of the workspace `ws`'s doctor.
fn backup_lines_in(fx: &Fx, ws: &Path) -> Vec<(String, String, String)> {
    let mut cli = fx.cli_in(ws);
    let out = cli.tool_ok("workspace.doctor", json!({"fix": false}), Some(&next_key()));
    out["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["id"].as_str().unwrap().starts_with("backup."))
        .map(|c| {
            assert_owner_words(c["id"].as_str().unwrap(), c["detail"].as_str().unwrap());
            (
                c["id"].as_str().unwrap().to_string(),
                c["state"].as_str().unwrap().to_string(),
                c["detail"].as_str().unwrap().to_string(),
            )
        })
        .collect()
}

fn line(id: &str, state: &str, detail: &str) -> (String, String, String) {
    (id.to_string(), state.to_string(), detail.to_string())
}

/// A drive whose backups open, then not connected, then whose password doesn't open them; the
/// newest backup none yet, just now, then 8 days ago. No line names a path.
#[test] // spec: OPS-103
fn the_doctor_checks_each_drive_and_the_newest_backup() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let id = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let drive = format!("backup.drive.{id}");
    let tool = line(
        "backup.restic",
        "ok",
        "backup tool: restic 0.20.0, matching its pin",
    );
    assert_eq!(
        backup_lines(&fx),
        [
            tool.clone(),
            line(
                &drive,
                "ok",
                "backup drive BLUE: connected, and its backups open"
            ),
            line("backup.age", "warning", "last backup: none yet"),
        ]
    );

    assert_eq!(run_backup(&mut app)["status"], "succeeded");
    assert_eq!(
        backup_lines(&fx)[2],
        line("backup.age", "ok", "last backup: just now")
    );

    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.clock.advance(8 * DAY);
    let lines = backup_lines(&fx);
    assert_eq!(
        lines,
        [
            tool.clone(),
            line(&drive, "warning", "backup drive BLUE: not connected"),
            line(
                "backup.age",
                "warning",
                "last backup: 8 days ago; back up now"
            ),
        ]
    );

    fx.drive.mounted.store(true, Ordering::SeqCst);
    fx.drive.script(&[row(&["snapshots"], &[], 12)]);
    assert_eq!(
        backup_lines(&fx)[1],
        line(
            &drive,
            "problem",
            "backup drive BLUE: the password on this PC doesn't open its backups; run lil \
             backup reconnect"
        )
    );
    let root = fx.drive.root.display().to_string();
    assert!(
        backup_lines(&fx).iter().all(|l| !l.2.contains(&root)),
        "a line names a path"
    );
    drop(app);
    fx.stop();
}

/// A restic error message line, as the stand-in prints it.
fn restic_failure(message: &str) -> String {
    json!({"message_type": "error", "error": {"message": message}}).to_string()
}

/// The drive line of `workspace.doctor` for `id`.
fn drive_line(fx: &Fx, id: &str) -> (String, String, String) {
    let lines = backup_lines(fx);
    lines
        .into_iter()
        .find(|l| l.0 == format!("backup.drive.{id}"))
        .expect("the drive's line")
}

/// A failed check is the drive's problem, in the check's own words, and stays so after a later
/// run whose second pass failed, while that run's step is `second pass`.
#[test] // spec: OPS-103, OPS-081
fn the_doctor_reports_a_failed_check_after_a_failed_second_pass_too() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let id = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let damaged = restic_failure("Fatal: repository contains errors");
    fx.drive
        .script(&[row(&["check"], std::slice::from_ref(&damaged), 1)]);
    run_backup(&mut app);
    let (_, state, detail) = drive_line(&fx, &id);
    assert_eq!(state, "problem", "{detail}");
    // The check's plain line, never restic's text.
    assert_eq!(
        detail,
        "backup drive BLUE: its last check found a problem: Some backup data on BLUE is \
         damaged; back up again to check it again"
    );

    fx.drive.script(&[
        row(
            &["backup", "--parent"],
            &[restic_failure("Fatal: the second pass broke")],
            1,
        ),
        row(&["check"], &[damaged], 1),
    ]);
    run_backup(&mut app);
    let learned = {
        let db = StateDb::open_read_only(
            &fx.env.env.local_dir().join("state.db"),
            StateScope::Suite,
            Arc::new(|what: &str| panic!("fatal: {what}")),
        )
        .unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let learned = rt
            .block_on(lil_core::backup::records::learned(&db, &id))
            .unwrap();
        db.close();
        learned
    };
    assert_eq!(
        learned.last_run.unwrap().failed_step,
        Some(lil_core::backup::records::Step::SecondPass)
    );
    assert!(learned.check_failed);
    let (_, state, again) = drive_line(&fx, &id);
    assert_eq!(
        (state.as_str(), again.as_str()),
        ("problem", detail.as_str())
    );
    drop(app);
    fx.stop();
}

/// Backups restic can't read for another reason than the password or for a lock that stays
/// (in at most [`lil_protocol::backup::PROBE_CALLS`] restic calls), a missing entry, and a
/// drive whose marker isn't the one added each have their line.
#[test] // spec: OPS-103, OPS-051
fn the_doctor_reports_unreadable_backups_a_missing_entry_and_an_imposter() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let id = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let drive = format!("backup.drive.{id}");
    fx.drive
        .script(&[row(&["snapshots"], &[restic_failure("Fatal: it broke")], 1)]);
    assert_eq!(
        drive_line(&fx, &id),
        line(
            &drive,
            "problem",
            "backup drive BLUE: its backups can't be read: The backup tool couldn't finish its \
             work on BLUE"
        )
    );

    // A lock that stays: `snapshots`, `unlock`, then `snapshots` once more, each within its
    // limit, and no more calls, so `lil doctor`'s minutes per drive hold.
    fx.drive.script(&[row(&["snapshots"], &[], 11)]);
    let calls = || restic_calls(&fx.drive, "snapshots") + restic_calls(&fx.drive, "unlock");
    let before = calls();
    assert_eq!(drive_line(&fx, &id).1, "problem");
    assert_eq!(
        u64::try_from(calls() - before).unwrap(),
        lil_protocol::backup::PROBE_CALLS
    );
    fx.drive.script(&[]);

    let password = fx.store.get(&entry(&id)).unwrap().unwrap();
    fx.store.remove(&entry(&id)).unwrap();
    assert_eq!(
        drive_line(&fx, &id),
        line(
            &drive,
            "problem",
            "backup drive BLUE: the password on this PC doesn't open its backups; run lil \
             backup reconnect"
        )
    );
    fx.store.set(&entry(&id), &password).unwrap();

    write_file(
        &fx.drive
            .root
            .join(BACKUPS_FOLDER)
            .join(REPO_ID)
            .join(MARKER_FILE),
        json!({"id": "dst_77770000", "repo_id": REPO_ID, "created": "2026-12-01T10:00:00Z"})
            .to_string()
            .as_bytes(),
    );
    assert_eq!(
        drive_line(&fx, &id),
        line(
            &drive,
            "problem",
            "backup drive BLUE: the drive that holds its backups isn't the one that was added, \
             so nothing is written to it"
        )
    );
    drop(app);
    fx.stop();
}

/// Old backups a run couldn't remove are a warning; while a run is out the drive's backups
/// aren't opened and its line is ok.
#[test] // spec: OPS-103, OPS-081
fn the_doctor_warns_of_old_backups_and_leaves_a_running_drive_unopened() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let id = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    fx.drive.script(&[row(
        &["forget"],
        &[restic_failure("Fatal: forget broke")],
        1,
    )]);
    run_backup(&mut app);
    let (_, state, detail) = drive_line(&fx, &id);
    assert_eq!(state, "warning", "{detail}");
    // The plain line, never restic's text.
    assert_eq!(
        detail,
        "backup drive BLUE: old backups couldn't be removed: The backup tool couldn't finish its \
         work on BLUE"
    );

    let release = fx.env.root().join("release-backup");
    let mut held = row(&["backup"], &[summary(FIRST, 100)], 0);
    held["wait_for"] = json!(release.display().to_string());
    held["times"] = json!(1);
    fx.drive.script(&[held]);
    let backups = restic_calls(&fx.drive, "backup");
    let submitted = app.tool("backup.run", json!({}), Some(&next_key()));
    assert_eq!(submitted["status"], "ok", "{submitted}");
    let job = submitted["structured"]["job"]["job_id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_until("the run's restic runs", || {
        restic_calls(&fx.drive, "backup") > backups
    });
    let snapshots = restic_calls(&fx.drive, "snapshots");
    assert_eq!(
        drive_line(&fx, &id),
        line(
            &format!("backup.drive.{id}"),
            "skipped",
            "backup drive BLUE: connected; its backups aren't opened while a backup or a \
             restore runs"
        )
    );
    assert_eq!(restic_calls(&fx.drive, "snapshots"), snapshots);
    write_file(&release, b"");
    let waited = app.tool("job.wait", json!({"job_id": job, "timeout_s": 60}), None);
    assert_eq!(
        waited["structured"]["job"]["status"], "succeeded",
        "{waited}"
    );
    drop(app);
    fx.stop();
}

/// A drive a stopped core left that is still checked is a warning, its backups unopened.
#[test] // spec: OPS-103, OPS-050
fn the_doctor_warns_of_a_drive_still_checked() {
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    fx.drive.mounted.store(false, Ordering::SeqCst);
    fx.start();
    let mut app = fx.app();
    assert_eq!(checking(&mut app), std::slice::from_ref(&id));
    wait_until("the pass finds the drive away", || {
        add_refused(&mut app, GUID2) == AWAY_BLUE
    });
    assert_eq!(
        drive_line(&fx, &id),
        line(
            &format!("backup.drive.{id}"),
            "warning",
            "backup drive BLUE: LILITH is checking this drive's backups"
        )
    );
    drop(app);
    fx.stop();
}

/// Destinations that can't be read are one problem line with nothing after it, naming the line
/// a TOML parse error points at; what a drive's runs learned that can't be read is the drive's
/// problem and the age's, never "none yet".
#[test] // spec: OPS-103
fn the_doctor_reports_records_it_cant_read() {
    let mut fx = Fx::new();
    let mut app = fx.app();
    let id = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    let tool = line(
        "backup.restic",
        "ok",
        "backup tool: restic 0.20.0, matching its pin",
    );
    let unread = Arc::new(AtomicBool::new(true));
    {
        let unread = unread.clone();
        fx.fp.on(
            "backup.learned_read",
            Box::new(move || {
                if unread.load(Ordering::SeqCst) {
                    Err(std::io::Error::other("the test fails the read"))
                } else {
                    Ok(())
                }
            }),
        );
    }
    assert_eq!(
        backup_lines(&fx),
        [
            tool.clone(),
            line(
                &format!("backup.drive.{id}"),
                "problem",
                "backup drive BLUE: LILITH's record of its backups can't be read"
            ),
            line(
                "backup.age",
                "problem",
                "last backup: LILITH's record of its backups can't be read"
            ),
        ]
    );
    unread.store(false, Ordering::SeqCst);

    fx.env.suite_toml_set("[backup]\ndestinations = 5\n");
    assert_eq!(
        backup_lines(&fx),
        [
            tool.clone(),
            line(
                "backup.destinations",
                "problem",
                "backups: the list of backup drives in suite.toml is damaged"
            ),
        ]
    );
    // Text that isn't TOML is written as text (`suite_toml_set` merges only TOML), the
    // workspace registry before it kept: a table header that never closes, two lines on.
    // The connection is made first: a core can't take a new one while the registry in
    // suite.toml can't be read.
    let mut cli = fx.cli();
    let file = fx.env.env.suite_toml();
    let kept = std::fs::read_to_string(&file).unwrap();
    let kept = kept.trim_end();
    let broken = kept.lines().count() + 2;
    write_file(
        &file,
        format!("{kept}\n\n[backup.destinations.dst_0a1b2c3d\nkind = 'drive'\n").as_bytes(),
    );
    let out = cli.tool_ok("workspace.doctor", json!({"fix": false}), Some(&next_key()));
    let damaged: Vec<_> = out["checks"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["id"].as_str().unwrap().starts_with("backup."))
        .map(|c| {
            assert_owner_words(c["id"].as_str().unwrap(), c["detail"].as_str().unwrap());
            line(
                c["id"].as_str().unwrap(),
                c["state"].as_str().unwrap(),
                c["detail"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        damaged,
        [
            tool,
            line(
                "backup.destinations",
                "problem",
                &format!(
                    "backups: the list of backup drives in suite.toml is damaged near line {broken}"
                ),
            ),
        ]
    );
    drop(app);
    fx.stop();
}
