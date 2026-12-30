//! The core's detectors (QA-109; Appendix M "Detectors"): one registry of named detectors, each
//! with an id, the code it raises, its interval and its run ([`Detector`]).
//!
//! - **The detectors** ([`registry`]): `disk_filling` ([`disk`]), `job_held` ([`queue`]),
//!   `engine_exited` ([`engine`]), `telemetry_memory_only` ([`telemetry`]), `log_capped`
//!   ([`logs`]) and `git_lock` ([`git_lock`], ARCH-083's stale lock), at the thresholds of
//!   Appendix M's Values. `frozen_interface` runs in the app (App reports), and the core
//!   records its heartbeat.
//! - **They only report** (QA-109): a run is handed reads alone ([`DetectorSources`], the
//!   diagnostics' own sources), holds no tool and no registry, and so can call no tool; what it
//!   reads (a volume's free space, the queue, the engine's exit, the telemetry's store, the
//!   log files, a git lock's age and whether it is held, whether git runs) it only reads.
//! - **A run** ([`Diagnostics::run_detector`]): one detector at a time, each inside an `internal`
//!   span (its 10 s budget), as a check's run is. What it saw is a list of subjects ([`Seen`]),
//!   each a fault, healthy or unread, at a place and with a key of its own (a volume, a job id,
//!   an engine, a database, a process's log):
//!   - a **fault** opens or adds to the finding of the detector's code at its place, through the
//!     core's reporting route, with an operation of the detector's id on that key. A fault that
//!     goes on is reported once, at the run that first saw it (once per core run), and again at
//!     each run while its finding carries a claim, so a claimed fix that didn't hold comes back
//!     (QA-114);
//!   - a **healthy** subject verifies the open finding at its place at once, with or without a
//!     claim, as a check's pass does ([`super::Findings::pass`]), unless a fault was seen at the
//!     same place in the same run. A healthy subject verifies only its own place's finding: a
//!     volume's, a process's log's. A code a detector raises is verified only so: the route's
//!     good runs ([`super::GOOD_RUNS`]) are for codes no detector or check tests, also when the
//!     code is a background one ([`raises`]);
//!   - an **unread** subject, one the run couldn't read (or whose read settles nothing), changes
//!     nothing: a fault the last run saw goes on, so its next fault is no new occurrence.
//! - **The heartbeat** (QA-117): each run writes the detector's (`heartbeats`: its id, its last
//!   run and its interval), kept across restarts, which Diagnostics' own health reads; once the
//!   detectors run by themselves, one with no run for twice its interval is late
//!   ([`super::health`]).
//! - **By themselves** ([`run_by_themselves`]): every detector at the core's start, then every
//!   [`DETECTOR_INTERVAL`] (a test channel's `LIL_TEST_DETECTORS_EVERY_MS`), each in turn. A
//!   run starts no call and holds no blocker, so the detectors never keep the core running
//!   (ARCH-020). Without them (a test channel without `LIL_TEST_DETECTORS_EVERY_MS`) no
//!   detector's heartbeat is watched.

mod disk;
mod engine;
pub(super) mod git_lock;
mod logs;
mod queue;
mod telemetry;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::Duration;

use lil_protocol::{CodeSpec, SpanKind, SpanStatus, codes};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

pub use disk::{
    DISK_LOW_BYTES, FULL_WITHIN, MODEL_FOLDER, RATE_WINDOW, VOLUME_READ_TIMEOUT, WORKSPACE_FOLDER,
};
pub use queue::JOB_HELD_AFTER;

use super::checks::SpanGuard;
use super::findings::claimed_entry;
use super::store::{HeartbeatRow, Row, ms};
use super::{Component, Diagnostics, Place, lock};
use crate::events::{Op, Reporter};
use crate::store::GitGate;

/// How often each of the core's detectors runs (Appendix M "Values").
pub const DETECTOR_INTERVAL: Duration = Duration::from_secs(60);

/// The detector that runs in the app, whose heartbeat the core records from the app's report.
pub const APP_DETECTORS: [&str; 1] = ["frozen_interface"];

/// What a detector saw of one subject.
#[derive(Debug, Clone, PartialEq)]
pub enum Observed {
    /// Its fault, with the occurrence's message and data (`null` for none).
    Fault { message: String, data: Value },
    /// Healthy: a pass of its key.
    Healthy,
    /// It couldn't be read this run, or what was read settles nothing: neither a fault nor a
    /// pass, and a fault the last run saw goes on (module docs).
    Unread,
}

/// One subject a detector's run looked at (module docs).
#[derive(Debug, Clone, PartialEq)]
pub struct Seen {
    pub component: Component,
    /// The place's subject.
    pub subject: String,
    /// The subject of the operation's key: the volume, the job id, the engine, the database or
    /// the process's log.
    pub key: String,
    pub observed: Observed,
}

/// What a detector's run returns.
pub type DetectorFuture<'a> = Pin<Box<dyn Future<Output = Vec<Seen>> + Send + 'a>>;
/// A detector's run: it reads, through the diagnostics' sources, and reports nothing itself.
pub type DetectorFn = for<'a> fn(&'a Diagnostics) -> DetectorFuture<'a>;

/// One detector (Appendix M: `Detector {id, code, interval, run}`).
#[derive(Clone, Copy)]
pub struct Detector {
    pub id: &'static str,
    /// The code its findings have.
    pub code: &'static CodeSpec,
    /// How often it runs by itself.
    pub interval: Duration,
    pub run: DetectorFn,
}

impl std::fmt::Debug for Detector {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Detector")
            .field("id", &self.id)
            .field("code", &self.code.code)
            .finish_non_exhaustive()
    }
}

/// The core's detectors (module docs).
const REGISTRY: [Detector; 6] = [
    detector("disk_filling", &codes::DISK_FILLING, disk::run),
    detector("job_held", &codes::JOB_HELD, queue::run),
    detector("engine_exited", &codes::ENGINE_EXITED, engine::run),
    detector(
        "telemetry_memory_only",
        &codes::TELEMETRY_MEMORY_ONLY,
        telemetry::run,
    ),
    detector("log_capped", &codes::LOG_CAPPED, logs::run),
    detector("git_lock", &codes::GIT_LOCK_STALE, git_lock::run),
];

const fn detector(id: &'static str, code: &'static CodeSpec, run: DetectorFn) -> Detector {
    Detector {
        id,
        code,
        interval: DETECTOR_INTERVAL,
        run,
    }
}

/// The core's detectors (module docs).
pub fn registry() -> Vec<Detector> {
    REGISTRY.to_vec()
}

/// Whether a detector of the registry raises `code`: then only that detector's healthy run
/// verifies its findings, never a good run of the reporting route (module docs).
pub fn raises(code: &str) -> bool {
    REGISTRY.iter().any(|d| d.code.code == code)
}

/// The folders whose volumes `disk_filling` watches, each with what it is ([`WORKSPACE_FOLDER`],
/// "the local data", [`MODEL_FOLDER`]).
pub type Folders = Arc<dyn Fn() -> Vec<(&'static str, PathBuf)> + Send + Sync>;
/// Reads the volume that holds a folder: its id and the bytes free (`Err`: why it can't).
pub type ReadVolume = Arc<dyn Fn(&Path) -> Result<VolumeRead, String> + Send + Sync>;
/// The queued jobs held now by a lane's pause or a restart, each with when its hold began (Unix
/// seconds; `Jobs::held_jobs`).
pub type HeldJobs = Arc<dyn Fn() -> Vec<(String, i64)> + Send + Sync>;

/// One open workspace's git lock, as `git_lock` and the fix "Remove the stale lock" read it.
#[derive(Debug, Clone)]
pub struct WorkspaceGit {
    /// The workspace's id: the finding's place.
    pub id: String,
    /// The workspace folder, which the fix's confirmation names with the workspace's name.
    pub root: PathBuf,
    pub gate: Arc<GitGate>,
}

/// The open workspaces' git locks.
pub type GitLocks = Arc<dyn Fn() -> Vec<WorkspaceGit> + Send + Sync>;
/// Whether a git process runs now (`Err`: why that can't be told).
pub type GitRunning = Arc<dyn Fn() -> Result<bool, String> + Send + Sync>;

/// Whether a git process (`git.exe`) runs now on this PC, from the process list; a list that
/// can't be read whole is an `Err`, never "no". Read only.
pub fn git_running() -> Result<bool, String> {
    lil_platform::process::image_running("git.exe").map_err(|e| e.to_string())
}

/// The place subject of every network share: `volume:network` (Appendix M "Detectors").
pub const NETWORK_VOLUME: &str = "network";

/// One read of a volume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeRead {
    /// The volume's GUID, or for one without (a network share) its root: what tells volumes
    /// apart, its key.
    pub id: String,
    /// Whether it is a network share (no GUID): then its place is [`NETWORK_VOLUME`]'s, one for
    /// every share.
    pub network: bool,
    pub free_bytes: u64,
}

/// Reads the volume that holds `path` (or would hold it): its GUID and its free bytes. Read
/// only.
pub fn read_volume(path: &Path) -> Result<VolumeRead, String> {
    let free_bytes = lil_platform::volume::free_bytes(path).map_err(|e| e.to_string())?;
    let (id, network) = match lil_platform::volume::volume_guid(path) {
        Ok(guid) => (guid, false),
        Err(_) => (
            lil_platform::volume::volume_root(path)
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .into_owned(),
            true,
        ),
    };
    Ok(VolumeRead {
        id,
        network,
        free_bytes,
    })
}

/// What the detectors read (module docs); the engines and the telemetry come from the
/// diagnostics' own sources.
#[derive(Clone)]
pub struct DetectorSources {
    pub folders: Folders,
    /// Whether [`MODEL_FOLDER`] isn't among them because the settings that name it couldn't be
    /// read: which volumes hold the folders can't be told then.
    pub models_unread: bool,
    pub volume: ReadVolume,
    pub held_jobs: HeldJobs,
    /// How long a held job waits before it is a finding: [`JOB_HELD_AFTER`], or a test
    /// channel's `LIL_TEST_JOB_HELD_SECS`.
    pub job_held_after: Duration,
    /// The open workspaces' git gates (`git_lock`).
    pub git_locks: GitLocks,
    /// Whether git runs now: [`git_running`], or a test channel's `LIL_TEST_GIT_RUNNING`.
    pub git_running: GitRunning,
}

impl Default for DetectorSources {
    fn default() -> DetectorSources {
        DetectorSources {
            folders: Arc::new(Vec::new),
            models_unread: false,
            volume: Arc::new(read_volume),
            held_jobs: Arc::new(Vec::new),
            job_held_after: JOB_HELD_AFTER,
            git_locks: Arc::new(Vec::new),
            git_running: Arc::new(git_running),
        }
    }
}

/// The detectors a [`Diagnostics`] runs, set once ([`Diagnostics::set_detectors`]).
pub(super) struct Detectors {
    list: Vec<Detector>,
    sources: DetectorSources,
}

/// What the detectors remember between runs, in memory (a core's start begins again).
#[derive(Default)]
struct Memory {
    /// The (detector, key) pairs whose fault the last run saw.
    faulty: BTreeSet<(&'static str, String)>,
    /// Each volume's reads, oldest first: (the monotonic time, the bytes free).
    volumes: BTreeMap<String, VecDeque<(Duration, u64)>>,
    /// The newest engine exit reported ([`crate::engines::comfyui::supervisor::EngineExit`]'s
    /// `seq`).
    exit_seen: u64,
    /// The volume each folder was on at its last read (`disk_filling`): what a folder that
    /// can't be read now leaves unread.
    folder_volumes: BTreeMap<PathBuf, (String, bool)>,
    /// The folders whose volume read still runs (one that stalled past its timeout): not read
    /// again until it ends.
    reading: Arc<Mutex<BTreeSet<PathBuf>>>,
}

/// The detectors' state inside [`Diagnostics`].
pub(super) struct DetectorBook {
    set: OnceLock<Detectors>,
    /// Each heartbeat's last run (Unix ms), as the store kept it and as this core's runs set it.
    last: Mutex<BTreeMap<String, i64>>,
    /// One detector runs at a time.
    one: tokio::sync::Mutex<()>,
    memory: Mutex<Memory>,
}

impl DetectorBook {
    /// The last runs the heartbeats of `rows` keep.
    pub(super) fn new(rows: Vec<HeartbeatRow>) -> DetectorBook {
        DetectorBook {
            set: OnceLock::new(),
            last: Mutex::new(rows.into_iter().map(|r| (r.id, r.last_run_ms)).collect()),
            one: tokio::sync::Mutex::new(()),
            memory: Mutex::new(Memory::default()),
        }
    }
}

/// A detector's heartbeat (QA-117), as [`Diagnostics::detector_heartbeats`] gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectorBeat {
    pub id: &'static str,
    /// Its last run (Unix ms), also by an earlier core; `None`: never.
    pub last_run_ms: Option<i64>,
    pub interval_s: u64,
}

impl Diagnostics {
    /// Sets the detectors it runs and what they read (the server's [`registry`]), once. A
    /// second call is a bug: a debug build panics, a release build keeps the first set.
    pub fn set_detectors(&self, list: Vec<Detector>, sources: DetectorSources) {
        let set = self.detectors.set.set(Detectors { list, sources }).is_ok();
        debug_assert!(set, "Diagnostics::set_detectors called twice");
    }

    /// The detectors' sources, once set (the fix "Remove the stale lock" reads the git locks
    /// through them too).
    pub(super) fn detector_sources(&self) -> Option<&DetectorSources> {
        self.detectors.set.get().map(|d| &d.sources)
    }

    /// Runs detector `id` (module docs); `false` when no detector set has that id.
    pub async fn run_detector(&self, id: &str) -> bool {
        let Some(detector) = self
            .detectors
            .set
            .get()
            .and_then(|d| d.list.iter().find(|d| d.id == id))
            .copied()
        else {
            return false;
        };
        self.run_detector_once(&detector).await;
        true
    }

    /// Runs every detector set, in turn.
    pub async fn run_detectors(&self) {
        let list = self
            .detectors
            .set
            .get()
            .map(|d| d.list.clone())
            .unwrap_or_default();
        for detector in &list {
            self.run_detector_once(detector).await;
        }
    }

    /// Each detector set, with its heartbeat (QA-117).
    pub fn detector_heartbeats(&self) -> Vec<DetectorBeat> {
        let last = lock(&self.detectors.last);
        self.detectors
            .set
            .get()
            .map(|d| d.list.as_slice())
            .unwrap_or_default()
            .iter()
            .map(|d| DetectorBeat {
                id: d.id,
                last_run_ms: last.get(d.id).copied(),
                interval_s: d.interval.as_secs(),
            })
            .collect()
    }

    /// Runs `detector`, one at a time, inside an `internal` span (module docs). The span ends
    /// when the run does, also when it is dropped mid-run (a drain stops the loop).
    async fn run_detector_once(&self, detector: &Detector) {
        let _one = self.detectors.one.lock().await;
        let span = SpanGuard {
            events: &self.events,
            span: self.events.open_span(SpanKind::Internal, Vec::new()),
        };
        span.span.clone().scope(self.detect(detector)).await;
        span.span.set_status(SpanStatus::Ok);
    }

    async fn detect(&self, detector: &Detector) {
        let at_ms = ms(self.clock.utc_now());
        let seen = (detector.run)(self).await;
        self.judge(detector, seen);
        lock(&self.detectors.last).insert(detector.id.to_string(), at_ms);
        self.detector_ran(detector.id);
        self.store.write(vec![Row::Heartbeat(HeartbeatRow {
            id: detector.id.to_string(),
            last_run_ms: at_ms,
            interval_s: detector.interval.as_secs(),
        })]);
    }

    /// Reports each fault `detector` saw, and passes each healthy subject (module docs).
    fn judge(&self, detector: &Detector, seen: Vec<Seen>) {
        let code = detector.code;
        let is_fault = |s: &Seen| matches!(s.observed, Observed::Fault { .. });
        let fault_places: BTreeSet<Place> = seen
            .iter()
            .filter(|s| is_fault(s))
            .map(|s| Place::new(s.component, &s.subject))
            .collect();
        // Kept: the faults seen again, and those of subjects this run couldn't read.
        let kept_keys: BTreeSet<&str> = seen
            .iter()
            .filter(|s| is_fault(s) || s.observed == Observed::Unread)
            .map(|s| s.key.as_str())
            .collect();
        // A fault this run read and didn't see again has ended: seen again later, it is new.
        lock(&self.detectors.memory)
            .faulty
            .retain(|(id, key)| *id != detector.id || kept_keys.contains(key.as_str()));
        for s in seen {
            let place = Place::new(s.component, &s.subject);
            match s.observed {
                Observed::Fault { message, data } => {
                    let op = Op::new(detector.id, &s.key);
                    let new = lock(&self.detectors.memory)
                        .faulty
                        .insert((detector.id, s.key.clone()));
                    if new || self.claimed_at(code, &place) {
                        Reporter::report(self, code, s.component, &s.subject, op, &message, data);
                    }
                }
                Observed::Healthy => {
                    // Verifies the finding at this subject's place alone, as a check's pass
                    // does, with or without a claim.
                    if !fault_places.contains(&place) {
                        self.change(|f, now_ms, fx| f.pass(code.code, &place, now_ms, fx));
                    }
                }
                Observed::Unread => {}
            }
        }
    }

    /// Whether the open finding of `code` at `place` carries a claim.
    pub(super) fn claimed_at(&self, code: &CodeSpec, place: &Place) -> bool {
        lock(&self.claimed).contains_key(&claimed_entry(code.code, place.as_str()))
    }
}

/// Runs the detectors by themselves (module docs) until `stop`: every one now, then every
/// `every`. From now their heartbeats are watched ([`Diagnostics::watch_detectors`]).
pub async fn run_by_themselves(
    diagnostics: Weak<Diagnostics>,
    every: Duration,
    stop: CancellationToken,
) {
    if let Some(d) = diagnostics.upgrade() {
        d.watch_detectors();
    }
    loop {
        let Some(d) = diagnostics.upgrade() else {
            return;
        };
        tokio::select! {
            () = stop.cancelled() => return,
            () = d.run_detectors() => {}
        }
        drop(d);
        tokio::select! {
            () = stop.cancelled() => return,
            () = tokio::time::sleep(every) => {}
        }
    }
}
