//! "Not answering" (APP-034; Appendix M "Values", "`core/ping`", "App reports"; PDF-R16): when a
//! core that is connected stops answering the app. Qt-free, on the times it is given; the Qt
//! bridge's runtime (`qt::runtime`) feeds it the app's calls and pings and acts on its changes.
//!
//! - **The oldest call:** while one of the app's calls has waited [`OLDEST_CALL`] for its answer,
//!   the core isn't answering. This catches a stuck dispatcher, which still answers pings. A
//!   long call ([`LONG_CALLS`]: work the core may rightly take longer over, done inline) doesn't
//!   count for it.
//! - **The probe** (PDF-R22): while only long calls wait and the oldest has waited
//!   [`OLDEST_CALL`], the app sends one cheap read, and again every [`OLDEST_CALL`] while only
//!   long calls wait ([`Answering::probe_due`]): `caps.get`, through the dispatcher's whole
//!   pipeline, or on a core without `caps.v1` `tools/list`, which the connection's request task
//!   answers from the registry, so it catches a stalled runtime or a full permit pool but not a
//!   stuck pipeline. It is a call like any other, so a stuck dispatcher shows as its age, within
//!   about twice [`OLDEST_CALL`]. A hang inside the long call alone, while the core answers the
//!   rest, isn't told: that is a stuck call, not a core that doesn't answer, and the surface that
//!   waits for it says so (PDF-R23: `CoreCall.SLOW_WAIT_MS`, SlowWaitLine).
//! - **The pings:** while a call waits, and while the core isn't answering, the app sends
//!   `core/ping` every [`PING_EVERY`], one at a time; [`PINGS_MISSED`] in a row with no answer
//!   within [`PING_WITHIN`] each, and the core isn't answering. An answer to any call or ping
//!   starts the count again, and puts the next ping off by [`PING_EVERY`].
//! - **Answering again:** once the core isn't answering, it stays so until it answers a call or a
//!   ping with neither rule holding: a call that ends unanswered (cancelled) is no answer. Then
//!   [`Change::Answered`] says how long it had been silent: by the oldest call's rule, since that
//!   call was made; by the pings', since the oldest waiting call was made or the core's last
//!   answer, whichever came later. The app reports `core.not_answering` then.
//! - **A core that isn't pinged** (it doesn't share `diagnostics.v1`): once no call waits, nothing
//!   can tell that it answers again, so the silence ends unanswered ([`Answering::ping_skipped`]),
//!   for the app's log only, as on a lost connection.
//! - **A gap of the app's own** (the PC slept, or the process was suspended): when the app itself
//!   didn't run for over [`WATCH_GAP`] while it watched, that time isn't the core's, so every age
//!   starts again from then ([`Answering::ran`]): the calls', the pings', the probe's and a
//!   silence's; a ping on its way across the gap counts neither as missed nor as answered. The
//!   stall watchdog has the same rule (`kWatcherGapMs`).
//! - **A lost connection** ends it all ([`Answering::lost`]): its calls ended with it, and a
//!   silence the core never answered is the app's log's, not a report to another core.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

pub use lil_client::waiting::{PING_EVERY, PING_WITHIN, PINGS_MISSED};

/// "Not answering": the app's oldest call has waited this long (Appendix M "Values").
pub const OLDEST_CALL: Duration = Duration::from_secs(15);
/// While a call waits or the core isn't answering, the app looks at least this often, so that a
/// gap of its own shows ([`Answering::ran`]).
pub const WATCH_EVERY: Duration = Duration::from_millis(500);
/// The app didn't run for longer than this: a gap of its own (Appendix M "App reports"), as the
/// stall watchdog's `kWatcherGapMs`.
pub const WATCH_GAP: Duration = Duration::from_secs(1);

/// The tools whose calls may rightly wait longer than [`OLDEST_CALL`] (Appendix M "App reports",
/// "Not answering"): the core does their work inline, and it grows with the files they handle.
/// `diagnostics.clear_thumbs` removes every file of a cache of up to 4 GiB, after any trim that
/// runs; `inbox.keep` hashes and copies a file in; `asset.restore_version` copies a version's
/// files and seals them; `trash.restore` moves an asset back and hashes its sealed files;
/// `diagnostics.check_run` runs a diagnostics check (git reads, or a backup check, which opens the drive);
/// `diagnostics.bundle` redacts up to 32 MiB of logs, and `diagnostics.bundle_save` writes them.
/// `backup.list` and `backup.restore` read the drive's backups, and `backup.destination_add` makes
/// them, as fast as the drive goes; `backup.destination_remove` waits for such work on another
/// drive to end. The other backup and integrity tools answer at once: their work is a job's.
/// While only these wait, the probe tells (module docs, PDF-R22).
pub const LONG_CALLS: &[&str] = &[
    "diagnostics.clear_thumbs",
    "inbox.keep",
    "asset.restore_version",
    "trash.restore",
    "diagnostics.check_run",
    "diagnostics.bundle",
    "diagnostics.bundle_save",
    "backup.list",
    "backup.restore",
    "backup.destination_add",
    "backup.destination_remove",
];

/// The `diagnostics.fix` fixes that are long calls too: `run_check_again` runs the finding's
/// check, as `diagnostics.check_run` does. The other fixes keep the oldest call's age.
pub const LONG_FIXES: &[&str] = &["run_check_again"];

/// Whether a call of `tool`, with the `fix` argument it carries if any, is a long one
/// ([`LONG_CALLS`], [`LONG_FIXES`]).
pub fn is_long(tool: &str, fix: Option<&str>) -> bool {
    LONG_CALLS.contains(&tool)
        || (tool == "diagnostics.fix" && fix.is_some_and(|f| LONG_FIXES.contains(&f)))
}

/// The times "Not answering" is told by; the runtime's tests shorten them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub oldest_call: Duration,
    pub ping_every: Duration,
    pub ping_within: Duration,
}

impl Limits {
    /// Appendix M's values.
    pub const SPEC: Limits = Limits {
        oldest_call: OLDEST_CALL,
        ping_every: PING_EVERY,
        ping_within: PING_WITHIN,
    };
}

/// Which rule told it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    /// The oldest call waited [`Limits::oldest_call`].
    OldestCall,
    /// [`PINGS_MISSED`] pings in a row weren't answered.
    Pings,
}

impl By {
    /// As a report's `data.by` says it.
    pub fn as_str(self) -> &'static str {
        match self {
            By::OldestCall => "oldest_call",
            By::Pings => "ping",
        }
    }
}

/// What changed, for the app to act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    /// The core stopped answering: the app shows "Not answering" and acts as on connection loss.
    Stopped(By),
    /// It answered again, after `silent` without an answer: the app reports it now.
    Answered { silent: Duration, by: By },
}

/// A silence the core never answered before its connection ended (module docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unanswered {
    pub silent: Duration,
    pub by: By,
}

#[derive(Debug, Clone, Copy)]
struct Call {
    made: Instant,
    /// A long call ([`LONG_CALLS`]): it doesn't count for the oldest call's rule.
    long: bool,
}

#[derive(Debug, Clone, Copy)]
struct Silence {
    since: Instant,
    by: By,
}

/// The app's calls and pings on one connection, and whether its core answers (module docs).
#[derive(Debug)]
pub struct Answering {
    limits: Limits,
    /// The calls waiting for their answer, by the id [`Answering::call_started`] gave.
    calls: BTreeMap<u64, Call>,
    next_call: u64,
    /// The next ping is due [`Limits::ping_every`] after this, while one is due at all.
    ping_from: Option<Instant>,
    /// The epoch of the ping on its way, if one is.
    ping_out: Option<u64>,
    /// Counts connections, and gaps ([`Answering::ran`]): a ping's outcome from before either is
    /// ignored.
    epoch: u64,
    missed: u32,
    last_answer: Option<Instant>,
    silence: Option<Silence>,
    /// When the last probe was sent, while only long calls wait (module docs).
    last_probe: Option<Instant>,
    /// When the app last ran ([`Answering::ran`]).
    ran_at: Option<Instant>,
}

impl Answering {
    pub fn new(limits: Limits) -> Answering {
        Answering {
            limits,
            calls: BTreeMap::new(),
            next_call: 0,
            ping_from: None,
            ping_out: None,
            epoch: 0,
            missed: 0,
            last_answer: None,
            silence: None,
            last_probe: None,
            ran_at: None,
        }
    }

    pub fn limits(&self) -> Limits {
        self.limits
    }

    /// Whether the core isn't answering now.
    pub fn not_answering(&self) -> bool {
        self.silence.is_some()
    }

    /// The app runs at `now`; the runtime says so before each thing it tells of, and every
    /// [`WATCH_EVERY`] while it watches. After a gap of over [`WATCH_GAP`] every age starts again
    /// at `now` (module docs).
    pub fn ran(&mut self, now: Instant) {
        let last = self.ran_at.replace(now);
        if last.is_none_or(|at| now.saturating_duration_since(at) <= WATCH_GAP) {
            return;
        }
        for call in self.calls.values_mut() {
            call.made = now;
        }
        for since in [
            &mut self.ping_from,
            &mut self.last_probe,
            &mut self.last_answer,
        ] {
            *since = since.map(|_| now);
        }
        if let Some(silence) = &mut self.silence {
            silence.since = now;
        }
        self.ping_out = None;
        self.epoch += 1;
        self.missed = 0;
    }

    /// A call was sent at `now`, a long one ([`LONG_CALLS`]) or not: its id, for
    /// [`Answering::call_answered`] or [`Answering::call_dropped`].
    pub fn call_started(&mut self, now: Instant, long: bool) -> u64 {
        self.next_call += 1;
        if self.calls.is_empty() && self.ping_from.is_none() {
            self.ping_from = Some(now);
        }
        self.calls.insert(self.next_call, Call { made: now, long });
        self.next_call
    }

    /// The core answered the call `id` at `now`.
    pub fn call_answered(&mut self, id: u64, now: Instant) -> Option<Change> {
        // A call of an earlier connection: that connection's loss settled it.
        self.calls.remove(&id)?;
        self.answered(now)
    }

    /// The call `id` ended without the core's answer (cancelled, or never sent).
    pub fn call_dropped(&mut self, id: u64) {
        self.calls.remove(&id);
        if self.calls.is_empty() {
            self.last_probe = None;
            if self.silence.is_none() {
                self.ping_from = None;
            }
        }
    }

    /// Whether a probe is due at `now` (module docs): every waiting call is long, the oldest has
    /// waited [`Limits::oldest_call`], and so long has passed since the last probe was sent.
    /// While a probe waits it is a call that isn't long, so none is due.
    pub fn probe_due(&self, now: Instant) -> bool {
        self.probe_at().is_some_and(|at| now >= at)
    }

    /// A probe was sent at `now`; the runtime counts it as a call ([`Answering::call_started`],
    /// not long).
    pub fn probe_sent(&mut self, now: Instant) {
        self.last_probe = Some(now);
    }

    /// When the next probe is due, while only long calls wait.
    fn probe_at(&self) -> Option<Instant> {
        if self.calls.is_empty() || self.calls.values().any(|c| !c.long) {
            return None;
        }
        let aged = self.oldest()? + self.limits.oldest_call;
        Some(match self.last_probe {
            Some(sent) => aged.max(sent + self.limits.oldest_call),
            None => aged,
        })
    }

    /// Whether a ping is due at `now`: a call waits or the core isn't answering, none is on its
    /// way, and the last ping (or answer, or the first call) was [`Limits::ping_every`] ago.
    pub fn ping_due(&self, now: Instant) -> bool {
        self.ping_out.is_none()
            && (!self.calls.is_empty() || self.silence.is_some())
            && self
                .ping_from
                .is_some_and(|from| now >= from + self.limits.ping_every)
    }

    /// A ping was sent at `now`: its epoch, for its outcome.
    pub fn ping_sent(&mut self, now: Instant) -> u64 {
        self.ping_out = Some(self.epoch);
        self.ping_from = Some(now);
        self.epoch
    }

    /// A ping was due at `now` and can't go (the core doesn't take pings): the next is put off
    /// by [`Limits::ping_every`], and the oldest call's age alone tells. Once no call waits, a
    /// silence has nothing left to end it: it ends here, unanswered, for the app's log (module
    /// docs), and the app reads the connection as answering again.
    pub fn ping_skipped(&mut self, now: Instant) -> Option<Unanswered> {
        if !self.calls.is_empty() {
            self.ping_from = Some(now);
            return None;
        }
        self.ping_from = None;
        self.missed = 0;
        self.silence.take().map(|s| Unanswered {
            silent: now.saturating_duration_since(s.since),
            by: s.by,
        })
    }

    /// The ping of `epoch` was answered at `now`.
    pub fn ping_answered(&mut self, epoch: u64, now: Instant) -> Option<Change> {
        if !self.ping_ended(epoch) {
            return None;
        }
        self.answered(now)
    }

    /// The ping of `epoch` got no answer within [`Limits::ping_within`]; it is `now`.
    pub fn ping_missed(&mut self, epoch: u64, now: Instant) -> Option<Change> {
        if !self.ping_ended(epoch) {
            return None;
        }
        self.missed += 1;
        self.check(now)
    }

    /// The ping of `epoch` couldn't go (no connection): no answer, and no miss either; the
    /// session tells the loss.
    pub fn ping_failed(&mut self, epoch: u64) {
        self.ping_ended(epoch);
    }

    /// The oldest call's age rule, at `now` (the runtime's timer).
    pub fn tick(&mut self, now: Instant) -> Option<Change> {
        self.check(now)
    }

    /// When to look again ([`Answering::tick`], [`Answering::ping_due`],
    /// [`Answering::probe_due`]) at the latest; `None`
    /// while nothing waits (a call starting, or a ping ending, wakes the runtime).
    pub fn next_wake(&self) -> Option<Instant> {
        let oldest = self
            .silence
            .is_none()
            .then(|| self.oldest_timed())
            .flatten()
            .map(|made| made + self.limits.oldest_call);
        let ping = if self.ping_out.is_none() && (!self.calls.is_empty() || self.silence.is_some())
        {
            self.ping_from.map(|from| from + self.limits.ping_every)
        } else {
            None
        };
        [oldest, ping, self.probe_at()].into_iter().flatten().min()
    }

    /// When to look again: at [`Answering::next_wake`], and every [`WATCH_EVERY`] at the latest
    /// while a call waits or the core isn't answering, a ping on its way among them, so that only
    /// a gap of the app's own shows as one ([`Answering::ran`]). `None` when nothing is watched.
    pub fn next_look(&self, now: Instant) -> Option<Instant> {
        let latest = now + WATCH_EVERY;
        (!self.calls.is_empty() || self.silence.is_some())
            .then(|| self.next_wake().map_or(latest, |at| at.min(latest)))
    }

    /// The connection ended at `now` (lost, left or replaced): everything starts again, and a
    /// silence the core never answered is returned for the app's log.
    pub fn lost(&mut self, now: Instant) -> Option<Unanswered> {
        let silence = self.silence.take();
        self.calls.clear();
        self.last_probe = None;
        self.ping_from = None;
        self.ping_out = None;
        self.epoch += 1;
        self.missed = 0;
        self.last_answer = None;
        silence.map(|s| Unanswered {
            silent: now.saturating_duration_since(s.since),
            by: s.by,
        })
    }

    /// When the oldest waiting call was made.
    fn oldest(&self) -> Option<Instant> {
        self.calls.values().map(|c| c.made).min()
    }

    /// When the oldest waiting call that isn't long was made: the oldest call's rule's.
    fn oldest_timed(&self) -> Option<Instant> {
        self.calls
            .values()
            .filter(|c| !c.long)
            .map(|c| c.made)
            .min()
    }

    /// Ends the ping on its way, if it is `epoch`'s.
    fn ping_ended(&mut self, epoch: u64) -> bool {
        if self.ping_out == Some(epoch) && epoch == self.epoch {
            self.ping_out = None;
            true
        } else {
            false
        }
    }

    /// Which rule holds at `now`, if one does.
    fn rule(&self, now: Instant) -> Option<By> {
        if self
            .oldest_timed()
            .is_some_and(|made| now.saturating_duration_since(made) >= self.limits.oldest_call)
        {
            Some(By::OldestCall)
        } else if self.missed >= PINGS_MISSED {
            Some(By::Pings)
        } else {
            None
        }
    }

    fn check(&mut self, now: Instant) -> Option<Change> {
        if self.silence.is_some() {
            return None;
        }
        let by = self.rule(now)?;
        let since = match (by, self.oldest(), self.last_answer) {
            (By::OldestCall, _, _) => self.oldest_timed().unwrap_or(now),
            (_, Some(made), Some(answer)) => made.max(answer),
            (_, made, answer) => made.or(answer).unwrap_or(now),
        };
        self.silence = Some(Silence { since, by });
        Some(Change::Stopped(by))
    }

    fn answered(&mut self, now: Instant) -> Option<Change> {
        self.missed = 0;
        self.last_answer = Some(now);
        // The next ping is due a full interval after an answer, and none while nothing waits.
        self.ping_from = (!self.calls.is_empty()).then_some(now);
        if self.calls.is_empty() {
            self.last_probe = None;
        }
        let silence = self.silence?;
        if self.rule(now).is_some() {
            // A call still waits past the limit: the core answers pings, not calls.
            return None;
        }
        self.silence = None;
        Some(Change::Answered {
            silent: now.saturating_duration_since(silence.since),
            by: silence.by,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    /// APP-034 (Appendix M "Values"): the app's oldest call waiting 15 s is "Not answering",
    /// though the core still answers pings (a stuck dispatcher); a call answered within the 15 s
    /// is not. Once the stuck call is answered, the core answers again, silent since that call
    /// was made.
    #[test] // spec: APP-034
    fn oldest_call_past_15s_is_not_answering() {
        let t0 = Instant::now();
        let mut a = Answering::new(Limits::SPEC);
        let quick = a.call_started(t0, false);
        assert_eq!(a.call_answered(quick, at(t0, 14_900)), None);
        assert_eq!(a.tick(at(t0, 20_000)), None, "nothing waits");
        assert_eq!(a.next_wake(), None);

        let t1 = at(t0, 30_000);
        let stuck = a.call_started(t1, false);
        assert_eq!(a.next_wake(), Some(at(t1, 5_000)), "the first ping");
        // Its pings are answered all along, each putting the next off by 5 s.
        for ms in [5_000, 10_010] {
            assert!(a.ping_due(at(t1, ms)), "{ms}");
            let e = a.ping_sent(at(t1, ms));
            assert_eq!(a.ping_answered(e, at(t1, ms + 10)), None);
        }
        assert_eq!(a.tick(at(t1, 14_999)), None);
        assert!(!a.not_answering());
        assert_eq!(
            a.tick(at(t1, 15_000)),
            Some(Change::Stopped(By::OldestCall))
        );
        assert!(a.not_answering());
        assert_eq!(a.tick(at(t1, 16_000)), None, "told once");
        // A ping answered while the call still waits doesn't end it.
        let e = a.ping_sent(at(t1, 16_000));
        assert_eq!(a.ping_answered(e, at(t1, 16_010)), None);
        assert!(a.not_answering());
        assert_eq!(
            a.call_answered(stuck, at(t1, 21_000)),
            Some(Change::Answered {
                silent: Duration::from_secs(21),
                by: By::OldestCall
            })
        );
        assert!(!a.not_answering());
        assert_eq!(a.next_wake(), None);
    }

    /// APP-034 (Appendix M "Values"): while a call waits the app pings every 5 s, one at a time;
    /// 2 pings in a row with no answer within 3 s each is "Not answering", before the oldest
    /// call's 15 s. An answer between two misses starts the count again.
    #[test] // spec: APP-034
    fn two_pings_unanswered_in_3s_is_not_answering() {
        let t0 = Instant::now();
        let mut a = Answering::new(Limits::SPEC);
        let call = a.call_started(t0, false);
        assert!(!a.ping_due(at(t0, 4_999)));
        assert!(a.ping_due(at(t0, 5_000)));
        let e = a.ping_sent(at(t0, 5_000));
        assert!(!a.ping_due(at(t0, 20_000)), "one at a time");
        assert_eq!(a.ping_missed(e, at(t0, 8_000)), None, "one miss");
        // Another call answered: the count starts again, the next ping 5 s later.
        let other = a.call_started(at(t0, 8_500), false);
        assert_eq!(a.call_answered(other, at(t0, 9_000)), None);
        assert!(!a.ping_due(at(t0, 13_999)));
        let e = a.ping_sent(at(t0, 14_000));
        assert_eq!(a.ping_missed(e, at(t0, 14_100)), None, "one miss again");
        // The oldest call reaches 15 s first here.
        assert_eq!(
            a.tick(at(t0, 15_000)),
            Some(Change::Stopped(By::OldestCall))
        );
        a.call_dropped(call);

        // Two misses in a row, 13 s into a call.
        let t1 = at(t0, 60_000);
        let mut a = Answering::new(Limits::SPEC);
        let call = a.call_started(t1, false);
        let e = a.ping_sent(at(t1, 5_000));
        assert_eq!(a.ping_missed(e, at(t1, 8_000)), None);
        assert_eq!(a.next_wake(), Some(at(t1, 10_000)));
        let e = a.ping_sent(at(t1, 10_000));
        assert_eq!(
            a.ping_missed(e, at(t1, 13_000)),
            Some(Change::Stopped(By::Pings))
        );
        assert!(a.not_answering());
        // It keeps pinging while it doesn't answer, the call cancelled or not; an answered ping
        // ends it.
        a.call_dropped(call);
        assert!(a.ping_due(at(t1, 15_000)));
        let e = a.ping_sent(at(t1, 15_000));
        assert_eq!(
            a.ping_answered(e, at(t1, 15_500)),
            Some(Change::Answered {
                silent: Duration::from_millis(15_500),
                by: By::Pings
            })
        );
        assert!(!a.not_answering());
        assert!(!a.ping_due(at(t1, 60_000)), "nothing waits");
    }

    /// Appendix M "App reports": a connection that ends before the core answered ends the
    /// silence for the app's log, never a report; a ping of the old connection counts for
    /// nothing on the next.
    #[test] // spec: APP-034
    fn a_silence_the_lost_connection_never_answered_is_for_the_log() {
        let t0 = Instant::now();
        let mut a = Answering::new(Limits::SPEC);
        let call = a.call_started(t0, false);
        let e = a.ping_sent(at(t0, 5_000));
        assert_eq!(
            a.tick(at(t0, 15_000)),
            Some(Change::Stopped(By::OldestCall))
        );
        assert_eq!(
            a.lost(at(t0, 18_000)),
            Some(Unanswered {
                silent: Duration::from_secs(18),
                by: By::OldestCall
            })
        );
        assert!(!a.not_answering());
        assert_eq!(a.call_answered(call, at(t0, 19_000)), None, "an old call");
        assert_eq!(a.ping_missed(e, at(t0, 19_000)), None, "an old ping");
        assert_eq!(a.lost(at(t0, 20_000)), None, "nothing more");
        assert_eq!(a.next_wake(), None);
    }

    /// PDF-R22: a long call ([`LONG_CALLS`]) doesn't count for the oldest call's 15 s. Once it
    /// has waited that long alone, a probe goes, and again every 15 s while it waits alone; each
    /// probe answered, the core answers, however long the call takes.
    #[test] // spec: APP-034, PDF-R22
    fn an_honest_long_call_with_its_probes_answered_is_answering() {
        assert!(is_long("diagnostics.clear_thumbs", None) && !is_long("test.echo", None));
        let t0 = Instant::now();
        let mut a = Answering::new(Limits::SPEC);
        let long = a.call_started(t0, true);
        assert!(!a.probe_due(at(t0, 14_999)));
        for ms in [15_000, 30_000, 45_000, 60_000] {
            assert!(!a.probe_due(at(t0, ms - 1)), "{ms}");
            assert!(a.probe_due(at(t0, ms)), "{ms}");
            a.probe_sent(at(t0, ms));
            let probe = a.call_started(at(t0, ms), false);
            assert!(!a.probe_due(at(t0, ms + 5)), "one at a time");
            assert_eq!(a.call_answered(probe, at(t0, ms + 10)), None);
            assert_eq!(a.tick(at(t0, ms + 20)), None, "{ms}");
            assert!(
                a.next_wake().is_some_and(|w| w <= at(t0, ms + 15_000)),
                "{ms}: woken for the next probe"
            );
        }
        assert!(!a.not_answering());
        assert_eq!(a.call_answered(long, at(t0, 61_000)), None);
        assert!(!a.probe_due(at(t0, 100_000)), "nothing waits");

        // Its pings missed: as for any call.
        let mut a = Answering::new(Limits::SPEC);
        a.call_started(t0, true);
        let e = a.ping_sent(at(t0, 5_000));
        assert_eq!(a.ping_missed(e, at(t0, 8_000)), None);
        let e = a.ping_sent(at(t0, 10_000));
        assert_eq!(
            a.ping_missed(e, at(t0, 13_000)),
            Some(Change::Stopped(By::Pings))
        );
    }

    /// PDF-R22: running a diagnostics check is a long call, by `check_run` or by
    /// `diagnostics.fix` with `run_check_again`; every other fix is quick and keeps the age.
    #[test] // spec: APP-034, PDF-R22
    fn a_check_run_is_long_and_a_quick_fix_is_aged() {
        assert!(is_long("diagnostics.check_run", None));
        assert!(is_long("diagnostics.fix", Some("run_check_again")));
        assert!(!is_long("diagnostics.fix", Some("restart_core")));
        assert!(!is_long("diagnostics.fix", None));
        assert!(!is_long("test.echo", Some("run_check_again")));

        let t0 = Instant::now();
        // A long check, its probe answered: answering, however long it takes.
        let mut a = Answering::new(Limits::SPEC);
        let check = a.call_started(t0, is_long("diagnostics.check_run", None));
        assert_eq!(a.tick(at(t0, 15_000)), None);
        assert!(a.probe_due(at(t0, 15_000)));
        a.probe_sent(at(t0, 15_000));
        let probe = a.call_started(at(t0, 15_000), false);
        assert_eq!(a.call_answered(probe, at(t0, 15_010)), None);
        assert_eq!(a.tick(at(t0, 29_000)), None);
        assert_eq!(a.call_answered(check, at(t0, 29_500)), None);
        assert!(!a.not_answering());

        // A quick fix that waits 15 s: the core isn't answering.
        let mut a = Answering::new(Limits::SPEC);
        a.call_started(t0, is_long("diagnostics.fix", Some("restart_core")));
        assert!(!a.probe_due(at(t0, 15_000)), "it is no long call");
        assert_eq!(
            a.tick(at(t0, 15_000)),
            Some(Change::Stopped(By::OldestCall))
        );
    }

    /// PDF-R22: of the backup and integrity tools the apps call, those that wait for a drive in
    /// the call are long; those that start a job or read what is stored keep the age.
    #[test] // spec: APP-034, PDF-R22, OPS-084
    fn the_backup_calls_that_wait_for_a_drive_are_long() {
        for tool in ["list", "restore", "destination_add", "destination_remove"] {
            assert!(is_long(&format!("backup.{tool}"), None), "{tool}");
        }
        for tool in [
            "backup.run",
            "backup.status",
            "backup.destinations",
            "integrity.run",
            "integrity.status",
        ] {
            assert!(!is_long(tool, None), "{tool}");
        }
    }

    /// PDF-R22: a probe that the core doesn't answer is a call like any other: 15 s on, the
    /// core isn't answering (a stuck dispatcher, which still answers pings), silent since the
    /// probe was made.
    #[test] // spec: APP-034, PDF-R22
    fn a_stuck_probe_is_not_answering() {
        let t0 = Instant::now();
        let mut a = Answering::new(Limits::SPEC);
        let long = a.call_started(t0, true);
        assert_eq!(
            a.tick(at(t0, 15_000)),
            None,
            "a long call's age tells nothing"
        );
        assert!(a.probe_due(at(t0, 15_000)));
        a.probe_sent(at(t0, 15_000));
        let probe = a.call_started(at(t0, 15_000), false);
        assert!(a.next_wake().is_some_and(|w| w <= at(t0, 30_000)));
        assert_eq!(a.tick(at(t0, 29_999)), None);
        assert_eq!(
            a.tick(at(t0, 30_000)),
            Some(Change::Stopped(By::OldestCall))
        );
        assert!(a.not_answering());
        assert_eq!(
            a.call_answered(long, at(t0, 30_500)),
            None,
            "the probe still waits"
        );
        assert_eq!(
            a.call_answered(probe, at(t0, 31_000)),
            Some(Change::Answered {
                silent: Duration::from_secs(16),
                by: By::OldestCall
            })
        );
    }

    /// PDF-R22: no probe goes while a call that isn't long waits: its own age tells, from when
    /// it was made. Once only the long call waits again, its probe is due.
    #[test] // spec: APP-034, PDF-R22
    fn no_probe_while_a_call_that_isnt_long_waits() {
        let t0 = Instant::now();
        let mut a = Answering::new(Limits::SPEC);
        a.call_started(t0, true);
        let short = a.call_started(at(t0, 10_000), false);
        for ms in [15_000, 20_000, 24_999] {
            assert!(!a.probe_due(at(t0, ms)), "{ms}");
            assert_eq!(a.tick(at(t0, ms)), None, "{ms}");
        }
        assert_eq!(
            a.tick(at(t0, 25_000)),
            Some(Change::Stopped(By::OldestCall)),
            "15 s after the short call"
        );
        assert!(!a.probe_due(at(t0, 25_500)));
        assert_eq!(
            a.call_answered(short, at(t0, 26_000)),
            Some(Change::Answered {
                silent: Duration::from_secs(16),
                by: By::OldestCall
            })
        );
        assert!(
            a.probe_due(at(t0, 26_000)),
            "the long call waits alone again"
        );
    }

    /// Runs `a` from `from` to `to`, `t0` being 0, as the runtime does while it watches.
    fn run(a: &mut Answering, t0: Instant, from: u64, to: u64) {
        for ms in (from..=to).step_by(500) {
            a.ran(at(t0, ms));
        }
    }

    /// Appendix M "App reports": the PC slept for an hour with a call waiting and a ping on its
    /// way. The hour isn't the core's: awake, neither the call's age nor that ping tells, and
    /// both rules count from then on.
    #[test] // spec: APP-034
    fn a_pc_that_slept_isnt_a_core_that_doesnt_answer() {
        const HOUR: u64 = 3_600_000;
        let t0 = Instant::now();
        let mut a = Answering::new(Limits::SPEC);
        a.ran(t0);
        let call = a.call_started(t0, false);
        run(&mut a, t0, 0, 5_000);
        let e = a.ping_sent(at(t0, 5_000));
        run(&mut a, t0, 5_500, 8_000);
        // One miss before it slept, and the next ping out.
        assert_eq!(a.ping_missed(e, at(t0, 8_000)), None);
        run(&mut a, t0, 8_000, 10_000);
        let e = a.ping_sent(at(t0, 10_000));

        let t1 = at(t0, HOUR);
        a.ran(t1);
        assert_eq!(a.ping_missed(e, t1), None, "sent before it slept");
        assert_eq!(a.tick(t1), None, "the call's hour isn't the core's");
        assert!(!a.not_answering());
        assert!(!a.ping_due(at(t1, 4_999)) && a.ping_due(at(t1, 5_000)));
        run(&mut a, t1, 500, 14_500);
        assert_eq!(a.tick(at(t1, 14_999)), None);
        assert_eq!(
            a.tick(at(t1, 15_000)),
            Some(Change::Stopped(By::OldestCall)),
            "the core really doesn't answer"
        );

        // A ping on its way sets no time of its own, and the app looks all the same.
        a.ping_sent(at(t1, 15_000));
        assert_eq!(a.next_wake(), None);
        assert_eq!(a.next_look(at(t1, 15_000)), Some(at(t1, 15_500)));

        // Asleep again meanwhile: the silence told is the time awake since.
        let t2 = at(t1, HOUR);
        a.ran(t2);
        assert!(a.not_answering(), "still no answer");
        run(&mut a, t2, 500, 2_000);
        assert_eq!(
            a.call_answered(call, at(t2, 2_000)),
            Some(Change::Answered {
                silent: Duration::from_secs(2),
                by: By::OldestCall
            })
        );
    }

    /// A long call's probe waits a full interval after a sleep too.
    #[test] // spec: APP-034, PDF-R22
    fn a_probe_is_due_a_full_interval_after_a_sleep() {
        let t0 = Instant::now();
        let mut a = Answering::new(Limits::SPEC);
        a.ran(t0);
        a.call_started(t0, true);
        let t1 = at(t0, 3_600_000);
        a.ran(t1);
        assert!(!a.probe_due(at(t1, 14_999)));
        assert!(a.probe_due(at(t1, 15_000)));
    }

    /// A core that isn't pinged (no `diagnostics.v1`): its oldest call's age alone tells; once
    /// that call is cancelled nothing could end the silence, so it ends at the next ping it
    /// skips, for the app's log, never a report.
    #[test] // spec: APP-034
    fn a_silence_no_ping_can_end_is_for_the_log() {
        let t0 = Instant::now();
        let mut a = Answering::new(Limits::SPEC);
        let call = a.call_started(t0, false);
        assert_eq!(a.ping_skipped(at(t0, 5_000)), None, "a call still waits");
        assert_eq!(
            a.tick(at(t0, 15_000)),
            Some(Change::Stopped(By::OldestCall))
        );
        a.call_dropped(call);
        assert!(a.not_answering(), "a cancel is no answer");
        assert_eq!(
            a.next_wake(),
            Some(at(t0, 10_000)),
            "the next ping is overdue"
        );
        assert!(a.ping_due(at(t0, 16_000)));
        assert_eq!(
            a.ping_skipped(at(t0, 16_000)),
            Some(Unanswered {
                silent: Duration::from_secs(16),
                by: By::OldestCall
            })
        );
        assert!(!a.not_answering());
        assert_eq!(a.next_wake(), None);
    }
}
