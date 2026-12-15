//! The thumbnail client (APP-038; Appendix J "Thumbnails in the panels"), Qt-free: what the app
//! knows of each thumbnail it shows, and what it still has to ask `app/thumbs.request` for. The
//! bridge's `Thumbs` singleton (`qt::thumb_client`) holds the one client of the process behind a
//! mutex and is the only part that calls the core.
//!
//! - **Keys** ([`ThumbKey`]): a workspace-relative path at a size ([`ThumbSize`]): a tier (96,
//!   160, 256, 384 or 512 px) at a screen scale of 100 to 400 %, or one of the three large sizes
//!   (1024, 2048 and 4096 px). Two sizes of one path are two keys. Any other size, and any path
//!   the core would refuse ([`check_rel_path`]: one bad path fails its whole request), is
//!   refused: [`ThumbClient::want`] answers the path's media kind icon and asks for nothing.
//! - **Batches** ([`Batch`]): a key wanted for the first time is queued, and answers `Pending`;
//!   wanting it again answers what is known, so a key is asked for once.
//!   [`ThumbClient::take_batch`] turns the queue into `app/thumbs.request` params, one size a
//!   request (`{items, tier, scale}` or `{items, large_px}`), at most [`BATCH_MAX`] items each,
//!   each with a serial that its answer ([`ThumbClient::on_answer`]) or failure
//!   ([`ThumbClient::on_failed`]) names: it only touches the keys still out in that batch, so
//!   the answer to a batch sent before a resync, a reset or a forget changes nothing. A failed
//!   batch shows its keys' icons; they are asked again on a resync.
//! - **Answers** ([`ThumbClient::on_answer`], matched to the keys asked by path and `px`):
//!   `ready` gives the PNG's `file:` URL ([`file_url`]), `icon` the media kind, and `pending`
//!   waits for the `thumbs` topic's event ([`ThumbClient::on_event`]). The waiting keys are kept
//!   by `(sha256, px)`, so one hash answers every path with that content, and a `ready` event of
//!   another size answers none. An `icon` event carries no size: it answers its hash's waiting
//!   keys at every size. A `pending` answer with a null hash can't be matched to an event and
//!   waits for the fallback.
//! - **Early events**: the core may publish a job's event before the request answers `pending`
//!   (a stale hash), and the app hears answers and events on separate queues. So while a key is
//!   out (asked, not answered), every event is also held, `ready` by `(sha256, px)` and `icon` by
//!   `sha256`, at most [`EARLY_MAX`], oldest dropped first; a `pending` answer that one matches
//!   is settled at once. They are forgotten on a reset and once no key is out. The "ask again"
//!   marks (below) are held the same way and share the bound: events and marks together are at
//!   most [`EARLY_MAX`], the oldest of either dropped first.
//! - **The fallback** ([`ThumbClient::tick`]): a key still pending [`FALLBACK_MS`] after it was
//!   sent, or after its `pending` answer, shows its media kind's icon (Review Focus 5). The icon
//!   is provisional: the key still waits, and a later answer or event settles it. A key queued
//!   and not sent (no connection) has no deadline. Times are the caller's `now_ms` on any
//!   monotonic clock.
//! - **Asked again on a mismatch**: when the file changed before its job read it, the event
//!   also carries `expected_sha256`, the hash the `pending` answer carried. Every key waiting
//!   under that hash, at every size, is queued again (as on a resync, for those keys only): it
//!   keeps showing what it shows and gets no deadline until it is sent. It isn't settled from
//!   the event: another path of the same old content waits under that hash rightly, and must get
//!   its own answer, not the changed file's picture.
//!   - While a key is out, such an event also leaves a mark "ask again" for the expected hash
//!     (held as an early event, above). A mark covers only the keys that were out when it was
//!     heard (asked in a batch sent before it): their `pending` answer under the marked hash is
//!     queued again at once instead of waiting, unless an early event of its own hash settles
//!     it, which comes first. A key asked after the mark was heard joins a job that hasn't
//!     ended, and waits for that job's event as usual. A mark isn't used up by one key: every
//!     size of a path, and every path of that old content, out when it was heard needs it, so
//!     such a path that truly still holds the old content is asked once more than needed.
//!   - The cap: one key is asked again for these reasons at most [`ASK_AGAIN_MAX`] times in one
//!     wait (the service may keep answering under the old hash while its index hasn't learned the
//!     new one). At the cap it waits under its hash as if the event had no `expected_sha256`:
//!     its icon after its deadline, and a later answer or event still settles it. The count
//!     starts again when the key is wanted anew after a release (a new entry), and on a resync
//!     or a reset. A settled key is never asked again without one of these.
//! - **Resync** ([`ThumbClient::on_resync`]): a `resync_required` (or a new connection) may have
//!   lost answers and events, so every key asked and not settled, showing its fallback icon or
//!   not, is queued again.
//! - **Forget** ([`ThumbClient::forget`]): every size of one path is forgotten, so the next want
//!   asks again (a model calls it when a row's file hash changes).
//! - **Reset** ([`ThumbClient::reset`]): a new core or a new default workspace (P4c-R31) forgets
//!   every key; the listeners stay.
//! - **Listeners** ([`ThumbClient::listen`]): each method that changes states returns the keys
//!   whose state changed (each once a call); [`notify`] hands them to the listeners after the
//!   client's mutex is released, so a listener may call the client, and a listener unlistened
//!   during a notification isn't called after that.
//! - **The original's size** ([`ThumbClient::original`]): a key settled `ready` keeps the
//!   `original` (`{w, h}`) its answer or event named (a large answer's, Appendix H), beside its
//!   state; an event held early keeps it until it is matched, and an answer or event without it
//!   clears an older one. Any other state names none.
//! - **Late** ([`ThumbClient::late`]): a key is late while it shows its fallback icon (the
//!   fallback, or a failed batch) and no answer or event has settled it. A real `icon`, a
//!   `ready`, a refused path and a key still `pending` are not late; a late key settled later
//!   stops being late, and its listeners are told as for any change.
//! - **Look-ups** ([`ThumbClient::peek`]): what the client holds of a key, or `None`, without
//!   wanting it: no entry is made, nothing is queued, no deadline starts, no listener is told.
//! - **The map** ([`thumb_map`], [`state_map`]): what QML reads of a key, the same seven keys
//!   everywhere (`Thumbs.request`, `Thumbs.held`, a model's `thumb` role): `state`, `url`, `px`,
//!   `mediaKind`, `originalWidth` and `originalHeight` (0 when not known) and `late`. A late key
//!   still says `state: "icon"`, so a reader that ignores `late` behaves as before.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use lil_schema::check_rel_path;
use lil_schema::display::media_kind_of;
use serde_json::{Value, json};

/// The tiers, in px at scale 1 (APP-038).
pub const TIERS: [u16; 5] = [96, 160, 256, 384, 512];
/// The screen scales, in percent (`app/thumbs.request`'s `scale` 1.0 to 4.0).
pub const SCALE_PCT: std::ops::RangeInclusive<u16> = 100..=400;
/// The largest tier size: `round(tier × scale)` is capped there, as the core caps it.
pub const TIER_MAX_PX: u32 = 2048;
/// The three large sizes (Appendix J), asked for with `large_px`.
pub const LARGE_PX: [u32; 3] = [1024, 2048, 4096];
/// The most items one `app/thumbs.request` takes.
pub const BATCH_MAX: usize = 500;
/// How long a key stays pending before it shows its icon.
pub const FALLBACK_MS: u64 = 15_000;
/// How many times one key is asked again in one wait because a `thumbs` event named the hash
/// it waits under as `expected_sha256` (module docs, "Asked again on a mismatch").
pub const ASK_AGAIN_MAX: usize = 3;
/// The most `thumbs` events held for keys still out (module docs), oldest dropped first.
pub const EARLY_MAX: usize = 1024;

/// A thumbnail's size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ThumbSize {
    /// A tier at a screen scale in percent.
    Tier { tier: u16, scale_pct: u16 },
    /// One of [`LARGE_PX`].
    Large(u32),
}

impl ThumbSize {
    /// The size in px the core renders: `round(tier × scale)`, at most [`TIER_MAX_PX`], the
    /// core's rule (`tools::tier_px`); a large size is itself.
    pub fn px(self) -> u32 {
        match self {
            ThumbSize::Tier { tier, scale_pct } => {
                let scale = f64::from(scale_pct) / 100.0;
                // At most 65,535 × 655.35: finite and positive, so the cast loses nothing kept.
                ((f64::from(tier) * scale).round() as u32).min(TIER_MAX_PX)
            }
            ThumbSize::Large(px) => px,
        }
    }

    /// The size's request arguments, `{tier, scale}` or `{large_px}`; `None` for a size the
    /// client refuses (module docs).
    pub fn request_args(self) -> Option<Value> {
        match self {
            ThumbSize::Tier { tier, scale_pct }
                if TIERS.contains(&tier) && SCALE_PCT.contains(&scale_pct) =>
            {
                Some(json!({"tier": tier, "scale": f64::from(scale_pct) / 100.0}))
            }
            ThumbSize::Large(px) if LARGE_PX.contains(&px) => Some(json!({"large_px": px})),
            _ => None,
        }
    }
}

/// One thumbnail: a workspace-relative path at a size.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ThumbKey {
    pub path: String,
    pub size: ThumbSize,
}

/// What a key shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThumbState {
    /// The PNG the core made, at `px`.
    Ready { url: String, px: u32 },
    /// No picture: the media kind's icon (`image`, `video`, ..., `other`).
    Icon { media_kind: String },
    /// Asked for, or waiting for its event.
    Pending,
}

/// A listener's handle, for [`ThumbClient::unlisten`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ListenerId(u64);

/// A listener: told the keys whose state changed. It runs on the thread that applied the change,
/// with the client unlocked.
pub type Listener = Box<dyn Fn(&[ThumbKey]) + Send + Sync>;

/// A listener as the client holds it: shared, so [`notify`] can call it unlocked.
type Held = Arc<dyn Fn(&[ThumbKey]) + Send + Sync>;

#[derive(Debug, Clone)]
enum Phase {
    /// Wanted, not asked for yet.
    Queued,
    /// In a batch taken, not answered yet.
    Asked,
    /// Answered `pending`, with its hash when the answer had one.
    Waiting(Option<String>),
    Done(ThumbState),
}

#[derive(Debug, Clone)]
struct Entry {
    phase: Phase,
    /// When an asked or waiting key falls back to its icon: [`FALLBACK_MS`] after it was sent,
    /// or after its `pending` answer. None while queued, and once it fell back.
    deadline_ms: Option<u64>,
    /// The batch that asked for it last: an answer to another changes nothing.
    batch: u64,
    /// It fell back to its icon, or its batch failed: it shows the icon, provisionally, until
    /// an answer or an event settles it.
    fell_back: bool,
    /// The answer's, or else the path's by its extension.
    media_kind: String,
    /// How many times it was asked again in this wait because of `expected_sha256`
    /// ([`ASK_AGAIN_MAX`]).
    asked_again: usize,
    /// The original's pixel size its `ready` answer or event named; `None` until then, and for
    /// one that named none (module docs, "The original's size").
    original: Option<(u32, u32)>,
}

impl Entry {
    fn state(&self) -> ThumbState {
        match &self.phase {
            Phase::Done(state) => state.clone(),
            _ if self.fell_back => ThumbState::Icon {
                media_kind: self.media_kind.clone(),
            },
            _ => ThumbState::Pending,
        }
    }

    /// It shows its fallback icon and nothing has settled it (module docs, "Late").
    fn late(&self) -> bool {
        self.fell_back && !matches!(self.phase, Phase::Done(_))
    }
}

/// The original's pixel size an answer or event names, `original: {w, h}`.
fn original_of(value: &Value) -> Option<(u32, u32)> {
    let original = value.get("original")?;
    let side = |name: &str| {
        original
            .get(name)
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
    };
    Some((side("w")?, side("h")?))
}

/// What a held event settles: the state (`None`: an `icon` event without a media kind) and the
/// original's size a `ready` event named.
type EarlyState = (Option<ThumbState>, Option<(u32, u32)>);

/// An event held for a key still out: its hash, and its px (`None` for an `icon` event).
type EarlyAt = (String, Option<u32>);

/// One of the things held while a key is out, in the order they came: an early event, or a
/// mark "ask again" for an expected hash (module docs).
#[derive(Debug, Clone)]
enum Early {
    Event(EarlyAt),
    Mark(String),
}

/// One `app/thumbs.request` to send: its params and the keys it asks for. Its answer goes to
/// [`ThumbClient::on_answer`], its failure to [`ThumbClient::on_failed`], with its `serial`.
#[derive(Debug, Clone)]
pub struct Batch {
    pub serial: u64,
    pub params: Value,
    pub keys: Vec<ThumbKey>,
}

/// The thumbnail client (module docs).
pub struct ThumbClient {
    entries: HashMap<ThumbKey, Entry>,
    /// The keys to ask for, in the order they were wanted (a key no longer queued is skipped).
    queue: VecDeque<ThumbKey>,
    /// The keys answered `pending`, by the hash and px their event will carry.
    waiting: HashMap<(String, u32), Vec<ThumbKey>>,
    /// The pending keys by deadline: the next fallback without a scan of every key.
    deadlines: BTreeSet<(u64, ThumbKey)>,
    /// How many keys are out (asked, not answered).
    out: usize,
    /// The events heard while a key was out (module docs), and the order they came in; `None`
    /// is an `icon` event without a media kind; with the original's size a `ready` event named.
    early: HashMap<EarlyAt, EarlyState>,
    /// The expected hashes of the events with `expected_sha256` heard while a key was out, each
    /// with the last batch serial handed out when it was heard (set again: the newer serial).
    marks: HashMap<String, u64>,
    early_order: VecDeque<Early>,
    /// Every size wanted since the last reset: an answer's `px` is matched against these.
    sizes: Vec<ThumbSize>,
    listeners: Vec<(ListenerId, Held)>,
    next_listener: u64,
    next_batch: u64,
    fallback_ms: u64,
}

impl Default for ThumbClient {
    fn default() -> Self {
        Self::new()
    }
}

impl ThumbClient {
    pub fn new() -> ThumbClient {
        ThumbClient {
            entries: HashMap::new(),
            queue: VecDeque::new(),
            waiting: HashMap::new(),
            deadlines: BTreeSet::new(),
            out: 0,
            early: HashMap::new(),
            marks: HashMap::new(),
            early_order: VecDeque::new(),
            sizes: Vec::new(),
            listeners: Vec::new(),
            next_listener: 0,
            next_batch: 0,
            fallback_ms: FALLBACK_MS,
        }
    }

    /// How long a key stays pending before it shows its icon, from now on ([`FALLBACK_MS`] by
    /// default; the QML tests shorten it).
    pub fn set_fallback_ms(&mut self, ms: u64) {
        self.fallback_ms = ms;
    }

    /// What `key` shows now. A key not known yet is queued and answers `Pending` (its fallback
    /// counts from when it is sent); a refused size, or a path the core would refuse
    /// (`check_rel_path`), answers the path's icon and is never sent or kept.
    pub fn want(&mut self, key: ThumbKey) -> ThumbState {
        if let Some(entry) = self.entries.get(&key) {
            return entry.state();
        }
        let media_kind = media_kind_of(&key.path).as_str().to_string();
        if key.size.request_args().is_none() || check_rel_path(&key.path).is_err() {
            return ThumbState::Icon { media_kind };
        }
        if !self.sizes.contains(&key.size) {
            self.sizes.push(key.size);
        }
        self.entries.insert(
            key.clone(),
            Entry {
                phase: Phase::Queued,
                deadline_ms: None,
                batch: 0,
                fell_back: false,
                media_kind,
                asked_again: 0,
                original: None,
            },
        );
        self.queue.push_back(key);
        ThumbState::Pending
    }

    /// What `key` shows now when the client holds it, `None` when it doesn't: a pure read. It
    /// creates no entry, queues nothing, starts no timer, tells no listener and changes no
    /// entry (module docs, "Look-ups").
    pub fn peek(&self, key: &ThumbKey) -> Option<ThumbState> {
        self.entries.get(key).map(Entry::state)
    }

    /// The original's pixel size the `ready` answer or event of `key` named; `None` for a key
    /// not held, not `ready`, or whose answer named none.
    pub fn original(&self, key: &ThumbKey) -> Option<(u32, u32)> {
        self.entries.get(key).and_then(|e| e.original)
    }

    /// Whether `key` is late: it shows its fallback icon (the fallback, or a failed batch) and no
    /// answer or event has settled it yet (module docs, "Late").
    pub fn late(&self, key: &ThumbKey) -> bool {
        self.entries.get(key).is_some_and(Entry::late)
    }

    /// Whether keys wait to be asked for.
    pub fn has_queued(&self) -> bool {
        !self.queue.is_empty()
    }

    /// The earliest time a pending key falls back to its icon, if one is pending.
    pub fn next_deadline(&self) -> Option<u64> {
        self.deadlines.first().map(|(at, _)| *at)
    }

    /// Moves `key` to `phase`, keeping the count of keys out and the deadlines in step.
    fn set_phase(&mut self, key: &ThumbKey, phase: Phase) {
        let Some(entry) = self.entries.get_mut(key) else {
            return;
        };
        if matches!(entry.phase, Phase::Asked) {
            self.out -= 1;
        }
        if matches!(phase, Phase::Asked) {
            self.out += 1;
        }
        let done = matches!(phase, Phase::Done(_));
        entry.phase = phase;
        if done {
            self.set_deadline(key, None);
        }
    }

    /// Settles `key` with `state` and the original's size its answer or event named (kept only
    /// for `ready`; an answer without one clears an older one).
    fn settle(&mut self, key: &ThumbKey, state: ThumbState, original: Option<(u32, u32)>) {
        let ready = matches!(state, ThumbState::Ready { .. });
        self.set_phase(key, Phase::Done(state));
        if let Some(entry) = self.entries.get_mut(key) {
            entry.original = original.filter(|_| ready);
        }
    }

    /// Sets `key`'s fallback deadline, keeping the deadlines in step.
    fn set_deadline(&mut self, key: &ThumbKey, at: Option<u64>) {
        let Some(entry) = self.entries.get_mut(key) else {
            return;
        };
        if let Some(old) = entry.deadline_ms {
            self.deadlines.remove(&(old, key.clone()));
        }
        entry.deadline_ms = at;
        if let Some(at) = at {
            self.deadlines.insert((at, key.clone()));
        }
    }

    /// Holds an event heard while a key is out (module docs).
    fn hold_early(&mut self, at: EarlyAt, state: EarlyState) {
        if self.out == 0 {
            return;
        }
        if self.early.insert(at.clone(), state).is_none() {
            self.early_order.push_back(Early::Event(at));
            self.trim_early();
        }
    }

    /// Holds a mark "ask again" for `sha`, heard while a key is out (module docs), with the
    /// last batch serial handed out: it covers the keys of that batch and older ones.
    fn hold_mark(&mut self, sha: &str) {
        if self.out == 0 {
            return;
        }
        if self
            .marks
            .insert(sha.to_string(), self.next_batch)
            .is_none()
        {
            self.early_order.push_back(Early::Mark(sha.to_string()));
            self.trim_early();
        }
    }

    /// Drops the oldest event or mark held once there are more than [`EARLY_MAX`].
    fn trim_early(&mut self) {
        if self.early_order.len() > EARLY_MAX
            && let Some(oldest) = self.early_order.pop_front()
        {
            match oldest {
                Early::Event(at) => {
                    self.early.remove(&at);
                }
                Early::Mark(sha) => {
                    self.marks.remove(&sha);
                }
            }
        }
    }

    /// Forgets the events held once no key is out.
    fn drop_early_if_none_out(&mut self) {
        if self.out == 0 {
            self.early.clear();
            self.marks.clear();
            self.early_order.clear();
        }
    }

    /// The queued keys as `app/thumbs.request` batches, one size a request, at most
    /// [`BATCH_MAX`] items each; they are asked from `now_ms` on, so their fallback counts from
    /// then (a key that fell back keeps its icon and doesn't fall back again).
    pub fn take_batch(&mut self, now_ms: u64) -> Vec<Batch> {
        let mut by_size: Vec<(ThumbSize, Vec<ThumbKey>)> = Vec::new();
        while let Some(key) = self.queue.pop_front() {
            let Some(entry) = self.entries.get(&key) else {
                continue;
            };
            if !matches!(entry.phase, Phase::Queued) {
                continue;
            }
            self.set_phase(&key, Phase::Asked);
            match by_size.iter_mut().find(|(size, _)| *size == key.size) {
                Some((_, keys)) => keys.push(key),
                None => by_size.push((key.size, vec![key])),
            }
        }
        let mut batches = Vec::new();
        for (size, keys) in by_size {
            let Some(args) = size.request_args() else {
                continue;
            };
            for chunk in keys.chunks(BATCH_MAX) {
                let mut params = args.clone();
                params["items"] = chunk.iter().map(|k| json!({"path": k.path})).collect();
                self.next_batch += 1;
                let serial = self.next_batch;
                for key in chunk {
                    let Some(entry) = self.entries.get_mut(key) else {
                        continue;
                    };
                    entry.batch = serial;
                    if !entry.fell_back {
                        let at = now_ms.saturating_add(self.fallback_ms);
                        self.set_deadline(key, Some(at));
                    }
                }
                batches.push(Batch {
                    serial,
                    params,
                    keys: chunk.to_vec(),
                });
            }
        }
        batches
    }

    /// The batch `serial` failed (an error, or no answer the client can use): its keys show
    /// their icon, provisionally, and wait for a resync or a new connection to be asked again,
    /// never in a loop. Returns the keys whose state changed.
    pub fn on_failed(&mut self, serial: u64) -> Vec<ThumbKey> {
        let keys: Vec<ThumbKey> = self
            .entries
            .iter()
            .filter(|(_, e)| matches!(e.phase, Phase::Asked) && e.batch == serial)
            .map(|(key, _)| key.clone())
            .collect();
        let mut changed = Vec::new();
        for key in keys {
            self.set_phase(&key, Phase::Waiting(None));
            self.set_deadline(&key, None);
            if let Some(entry) = self.entries.get_mut(&key)
                && !std::mem::replace(&mut entry.fell_back, true)
            {
                changed.push(key);
            }
        }
        self.drop_early_if_none_out();
        changed
    }

    /// Forgets every size of `path` (its file changed in place): the next `want` asks the core
    /// again, and an answer or event still on its way for the old keys changes nothing. Returns
    /// the keys forgotten.
    pub fn forget(&mut self, path: &str) -> Vec<ThumbKey> {
        let keys: Vec<ThumbKey> = self
            .sizes
            .iter()
            .map(|&size| ThumbKey {
                path: path.to_string(),
                size,
            })
            .filter(|key| self.entries.contains_key(key))
            .collect();
        for key in &keys {
            self.set_deadline(key, None);
            let Some(entry) = self.entries.remove(key) else {
                continue;
            };
            match entry.phase {
                Phase::Asked => self.out -= 1,
                Phase::Waiting(Some(sha)) => {
                    let at = (sha, key.size.px());
                    if let Some(waiting) = self.waiting.get_mut(&at) {
                        waiting.retain(|k| k != key);
                        if waiting.is_empty() {
                            self.waiting.remove(&at);
                        }
                    }
                }
                _ => {}
            }
        }
        self.drop_early_if_none_out();
        keys
    }

    /// The result (`{thumbs: [ThumbView]}`) of the batch `serial`: each item answers the keys
    /// that batch asked of its path at its `px`. Returns the keys whose state changed.
    pub fn on_answer(&mut self, serial: u64, result: &Value, now_ms: u64) -> Vec<ThumbKey> {
        let mut changed = Vec::new();
        let Some(items) = result.get("thumbs").and_then(Value::as_array) else {
            return changed;
        };
        for item in items {
            let (Some(path), Some(px)) = (
                item.get("path").and_then(Value::as_str),
                item.get("px")
                    .and_then(Value::as_u64)
                    .and_then(|px| u32::try_from(px).ok()),
            ) else {
                continue;
            };
            let sha = item.get("sha256").and_then(Value::as_str);
            let media_kind = item.get("media_kind").and_then(Value::as_str);
            let state = item.get("state").and_then(Value::as_str).unwrap_or("");
            let file = item.get("file").and_then(Value::as_str);
            let keys: Vec<ThumbKey> = self
                .sizes
                .iter()
                .filter(|size| size.px() == px)
                .map(|&size| ThumbKey {
                    path: path.to_string(),
                    size,
                })
                .collect();
            for key in keys {
                let Some(entry) = self.entries.get_mut(&key) else {
                    continue;
                };
                if !matches!(entry.phase, Phase::Asked) || entry.batch != serial {
                    continue;
                }
                if let Some(kind) = media_kind {
                    entry.media_kind = kind.to_string();
                }
                let own_kind = entry.media_kind.clone();
                let settled = match (state, file) {
                    ("ready", Some(file)) => Some((
                        ThumbState::Ready {
                            url: file_url(file),
                            px,
                        },
                        original_of(item),
                    )),
                    // Its event may have come first.
                    ("pending", _) => sha.and_then(|sha| {
                        let (early, original) = self
                            .early
                            .get(&(sha.to_string(), Some(px)))
                            .or_else(|| self.early.get(&(sha.to_string(), None)))?;
                        let state = early.clone().unwrap_or(ThumbState::Icon {
                            media_kind: own_kind.clone(),
                        });
                        Some((state, *original))
                    }),
                    _ => Some((
                        ThumbState::Icon {
                            media_kind: own_kind,
                        },
                        None,
                    )),
                };
                if let Some((settled, original)) = settled {
                    self.settle(&key, settled, original);
                    changed.push(key);
                    continue;
                }
                // An event heard while it was out named its hash as expected: asked again. Only
                // a batch sent before the mark was heard (`next_batch` is the last serial handed
                // out); a newer one joins a job that hasn't ended and waits for its event.
                if sha.is_some_and(|sha| self.marks.get(sha).is_some_and(|&at| serial <= at))
                    && self.requeue(&key)
                {
                    continue;
                }
                self.set_phase(&key, Phase::Waiting(sha.map(str::to_string)));
                // A key that fell back keeps its icon; the others get 15 s more for the event.
                if self.entries.get(&key).is_some_and(|e| !e.fell_back) {
                    let at = now_ms.saturating_add(self.fallback_ms);
                    self.set_deadline(&key, Some(at));
                }
                if let Some(sha) = sha {
                    self.waiting
                        .entry((sha.to_string(), px))
                        .or_default()
                        .push(key);
                }
            }
        }
        self.drop_early_if_none_out();
        changed
    }

    /// A `thumbs` event's data: `{kind: "ready", sha256, renderer, px, file}` answers the keys
    /// waiting for that hash at that px, `{kind: "icon", sha256, media_kind}` those waiting for
    /// that hash at any px. With `expected_sha256`, the keys waiting under that hash are asked
    /// again (module docs). Returns the keys whose state changed.
    pub fn on_event(&mut self, event: &Value) -> Vec<ThumbKey> {
        let mut changed = Vec::new();
        let Some(sha) = event.get("sha256").and_then(Value::as_str) else {
            return changed;
        };
        if let Some(expected) = event.get("expected_sha256").and_then(Value::as_str) {
            self.ask_again(expected);
            self.hold_mark(expected);
        }
        let original = original_of(event);
        let (answered, state): (Vec<(String, u32)>, Option<ThumbState>) =
            match event.get("kind").and_then(Value::as_str) {
                Some("ready") => {
                    let (Some(px), Some(file)) = (
                        event
                            .get("px")
                            .and_then(Value::as_u64)
                            .and_then(|px| u32::try_from(px).ok()),
                        event.get("file").and_then(Value::as_str),
                    ) else {
                        return changed;
                    };
                    let url = file_url(file);
                    let state = ThumbState::Ready { url, px };
                    self.hold_early((sha.to_string(), Some(px)), (Some(state.clone()), original));
                    (vec![(sha.to_string(), px)], Some(state))
                }
                Some("icon") => {
                    let sizes = self
                        .waiting
                        .keys()
                        .filter(|(s, _)| s == sha)
                        .cloned()
                        .collect();
                    let state = event.get("media_kind").and_then(Value::as_str).map(|kind| {
                        ThumbState::Icon {
                            media_kind: kind.to_string(),
                        }
                    });
                    self.hold_early((sha.to_string(), None), (state.clone(), None));
                    (sizes, state)
                }
                _ => return changed,
            };
        for at in answered {
            for key in self.waiting.remove(&at).unwrap_or_default() {
                let Some(entry) = self.entries.get(&key) else {
                    continue;
                };
                if !matches!(&entry.phase, Phase::Waiting(Some(s)) if *s == at.0) {
                    continue;
                }
                let settled = state.clone().unwrap_or_else(|| ThumbState::Icon {
                    media_kind: entry.media_kind.clone(),
                });
                self.settle(&key, settled, original);
                changed.push(key);
            }
        }
        changed
    }

    /// Queues again every key waiting under `sha`, at every size, within the cap (a key at the
    /// cap keeps waiting).
    fn ask_again(&mut self, sha: &str) {
        let ats: Vec<(String, u32)> = self
            .waiting
            .keys()
            .filter(|(s, _)| s == sha)
            .cloned()
            .collect();
        for at in ats {
            let mut kept = Vec::new();
            for key in self.waiting.remove(&at).unwrap_or_default() {
                let Some(entry) = self.entries.get(&key) else {
                    continue;
                };
                if !matches!(&entry.phase, Phase::Waiting(Some(s)) if *s == at.0) {
                    continue;
                }
                if !self.requeue(&key) {
                    kept.push(key);
                }
            }
            if !kept.is_empty() {
                self.waiting.insert(at, kept);
            }
        }
    }

    /// Queues `key` to be asked again because of `expected_sha256`, unless it was already
    /// [`ASK_AGAIN_MAX`] times in this wait: it shows what it showed, and its fallback counts
    /// again from its send (one that fell back keeps its icon). Returns whether it was queued.
    fn requeue(&mut self, key: &ThumbKey) -> bool {
        let Some(entry) = self.entries.get_mut(key) else {
            return false;
        };
        if entry.asked_again >= ASK_AGAIN_MAX {
            return false;
        }
        entry.asked_again += 1;
        self.set_phase(key, Phase::Queued);
        self.set_deadline(key, None);
        self.queue.push_back(key.clone());
        true
    }

    /// The keys still pending at their deadline show their icon, provisionally (review H-1): they
    /// stay asked or waiting, so a late answer or event still settles them. Returns them.
    pub fn tick(&mut self, now_ms: u64) -> Vec<ThumbKey> {
        let mut due = Vec::new();
        while let Some((at, _)) = self.deadlines.first()
            && *at <= now_ms
            && let Some((_, key)) = self.deadlines.pop_first()
        {
            if let Some(entry) = self.entries.get_mut(&key) {
                entry.deadline_ms = None;
                entry.fell_back = true;
            }
            due.push(key);
        }
        due
    }

    /// A `resync_required`, a snapshot or a new connection: every key asked and not answered,
    /// waiting for its event, or showing its icon by fallback is queued again (one that fell back
    /// keeps its icon meanwhile); the others' fallback counts again from their send.
    pub fn on_resync(&mut self) {
        self.waiting.clear();
        self.deadlines.clear();
        for (key, entry) in &mut self.entries {
            entry.asked_again = 0;
            if matches!(entry.phase, Phase::Asked | Phase::Waiting(_)) {
                entry.phase = Phase::Queued;
                entry.deadline_ms = None;
                self.queue.push_back(key.clone());
            }
        }
        self.out = 0;
        self.drop_early_if_none_out();
    }

    /// Forgets every key, asked or answered (a new core, a new default workspace): an answer or
    /// event still on its way changes nothing. Returns the keys forgotten, whose state is
    /// unknown again (a listener that wants one again asks for it anew). The listeners and the
    /// fallback stay.
    pub fn reset(&mut self) -> Vec<ThumbKey> {
        self.queue.clear();
        self.waiting.clear();
        self.sizes.clear();
        self.deadlines.clear();
        self.out = 0;
        self.drop_early_if_none_out();
        self.entries.drain().map(|(key, _)| key).collect()
    }

    /// Adds a listener (module docs).
    pub fn listen(&mut self, f: Listener) -> ListenerId {
        self.next_listener += 1;
        let id = ListenerId(self.next_listener);
        self.listeners.push((id, Arc::from(f)));
        id
    }

    /// Removes a listener; it isn't called after this returns, on this thread.
    pub fn unlisten(&mut self, id: ListenerId) {
        self.listeners.retain(|(l, _)| *l != id);
    }

    fn listening(&self, id: ListenerId) -> bool {
        self.listeners.iter().any(|(l, _)| *l == id)
    }
}

fn lock(client: &Mutex<ThumbClient>) -> MutexGuard<'_, ThumbClient> {
    client.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Tells `client`'s listeners that `changed` changed, with the mutex released while each runs:
/// a listener may call the client. One unlistened before its turn isn't called.
pub fn notify(client: &Mutex<ThumbClient>, changed: &[ThumbKey]) {
    if changed.is_empty() {
        return;
    }
    let listeners = lock(client).listeners.clone();
    for (id, listener) in listeners {
        if lock(client).listening(id) {
            listener(changed);
        }
    }
}

/// The map QML reads of a thumbnail (`Thumbs.request`, `Thumbs.held`, a model's `thumb` role):
/// always these seven keys (module docs, "The map").
pub fn thumb_map(
    state: &str,
    url: &str,
    px: u32,
    media_kind: &str,
    original: Option<(u32, u32)>,
    late: bool,
) -> Value {
    let (width, height) = original.unwrap_or((0, 0));
    json!({"state": state, "url": url, "px": px, "mediaKind": media_kind,
           "originalWidth": width, "originalHeight": height, "late": late})
}

/// [`thumb_map`] of what the client says of a key of `path`: its state (`None`, a look-up of a
/// key not held: `state: "none"`, every other key empty), the original's size its answer named,
/// and whether it is late. `mediaKind` is the path's by its extension unless an icon names one.
pub fn state_map(
    path: &str,
    state: Option<&ThumbState>,
    original: Option<(u32, u32)>,
    late: bool,
) -> Value {
    let by_name = media_kind_of(path).as_str();
    match state {
        Some(ThumbState::Ready { url, px }) => {
            thumb_map("ready", url, *px, by_name, original, late)
        }
        Some(ThumbState::Icon { media_kind }) => thumb_map("icon", "", 0, media_kind, None, late),
        Some(ThumbState::Pending) => thumb_map("pending", "", 0, by_name, None, late),
        None => thumb_map("none", "", 0, "", None, false),
    }
}

/// A local file's `file:` URL: `C:\a b\x.png` is `file:///C:/a%20b/x.png`, a UNC path
/// `\\host\share\x.png` is `file://host/share/x.png`. Every byte but the ASCII letters and
/// digits and `-._~/:` is percent-encoded.
pub fn file_url(path: &str) -> String {
    let forward = path.replace('\\', "/");
    let forward = forward.strip_prefix("//?/").unwrap_or(&forward);
    let (prefix, rest) = match forward.strip_prefix("//") {
        Some(unc) => ("file://", unc),
        None if forward.starts_with('/') => ("file://", forward),
        None => ("file:///", forward),
    };
    let mut url = String::from(prefix);
    for b in rest.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/:".contains(&b) {
            url.push(char::from(b));
        } else {
            let _ = write!(url, "%{b:02X}");
        }
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn tier(path: &str, tier: u16) -> ThumbKey {
        ThumbKey {
            path: path.to_string(),
            size: ThumbSize::Tier {
                tier,
                scale_pct: 100,
            },
        }
    }

    fn view(path: &str, px: u32, state: &str, sha: Option<&str>, file: Option<&str>) -> Value {
        let mut v = json!({"path": path, "sha256": sha, "media_kind": "image",
                           "renderer": "image@1", "state": state, "px": px});
        if let Some(file) = file {
            v["file"] = json!(file);
        }
        v
    }

    fn answer(views: Vec<Value>) -> Value {
        json!({"thumbs": views})
    }

    /// Wants `keys` and asks for them: one batch.
    fn asked(client: &mut ThumbClient, keys: &[ThumbKey]) -> u64 {
        for key in keys {
            assert_eq!(client.want(key.clone()), ThumbState::Pending);
        }
        let batches = client.take_batch(0);
        assert_eq!(batches.len(), 1);
        batches[0].serial
    }

    #[test] // spec: APP-038
    fn a_batch_holds_at_most_500() {
        let mut client = ThumbClient::new();
        for i in 0..1203 {
            client.want(tier(&format!("p/a{i}.png"), 256));
        }
        let batches = client.take_batch(0);
        let sizes: Vec<usize> = batches.iter().map(|b| b.keys.len()).collect();
        assert_eq!(sizes, [500, 500, 203]);
        for batch in &batches {
            let items = batch.params["items"].as_array().unwrap();
            assert_eq!(items.len(), batch.keys.len());
            assert!(items.len() <= BATCH_MAX);
            assert_eq!(items[0]["path"], json!(batch.keys[0].path));
            assert_eq!(batch.params["tier"], json!(256));
            assert_eq!(batch.params["scale"], json!(1.0));
        }
        assert!(client.take_batch(0).is_empty(), "each key is taken once");
        assert!(!client.has_queued());
    }

    #[test] // spec: APP-038
    fn one_key_is_asked_once() {
        let mut client = ThumbClient::new();
        let key = tier("p/a.png", 256);
        assert_eq!(client.want(key.clone()), ThumbState::Pending);
        assert_eq!(client.want(key.clone()), ThumbState::Pending);
        let batches = client.take_batch(0);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].keys, std::slice::from_ref(&key));
        // Wanted again while asked: nothing more to ask.
        assert_eq!(client.want(key), ThumbState::Pending);
        assert!(client.take_batch(0).is_empty());
    }

    #[test] // spec: APP-038
    fn a_ready_answer_gives_the_file_url_and_an_icon_answer_the_media_kind() {
        let mut client = ThumbClient::new();
        let (png, clip) = (tier("p/a.png", 160), tier("p/clip.mp4", 160));
        let s = asked(&mut client, &[png.clone(), clip.clone()]);
        let mut icon = view("p/clip.mp4", 160, "icon", Some(SHA_B), None);
        icon["media_kind"] = json!("video");
        let changed = client.on_answer(
            s,
            &answer(vec![
                view(
                    "p/a.png",
                    160,
                    "ready",
                    Some(SHA_A),
                    Some(r"C:\cache\thumbs\aa.png"),
                ),
                icon,
            ]),
            10,
        );
        assert_eq!(changed, [png.clone(), clip.clone()]);
        assert_eq!(
            client.want(png),
            ThumbState::Ready {
                url: "file:///C:/cache/thumbs/aa.png".into(),
                px: 160
            }
        );
        assert_eq!(
            client.want(clip),
            ThumbState::Icon {
                media_kind: "video".into()
            }
        );
    }

    #[test] // spec: APP-038
    fn one_sha256_answers_two_paths() {
        let mut client = ThumbClient::new();
        let (a, b) = (tier("p/a.png", 256), tier("q/copy of a.png", 256));
        let s = asked(&mut client, &[a.clone(), b.clone()]);
        let changed = client.on_answer(
            s,
            &answer(vec![
                view("p/a.png", 256, "pending", Some(SHA_A), None),
                view("q/copy of a.png", 256, "pending", Some(SHA_A), None),
            ]),
            10,
        );
        assert!(changed.is_empty(), "pending stays pending: {changed:?}");
        let event = json!({"kind": "ready", "sha256": SHA_A, "renderer": "image@1", "px": 256,
                           "file": "C:/cache/thumbs/aa.png"});
        assert_eq!(client.on_event(&event), [a.clone(), b.clone()]);
        let ready = ThumbState::Ready {
            url: "file:///C:/cache/thumbs/aa.png".into(),
            px: 256,
        };
        assert_eq!(client.want(a), ready);
        assert_eq!(client.want(b), ready);
        assert!(client.on_event(&event).is_empty(), "answered once");
    }

    #[test] // spec: APP-038
    fn a_ready_event_of_another_size_does_not_answer() {
        let mut client = ThumbClient::new();
        let key = tier("p/a.png", 256);
        let s = asked(&mut client, std::slice::from_ref(&key));
        client.on_answer(
            s,
            &answer(vec![view("p/a.png", 256, "pending", Some(SHA_A), None)]),
            10,
        );
        let other = json!({"kind": "ready", "sha256": SHA_A, "renderer": "image@1", "px": 512,
                           "file": "C:/cache/thumbs/aa-512.png"});
        assert!(client.on_event(&other).is_empty());
        let another_hash = json!({"kind": "ready", "sha256": SHA_B, "renderer": "image@1",
                                  "px": 256, "file": "C:/cache/thumbs/bb.png"});
        assert!(client.on_event(&another_hash).is_empty());
        assert_eq!(client.want(key.clone()), ThumbState::Pending);
        let own = json!({"kind": "ready", "sha256": SHA_A, "renderer": "image@1", "px": 256,
                         "file": "C:/cache/thumbs/aa.png"});
        assert_eq!(client.on_event(&own), [key]);
    }

    #[test] // spec: APP-038
    fn an_icon_event_answers_its_hash_at_every_size() {
        let mut client = ThumbClient::new();
        let (small, large) = (
            tier("p/a.png", 96),
            ThumbKey {
                path: "p/a.png".into(),
                size: ThumbSize::Large(1024),
            },
        );
        client.want(small.clone());
        client.want(large.clone());
        let batches = client.take_batch(0);
        assert_eq!(batches.len(), 2, "one request a size");
        client.on_answer(
            batches[0].serial,
            &answer(vec![view("p/a.png", 96, "pending", Some(SHA_A), None)]),
            10,
        );
        client.on_answer(
            batches[1].serial,
            &answer(vec![view("p/a.png", 1024, "pending", Some(SHA_A), None)]),
            10,
        );
        let event = json!({"kind": "icon", "sha256": SHA_A, "media_kind": "image"});
        let mut changed = client.on_event(&event);
        changed.sort_by_key(|k| k.size.px());
        assert_eq!(changed, [small, large]);
    }

    #[test] // spec: APP-038
    fn pending_turns_to_icon_after_15_s() {
        let mut client = ThumbClient::new();
        let (answered, unanswered) = (tier("p/a.png", 256), tier("p/b.webp", 256));
        let now_ms = 1_000;
        client.want(answered.clone());
        client.want(unanswered.clone());
        let s = client.take_batch(now_ms)[0].serial;
        client.on_answer(
            s,
            &answer(vec![view("p/a.png", 256, "pending", Some(SHA_A), None)]),
            now_ms + 2_000,
        );
        assert!(client.tick(now_ms + 14_999).is_empty());
        assert_eq!(client.next_deadline(), Some(now_ms + 15_000));
        // No answer at all: 15 s after it was sent.
        assert_eq!(
            client.tick(now_ms + 15_000),
            std::slice::from_ref(&unanswered)
        );
        assert_eq!(
            client.want(unanswered),
            ThumbState::Icon {
                media_kind: "image".into()
            }
        );
        // Answered `pending`: 15 s after the answer, with the answer's media kind.
        assert!(client.tick(now_ms + 16_999).is_empty());
        assert_eq!(
            client.tick(now_ms + 17_000),
            std::slice::from_ref(&answered)
        );
        assert_eq!(client.next_deadline(), None);
        assert_eq!(
            client.want(answered.clone()),
            ThumbState::Icon {
                media_kind: "image".into()
            }
        );
        // The icon is provisional (H-1): its event, late, still answers it.
        let late = json!({"kind": "ready", "sha256": SHA_A, "renderer": "image@1", "px": 256,
                          "file": "C:/cache/thumbs/aa.png"});
        assert_eq!(client.on_event(&late), std::slice::from_ref(&answered));
        assert!(matches!(
            client.want(answered),
            ThumbState::Ready { px: 256, .. }
        ));
    }

    #[test] // spec: APP-038
    fn pending_with_a_null_sha256_waits_for_the_timeout() {
        let mut client = ThumbClient::new();
        let key = tier("p/a.png", 256);
        let s = asked(&mut client, std::slice::from_ref(&key));
        client.on_answer(
            s,
            &answer(vec![view("p/a.png", 256, "pending", None, None)]),
            0,
        );
        let event = json!({"kind": "icon", "sha256": null, "media_kind": "image"});
        assert!(client.on_event(&event).is_empty());
        let ready = json!({"kind": "ready", "sha256": SHA_A, "renderer": "image@1", "px": 256,
                           "file": "C:/cache/thumbs/aa.png"});
        assert!(client.on_event(&ready).is_empty());
        assert_eq!(client.want(key.clone()), ThumbState::Pending);
        assert_eq!(client.tick(FALLBACK_MS), [key]);
    }

    fn ready_event(sha: &str, px: u32, file: &str) -> Value {
        json!({"kind": "ready", "sha256": sha, "renderer": "image@1", "px": px, "file": file})
    }

    #[test] // spec: APP-038
    fn a_ready_event_before_its_pending_answer_answers_it() {
        // The core publishes a job's event before the request answers `pending` (a stale hash),
        // and the app hears the two on separate queues.
        let mut client = ThumbClient::new();
        let key = tier("p/a.png", 256);
        let s = asked(&mut client, std::slice::from_ref(&key));
        assert!(
            client
                .on_event(&ready_event(SHA_A, 256, "C:/cache/thumbs/aa.png"))
                .is_empty()
        );
        let changed = client.on_answer(
            s,
            &answer(vec![view("p/a.png", 256, "pending", Some(SHA_A), None)]),
            10,
        );
        assert_eq!(changed, std::slice::from_ref(&key));
        assert_eq!(
            client.want(key),
            ThumbState::Ready {
                url: "file:///C:/cache/thumbs/aa.png".into(),
                px: 256
            }
        );
        assert_eq!(client.next_deadline(), None);
    }

    #[test] // spec: APP-038
    fn an_icon_event_before_its_pending_answer_answers_it() {
        let mut client = ThumbClient::new();
        let key = tier("p/clip.mp4", 160);
        let s = asked(&mut client, std::slice::from_ref(&key));
        let event = json!({"kind": "icon", "sha256": SHA_A, "media_kind": "video"});
        assert!(client.on_event(&event).is_empty());
        let changed = client.on_answer(
            s,
            &answer(vec![view("p/clip.mp4", 160, "pending", Some(SHA_A), None)]),
            10,
        );
        assert_eq!(changed, std::slice::from_ref(&key));
        assert_eq!(
            client.want(key),
            ThumbState::Icon {
                media_kind: "video".into()
            }
        );
    }

    #[test] // spec: APP-038
    fn an_early_event_of_another_size_or_hash_does_not_answer() {
        let mut client = ThumbClient::new();
        let key = tier("p/a.png", 256);
        let s = asked(&mut client, std::slice::from_ref(&key));
        client.on_event(&ready_event(SHA_A, 512, "C:/cache/thumbs/aa-512.png"));
        client.on_event(&ready_event(SHA_B, 256, "C:/cache/thumbs/bb.png"));
        let changed = client.on_answer(
            s,
            &answer(vec![view("p/a.png", 256, "pending", Some(SHA_A), None)]),
            10,
        );
        assert!(changed.is_empty(), "{changed:?}");
        assert_eq!(client.want(key.clone()), ThumbState::Pending);
        assert_eq!(
            client.on_event(&ready_event(SHA_A, 256, "C:/cache/thumbs/aa.png")),
            [key]
        );
    }

    #[test] // spec: APP-038
    fn an_event_that_answers_one_path_still_answers_another_out() {
        // Two paths of one content in two batches: the first waits, the second is still out
        // when the event comes.
        let mut client = ThumbClient::new();
        let (a, b) = (tier("p/a.png", 256), tier("q/copy of a.png", 256));
        let s = asked(&mut client, std::slice::from_ref(&a));
        client.on_answer(
            s,
            &answer(vec![view("p/a.png", 256, "pending", Some(SHA_A), None)]),
            10,
        );
        let s = asked(&mut client, std::slice::from_ref(&b));
        let event = ready_event(SHA_A, 256, "C:/cache/thumbs/aa.png");
        assert_eq!(client.on_event(&event), std::slice::from_ref(&a));
        let changed = client.on_answer(
            s,
            &answer(vec![view(
                "q/copy of a.png",
                256,
                "pending",
                Some(SHA_A),
                None,
            )]),
            20,
        );
        assert_eq!(changed, [b]);
    }

    #[test] // spec: APP-038
    fn the_early_events_held_are_capped() {
        let mut client = ThumbClient::new();
        let (oldest, newest) = (tier("p/a.png", 256), tier("p/b.png", 256));
        let s = asked(&mut client, &[oldest.clone(), newest.clone()]);
        let sha = |i: usize| format!("{i:064x}");
        for i in 0..=EARLY_MAX {
            client.on_event(&ready_event(&sha(i), 256, &format!("C:/cache/{i}.png")));
        }
        let changed = client.on_answer(
            s,
            &answer(vec![
                view("p/a.png", 256, "pending", Some(&sha(0)), None),
                view("p/b.png", 256, "pending", Some(&sha(EARLY_MAX)), None),
            ]),
            10,
        );
        assert_eq!(
            changed,
            std::slice::from_ref(&newest),
            "the oldest was dropped"
        );
        assert_eq!(client.want(oldest), ThumbState::Pending);
    }

    #[test] // spec: APP-038
    fn the_early_events_are_forgotten_on_reset_and_once_nothing_is_out() {
        let event = ready_event(SHA_A, 256, "C:/cache/thumbs/aa.png");
        let pending = |path: &str| answer(vec![view(path, 256, "pending", Some(SHA_A), None)]);
        let key = tier("p/a.png", 256);

        // A reset.
        let mut client = ThumbClient::new();
        asked(&mut client, std::slice::from_ref(&key));
        client.on_event(&event);
        client.reset();
        let s = asked(&mut client, std::slice::from_ref(&key));
        assert!(client.on_answer(s, &pending("p/a.png"), 10).is_empty());

        // The last key out answered.
        let mut client = ThumbClient::new();
        let other = tier("p/b.png", 256);
        let s = asked(&mut client, std::slice::from_ref(&other));
        client.on_event(&event);
        client.on_answer(
            s,
            &answer(vec![view("p/b.png", 256, "icon", Some(SHA_B), None)]),
            10,
        );
        let s = asked(&mut client, std::slice::from_ref(&key));
        assert!(client.on_answer(s, &pending("p/a.png"), 20).is_empty());

        // Heard while nothing was out.
        let mut client = ThumbClient::new();
        client.on_event(&event);
        let s = asked(&mut client, std::slice::from_ref(&key));
        assert!(client.on_answer(s, &pending("p/a.png"), 10).is_empty());
    }

    #[test] // spec: APP-038
    fn resync_asks_again_for_what_is_pending() {
        let mut client = ThumbClient::new();
        let (waiting, asked_only, ready, queued) = (
            tier("p/a.png", 256),
            tier("p/b.png", 256),
            tier("p/c.png", 256),
            tier("p/d.png", 256),
        );
        let s = asked(
            &mut client,
            &[waiting.clone(), asked_only.clone(), ready.clone()],
        );
        client.on_answer(
            s,
            &answer(vec![
                view("p/a.png", 256, "pending", Some(SHA_A), None),
                view(
                    "p/c.png",
                    256,
                    "ready",
                    Some(SHA_B),
                    Some("C:/cache/thumbs/bb.png"),
                ),
            ]),
            10,
        );
        client.want(queued.clone());
        client.on_resync();
        let batches = client.take_batch(0);
        assert_eq!(batches.len(), 1);
        let mut again = batches[0].keys.clone();
        again.sort_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(again, [waiting.clone(), asked_only, queued]);
        // The event of the first ask no longer matches: the key waits for its new answer.
        let event = json!({"kind": "ready", "sha256": SHA_A, "renderer": "image@1", "px": 256,
                           "file": "C:/cache/thumbs/aa.png"});
        assert!(client.on_event(&event).is_empty());
        let changed = client.on_answer(
            batches[0].serial,
            &answer(vec![view(
                "p/a.png",
                256,
                "ready",
                Some(SHA_A),
                Some("C:/cache/thumbs/aa.png"),
            )]),
            30,
        );
        assert_eq!(changed, [waiting]);
    }

    #[test] // spec: APP-038
    fn a_resync_leaves_no_key_out() {
        // A key asked, queued again by a resync, asked and answered: nothing is out after
        // that, so an event heard then isn't held for a later `pending` answer.
        let mut client = ThumbClient::new();
        let (key, later) = (tier("p/a.png", 256), tier("p/b.png", 256));
        asked(&mut client, std::slice::from_ref(&key));
        client.on_resync();
        let batches = client.take_batch(0);
        assert_eq!(batches.len(), 1);
        let s = batches[0].serial;
        let ready = view(
            "p/a.png",
            256,
            "ready",
            Some(SHA_B),
            Some("C:/cache/thumbs/bb.png"),
        );
        assert_eq!(client.on_answer(s, &answer(vec![ready]), 10), [key]);
        client.on_event(&ready_event(SHA_A, 256, "C:/cache/thumbs/aa.png"));
        let s = asked(&mut client, std::slice::from_ref(&later));
        let changed = client.on_answer(
            s,
            &answer(vec![view("p/b.png", 256, "pending", Some(SHA_A), None)]),
            20,
        );
        assert!(changed.is_empty(), "{changed:?}");
    }

    fn heard_by(shared: &Mutex<ThumbClient>) -> Arc<Mutex<Vec<ThumbKey>>> {
        let heard: Arc<Mutex<Vec<ThumbKey>>> = Arc::default();
        let sink = heard.clone();
        lock(shared).listen(Box::new(move |keys: &[ThumbKey]| {
            sink.lock().unwrap().extend_from_slice(keys);
        }));
        heard
    }

    const SHA_C: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

    /// A mismatch event (Task 11b): the bytes read had hash `sha`, the job's waiters were given
    /// `expected`.
    fn mismatch_event(sha: &str, px: u32, file: &str, expected: &str) -> Value {
        let mut event = ready_event(sha, px, file);
        event["expected_sha256"] = json!(expected);
        event
    }

    /// Answers `keys` (one batch, one size) `pending` under `sha`.
    fn waiting_under(client: &mut ThumbClient, keys: &[ThumbKey], sha: &str, now_ms: u64) {
        let s = asked(client, keys);
        let px = keys[0].size.px();
        let views = keys
            .iter()
            .map(|k| view(&k.path, px, "pending", Some(sha), None))
            .collect();
        assert!(client.on_answer(s, &answer(views), now_ms).is_empty());
    }

    #[test] // spec: APP-038
    fn a_mismatch_event_asks_again_for_keys_waiting_under_the_expected_hash() {
        let shared = Mutex::new(ThumbClient::new());
        let heard = heard_by(&shared);
        let key = tier("p/a.png", 256);
        let mut client = lock(&shared);
        waiting_under(&mut client, std::slice::from_ref(&key), SHA_A, 10);
        // The file changed before its job read it: the event names the hash read and the hash
        // the key waits under.
        let event = mismatch_event(SHA_B, 256, "C:/cache/thumbs/bb.png", SHA_A);
        let changed = client.on_event(&event);
        assert!(
            changed.is_empty(),
            "it still shows what it showed: {changed:?}"
        );
        assert_eq!(client.want(key.clone()), ThumbState::Pending);
        assert_eq!(client.next_deadline(), None, "no deadline until it is sent");
        let batches = client.take_batch(100);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].keys, std::slice::from_ref(&key));
        assert_eq!(batches[0].params["items"], json!([{"path": "p/a.png"}]));
        assert_eq!(client.next_deadline(), Some(100 + FALLBACK_MS));
        // The old hash's event no longer answers it.
        assert!(
            client
                .on_event(&ready_event(SHA_A, 256, "C:/cache/thumbs/aa.png"))
                .is_empty()
        );
        // Its new answer is `pending` under the hash read, and that hash's event settles it.
        let pending = answer(vec![view("p/a.png", 256, "pending", Some(SHA_B), None)]);
        assert!(
            client
                .on_answer(batches[0].serial, &pending, 110)
                .is_empty()
        );
        let changed = client.on_event(&ready_event(SHA_B, 256, "C:/cache/thumbs/bb.png"));
        assert_eq!(changed, std::slice::from_ref(&key));
        drop(client);
        notify(&shared, &changed);
        assert_eq!(*heard.lock().unwrap(), std::slice::from_ref(&key));
        assert_eq!(
            lock(&shared).want(key),
            ThumbState::Ready {
                url: "file:///C:/cache/thumbs/bb.png".into(),
                px: 256
            }
        );
    }

    #[test] // spec: APP-038
    fn a_mismatch_event_asks_again_at_every_size() {
        let mut client = ThumbClient::new();
        let (small, big) = (tier("p/a.png", 96), tier("p/a.png", 256));
        waiting_under(&mut client, std::slice::from_ref(&small), SHA_A, 10);
        waiting_under(&mut client, std::slice::from_ref(&big), SHA_A, 10);
        // A `ready` event of one size names the expected hash: every size waiting under it is
        // asked again.
        let event = mismatch_event(SHA_B, 256, "C:/cache/thumbs/bb.png", SHA_A);
        assert!(client.on_event(&event).is_empty());
        let mut again: Vec<ThumbKey> = client
            .take_batch(20)
            .into_iter()
            .flat_map(|b| b.keys)
            .collect();
        again.sort();
        assert_eq!(again, [small, big]);
    }

    #[test] // spec: APP-038
    fn two_paths_of_one_old_content_each_get_their_own_answer() {
        // P and Q held the same bytes; P changed. Both are asked again, and each gets its own
        // file's picture.
        let mut client = ThumbClient::new();
        let (p, q) = (tier("p/p.png", 256), tier("q/q.png", 256));
        waiting_under(&mut client, &[p.clone(), q.clone()], SHA_A, 10);
        let (aa, bb) = ("C:/cache/thumbs/aa.png", "C:/cache/thumbs/bb.png");
        assert!(
            client
                .on_event(&mismatch_event(SHA_B, 256, bb, SHA_A))
                .is_empty()
        );
        assert_eq!(client.want(q.clone()), ThumbState::Pending, "Q isn't P's");
        let batches = client.take_batch(20);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].keys, [p.clone(), q.clone()]);
        let changed = client.on_answer(
            batches[0].serial,
            &answer(vec![
                view("p/p.png", 256, "ready", Some(SHA_B), Some(bb)),
                view("q/q.png", 256, "pending", Some(SHA_A), None),
            ]),
            30,
        );
        assert_eq!(changed, std::slice::from_ref(&p));
        let (p_shows, q_shows) = (
            ThumbState::Ready {
                url: file_url(bb),
                px: 256,
            },
            ThumbState::Ready {
                url: file_url(aa),
                px: 256,
            },
        );
        assert_eq!(client.want(p.clone()), p_shows);
        assert_eq!(client.want(q.clone()), ThumbState::Pending);
        let changed = client.on_event(&ready_event(SHA_A, 256, aa));
        assert_eq!(changed, std::slice::from_ref(&q));
        assert_eq!(client.want(q), q_shows);
        assert_eq!(client.want(p), p_shows);
    }

    #[test] // spec: APP-038
    fn a_mismatch_event_does_not_touch_other_hashes() {
        let mut client = ThumbClient::new();
        let (a, c) = (tier("p/a.png", 256), tier("p/c.png", 256));
        waiting_under(&mut client, std::slice::from_ref(&a), SHA_A, 10);
        waiting_under(&mut client, std::slice::from_ref(&c), SHA_C, 10);
        let event = mismatch_event(SHA_B, 256, "C:/cache/thumbs/bb.png", SHA_A);
        assert!(client.on_event(&event).is_empty());
        let batches = client.take_batch(20);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].keys, std::slice::from_ref(&a));
        // `c` still waits under its own hash, with its own deadline.
        assert_eq!(client.next_deadline(), Some(10 + FALLBACK_MS));
        let changed = client.on_event(&ready_event(SHA_C, 256, "C:/cache/thumbs/cc.png"));
        assert_eq!(changed, [c]);
    }

    #[test] // spec: APP-038
    fn a_key_showing_its_fallback_icon_is_asked_again_once_and_keeps_its_icon() {
        let mut client = ThumbClient::new();
        let key = tier("p/a.png", 256);
        waiting_under(&mut client, std::slice::from_ref(&key), SHA_A, 0);
        assert_eq!(client.tick(FALLBACK_MS), std::slice::from_ref(&key));
        let icon = ThumbState::Icon {
            media_kind: "image".into(),
        };
        let event = mismatch_event(SHA_B, 256, "C:/cache/thumbs/bb.png", SHA_A);
        assert!(client.on_event(&event).is_empty(), "its icon stays");
        assert_eq!(client.want(key.clone()), icon);
        let batches = client.take_batch(FALLBACK_MS + 1);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].keys, std::slice::from_ref(&key));
        // It doesn't fall back twice.
        assert_eq!(client.next_deadline(), None);
        assert!(client.tick(u64::MAX).is_empty());
        assert_eq!(client.want(key.clone()), icon);
        let changed = client.on_answer(
            batches[0].serial,
            &answer(vec![view(
                "p/a.png",
                256,
                "ready",
                Some(SHA_B),
                Some("C:/cache/thumbs/bb.png"),
            )]),
            FALLBACK_MS + 2,
        );
        assert_eq!(changed, std::slice::from_ref(&key));
        assert!(matches!(client.want(key), ThumbState::Ready { .. }));
    }

    #[test] // spec: APP-038
    fn an_event_without_expected_sha256_is_handled_as_before() {
        // No field (or not a string): nothing is asked again, and the key waiting under the
        // event's hash is settled.
        let mut client = ThumbClient::new();
        let (a, b) = (tier("p/a.png", 256), tier("p/b.png", 256));
        waiting_under(&mut client, std::slice::from_ref(&a), SHA_A, 10);
        waiting_under(&mut client, std::slice::from_ref(&b), SHA_B, 10);
        let mut event = ready_event(SHA_B, 256, "C:/cache/thumbs/bb.png");
        event["expected_sha256"] = Value::Null;
        assert_eq!(client.on_event(&event), std::slice::from_ref(&b));
        assert!(!client.has_queued());
        assert!(client.take_batch(20).is_empty());
        assert_eq!(
            client.on_event(&ready_event(SHA_A, 256, "C:/cache/thumbs/aa.png")),
            [a]
        );
    }

    /// Sends what is queued and answers it `pending` under A, then tells the client
    /// `(B, expected A)`, again and again from `now_ms`; returns how many times `key` was sent
    /// and the time of the last answer. Each batch must hold `key` alone.
    fn mismatch_cycles(client: &mut ThumbClient, key: &ThumbKey, mut now_ms: u64) -> (usize, u64) {
        let px = key.size.px();
        let event = mismatch_event(SHA_B, px, "C:/cache/thumbs/bb.png", SHA_A);
        let mut sends = 0;
        loop {
            let batches = client.take_batch(now_ms);
            if batches.is_empty() {
                return (sends, now_ms);
            }
            assert_eq!(batches.len(), 1);
            assert_eq!(batches[0].keys, std::slice::from_ref(key));
            sends += 1;
            assert!(sends <= 10, "asked again without end");
            now_ms += 10;
            let pending = answer(vec![view(&key.path, px, "pending", Some(SHA_A), None)]);
            assert!(
                client
                    .on_answer(batches[0].serial, &pending, now_ms)
                    .is_empty()
            );
            assert!(client.on_event(&event).is_empty());
        }
    }

    #[test] // spec: APP-038
    fn asking_again_is_capped_in_one_wait() {
        // The service keeps answering `pending` under the old hash, and its job keeps naming
        // that hash as expected (its index never learns the new one).
        let mut client = ThumbClient::new();
        let key = tier("p/a.png", 256);
        client.want(key.clone());
        let (sends, now) = mismatch_cycles(&mut client, &key, 0);
        assert_eq!(sends, 1 + ASK_AGAIN_MAX);
        // At the cap it waits under its hash, with its deadline.
        assert_eq!(client.want(key.clone()), ThumbState::Pending);
        assert_eq!(client.next_deadline(), Some(now + FALLBACK_MS));
        assert_eq!(client.tick(now + FALLBACK_MS), std::slice::from_ref(&key));
        assert!(matches!(client.want(key.clone()), ThumbState::Icon { .. }));
        assert!(client.take_batch(now + FALLBACK_MS).is_empty());
        let changed = client.on_event(&ready_event(SHA_A, 256, "C:/cache/thumbs/aa.png"));
        assert_eq!(changed, std::slice::from_ref(&key));
        assert_eq!(
            client.want(key),
            ThumbState::Ready {
                url: "file:///C:/cache/thumbs/aa.png".into(),
                px: 256
            }
        );
    }

    #[test] // spec: APP-038
    fn the_ask_again_count_starts_again_after_a_release_and_after_a_resync() {
        let mut client = ThumbClient::new();
        let key = tier("p/a.png", 256);
        client.want(key.clone());
        assert_eq!(mismatch_cycles(&mut client, &key, 0).0, 1 + ASK_AGAIN_MAX);
        // Settled, released and wanted anew: a new wait.
        client.on_event(&ready_event(SHA_A, 256, "C:/cache/thumbs/aa.png"));
        assert!(matches!(client.want(key.clone()), ThumbState::Ready { .. }));
        client.forget("p/a.png");
        assert_eq!(client.want(key.clone()), ThumbState::Pending);
        assert_eq!(mismatch_cycles(&mut client, &key, 100).0, 1 + ASK_AGAIN_MAX);
        // At the cap again, a resync asks again, and the count starts again too.
        client.on_resync();
        assert_eq!(mismatch_cycles(&mut client, &key, 200).0, 1 + ASK_AGAIN_MAX);
    }

    #[test] // spec: APP-038
    fn two_sizes_of_one_path_have_their_own_ask_again_count() {
        let mut client = ThumbClient::new();
        let (small, big) = (tier("p/a.png", 96), tier("p/a.png", 256));
        let event = mismatch_event(SHA_B, 256, "C:/cache/thumbs/bb.png", SHA_A);
        let pending =
            |path: &str, px: u32| answer(vec![view(path, px, "pending", Some(SHA_A), None)]);
        // The small one is asked again twice before the big one is wanted.
        client.want(small.clone());
        for _ in 0..2 {
            let s = client.take_batch(0)[0].serial;
            client.on_answer(s, &pending("p/a.png", 96), 1);
            assert!(client.on_event(&event).is_empty());
        }
        let s = client.take_batch(0)[0].serial;
        client.on_answer(s, &pending("p/a.png", 96), 1);
        client.want(big.clone());
        let s = client.take_batch(0)[0].serial;
        client.on_answer(s, &pending("p/a.png", 256), 1);
        // Both wait under A: the small one is asked a third time, the big one a first.
        assert!(client.on_event(&event).is_empty());
        let batches = client.take_batch(2);
        let mut sent: Vec<ThumbKey> = batches.iter().flat_map(|b| b.keys.clone()).collect();
        sent.sort();
        assert_eq!(sent, [small.clone(), big.clone()]);
        for batch in &batches {
            let px = batch.keys[0].size.px();
            client.on_answer(batch.serial, &pending("p/a.png", px), 3);
        }
        // The small one is at its cap; the big one is asked again.
        assert!(client.on_event(&event).is_empty());
        let batches = client.take_batch(4);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].keys, [big]);
        assert_eq!(client.want(small), ThumbState::Pending);
    }

    #[test] // spec: APP-038
    fn a_mismatch_event_heard_before_the_pending_answer_asks_again() {
        let (aa, bb) = ("C:/cache/thumbs/aa.png", "C:/cache/thumbs/bb.png");
        let key = tier("p/a.png", 256);
        let pending = |sha: &str| answer(vec![view("p/a.png", 256, "pending", Some(sha), None)]);

        // Alone: the key is queued again at once, with no wait under A.
        let mut client = ThumbClient::new();
        let s = asked(&mut client, std::slice::from_ref(&key));
        assert!(
            client
                .on_event(&mismatch_event(SHA_B, 256, bb, SHA_A))
                .is_empty()
        );
        assert!(client.on_answer(s, &pending(SHA_A), 10).is_empty());
        assert_eq!(client.want(key.clone()), ThumbState::Pending);
        assert_eq!(client.next_deadline(), None, "no deadline until it is sent");
        assert!(client.on_event(&ready_event(SHA_A, 256, aa)).is_empty());
        let batches = client.take_batch(20);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].keys, std::slice::from_ref(&key));
        // Nothing was out when it was queued, so B's event wasn't held: B's next event settles it.
        assert!(
            client
                .on_answer(batches[0].serial, &pending(SHA_B), 30)
                .is_empty()
        );
        assert_eq!(
            client.on_event(&ready_event(SHA_B, 256, bb)),
            std::slice::from_ref(&key)
        );

        // With another key still out, B's event is still held: the next answer is settled by it.
        let mut client = ThumbClient::new();
        let other = tier("p/other.png", 256);
        asked(&mut client, std::slice::from_ref(&other));
        let s = asked(&mut client, std::slice::from_ref(&key));
        assert!(
            client
                .on_event(&mismatch_event(SHA_B, 256, bb, SHA_A))
                .is_empty()
        );
        assert!(client.on_answer(s, &pending(SHA_A), 10).is_empty());
        let batches = client.take_batch(20);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].keys, std::slice::from_ref(&key));
        assert_eq!(
            client.on_answer(batches[0].serial, &pending(SHA_B), 30),
            std::slice::from_ref(&key)
        );
        assert_eq!(
            client.want(key),
            ThumbState::Ready {
                url: file_url(bb),
                px: 256
            }
        );
    }

    #[test] // spec: APP-038
    fn a_mark_heard_before_the_answers_asks_again_at_every_size() {
        let mut client = ThumbClient::new();
        let (small, big) = (tier("p/a.png", 96), tier("p/a.png", 256));
        client.want(small.clone());
        client.want(big.clone());
        let batches = client.take_batch(0);
        assert_eq!(batches.len(), 2);
        // A `ready` event of one size, heard while both are out.
        let event = mismatch_event(SHA_B, 256, "C:/cache/thumbs/bb.png", SHA_A);
        assert!(client.on_event(&event).is_empty());
        for batch in &batches {
            let px = batch.keys[0].size.px();
            let pending = answer(vec![view("p/a.png", px, "pending", Some(SHA_A), None)]);
            assert!(client.on_answer(batch.serial, &pending, 10).is_empty());
        }
        let mut sent: Vec<ThumbKey> = client
            .take_batch(20)
            .into_iter()
            .flat_map(|b| b.keys)
            .collect();
        sent.sort();
        assert_eq!(sent, [small, big]);
    }

    #[test] // spec: APP-038
    fn the_ask_again_mark_is_forgotten_once_no_key_is_out() {
        let mut client = ThumbClient::new();
        let (first, later) = (tier("p/a.png", 256), tier("q/a copy.png", 256));
        let s = asked(&mut client, std::slice::from_ref(&first));
        client.on_event(&mismatch_event(SHA_B, 256, "C:/cache/thumbs/bb.png", SHA_A));
        let ready = view(
            "p/a.png",
            256,
            "ready",
            Some(SHA_B),
            Some("C:/cache/thumbs/bb.png"),
        );
        assert_eq!(client.on_answer(s, &answer(vec![ready]), 10), [first]);
        // Nothing is out now: a later `pending` answer under A waits under A.
        let s = asked(&mut client, std::slice::from_ref(&later));
        let pending = answer(vec![view(
            "q/a copy.png",
            256,
            "pending",
            Some(SHA_A),
            None,
        )]);
        assert!(client.on_answer(s, &pending, 20).is_empty());
        assert!(client.take_batch(30).is_empty());
        assert_eq!(
            client.on_event(&ready_event(SHA_A, 256, "C:/cache/thumbs/aa.png")),
            [later]
        );
    }

    #[test] // spec: APP-038
    fn asking_again_through_marks_alone_is_capped() {
        // Each mismatch event is heard while the key is out, before its `pending` answer.
        let mut client = ThumbClient::new();
        let key = tier("p/a.png", 256);
        let event = mismatch_event(SHA_B, 256, "C:/cache/thumbs/bb.png", SHA_A);
        let pending = answer(vec![view("p/a.png", 256, "pending", Some(SHA_A), None)]);
        client.want(key.clone());
        let mut sends = 0;
        loop {
            let batches = client.take_batch(sends * 10);
            if batches.is_empty() {
                break;
            }
            sends += 1;
            assert!(sends <= 10, "asked again without end");
            assert!(client.on_event(&event).is_empty());
            assert!(
                client
                    .on_answer(batches[0].serial, &pending, sends * 10 + 5)
                    .is_empty()
            );
        }
        assert_eq!(usize::try_from(sends).unwrap(), 1 + ASK_AGAIN_MAX);
        // At the cap it waits under A, and A's event settles it.
        assert_eq!(
            client.on_event(&ready_event(SHA_A, 256, "C:/cache/thumbs/aa.png")),
            [key]
        );
    }

    #[test] // spec: APP-038
    fn an_early_event_of_its_own_hash_outranks_a_mark() {
        // A's own picture was announced too while the key was out: the `pending` A answer is
        // settled by it, as an early event always settles.
        let mut client = ThumbClient::new();
        let key = tier("p/a.png", 256);
        let s = asked(&mut client, std::slice::from_ref(&key));
        client.on_event(&mismatch_event(SHA_B, 256, "C:/cache/thumbs/bb.png", SHA_A));
        client.on_event(&ready_event(SHA_A, 256, "C:/cache/thumbs/aa.png"));
        let pending = answer(vec![view("p/a.png", 256, "pending", Some(SHA_A), None)]);
        assert_eq!(
            client.on_answer(s, &pending, 10),
            std::slice::from_ref(&key)
        );
        assert!(client.take_batch(20).is_empty());
        assert_eq!(
            client.want(key),
            ThumbState::Ready {
                url: "file:///C:/cache/thumbs/aa.png".into(),
                px: 256
            }
        );
    }

    #[test] // spec: APP-038
    fn a_mark_applies_only_to_keys_out_when_it_was_heard() {
        // Review M-1: another key stays out throughout, so the mark is held. K is asked again
        // by the first job's event; its next request joins the next job, which hasn't ended,
        // and is answered `pending` A again: that answer waits for the next job's event
        // instead of spending K's asks.
        let bb = "C:/cache/thumbs/bb.png";
        let mut client = ThumbClient::new();
        let (other, key) = (tier("p/other.png", 256), tier("p/a.png", 256));
        asked(&mut client, std::slice::from_ref(&other));
        let pending = |sha: &str| answer(vec![view("p/a.png", 256, "pending", Some(sha), None)]);
        let s = asked(&mut client, std::slice::from_ref(&key));
        assert!(client.on_answer(s, &pending(SHA_A), 10).is_empty());
        // The first job's event: K, waiting, is asked again, and a mark for A is held.
        assert!(
            client
                .on_event(&mismatch_event(SHA_B, 256, bb, SHA_A))
                .is_empty()
        );
        let batches = client.take_batch(20);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].keys, std::slice::from_ref(&key));
        // Its batch is newer than the mark: the `pending` A answer waits under A.
        assert!(
            client
                .on_answer(batches[0].serial, &pending(SHA_A), 30)
                .is_empty()
        );
        assert!(
            client.take_batch(40).is_empty(),
            "not queued by the old mark"
        );
        assert_eq!(client.entries[&key].asked_again, 1);
        // The next job's event asks it again (its second ask), and B's event, held while the
        // other key is out, settles its next answer.
        assert!(
            client
                .on_event(&mismatch_event(SHA_B, 256, bb, SHA_A))
                .is_empty()
        );
        let batches = client.take_batch(50);
        assert_eq!(batches[0].keys, std::slice::from_ref(&key));
        assert_eq!(client.entries[&key].asked_again, 2);
        assert_eq!(
            client.on_answer(batches[0].serial, &pending(SHA_B), 60),
            std::slice::from_ref(&key)
        );
        assert_eq!(
            client.want(key),
            ThumbState::Ready {
                url: file_url(bb),
                px: 256
            }
        );
        // The other key was never asked again: it is still out.
        assert_eq!(client.want(other), ThumbState::Pending);
    }

    #[test] // spec: APP-038
    fn a_path_wanted_after_a_mark_is_sent_once_and_waits() {
        // A path that truly still holds the old content, wanted after the mark was heard.
        let mut client = ThumbClient::new();
        let (other, later) = (tier("p/other.png", 256), tier("q/old.png", 256));
        asked(&mut client, std::slice::from_ref(&other));
        client.on_event(&mismatch_event(SHA_B, 256, "C:/cache/thumbs/bb.png", SHA_A));
        let s = asked(&mut client, std::slice::from_ref(&later));
        let pending = answer(vec![view("q/old.png", 256, "pending", Some(SHA_A), None)]);
        assert!(client.on_answer(s, &pending, 10).is_empty());
        assert!(client.take_batch(20).is_empty(), "sent once");
        assert_eq!(
            client.on_event(&ready_event(SHA_A, 256, "C:/cache/thumbs/aa.png")),
            [later]
        );
    }

    #[test] // spec: APP-038
    fn a_mark_is_dropped_with_the_oldest_early_events() {
        // Marks share EARLY_MAX with the early events: a mark followed by EARLY_MAX events is
        // trimmed, so a `pending` answer under its hash waits.
        let mut client = ThumbClient::new();
        let key = tier("p/a.png", 256);
        let s = asked(&mut client, std::slice::from_ref(&key));
        client.on_event(&mismatch_event(SHA_B, 256, "C:/cache/thumbs/bb.png", SHA_A));
        for i in 0..EARLY_MAX {
            let sha = format!("{i:064x}");
            client.on_event(&ready_event(&sha, 256, &format!("C:/cache/{i}.png")));
        }
        let pending = answer(vec![view("p/a.png", 256, "pending", Some(SHA_A), None)]);
        assert!(client.on_answer(s, &pending, 10).is_empty());
        assert!(client.take_batch(20).is_empty(), "the mark was dropped");
        assert_eq!(
            client.on_event(&ready_event(SHA_A, 256, "C:/cache/thumbs/aa.png")),
            [key]
        );
    }

    #[test] // spec: APP-038
    fn a_ready_event_after_the_fallback_ends_ready_and_notifies() {
        // H-1: the core's queue of jobs is long, and the render ends after the fallback.
        let shared = Mutex::new(ThumbClient::new());
        let heard = heard_by(&shared);
        let key = tier("p/a.png", 256);
        {
            let mut client = lock(&shared);
            let s = asked(&mut client, std::slice::from_ref(&key));
            client.on_answer(
                s,
                &answer(vec![view("p/a.png", 256, "pending", Some(SHA_A), None)]),
                0,
            );
            assert_eq!(client.tick(FALLBACK_MS), std::slice::from_ref(&key));
            assert!(matches!(client.want(key.clone()), ThumbState::Icon { .. }));
        }
        let changed = lock(&shared).on_event(&ready_event(SHA_A, 256, "C:/cache/thumbs/aa.png"));
        assert_eq!(changed, std::slice::from_ref(&key));
        notify(&shared, &changed);
        assert_eq!(*heard.lock().unwrap(), std::slice::from_ref(&key));
        assert!(matches!(
            lock(&shared).want(key),
            ThumbState::Ready { px: 256, .. }
        ));
    }

    #[test] // spec: APP-038
    fn a_late_answer_after_the_fallback_still_answers() {
        let mut client = ThumbClient::new();
        let key = tier("p/a.png", 256);
        let s = asked(&mut client, std::slice::from_ref(&key));
        assert_eq!(client.tick(FALLBACK_MS), std::slice::from_ref(&key));
        let changed = client.on_answer(
            s,
            &answer(vec![view(
                "p/a.png",
                256,
                "ready",
                Some(SHA_A),
                Some("C:/cache/thumbs/aa.png"),
            )]),
            FALLBACK_MS + 1,
        );
        assert_eq!(changed, std::slice::from_ref(&key));
        assert!(matches!(client.want(key), ThumbState::Ready { .. }));
    }

    #[test] // spec: APP-038
    fn a_resync_after_the_fallback_asks_again() {
        let mut client = ThumbClient::new();
        let (waited, unanswered) = (tier("p/a.png", 256), tier("p/b.png", 256));
        let s = asked(&mut client, &[waited.clone(), unanswered.clone()]);
        client.on_answer(
            s,
            &answer(vec![view("p/a.png", 256, "pending", Some(SHA_A), None)]),
            0,
        );
        assert_eq!(client.tick(FALLBACK_MS).len(), 2);
        client.on_resync();
        let batches = client.take_batch(FALLBACK_MS + 1);
        assert_eq!(batches.len(), 1);
        let mut again = batches[0].keys.clone();
        again.sort();
        assert_eq!(again, [waited.clone(), unanswered.clone()]);
        // Asked again, it keeps its icon, and doesn't fall back twice.
        assert!(matches!(
            client.want(waited.clone()),
            ThumbState::Icon { .. }
        ));
        assert_eq!(client.next_deadline(), None);
        let changed = client.on_answer(
            batches[0].serial,
            &answer(vec![view(
                "p/a.png",
                256,
                "ready",
                Some(SHA_A),
                Some("C:/cache/thumbs/aa.png"),
            )]),
            FALLBACK_MS + 3,
        );
        assert_eq!(changed, [waited]);
    }

    #[test] // spec: APP-038
    fn a_key_queued_for_20_s_without_a_connection_stays_pending() {
        let mut client = ThumbClient::new();
        let key = tier("p/a.png", 256);
        assert_eq!(client.want(key.clone()), ThumbState::Pending);
        // Nothing is sent while the connection is down.
        assert!(client.tick(20_000).is_empty());
        assert_eq!(client.next_deadline(), None);
        assert_eq!(client.want(key.clone()), ThumbState::Pending);
        // Back: it is sent.
        let batches = client.take_batch(20_000);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].keys, [key]);
    }

    #[test] // spec: APP-038
    fn the_fallback_counts_from_the_send() {
        let mut client = ThumbClient::new();
        let key = tier("p/a.png", 256);
        client.want(key.clone());
        client.take_batch(20_000);
        assert_eq!(client.next_deadline(), Some(20_000 + FALLBACK_MS));
        assert!(client.tick(20_000 + FALLBACK_MS - 1).is_empty());
        assert_eq!(client.tick(20_000 + FALLBACK_MS), [key]);
    }

    #[test] // spec: APP-038
    fn a_path_the_core_refuses_is_never_sent() {
        // The core refuses a whole request if one path fails `check_rel_path` (M-1).
        let mut client = ThumbClient::new();
        let (good, other) = (tier("p/a.png", 256), tier("p/b.png", 256));
        let long = format!("p/{}.png", "a".repeat(200));
        let refused = [
            long.as_str(),
            "p/CON.png",
            "p/../b.png",
            "p/a?.png",
            "/p/a.png",
            r"p\a.png",
            "",
        ];
        client.want(good.clone());
        for path in refused {
            let key = tier(path, 256);
            assert!(
                matches!(client.want(key.clone()), ThumbState::Icon { .. }),
                "{path:?}"
            );
            assert!(matches!(client.want(key), ThumbState::Icon { .. }));
        }
        client.want(other.clone());
        let batches = client.take_batch(0);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].keys, [good, other]);
        assert_eq!(
            batches[0].params["items"],
            json!([{"path": "p/a.png"}, {"path": "p/b.png"}])
        );
    }

    #[test] // spec: APP-038
    fn a_failed_batch_shows_the_icon_until_asked_again() {
        let mut client = ThumbClient::new();
        let (a, b) = (tier("p/a.png", 256), tier("p/b.png", 256));
        let s = asked(&mut client, &[a.clone(), b.clone()]);
        assert!(client.on_failed(s + 1).is_empty(), "another batch");
        let mut changed = client.on_failed(s);
        changed.sort();
        assert_eq!(changed, [a.clone(), b.clone()]);
        assert!(matches!(client.want(a.clone()), ThumbState::Icon { .. }));
        // Not asked again in a loop, and no fallback left to run.
        assert!(client.take_batch(2).is_empty());
        assert_eq!(client.next_deadline(), None);
        // A resync or a new connection asks again.
        client.on_resync();
        let batches = client.take_batch(3);
        assert_eq!(batches.len(), 1);
        let changed = client.on_answer(
            batches[0].serial,
            &answer(vec![view(
                "p/a.png",
                256,
                "ready",
                Some(SHA_A),
                Some("C:/cache/thumbs/aa.png"),
            )]),
            4,
        );
        assert_eq!(changed, [a]);
    }

    #[test] // spec: APP-038
    fn forget_asks_again_for_every_size_of_its_path() {
        // M-2: the file was rewritten in place.
        let shared = Mutex::new(ThumbClient::new());
        let heard = heard_by(&shared);
        let (small, big, other) = (
            tier("p/a.png", 96),
            tier("p/a.png", 256),
            tier("p/b.png", 256),
        );
        let mut client = lock(&shared);
        client.want(small.clone());
        client.want(big.clone());
        client.want(other.clone());
        let batches = client.take_batch(0);
        for batch in &batches {
            let px = batch.keys[0].size.px();
            let views = batch
                .keys
                .iter()
                .map(|k| view(&k.path, px, "ready", Some(SHA_A), Some("C:/cache/old.png")))
                .collect();
            client.on_answer(batch.serial, &answer(views), 1);
        }
        let mut forgotten = client.forget("p/a.png");
        forgotten.sort();
        assert_eq!(forgotten, [small.clone(), big.clone()]);
        drop(client);
        notify(&shared, &forgotten);
        assert_eq!(
            heard.lock().unwrap().len(),
            2,
            "every forgotten key is told"
        );

        let mut client = lock(&shared);
        assert_eq!(client.want(big.clone()), ThumbState::Pending);
        assert!(matches!(client.want(other), ThumbState::Ready { .. }));
        let batches = client.take_batch(3);
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].keys, [big]);
    }

    #[test] // spec: APP-038
    fn a_late_answer_for_a_forgotten_key_changes_nothing() {
        let mut client = ThumbClient::new();
        let (a, b) = (tier("p/a.png", 256), tier("p/b.png", 256));
        let old = asked(&mut client, &[a.clone(), b.clone()]);
        client.on_answer(
            old,
            &answer(vec![view("p/b.png", 256, "pending", Some(SHA_B), None)]),
            1,
        );
        assert_eq!(client.forget("p/a.png"), std::slice::from_ref(&a));
        assert_eq!(client.forget("p/b.png"), std::slice::from_ref(&b));
        client.want(a.clone());
        let fresh = client.take_batch(2)[0].serial;
        // The old batch's answer is of the old bytes: it changes nothing.
        let stale = answer(vec![view(
            "p/a.png",
            256,
            "ready",
            Some(SHA_A),
            Some("C:/cache/old.png"),
        )]);
        assert!(client.on_answer(old, &stale, 3).is_empty());
        assert_eq!(client.want(a.clone()), ThumbState::Pending);
        // Nor does the event the forgotten waiting key waited for.
        assert!(
            client
                .on_event(&ready_event(SHA_B, 256, "C:/cache/old-b.png"))
                .is_empty()
        );
        let changed = client.on_answer(
            fresh,
            &answer(vec![view(
                "p/a.png",
                256,
                "ready",
                Some(SHA_B),
                Some("C:/cache/new.png"),
            )]),
            4,
        );
        assert_eq!(changed, std::slice::from_ref(&a));
        assert_eq!(
            client.want(a),
            ThumbState::Ready {
                url: "file:///C:/cache/new.png".into(),
                px: 256
            }
        );
    }

    #[test] // spec: APP-038
    fn a_pending_answer_tells_nobody_and_its_event_tells_each_key() {
        let shared = Mutex::new(ThumbClient::new());
        let heard: Arc<Mutex<Vec<Vec<ThumbKey>>>> = Arc::default();
        let sink = heard.clone();
        lock(&shared).listen(Box::new(move |keys: &[ThumbKey]| {
            sink.lock().unwrap().push(keys.to_vec());
        }));
        let (a, b) = (tier("p/a.png", 256), tier("q/b.png", 256));
        let s = asked(&mut lock(&shared), &[a.clone(), b.clone()]);
        // A second item of one path in one answer (a duplicated request) finds its key no
        // longer asked, so it waits once.
        let changed = lock(&shared).on_answer(
            s,
            &answer(vec![
                view("p/a.png", 256, "pending", Some(SHA_A), None),
                view("q/b.png", 256, "pending", Some(SHA_A), None),
                view("p/a.png", 256, "pending", Some(SHA_A), None),
            ]),
            10,
        );
        notify(&shared, &changed);
        assert!(
            heard.lock().unwrap().is_empty(),
            "nothing changed, nothing told"
        );
        let event = json!({"kind": "ready", "sha256": SHA_A, "renderer": "image@1", "px": 256,
                           "file": "C:/cache/thumbs/aa.png"});
        let changed = lock(&shared).on_event(&event);
        notify(&shared, &changed);
        assert_eq!(*heard.lock().unwrap(), [vec![a, b]]);
    }

    #[test] // spec: APP-038
    fn a_listener_may_call_the_client_from_its_callback() {
        let shared = Arc::new(Mutex::new(ThumbClient::new()));
        let again: Arc<Mutex<Vec<ThumbState>>> = Arc::default();
        let (client, sink) = (shared.clone(), again.clone());
        lock(&shared).listen(Box::new(move |keys: &[ThumbKey]| {
            for key in keys {
                // The mutex is free: this would deadlock if it were held.
                let state = lock(&client).want(key.clone());
                sink.lock().unwrap().push(state);
            }
        }));
        let key = tier("p/a.png", 256);
        let s = asked(&mut lock(&shared), std::slice::from_ref(&key));
        let changed = lock(&shared).on_answer(
            s,
            &answer(vec![view("p/a.png", 256, "icon", Some(SHA_A), None)]),
            10,
        );
        notify(&shared, &changed);
        assert_eq!(
            *again.lock().unwrap(),
            [ThumbState::Icon {
                media_kind: "image".into()
            }]
        );
    }

    #[test] // spec: APP-038
    fn a_listener_unlistened_during_a_notification_is_not_called() {
        let shared = Arc::new(Mutex::new(ThumbClient::new()));
        let calls: Arc<Mutex<Vec<&'static str>>> = Arc::default();
        let second: Arc<Mutex<Option<ListenerId>>> = Arc::default();
        let (client, sink, victim) = (shared.clone(), calls.clone(), second.clone());
        lock(&shared).listen(Box::new(move |_: &[ThumbKey]| {
            sink.lock().unwrap().push("first");
            // A model destroyed while the notification is on its way.
            if let Some(id) = victim.lock().unwrap().take() {
                lock(&client).unlisten(id);
            }
        }));
        let sink = calls.clone();
        let id = lock(&shared).listen(Box::new(move |_: &[ThumbKey]| {
            sink.lock().unwrap().push("second");
        }));
        *second.lock().unwrap() = Some(id);
        notify(&shared, &[tier("p/a.png", 256)]);
        notify(&shared, &[tier("p/a.png", 256)]);
        assert_eq!(*calls.lock().unwrap(), ["first", "first"]);
    }

    #[test] // spec: APP-038
    fn reset_forgets_everything() {
        let shared = Mutex::new(ThumbClient::new());
        let heard: Arc<Mutex<Vec<ThumbKey>>> = Arc::default();
        let sink = heard.clone();
        lock(&shared).listen(Box::new(move |keys: &[ThumbKey]| {
            sink.lock().unwrap().extend_from_slice(keys);
        }));
        let (ready, waiting, out, queued) = (
            tier("p/a.png", 256),
            tier("p/b.png", 256),
            tier("p/c.png", 256),
            tier("p/d.png", 256),
        );
        let old;
        {
            let mut client = lock(&shared);
            let s = asked(&mut client, &[ready.clone(), waiting.clone()]);
            client.on_answer(
                s,
                &answer(vec![
                    view(
                        "p/a.png",
                        256,
                        "ready",
                        Some(SHA_A),
                        Some("C:/cache/thumbs/aa.png"),
                    ),
                    view("p/b.png", 256, "pending", Some(SHA_B), None),
                ]),
                10,
            );
            client.want(out.clone());
            let batches = client.take_batch(0);
            assert_eq!(batches.len(), 1, "a batch is out");
            old = batches[0].serial;
            client.want(queued.clone());
        }
        let mut forgotten = lock(&shared).reset();
        forgotten.sort_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(
            forgotten,
            [ready.clone(), waiting.clone(), out.clone(), queued]
        );
        let mut client = lock(&shared);
        assert!(!client.has_queued());
        assert!(client.take_batch(0).is_empty());
        assert_eq!(client.next_deadline(), None);
        assert!(client.tick(u64::MAX).is_empty());
        // The late answer of the batch that was out, and the event of the old pending key,
        // change nothing.
        let late = answer(vec![view(
            "p/c.png",
            256,
            "ready",
            Some(SHA_A),
            Some("C:/old/aa.png"),
        )]);
        assert!(client.on_answer(old, &late, 40).is_empty());
        let event = json!({"kind": "ready", "sha256": SHA_B, "renderer": "image@1", "px": 256,
                           "file": "C:/old/bb.png"});
        assert!(client.on_event(&event).is_empty());
        // Wanted again, a key is queued anew, and the old batch's late answer still changes
        // nothing, before it is asked again and after: it answers another batch.
        assert_eq!(client.want(out.clone()), ThumbState::Pending);
        assert!(client.on_answer(old, &late, 60).is_empty());
        let batches = client.take_batch(60);
        assert_eq!(batches.len(), 1);
        assert!(client.on_answer(old, &late, 65).is_empty());
        // The listeners stay.
        let changed = client.on_answer(
            batches[0].serial,
            &answer(vec![view("p/c.png", 256, "icon", Some(SHA_A), None)]),
            70,
        );
        drop(client);
        notify(&shared, &changed);
        assert_eq!(*heard.lock().unwrap(), [out]);
    }

    #[test] // spec: APP-038
    fn two_sizes_of_one_path_are_two_keys() {
        let mut client = ThumbClient::new();
        let (small, big) = (tier("p/a.png", 96), tier("p/a.png", 512));
        client.want(small.clone());
        client.want(big.clone());
        let batches = client.take_batch(0);
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].params["tier"], json!(96));
        assert_eq!(batches[1].params["tier"], json!(512));
        let changed = client.on_answer(
            batches[1].serial,
            &answer(vec![view(
                "p/a.png",
                512,
                "ready",
                Some(SHA_A),
                Some("C:/cache/aa-512.png"),
            )]),
            10,
        );
        assert_eq!(changed, std::slice::from_ref(&big));
        assert_eq!(client.want(small), ThumbState::Pending);
        assert!(matches!(
            client.want(big),
            ThumbState::Ready { px: 512, .. }
        ));
    }

    #[test] // spec: APP-038
    fn tiers_and_large_sizes_map_to_request_arguments() {
        for t in TIERS {
            for scale_pct in [100, 125, 150, 200, 400] {
                let size = ThumbSize::Tier { tier: t, scale_pct };
                let args = size.request_args().expect("a tier at a scale");
                assert_eq!(args["tier"], json!(t));
                assert_eq!(args["scale"], json!(f64::from(scale_pct) / 100.0));
                assert!(args.get("large_px").is_none());
            }
        }
        assert_eq!(
            ThumbSize::Tier {
                tier: 384,
                scale_pct: 200
            }
            .px(),
            768
        );
        assert_eq!(
            ThumbSize::Tier {
                tier: 96,
                scale_pct: 125
            }
            .px(),
            120
        );
        assert_eq!(
            ThumbSize::Tier {
                tier: 160,
                scale_pct: 175
            }
            .px(),
            280
        );
        assert_eq!(
            ThumbSize::Tier {
                tier: 512,
                scale_pct: 400
            }
            .px(),
            2048
        );
        for px in LARGE_PX {
            let size = ThumbSize::Large(px);
            assert_eq!(size.request_args(), Some(json!({"large_px": px})));
            assert_eq!(size.px(), px);
        }
        let refused = [
            ThumbSize::Tier {
                tier: 100,
                scale_pct: 100,
            },
            ThumbSize::Tier {
                tier: 768,
                scale_pct: 100,
            },
            ThumbSize::Tier {
                tier: 256,
                scale_pct: 99,
            },
            ThumbSize::Tier {
                tier: 256,
                scale_pct: 401,
            },
            ThumbSize::Tier {
                tier: 256,
                scale_pct: 0,
            },
            ThumbSize::Large(768),
            ThumbSize::Large(513),
            ThumbSize::Large(512),
            ThumbSize::Large(8192),
        ];
        let mut client = ThumbClient::new();
        for size in refused {
            assert_eq!(size.request_args(), None, "{size:?}");
            let key = ThumbKey {
                path: "p/clip.mp4".into(),
                size,
            };
            assert_eq!(
                client.want(key),
                ThumbState::Icon {
                    media_kind: "video".into()
                },
                "{size:?}"
            );
        }
        assert!(!client.has_queued(), "a refused size asks for nothing");
    }

    #[test] // spec: APP-038
    fn file_urls_are_percent_encoded() {
        assert_eq!(
            file_url(r"C:\LILITH data\thumbs\ab#1%.png"),
            "file:///C:/LILITH%20data/thumbs/ab%231%25.png"
        );
        assert_eq!(
            file_url("C:/données/a.png"),
            "file:///C:/donn%C3%A9es/a.png"
        );
        assert_eq!(file_url(r"\\host\share\a.png"), "file://host/share/a.png");
        assert_eq!(file_url(r"\\?\C:\cache\a.png"), "file:///C:/cache/a.png");
        assert_eq!(file_url("/var/cache/a.png"), "file:///var/cache/a.png");
    }

    fn large(path: &str, px: u32) -> ThumbKey {
        ThumbKey {
            path: path.to_string(),
            size: ThumbSize::Large(px),
        }
    }

    /// `view` with the original's size.
    fn view_of(path: &str, px: u32, sha: &str, file: &str, (w, h): (u32, u32)) -> Value {
        let mut v = view(path, px, "ready", Some(sha), Some(file));
        v["original"] = json!({"w": w, "h": h});
        v
    }

    /// `ready_event` with the original's size.
    fn ready_event_of(sha: &str, px: u32, file: &str, (w, h): (u32, u32)) -> Value {
        let mut e = ready_event(sha, px, file);
        e["original"] = json!({"w": w, "h": h});
        e
    }

    /// Task 32: the original's size an answer or an event names reaches its key; an event held
    /// early keeps it until its `pending` answer matches it.
    #[test] // spec: APP-038
    fn an_answers_and_an_events_original_reach_the_key() {
        let mut client = ThumbClient::new();
        let (a, b, c) = (
            large("p/a.png", 1024),
            large("p/b.png", 1024),
            large("p/c.png", 1024),
        );
        let s = asked(&mut client, &[a.clone(), b.clone(), c.clone()]);
        // c's event comes before its `pending` answer.
        let early = ready_event_of(SHA_B, 1024, "C:/cache/thumbs/c.png", (300, 200));
        assert!(client.on_event(&early).is_empty());
        let changed = client.on_answer(
            s,
            &answer(vec![
                view_of(
                    "p/a.png",
                    1024,
                    SHA_A,
                    "C:/cache/thumbs/a.png",
                    (3000, 1500),
                ),
                view("p/b.png", 1024, "pending", Some(SHA_A), None),
                view("p/c.png", 1024, "pending", Some(SHA_B), None),
            ]),
            0,
        );
        assert_eq!(changed, [a.clone(), c.clone()]);
        assert_eq!(client.original(&a), Some((3000, 1500)), "from the answer");
        assert_eq!(client.original(&c), Some((300, 200)), "held early");
        assert_eq!(client.original(&b), None, "pending");
        let event = ready_event_of(SHA_A, 1024, "C:/cache/thumbs/b.png", (1024, 512));
        assert_eq!(client.on_event(&event), std::slice::from_ref(&b));
        assert_eq!(client.original(&b), Some((1024, 512)), "from the event");
    }

    /// Task 32: `forget` drops a key's original with the key, so the key asked again and answered
    /// without one holds none. (Only a settled key holds an original, and it leaves that state
    /// only through `forget` or `reset`, which remove it: an answer never meets an older size.)
    #[test] // spec: APP-038
    fn forget_drops_the_original_with_the_key() {
        let mut client = ThumbClient::new();
        let a = large("p/a.png", 2048);
        let s = asked(&mut client, std::slice::from_ref(&a));
        let file = "C:/cache/thumbs/a.png";
        client.on_answer(
            s,
            &answer(vec![view_of("p/a.png", 2048, SHA_A, file, (4000, 3000))]),
            0,
        );
        assert_eq!(client.original(&a), Some((4000, 3000)));
        client.forget("p/a.png");
        assert_eq!(client.original(&a), None, "forgotten");
        let s = asked(&mut client, std::slice::from_ref(&a));
        client.on_answer(
            s,
            &answer(vec![view(
                "p/a.png",
                2048,
                "ready",
                Some(SHA_B),
                Some(file),
            )]),
            1,
        );
        assert!(matches!(client.peek(&a), Some(ThumbState::Ready { .. })));
        assert_eq!(client.original(&a), None, "the new answer names none");
    }

    /// Task 32: a key is late while it shows its fallback icon (the fallback, a failed batch) and
    /// nothing settled it; a real `icon` answer, a pending key and a refused path aren't. A late
    /// key settled later stops being late, and its listeners are told.
    #[test] // spec: APP-038
    fn late_is_the_fallback_icon_until_an_answer_settles_it() {
        let mut client = ThumbClient::new();
        let (timed, real, failed) = (
            large("p/t.png", 1024),
            large("p/r.png", 1024),
            large("p/f.png", 1024),
        );
        let s = asked(&mut client, &[timed.clone(), real.clone()]);
        assert!(!client.late(&timed), "pending is not late");
        client.on_answer(
            s,
            &answer(vec![view("p/r.png", 1024, "icon", Some(SHA_B), None)]),
            0,
        );
        assert!(matches!(client.peek(&real), Some(ThumbState::Icon { .. })));
        assert!(!client.late(&real), "a real icon is not late");
        assert_eq!(client.tick(FALLBACK_MS), std::slice::from_ref(&timed));
        assert!(matches!(client.peek(&timed), Some(ThumbState::Icon { .. })));
        assert!(client.late(&timed), "the fallback is late");
        let s = asked(&mut client, std::slice::from_ref(&failed));
        client.on_failed(s);
        assert!(client.late(&failed), "a failed batch is late");
        assert_eq!(
            client.want(large("../out.png", 1024)),
            ThumbState::Icon {
                media_kind: "image".into()
            }
        );
        assert!(!client.late(&large("../out.png", 1024)), "a refused path");

        // Settled late: no longer late, and the listener hears it.
        let client = Mutex::new(client);
        let heard = Arc::new(Mutex::new(Vec::new()));
        let into = heard.clone();
        lock(&client).listen(Box::new(move |keys: &[ThumbKey]| {
            into.lock().unwrap().extend_from_slice(keys);
        }));
        // `timed` was never answered: its batch's answer settles it.
        let changed = lock(&client).on_answer(
            1,
            &answer(vec![view_of(
                "p/t.png",
                1024,
                SHA_A,
                "C:/cache/thumbs/t.png",
                (64, 64),
            )]),
            FALLBACK_MS + 1,
        );
        notify(&client, &changed);
        assert!(!lock(&client).late(&timed), "settled");
        assert_eq!(lock(&client).original(&timed), Some((64, 64)));
        assert_eq!(*heard.lock().unwrap(), [timed]);
    }

    /// Task 32: a look-up of a key not held answers `None` and changes nothing: no entry, no
    /// queued key, no deadline.
    #[test] // spec: APP-038
    fn peek_of_an_unknown_key_changes_nothing() {
        let mut client = ThumbClient::new();
        let known = large("p/k.png", 1024);
        client.want(known.clone());
        let (entries, queued, sizes) =
            (client.entries.len(), client.queue.len(), client.sizes.len());
        assert_eq!(client.peek(&large("p/u.png", 2048)), None);
        assert_eq!(client.peek(&tier("p/u.png", 96)), None);
        assert_eq!(client.entries.len(), entries);
        assert_eq!(client.queue.len(), queued);
        assert_eq!(client.sizes.len(), sizes, "no size is added");
        assert_eq!(client.next_deadline(), None);
        assert_eq!(
            client.take_batch(0).len(),
            1,
            "only the key wanted is asked"
        );
    }

    /// Task 32: a look-up of a ready key answers its state (and its original stays readable);
    /// of a pending key, `Pending`, queueing nothing more.
    #[test] // spec: APP-038
    fn peek_answers_what_the_client_holds() {
        let mut client = ThumbClient::new();
        let (ready, pending) = (large("p/r.png", 1024), large("p/p.png", 1024));
        let s = asked(&mut client, &[ready.clone(), pending.clone()]);
        client.on_answer(
            s,
            &answer(vec![
                view_of("p/r.png", 1024, SHA_A, "C:/cache/thumbs/r.png", (800, 600)),
                view("p/p.png", 1024, "pending", Some(SHA_B), None),
            ]),
            0,
        );
        assert_eq!(
            client.peek(&ready),
            Some(ThumbState::Ready {
                url: "file:///C:/cache/thumbs/r.png".into(),
                px: 1024
            })
        );
        assert_eq!(client.original(&ready), Some((800, 600)));
        assert_eq!(client.peek(&pending), Some(ThumbState::Pending));
        assert!(!client.has_queued(), "a look-up asks nothing");
        assert!(client.take_batch(1).is_empty());
    }

    /// Task 32: the map QML reads has the same seven keys for every state, and `none` for a
    /// look-up of a key not held.
    #[test] // spec: APP-038
    fn the_map_has_seven_keys_in_every_state() {
        let ready = ThumbState::Ready {
            url: "file:///C:/a.png".into(),
            px: 1024,
        };
        assert_eq!(
            state_map("p/a.png", Some(&ready), Some((300, 200)), false),
            json!({"state": "ready", "url": "file:///C:/a.png", "px": 1024, "mediaKind": "image",
                   "originalWidth": 300, "originalHeight": 200, "late": false})
        );
        let icon = ThumbState::Icon {
            media_kind: "video".into(),
        };
        assert_eq!(
            state_map("p/a.png", Some(&icon), None, true),
            json!({"state": "icon", "url": "", "px": 0, "mediaKind": "video",
                   "originalWidth": 0, "originalHeight": 0, "late": true})
        );
        assert_eq!(
            state_map("p/a.png", Some(&ThumbState::Pending), None, false),
            json!({"state": "pending", "url": "", "px": 0, "mediaKind": "image",
                   "originalWidth": 0, "originalHeight": 0, "late": false})
        );
        assert_eq!(
            state_map("p/a.png", None, None, false),
            json!({"state": "none", "url": "", "px": 0, "mediaKind": "",
                   "originalWidth": 0, "originalHeight": 0, "late": false})
        );
    }
}
