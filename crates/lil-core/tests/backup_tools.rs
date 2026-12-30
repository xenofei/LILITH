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
//!
//! This file is the fixture; the tests are in its modules, by subject.

#[path = "backup_tools/add.rs"]
mod add;
#[path = "backup_tools/agents.rs"]
mod agents;
mod common;
#[path = "backup_tools/damaged_entry.rs"]
mod damaged_entry;
#[path = "backup_tools/doctor.rs"]
mod doctor;
#[path = "backup_tools/faults.rs"]
mod faults;
#[path = "backup_tools/keys_and_marks.rs"]
mod keys_and_marks;
#[path = "backup_tools/left.rs"]
mod left;
#[path = "backup_tools/owner_words.rs"]
mod owner_words;
#[path = "backup_tools/reconnect.rs"]
mod reconnect;
#[path = "backup_tools/replay.rs"]
mod replay;
#[path = "backup_tools/runs.rs"]
mod runs;
#[path = "backup_tools/sheet.rs"]
mod sheet;
#[path = "backup_tools/two_drives.rs"]
mod two_drives;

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
    /// Whether the second drive is plugged in.
    mounted2: Arc<AtomicBool>,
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
            mounted2: Arc::new(AtomicBool::new(true)),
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
        let (mounted2, fixed2) = (self.mounted2.clone(), self.fixed2.clone());
        let swapped = self.swapped.clone();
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
                    let second = mounted2.load(Ordering::SeqCst).then(|| Volume {
                        guid: GUID2.into(),
                        root: root2.clone(),
                        label: "RED".into(),
                        disks: vec![8],
                        fixed: fixed2.load(Ordering::SeqCst),
                        free_bytes: 1 << 40,
                    });
                    first.into_iter().chain(second).collect()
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
    run_backup_with(app, json!({}))
}

/// [`run_backup`] with `args`.
fn run_backup_with(app: &mut TestApp, args: Value) -> Value {
    let submitted = app.tool("backup.run", args, Some(&next_key()));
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

/// Waits until the default workspace's open has recorded its id in `suite.toml` (a write the
/// open makes once, after the app connected): a test that counts `suite.toml`'s writes starts
/// counting after it.
fn wait_id_recorded(fx: &Fx) {
    let id = fx.env.workspace_id(&fx.ws);
    wait_until("the workspace's open records its id", || {
        fx.env.env.read_suite_toml().is_ok_and(|t| t.contains(&id))
    });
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

/// Clears its flag when dropped, a panic's unwinding included.
struct ClearOnDrop(Arc<AtomicBool>);

impl Drop for ClearOnDrop {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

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

/// A recovery sheet's password as a person might type it: in groups, in lower case.
const SHEET: &str = "abcd efgh ijkl mnop qrst uvwx yz23 4567 abcd efgh ijkl mnop qrst";
/// [`SHEET`] as restic takes it.
const SHEET_RESTIC: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567ABCDEFGHIJKLMNOPQRST";

const MARKS_UNREAD_WORDS: &str = "LILITH couldn't read which backup drives it is still checking. \
                                  Start LILITH again before adding a drive.";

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

// ---------------------------------------------------------------------------------------------
// lil doctor's backup checks (workspace.doctor).
// ---------------------------------------------------------------------------------------------

/// Damages the entry of the drive `id` in `suite.toml`, as a hand edit would: its `volume_guid`
/// goes, and every other line stays.
fn damage_entry(fx: &Fx, id: &str) {
    let suite = fx.env.env.suite_toml();
    let whole = std::fs::read_to_string(&suite).unwrap();
    let mut its = false;
    let mut kept = String::new();
    for l in whole.lines() {
        if l.starts_with('[') {
            its = l.contains(id);
        }
        if !(its && l.starts_with("volume_guid")) {
            kept.push_str(l);
            kept.push('\n');
        }
    }
    assert_ne!(kept.lines().count(), whole.lines().count(), "{whole}");
    write_file(&suite, kept.as_bytes());
}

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
