//! Diagnostics watches itself (QA-117; Appendix M "Diagnostics watches itself"):
//! `diagnostics.health`'s counts, each detector's and check's heartbeat and when it is late, and
//! the clock jumps.
//!
//! - **The counts** ([`Diagnostics::health`]): the events the bus dropped, by reason, and those of
//!   a kind the event registry doesn't declare; the store's writes that didn't reach the file,
//!   its size against [`STORE_CAP`] and its pinned evidence against [`PINNED_CAP`], and whether
//!   it is on the file (`ok`) or keeps this run in memory (`memory_only`).
//! - **The heartbeats**: each detector's and check's last run (the `heartbeats` table, also an
//!   earlier core's), and each app detector's last `{heartbeat}` report in this core (held in
//!   memory per caller kind, never in the table: [`crate::events::AppHeartbeats`]), listed as
//!   `<caller>/<name>` (`ui:image/frozen_interface`). Each is watched only where what runs it runs
//!   by itself, in a window that begins when that starts, and its time counts only while the PC
//!   is awake (the clock's monotonic time less what it slept), so neither a wall clock that
//!   jumps nor a PC that slept makes one late. A step between two readings of the clocks more
//!   than 2 s longer than the watch's interval is a stall (the core was suspended or starved, or
//!   a sleep went unseen): the next watch judges nothing, so the loops get one interval to run
//!   again, unless the watch before it judged nothing, so at least every second watch judges;
//!   a step of more than [`LATE_AFTER`] times the interval counts as one interval. Each watch
//!   reads the clocks again at its very end, so a step between two watches is the interval plus
//!   the timer's lateness and the hand-off to the next watch.
//!   - a **core detector** once the detectors run by themselves (never on a test channel without
//!     `LIL_TEST_DETECTORS_EVERY_MS`, where they write no heartbeat unless a test runs them);
//!   - a **check** once the checks run by themselves (never on a test channel), counted in quiet
//!     time: the awake time while the core has been quiet ([`super::checks::Quiet`]: no call or
//!     job, an app connected) for [`IDLE_AFTER`] or longer, the time the idle checks may run
//!     (QA-108). So a day with no app open, or a long batch with one open, makes none late. A
//!     try that was `skipped` (no default workspace, or `torch_build` while the engine is
//!     stopped) writes no heartbeat but counts here: it ran, with nothing it could check. A
//!     `doctor_only` check is never watched and has no say in verification;
//!   - an **app detector** (`frozen_interface`) from its first heartbeat in this core, while an
//!     app of its caller kind is connected, its window beginning at that app's connection; and,
//!     after a core restart, one that a claimed finding at its app's place waits on, from that
//!     app's connection even before its first heartbeat here: each heartbeat its occurrences name
//!     in `data.heartbeats` that this build knows (`APP_HEARTBEATS`), none when they name only
//!     heartbeats it doesn't know, and every known one only when no occurrence has
//!     `data.heartbeats` at all. The finding comes back when one it waits on stays silent for
//!     twice its interval, and is verified at the first on-time beat of a known heartbeat at
//!     its place (every due there on time). Once the claim goes, those heartbeats are late no
//!     longer.
//! - **Late** at [`LATE_AFTER`] times its interval after its last beat in its window, or after
//!   the window began with none: a heartbeat that becomes late is reported as
//!   `diagnostics.heartbeat_missed` at the place of the process that runs it, `process:lil-core`
//!   for the core's detectors and checks and `process:lil-<app>` for an app's, one occurrence per
//!   watch naming each that became late (`data.heartbeats`), and again at each watch while its
//!   finding carries a claim and one is late. It stays late until it beats on time. The finding
//!   is verified once every heartbeat at its place is watched and has beaten on time in its
//!   window, never by time alone (QA-114): after the core restarts, once each detector and check
//!   has run again; after an app reconnects (or the core restarts while the finding is
//!   claimed), once it beats again. `diagnostics.health`'s `late` is as the last watch judged
//!   it. A closed app's heartbeat
//!   leaves its finding as it is. On a test channel with `LIL_TEST_DETECTORS_EVERY_MS` the
//!   checks are unwatched, so a finding at the core's place is never verified there. At an app's
//!   place the finding offers no fix ([`super::fixes_at`]).
//! - **A clock jump** ([`CLOCK_JUMP`]): at each watch, the wall clock and the monotonic clock
//!   moved by amounts more than 2 s apart (time the PC slept aside). It is a marker, not a
//!   finding: one `diagnostics` `clock_jump {wall_ms, monotonic_ms}` (how far each moved since the
//!   last watch), counted in `clock_jumps`, and the snooze timer reads the clock again
//!   ([`Diagnostics::clock_moved`]).
//! - **The watch** ([`watch_by_itself`]): with the detectors, every
//!   [`super::detectors::DETECTOR_INTERVAL`] (a test channel's `LIL_TEST_DETECTORS_EVERY_MS`);
//!   each watch also publishes `diagnostics` `health` (the fields of `diagnostics.health`) when a
//!   count, the store's state or a heartbeat's lateness changed since the last, or a finding
//!   became not checked any more or is checked again ([`super::findings`]), which has no event of
//!   its own: an open panel reads the findings again.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, MutexGuard, OnceLock, Weak};
use std::time::Duration;

use lil_platform::Clock;
use lil_protocol::app::APP_HEARTBEATS;
use lil_protocol::codes;
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use super::checks::{IDLE_AFTER, Quiet, Runs};
use super::store::{PINNED_CAP, STORE_CAP, ms};
use super::{
    Component, DIAGNOSTICS_TOPIC, Diagnostics, MAX_SHOWN_OCCURRENCES, Place, STORE_PROCESS,
    finding_key, lock,
};
use crate::telemetry::format_ts;

/// A heartbeat is late at this many times its interval (Appendix M "Values").
pub const LATE_AFTER: u32 = 2;
/// A clock jump: the wall clock and the monotonic clock disagree by more than this (Appendix M
/// "Values").
pub const CLOCK_JUMP: Duration = Duration::from_secs(2);
/// A step between two readings of the clocks more than this longer than the watch's interval is
/// a stall: the core was suspended or starved (module docs).
const STALL_SLACK: Duration = Duration::from_secs(2);

/// Diagnostics' own health (QA-117), as `diagnostics.health` returns it (module docs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Health {
    /// The events the core dropped since it started, by reason: `client_queue_full`,
    /// `payload_too_large` and `store_queue_full`, each listed.
    pub dropped: BTreeMap<String, u64>,
    /// The events the core published of a kind the event registry doesn't declare.
    pub unknown_kinds: u64,
    /// The store's writes this run that didn't reach the file: a failed open, each batch or
    /// prune that failed on the file, and each batch kept in memory after that.
    pub store_write_failures: u64,
    /// The bytes of the store's pages in use.
    pub store_bytes: u64,
    /// The store's cap (100 MB).
    pub store_cap: u64,
    /// The open and recently fixed findings' evidence, which the age and the size don't prune.
    pub pinned_bytes: u64,
    /// The pinned evidence's cap (50 MB).
    pub pinned_cap: u64,
    /// Each detector's and check's heartbeat, then each app detector's.
    pub heartbeats: Vec<Heartbeat>,
    /// The clock jumps seen since the core started.
    pub clock_jumps: u64,
    /// Whether the store is on its file or keeps this run in memory.
    pub store: StoreState,
}

/// One heartbeat in [`Health`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Heartbeat {
    /// A detector's or check's id, or an app detector's `<caller>/<name>`.
    pub id: String,
    /// Its last run (RFC 3339 UTC), also by an earlier core; null for never.
    pub last_run: Option<String>,
    pub interval_s: u64,
    /// No heartbeat for [`LATE_AFTER`] times its interval, as the last watch judged it (module
    /// docs).
    pub late: bool,
}

/// Where the store keeps this run's rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StoreState {
    Ok,
    MemoryOnly,
}

/// What Diagnostics knows of its own watch (module docs), inside [`Diagnostics`].
pub(super) struct Watch {
    state: Mutex<WatchState>,
    /// How long the core has been quiet with an app connected ([`super::checks::Quiet`]), from
    /// when the checks run by themselves.
    quiet: OnceLock<Quiet>,
}

impl Watch {
    pub(super) fn new(clock: &dyn Clock) -> Watch {
        let slept = clock.slept();
        let monotonic = clock.monotonic();
        Watch {
            state: Mutex::new(WatchState {
                monotonic_at: monotonic,
                slept_at: slept,
                awake: Duration::ZERO,
                every: None,
                stalled: false,
                skipped: false,
                apps: BTreeMap::new(),
                quiet_time: Duration::ZERO,
                quiet_at: Duration::ZERO,
                detectors_from: None,
                checks_from: None,
                detector_runs: BTreeMap::new(),
                check_tries: BTreeMap::new(),
                app_beats: BTreeMap::new(),
                late: BTreeMap::new(),
                clocks: (ms(clock.utc_now()), monotonic, slept),
                clock_jumps: 0,
                shown: None,
            }),
            quiet: OnceLock::new(),
        }
    }
}

/// An app connected now.
struct App {
    /// Its caller kind (`ui:<app>`).
    caller: String,
    /// When it said hello: the awake time, and the clock's monotonic time.
    awake: Duration,
    monotonic: Duration,
}

struct WatchState {
    /// The clock's monotonic time and time asleep at the last reading (the time asleep as last
    /// read, when it can't be read now).
    monotonic_at: Duration,
    slept_at: Option<Duration>,
    /// The awake time, from the watch's start: it never goes back.
    awake: Duration,
    /// How often the watch runs ([`Diagnostics::watch_every`]): a stretch with no reading for
    /// more than [`LATE_AFTER`] times that counts as that once.
    every: Option<Duration>,
    /// A step more than [`STALL_SLACK`] longer than `every` since the last watch: the next
    /// watch judges nothing, unless the watch before it judged nothing.
    stalled: bool,
    /// The last watch judged nothing: the next one judges, whatever its step.
    skipped: bool,
    /// The apps connected now, by connection.
    apps: BTreeMap<u64, App>,
    /// The quiet time (module docs), counted up to the awake time `quiet_at`.
    quiet_time: Duration,
    quiet_at: Duration,
    /// When the detectors began to run by themselves (awake time); `None`: they don't.
    detectors_from: Option<Duration>,
    /// When the checks began to run by themselves (quiet time); `None`: they don't.
    checks_from: Option<Duration>,
    /// Each detector's last run in this core (awake time).
    detector_runs: BTreeMap<String, Duration>,
    /// Each check's last try in this core, `skipped` included (quiet time).
    check_tries: BTreeMap<String, Duration>,
    /// Each app detector's last heartbeat seen at a watch, by (caller, name): its monotonic
    /// stamp, and the awake time a watch first saw it.
    app_beats: BTreeMap<(String, String), (Duration, Duration)>,
    /// The heartbeats late now, by the place of their finding.
    late: BTreeMap<String, BTreeSet<String>>,
    /// The wall clock (Unix ms), the monotonic clock and the time asleep at the last watch.
    clocks: (i64, Duration, Option<Duration>),
    clock_jumps: u64,
    /// What the last watch saw of the health ([`signature`]).
    shown: Option<Value>,
}

impl WatchState {
    /// The awake time now (module docs): the monotonic clock's step since the last reading,
    /// less what the PC slept in it. A step more than [`STALL_SLACK`] longer than the watch's
    /// interval (the core was suspended or starved, or a sleep went unseen) makes the next watch
    /// judge nothing, unless the one before it judged nothing; one longer than [`LATE_AFTER`]
    /// times the interval counts as one interval. Each watch reads the clocks again at its very
    /// end, so a step between two watches is the interval plus the timer's lateness and the
    /// hand-off to the next watch.
    fn awake(&mut self, clock: &dyn Clock) -> Duration {
        let monotonic = clock.monotonic();
        let mut step = monotonic.saturating_sub(self.monotonic_at);
        self.monotonic_at = monotonic;
        if let Some(slept) = clock.slept() {
            if let Some(was) = self.slept_at {
                step = step.saturating_sub(slept.saturating_sub(was));
            }
            self.slept_at = Some(slept);
        }
        if let Some(every) = self.every
            && step > every + STALL_SLACK
        {
            self.stalled = true;
            if step > every * LATE_AFTER {
                step = every;
            }
        }
        self.awake += step;
        self.awake
    }

    /// Counts the quiet time up to now, `quiet` being how long the core has been quiet with an
    /// app connected (`None`: it isn't): of the awake time since the last count, the part that
    /// lies [`IDLE_AFTER`] or more into that quiet stretch.
    fn count_quiet(&mut self, quiet: Option<Duration>) {
        let since = self.awake.saturating_sub(self.quiet_at);
        if let Some(quiet) = quiet {
            self.quiet_time += since.min(quiet.saturating_sub(IDLE_AFTER));
        }
        self.quiet_at = self.awake;
    }
}

/// How a heartbeat stands now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Judged {
    Late,
    /// It beat since its window began, and not too long ago.
    OnTime,
    /// It hasn't beaten since its window began, which began too recently for it to be late.
    Waiting,
    /// What runs it doesn't run by itself here (or its app isn't connected): neither late nor
    /// on time.
    Unwatched,
    /// Never watched (a `doctor_only` check): it has no say in its place's verification.
    Never,
}

/// One heartbeat, judged.
struct Due {
    id: String,
    place: Place,
    last_run_ms: Option<i64>,
    interval: Duration,
    judged: Judged,
}

/// A report of `diagnostics.heartbeat_missed` a watch makes at `place`: `beats`, each with its
/// interval; `only_if_claimed`, for those still late, made only while its finding carries a claim.
struct Missed {
    place: Place,
    beats: Vec<(String, Duration)>,
    only_if_claimed: bool,
}

/// How a heartbeat whose window began at `from` stands at `now`: `beat` is its last beat since
/// then, if any. Late at [`LATE_AFTER`] times `interval` after its last beat, or after `from`
/// with none.
fn judge(beat: Option<Duration>, from: Duration, now: Duration, interval: Duration) -> Judged {
    if now.saturating_sub(beat.unwrap_or(from)) >= interval * LATE_AFTER {
        Judged::Late
    } else if beat.is_some() {
        Judged::OnTime
    } else {
        Judged::Waiting
    }
}

/// The place of `caller`'s process: `process:lil-<app>` for an app (`ui:<app>`).
fn app_place(caller: &str) -> Place {
    let process = caller
        .strip_prefix("ui:")
        .map_or_else(|| caller.to_string(), |app| format!("lil-{app}"));
    Place::new(Component::Process, &process)
}

/// What a `health` event follows: everything but the sizes and the last runs, which change at
/// every write and every run.
fn signature(health: &Health) -> Value {
    let late: Vec<&str> = health
        .heartbeats
        .iter()
        .filter(|h| h.late)
        .map(|h| h.id.as_str())
        .collect();
    json!({
        "dropped": health.dropped,
        "unknown_kinds": health.unknown_kinds,
        "store_write_failures": health.store_write_failures,
        "clock_jumps": health.clock_jumps,
        "store": health.store,
        "late": late,
    })
}

impl Diagnostics {
    /// The watch's state, its awake time brought up to now; with `quiet`, its quiet time too
    /// (read before the lock: the lifecycle's look takes locks of its own).
    fn watch_now(&self, quiet: bool) -> MutexGuard<'_, WatchState> {
        let quiet = if quiet {
            self.watch.quiet.get().map(|q| q())
        } else {
            None
        };
        let mut w = lock(&self.watch.state);
        w.awake(&*self.clock);
        if let Some(quiet) = quiet {
            w.count_quiet(quiet);
        }
        w
    }

    /// The watch runs every `every` from now ([`watch_by_itself`]).
    pub fn watch_every(&self, every: Duration) {
        let mut w = self.watch_now(false);
        w.every = Some(every);
    }

    /// The detectors run by themselves from now (module docs); a second call changes nothing.
    pub fn watch_detectors(&self) {
        let mut w = self.watch_now(false);
        let awake = w.awake;
        w.detectors_from.get_or_insert(awake);
    }

    /// The checks run by themselves from now, while `quiet` says the core has been quiet for
    /// [`IDLE_AFTER`] with an app connected (module docs); a second call changes nothing.
    pub fn watch_checks(&self, quiet: Quiet) {
        let _ = self.watch.quiet.set(quiet);
        let mut w = self.watch_now(true);
        let quiet_time = w.quiet_time;
        w.checks_from.get_or_insert(quiet_time);
    }

    /// Detector `id` ran now.
    pub(super) fn detector_ran(&self, id: &str) {
        let mut w = self.watch_now(false);
        let awake = w.awake;
        w.detector_runs.insert(id.to_string(), awake);
    }

    /// Check `id` was tried now, `skipped` or not.
    pub(super) fn check_tried(&self, id: &str) {
        let mut w = self.watch_now(true);
        let quiet_time = w.quiet_time;
        w.check_tries.insert(id.to_string(), quiet_time);
    }

    /// An app (`caller`, `ui:<app>`) said hello on connection `conn_id`.
    pub(super) fn app_connected(&self, conn_id: u64, caller: String) {
        let monotonic = self.clock.monotonic();
        let mut w = self.watch_now(false);
        let awake = w.awake;
        w.apps.insert(
            conn_id,
            App {
                caller,
                awake,
                monotonic,
            },
        );
    }

    /// Connection `conn_id` closed.
    pub(super) fn connection_closed(&self, conn_id: u64) {
        self.watch_now(false).apps.remove(&conn_id);
    }

    /// The caller kinds (`ui:<app>`) whose app's place holds a claimed `heartbeat_missed`
    /// finding (module docs).
    fn claimed_apps(&self) -> BTreeSet<String> {
        let code = codes::DIAGNOSTICS_HEARTBEAT_MISSED.code;
        lock(&self.claimed)
            .keys()
            .filter_map(|entry| {
                let (of, place) = entry.split_once('\n')?;
                let app = place.strip_prefix("process:lil-")?;
                (of == code && place != format!("process:{STORE_PROCESS}"))
                    .then(|| format!("ui:{app}"))
            })
            .collect()
    }

    /// The app heartbeats a claimed finding at `caller`'s place waits on: those its
    /// occurrences name (`data.heartbeats`, `<caller>/<name>`) that this build knows
    /// ([`APP_HEARTBEATS`]), each with its interval. Occurrences that name only heartbeats this
    /// build doesn't know give none. Only when no occurrence has `data.heartbeats` at all (a
    /// finding without that data) is it every heartbeat in [`APP_HEARTBEATS`].
    fn awaited_beats(&self, caller: &str) -> Vec<(&'static str, Duration)> {
        let place = app_place(caller);
        let key = finding_key(codes::DIAGNOSTICS_HEARTBEAT_MISSED.code, &place);
        self.store.flush();
        let (rows, _) = self.store.occurrences(&key, MAX_SHOWN_OCCURRENCES);
        let mut named = false;
        let mut names = BTreeSet::new();
        for row in rows {
            let data: Option<Value> = row.data.and_then(|d| serde_json::from_str(&d).ok());
            let Some(ids) = data.as_ref().and_then(|d| d["heartbeats"].as_array()) else {
                continue;
            };
            named = true;
            for id in ids.iter().filter_map(Value::as_str) {
                if let Some(name) = id
                    .strip_prefix(caller)
                    .and_then(|rest| rest.strip_prefix('/'))
                {
                    names.insert(name.to_string());
                }
            }
        }
        APP_HEARTBEATS
            .into_iter()
            .filter(|(name, _)| !named || names.contains(*name))
            .collect()
    }

    /// Every heartbeat, judged now (module docs): the core's detectors, its checks, then the
    /// apps' heartbeats, and each app heartbeat a claimed finding waits on that hasn't come in
    /// this core. A watch (`seen`) takes in each app heartbeat it hasn't seen yet;
    /// `diagnostics.health` changes nothing.
    fn heartbeats_now(&self, seen: bool) -> Vec<Due> {
        let detectors = self.detector_heartbeats();
        let checks = self.check_beats();
        let app_beats = self.events.app_heartbeats().all();
        // The clocks first, then the store's read of what claimed findings wait on, so that
        // read is in the watch's own time and not in the step between watches.
        drop(self.watch_now(true));
        let awaited: Vec<(String, Vec<(&'static str, Duration)>)> = self
            .claimed_apps()
            .into_iter()
            .map(|caller| {
                let beats = self.awaited_beats(&caller);
                (caller, beats)
            })
            .collect();
        let core = Place::new(Component::Process, STORE_PROCESS);
        let mut w = lock(&self.watch.state);
        let awake = w.awake;
        let mut out = Vec::with_capacity(detectors.len() + checks.len() + app_beats.len());
        for d in detectors {
            let interval = Duration::from_secs(d.interval_s);
            let judged = match w.detectors_from {
                None => Judged::Unwatched,
                Some(from) => {
                    let ran = w.detector_runs.get(d.id).copied().filter(|t| *t >= from);
                    judge(ran, from, awake, interval)
                }
            };
            out.push(Due {
                id: d.id.to_string(),
                place: core.clone(),
                last_run_ms: d.last_run_ms,
                interval,
                judged,
            });
        }
        for c in checks {
            let judged = match w.checks_from {
                _ if c.runs == Runs::DoctorOnly => Judged::Never,
                None => Judged::Unwatched,
                Some(from) => {
                    let tried = w.check_tries.get(c.id).copied().filter(|t| *t >= from);
                    judge(tried, from, w.quiet_time, c.interval)
                }
            };
            out.push(Due {
                id: c.id.to_string(),
                place: core.clone(),
                last_run_ms: c.last_run_ms,
                interval: c.interval,
                judged,
            });
        }
        // A claimed finding at an app's place, its heartbeat not yet come in this core (after a
        // restart): watched from that app's connection, so it is verified when the app beats
        // and comes back when it doesn't.
        for (caller, beats) in &awaited {
            for &(name, interval) in beats {
                if app_beats
                    .iter()
                    .any(|b| b.caller == *caller && b.name == name)
                {
                    continue;
                }
                let judged = match w
                    .apps
                    .values()
                    .filter(|a| a.caller == *caller)
                    .min_by_key(|a| a.awake)
                {
                    None => Judged::Unwatched,
                    Some(app) => judge(None, app.awake, awake, interval),
                };
                out.push(Due {
                    id: format!("{caller}/{name}"),
                    place: app_place(caller),
                    last_run_ms: None,
                    interval,
                    judged,
                });
            }
        }
        for b in app_beats {
            let key = (b.caller.clone(), b.name.clone());
            let first_seen = match w.app_beats.get(&key) {
                Some((stamp, at)) if *stamp == b.last_monotonic => *at,
                _ => {
                    if seen {
                        w.app_beats.insert(key, (b.last_monotonic, awake));
                    }
                    awake
                }
            };
            // Watched from the first connection of its caller kind still open; it beat since
            // only if its stamp is that connection's or later.
            let judged = match w
                .apps
                .values()
                .filter(|a| a.caller == b.caller)
                .min_by_key(|a| a.awake)
            {
                None => Judged::Unwatched,
                Some(app) => {
                    let beat =
                        (b.last_monotonic >= app.monotonic).then_some(first_seen.max(app.awake));
                    judge(beat, app.awake, awake, b.interval)
                }
            };
            out.push(Due {
                id: format!("{}/{}", b.caller, b.name),
                place: app_place(&b.caller),
                last_run_ms: Some(ms(b.last_run)),
                interval: b.interval,
                judged,
            });
        }
        out
    }

    /// Diagnostics' own health now (module docs). It reads the store's size: on the runtime,
    /// call it with `spawn_blocking`.
    pub fn health(&self) -> Health {
        let dues = self.heartbeats_now(false);
        let (kept, clock_jumps) = {
            let w = lock(&self.watch.state);
            (w.late.clone(), w.clock_jumps)
        };
        let heartbeats = dues
            .into_iter()
            .map(|d| {
                // As the last watch judged it: late until a watch sees it beat on time.
                let late = kept
                    .get(d.place.as_str())
                    .is_some_and(|ids| ids.contains(&d.id));
                Heartbeat {
                    id: d.id,
                    last_run: d.last_run_ms.map(format_ts),
                    interval_s: d.interval.as_secs(),
                    late,
                }
            })
            .collect();
        Health {
            dropped: self
                .events
                .dropped()
                .by_reason()
                .into_iter()
                .map(|(reason, n)| (reason.to_string(), n))
                .collect(),
            unknown_kinds: self.events.unknown_count(),
            store_write_failures: self.store.failed_writes(),
            store_bytes: self.store.bytes(),
            store_cap: STORE_CAP,
            pinned_bytes: self.store.pinned_bytes(self.clock.utc_now()),
            pinned_cap: PINNED_CAP,
            heartbeats,
            clock_jumps,
            store: if self.store.is_memory_only() {
                StoreState::MemoryOnly
            } else {
                StoreState::Ok
            },
        }
    }

    /// One watch (module docs): a clock jump is marked, each heartbeat that became late is
    /// reported, a place whose watched heartbeats have all beaten on time since their windows
    /// began is verified, and a change of the health is published. It reads the store's size:
    /// on the runtime, call it with `spawn_blocking`.
    pub fn watch_itself(&self) {
        self.notice_clock_jump();
        let mut places: BTreeMap<Place, Vec<Due>> = BTreeMap::new();
        for due in self.heartbeats_now(true) {
            places.entry(due.place.clone()).or_default().push(due);
        }
        // What each place reports: those that became late, or while its finding carries a
        // claim, every one still late.
        let mut reports: Vec<Missed> = Vec::new();
        let mut passes: Vec<Place> = Vec::new();
        {
            let mut w = lock(&self.watch.state);
            // After a stall, the loops get one interval to run before anything is judged; the
            // watch after a skipped one judges, so at least every second watch does.
            let judging = !std::mem::take(&mut w.stalled) || std::mem::take(&mut w.skipped);
            w.skipped = !judging;
            if !judging {
                places.clear();
            }
            for (place, dues) in &places {
                let kept = w.late.entry(place.to_string()).or_default();
                let mut became: Vec<(String, Duration)> = Vec::new();
                for d in dues {
                    match d.judged {
                        Judged::Late => {
                            if kept.insert(d.id.clone()) {
                                became.push((d.id.clone(), d.interval));
                            }
                        }
                        Judged::OnTime => {
                            kept.remove(&d.id);
                        }
                        Judged::Waiting | Judged::Unwatched | Judged::Never => {}
                    }
                }
                if !became.is_empty() {
                    reports.push(Missed {
                        place: place.clone(),
                        beats: became,
                        only_if_claimed: false,
                    });
                } else if !kept.is_empty() {
                    // Only those late now: a closed app's heartbeat leaves its finding as it is.
                    let still: Vec<(String, Duration)> = dues
                        .iter()
                        .filter(|d| d.judged == Judged::Late)
                        .map(|d| (d.id.clone(), d.interval))
                        .collect();
                    if !still.is_empty() {
                        reports.push(Missed {
                            place: place.clone(),
                            beats: still,
                            only_if_claimed: true,
                        });
                    }
                } else if dues.iter().any(|d| d.judged == Judged::OnTime)
                    && dues
                        .iter()
                        .all(|d| matches!(d.judged, Judged::OnTime | Judged::Never))
                {
                    passes.push(place.clone());
                }
            }
            if judging {
                // A heartbeat with no due left at its place (one a claimed finding waited on,
                // once the claim went) is late no longer.
                let due: BTreeSet<(&str, &str)> = places
                    .iter()
                    .flat_map(|(place, dues)| dues.iter().map(|d| (place.as_str(), d.id.as_str())))
                    .collect();
                for (place, ids) in &mut w.late {
                    ids.retain(|id| due.contains(&(place.as_str(), id.as_str())));
                }
            }
            w.late.retain(|_, ids| !ids.is_empty());
        }
        let code = &codes::DIAGNOSTICS_HEARTBEAT_MISSED;
        for Missed {
            place,
            beats,
            only_if_claimed,
        } in reports
        {
            if only_if_claimed && !self.claimed_at(code, &place) {
                continue;
            }
            let named: Vec<String> = beats
                .iter()
                .map(|(id, every)| format!("{id} (every {} s)", every.as_secs()))
                .collect();
            let ids: Vec<&str> = beats.iter().map(|(id, _)| id.as_str()).collect();
            self.report(
                code,
                place,
                &format!(
                    "Not run for twice its interval, so it is late: {}.",
                    named.join(", ")
                ),
                json!({"heartbeats": ids}),
            );
        }
        for place in passes {
            self.change(|f, now_ms, fx| f.pass(code.code, &place, now_ms, fx));
        }
        self.publish_health();
        // The watch's last reading of the clocks, so the next step is only the time between
        // watches.
        drop(self.watch_now(false));
    }

    /// Marks a clock jump since the last watch (module docs).
    fn notice_clock_jump(&self) {
        let wall = ms(self.clock.utc_now());
        let monotonic = self.clock.monotonic();
        let slept = self.clock.slept();
        let jumped = {
            let mut w = lock(&self.watch.state);
            let (was_wall, was_monotonic, was_slept) =
                std::mem::replace(&mut w.clocks, (wall, monotonic, slept));
            let wall_ms = wall.saturating_sub(was_wall);
            let monotonic_ms =
                i64::try_from(monotonic.saturating_sub(was_monotonic).as_millis()).unwrap_or(0);
            let jump = i64::try_from(CLOCK_JUMP.as_millis()).unwrap_or(i64::MAX);
            let apart = |expected: i64| wall_ms.saturating_sub(expected).abs() > jump;
            // A monotonic clock that stops while the PC sleeps moves less than the wall clock by
            // the time asleep: that is no jump.
            let slept_ms = match (was_slept, slept) {
                (Some(was), Some(now)) => {
                    Some(i64::try_from(now.saturating_sub(was).as_millis()).unwrap_or(0))
                }
                _ => None,
            };
            let jumped = apart(monotonic_ms)
                && slept_ms.is_none_or(|s| apart(monotonic_ms.saturating_add(s)));
            if jumped {
                w.clock_jumps += 1;
            }
            jumped.then_some((wall_ms, monotonic_ms))
        };
        if let Some((wall_ms, monotonic_ms)) = jumped {
            self.events.publish(
                DIAGNOSTICS_TOPIC,
                json!({"kind": "clock_jump", "wall_ms": wall_ms, "monotonic_ms": monotonic_ms}),
            );
            self.clock_moved();
        }
    }

    /// Publishes `diagnostics` `health` when the health changed since the last watch (module
    /// docs; the first watch only takes it in), or a finding moved in or out of those not checked
    /// any more.
    fn publish_health(&self) {
        let moved = self.change(|f, _, _| f.take_moved());
        let health = self.health();
        let seen = signature(&health);
        let changed = {
            let mut w = lock(&self.watch.state);
            let changed = w.shown.as_ref().is_some_and(|shown| *shown != seen);
            w.shown = Some(seen);
            changed
        };
        if !changed && !moved {
            return;
        }
        let mut data = json!({"kind": "health"});
        if let (Some(event), Ok(Value::Object(fields))) =
            (data.as_object_mut(), serde_json::to_value(&health))
        {
            event.extend(fields);
        }
        self.events.publish(DIAGNOSTICS_TOPIC, data);
    }
}

/// Diagnostics watches itself (module docs) until `stop`: a watch now, then every `every`.
pub async fn watch_by_itself(
    diagnostics: Weak<Diagnostics>,
    every: Duration,
    stop: CancellationToken,
) {
    if let Some(d) = diagnostics.upgrade() {
        d.watch_every(every);
    }
    loop {
        let Some(d) = diagnostics.upgrade() else {
            return;
        };
        // It reads the store's size: off the runtime's workers.
        let watched = tokio::task::spawn_blocking(move || {
            d.watch_itself();
            d.keep_logs_by_the_clock();
        });
        tokio::select! {
            () = stop.cancelled() => return,
            _ = watched => {}
        }
        tokio::select! {
            () = stop.cancelled() => return,
            () = tokio::time::sleep(every) => {}
        }
    }
}
