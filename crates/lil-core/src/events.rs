//! The event bus (ARCH-032, CORE-012) behind `lil/subscribe`, `lil/unsubscribe` and the
//! `lil/event` notifications. Infrastructure, not a CORE-014 module.
//!
//! - **Sequences.** Each topic's `seq` goes up by one per [`EventBus::publish`], from 1, or
//!   from the base below once a tombstone has been evicted (for a topic re-created after it
//!   was forgotten, from its tombstone).
//! - **History.** Each topic keeps its events for [`HISTORY_SECS`] of *monotonic* time (a
//!   wall-clock jump changes nothing) and at most its [`HISTORY_MAX_EVENTS`] newest events
//!   (ARCH-032 clarification), pruned on publish and on subscribe (CORE-012). A `preview:`
//!   topic keeps only its newest event ([`PREVIEW_HISTORY`]): a late subscriber wants only the
//!   newest frame. A publish also prunes every topic once per [`SWEEP_EVERY`], so a topic
//!   nothing publishes to any more (a finished job's) holds nothing once its events are
//!   [`HISTORY_SECS`] old; a topic's seq is kept, so cursors stay valid. A per-job topic
//!   (`job:`, `preview:`) no client follows is forgotten once empty, its seq kept as a
//!   tombstone ([`TOMBSTONES`] at most): published again, it goes on from there. A subscribe
//!   makes no entry for a topic nothing publishes on: it is answered from its tombstone or the
//!   base.
//!   A topic with no entry and no tombstone starts above every seq no longer kept, so an old
//!   cursor of it gets a snapshot or `resync_required`, never a replay (Appendix G "Events").
//! - **Subscribing with a cursor `s`.** `s` equal to the topic's current seq replays nothing;
//!   a history that still holds `s+1..=current` replays those events in order; anything else
//!   (older than the history, or beyond the current seq, such as a cursor from an earlier
//!   core) gets one `snapshot` from the [`SnapshotProvider`] with the longest matching prefix,
//!   or else one `resync_required`. No cursor means live events only. A topic the client
//!   already subscribes to ignores its cursor, and a replay that overflows the queue stops
//!   (the resyncs cover it).
//! - **Every topic** (`*`, [`ALL_TOPICS`]; QA-106, since `lil_protocol::ALL_TOPICS_SINCE`). A
//!   client subscribed to `*` gets every event published from then on, on whatever topic, except
//!   APP-134's leave-outs (`events_registry::left_out_of_event_log`), so what the diagnostics store
//!   keeps: the event log follows it. It is answered at seq 0, takes no cursor (one given is
//!   ignored: no replay, snapshot or resync), and nothing is published on it. A client that also
//!   follows an event's own topic gets the event once, in that topic's order, as without `*`. A
//!   full queue gives it `resync_required` on `*` (seq 0) beside its other topics'. An unsubscribe
//!   drops the queued events no topic still followed covers: `*` covers the published events it
//!   got. Publishing asks one more set lookup per client, and only while the event isn't a
//!   leave-out.
//! - **Snapshots** are computed outside every lock ([`EventBus::subscribe`]):
//!   1. under the bus lock, the topics are recorded, the replays the history covers are
//!      queued, and each topic that needs a snapshot is marked *pending* for the client with
//!      `s0`, its current seq. A pending topic's live events stay in the history and are not
//!      queued;
//!   2. each provider is awaited with no lock held;
//!   3. under the bus lock again, if the client still subscribes to the topic (and it is still
//!      pending from this call), the snapshot is queued at seq `s0`, then the history's events
//!      after `s0` (or `resync_required` when the history no longer holds them all), and the
//!      topic stops being pending.
//! - **Delivery.** Each client has its own queue of at most [`CLIENT_QUEUE`] events and
//!   [`CLIENT_QUEUE_BYTES`] bytes of lines (ARCH-025: bounded in bytes too), separate
//!   from the connection's outbound channel that responses share. A forwarder task per client
//!   moves events from the queue into that channel in order, as `lil/event` lines; only it
//!   ever waits on a slow client. When [`EventBus::publish`] finds a client's queue full (either
//!   bound), it
//!   clears the queue and queues one `resync_required` per topic the client subscribes to, at
//!   that topic's current seq. Responses are never dropped: only the bus queue overflows.
//! - **Line cap** (ARCH-025). Each event's line is encoded once, when it is published (or
//!   when a snapshot is taken), and shared by every queue and the history. A line that would
//!   pass 4 MiB is replaced there by `resync_required` for its topic and seq, and logged.
//! - **Forwarder lifetime.** A forwarder ends when its client is dropped
//!   ([`EventBus::drop_client`], from `Router::closed`), re-attached, or the bus is dropped,
//!   and when the outbound channel closes.
//! - **`asset_changed`** (ARCH-032; Appendix J "Events"). Every event [`EventBus::publish`]
//!   puts on an asset's topic, `asset:lil://<workspace id>/<project>/<asset_id>`, is followed by
//!   `{kind: "asset_changed", project, asset_id, change}` on `workspace`, where `change` is the
//!   event's `kind`, whatever kind it is (a later plan's too). The announcement carries nothing
//!   else: a reader re-reads. It is published in the same hold of the bus lock, right after the
//!   asset's event, so a client that follows both topics gets the asset's event first and the
//!   announcement next, with nothing between them. There are three exceptions. While the
//!   client's subscription to the asset's topic still waits for its snapshot, the
//!   announcement comes at once and the asset's event only after the snapshot. When the
//!   queue overflows between the two, `resync_required` events come between them. And a
//!   client that reconnects with cursors gets each topic's history as one block, in the order
//!   its call lists the topics, so the announcements can come before the asset events they
//!   announce; each event still arrives once, and in order on its own topic. An event
//!   whose data has no string `kind` (`test.publish` can put anything on a topic), an event on
//!   any other topic, an `asset:` topic that isn't `lil://<workspace id>/<project>/<asset_id>`,
//!   a snapshot and a `resync_required` are not announced.
//! - **`created`** (ARCH-044; Appendix J "Events"). An asset's first manifest write publishes
//!   `{kind: "created"}` on the asset's topic before any other event of that write, so a new
//!   asset is announced on `workspace` like any other change (`change: "created"`). Its
//!   publishers are the Record stage (`pipeline::apply_record`, for a copy-mode `asset.import`
//!   and so `inbox.keep`) and a link-mode `asset.import` (`tools::asset_tools`).
//! - **The event registry** (QA-107, PDF-R4). Every event is looked up in
//!   `lil_protocol::events_registry` by its topic and its data's string `kind` (none is
//!   `NO_KIND`) before it is recorded. One the registry doesn't declare (or has retired) is
//!   counted ([`EventBus::unknown_count`], QA-117); then a test or dev build panics
//!   (`debug_assert!`), while a stable build (`LIL_BUILD_CHANNEL=stable`) delivers it.
//! - **Version and span** (QA-107, PDF-R5). Each event a publish records carries `v`, the
//!   registry's version ([`events_registry::REGISTRY_VERSION`]), and, when it is published in a
//!   span ([`span`]), that span's fields as they are at the publish; an `asset_changed`
//!   announcement carries its event's. A snapshot and a `resync_required` carry neither.
//! - **Dropped events** (QA-117). The bus counts the events it drops, by reason
//!   ([`EventBus::dropped`]): [`DROP_CLIENT_QUEUE_FULL`], the events a full client queue lost
//!   when it overflowed (the events it held and the one that didn't fit; the snapshots and
//!   `resync_required` lines it held are not counted, nor the rest of a replay the overflow
//!   stopped: the `resync_required` it queues covers those), and
//!   [`DROP_PAYLOAD_TOO_LARGE`], each event whose line passed the 4 MiB cap and was replaced
//!   by `resync_required` (once, when it was published or its snapshot taken), and
//!   [`DROP_STORE_QUEUE_FULL`], each event the sink (below) didn't take: its queue was full, or
//!   its store closed. `diagnostics.health` reports them, and the test kit fails a core test
//!   that dropped one.
//! - **The sink** (QA-106, PDF-R6). One [`EventSink`] may be set ([`EventBus::set_sink`]): each
//!   event a publish records (an `asset_changed` announcement too) is handed to it with its seq,
//!   its data's string `kind` and its line, under the bus lock, so in the order of the publishes
//!   (per topic, in seq order). A sink never waits: the
//!   diagnostics store's only queues the event for its writer, so `publish` never waits on the
//!   disk, and an event it doesn't take is counted as dropped. Snapshots and the
//!   `resync_required` of a full queue are not handed to it; an event too large to send is, as
//!   the `resync_required` line that replaced it.
//! - **Seqs** ([`EventBus::seqs`]): every topic's seq at one moment, as a subscribe would read
//!   it, so a reader of the diagnostics store can tell the events published before that moment
//!   from those after it (`diagnostics.events`).
//! - **The reporting route** (QA-106, QA-113; [`report`]). Every module reports a coded
//!   problem to Diagnostics through the bus's [`DiagnosticsSink`]
//!   ([`EventBus::diagnostics_sink`]), which the server routes to Diagnostics once it is
//!   built ([`EventBus::set_reporter`]), so no module but the server names `diagnostics`.
//! - **Apps' heartbeats** (QA-117; [`heartbeats`]). The last `{heartbeat}` report of each
//!   app's detector ([`EventBus::app_heartbeats`]), which the router records and Diagnostics
//!   reads.
//!
//! **Locks.** One `std` mutex guards the topics and the clients; each client's queue has its
//! own, taken after the bus lock when both are needed. Nothing is awaited while either is
//! held: a [`SnapshotProvider`] runs with no lock held (it may read the workspace, and a
//! publish to any client goes on meanwhile), and the events published while it ran follow
//! its snapshot in order.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use lil_platform::{BUILD_CHANNEL, Clock};
use lil_protocol::events_registry;
use lil_protocol::{
    ALL_TOPICS, CLIENT_QUEUE, CLIENT_QUEUE_BYTES, EventKind, EventParams, HISTORY_MAX_EVENTS,
    HISTORY_SECS, SpanFields, TopicState, encode_notification, fits_line, method,
};
use lil_schema::SCHEME;
use serde_json::{Value, json};
use tokio::sync::{Notify, mpsc};
use tokio_util::sync::CancellationToken;

pub mod heartbeats;
pub mod panics;
pub mod report;
pub mod span;
pub mod watched;

pub use heartbeats::{AppHeartbeat, AppHeartbeats};
pub use watched::spawn_watched;

pub use report::{
    CORE_PROCESS, DiagnosticsSink, FailureLatch, Op, PlaceComponent, PlacedSink, Reporter,
};
pub(crate) use report::{app_op, app_op_subject};

/// The history a `preview:` topic keeps (Appendix G "Events").
pub const PREVIEW_HISTORY: usize = 1;
/// How often a publish prunes every topic's history (Appendix G "Events").
pub const SWEEP_EVERY: Duration = Duration::from_secs(60);
/// How many forgotten per-job topics keep their seq as a tombstone (Appendix G "Events").
pub const TOMBSTONES: usize = 4096;

/// A client of the bus: the connection's `ConnCtx::conn_id`.
pub type ClientId = u64;

/// The reason a full client queue drops events (module docs, QA-117).
pub const DROP_CLIENT_QUEUE_FULL: &str = "client_queue_full";
/// The reason an event whose line would pass 4 MiB is dropped (module docs, QA-117).
pub const DROP_PAYLOAD_TOO_LARGE: &str = "payload_too_large";
/// The reason an event the sink didn't take is dropped from the store (module docs, QA-117).
pub const DROP_STORE_QUEUE_FULL: &str = "store_queue_full";

/// The events the bus dropped since it was made, by reason (module docs, QA-117).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Dropped {
    /// [`DROP_CLIENT_QUEUE_FULL`]: each client's lost events count.
    pub client_queue_full: u64,
    /// [`DROP_PAYLOAD_TOO_LARGE`].
    pub payload_too_large: u64,
    /// [`DROP_STORE_QUEUE_FULL`].
    pub store_queue_full: u64,
}

impl Dropped {
    /// Every reason with its count, in a fixed order.
    pub fn by_reason(&self) -> [(&'static str, u64); 3] {
        [
            (DROP_CLIENT_QUEUE_FULL, self.client_queue_full),
            (DROP_PAYLOAD_TOO_LARGE, self.payload_too_large),
            (DROP_STORE_QUEUE_FULL, self.store_queue_full),
        ]
    }
}

/// A client's own form of an event line ([`EventBus::attach_shaped`]): given its topic and
/// line, the line to send instead, or `None` for the line as it is.
pub type LineShape = Arc<dyn Fn(&str, &str) -> Option<String> + Send + Sync>;

/// Gives the current state of a topic, for a subscriber whose cursor the history no longer
/// covers. It runs with no bus lock held (module docs).
pub trait SnapshotProvider: Send + Sync {
    fn snapshot<'a>(&'a self, topic: &'a str) -> Pin<Box<dyn Future<Output = Value> + Send + 'a>>;
}

/// Hears every event the bus publishes (module docs, "The sink"). Called under the bus lock:
/// it must not wait, and must not call the bus.
pub trait EventSink: Send + Sync {
    /// `kind` is the event's data's string `kind`, if it has one; `left_out` says the event is
    /// one of APP-134's leave-outs (module docs, "Every topic"); `line` is the event's
    /// `lil/event` line, as subscribers get it. `false` when the sink didn't take it, which the
    /// bus counts as [`DROP_STORE_QUEUE_FULL`].
    fn published(
        &self,
        topic: &Arc<str>,
        seq: u64,
        kind: Option<&str>,
        left_out: bool,
        line: &Arc<str>,
    ) -> bool;
}

/// Every topic's seq at one moment ([`EventBus::seqs`]; module docs, "Seqs").
#[derive(Debug, Clone, Default)]
pub struct Seqs {
    live: HashMap<String, u64>,
    forgotten: HashMap<String, u64>,
    base: u64,
}

impl Seqs {
    /// `topic`'s seq then, as a subscribe read it: its live entry's, else its tombstone's,
    /// else the base a topic with neither starts above. An event of `topic` published since
    /// has a higher seq.
    pub fn of(&self, topic: &str) -> u64 {
        self.live
            .get(topic)
            .or_else(|| self.forgotten.get(topic))
            .copied()
            .unwrap_or(self.base)
    }

    /// The topics with a live entry then, with their seqs.
    pub fn live(&self) -> &HashMap<String, u64> {
        &self.live
    }
}

/// The core's event bus (module docs).
pub struct EventBus {
    clock: Arc<dyn Clock>,
    inner: Mutex<Inner>,
    /// The open spans whose kind has a slow-operation budget ([`span`]).
    budgeted: span::Budgeted,
    /// The core's reporting route ([`report`]).
    diagnostics: DiagnosticsSink,
    /// Apps' heartbeats ([`heartbeats`]).
    app_heartbeats: AppHeartbeats,
}

#[derive(Default)]
struct Inner {
    topics: HashMap<String, Topic>,
    clients: HashMap<ClientId, Client>,
    /// `(topic prefix, provider)`.
    providers: Vec<(String, Arc<dyn SnapshotProvider>)>,
    /// The last token handed to a pending snapshot.
    tokens: u64,
    /// When a publish last pruned every topic (monotonic).
    swept: Duration,
    /// The seqs of the per-job topics the sweep forgot.
    forgotten: Forgotten,
    /// The events published that the registry doesn't declare (QA-117).
    unknown: u64,
    /// The events dropped, by reason (QA-117).
    dropped: Dropped,
    /// Whether an undeclared event is only counted, as in a stable build (module docs).
    stable: bool,
    /// Hears every published event (module docs, "The sink").
    sink: Option<Arc<dyn EventSink>>,
}

/// The seqs of forgotten per-job topics, as tombstones (re-review fix I-1): a topic published
/// or subscribed again continues its numbering from its tombstone, so an old cursor of it is
/// judged against its real seq. The newest [`TOMBSTONES`] are kept; `base` is the highest seq
/// of those no longer kept, and a topic with neither a live entry nor a tombstone starts its
/// numbering there, so a cursor of a topic whose tombstone is gone is always older than its
/// history (a snapshot or `resync_required`), never a replay that skips events.
#[derive(Default)]
struct Forgotten {
    /// Topic → (its seq, the generation of its entry in `order`).
    seqs: HashMap<String, (u64, u64)>,
    /// Forgotten topics, oldest first, with their generation; an entry whose generation
    /// `seqs` no longer holds is stale and skipped.
    order: VecDeque<(String, u64)>,
    generation: u64,
    base: u64,
    /// How many are kept; 0 means [`TOMBSTONES`] (a test sets fewer).
    cap: usize,
}

impl Forgotten {
    fn cap(&self) -> usize {
        if self.cap == 0 { TOMBSTONES } else { self.cap }
    }

    /// Keeps `topic`'s `seq`; the oldest tombstone beyond the cap goes, raising `base`.
    fn keep(&mut self, topic: String, seq: u64) {
        self.generation += 1;
        self.seqs.insert(topic.clone(), (seq, self.generation));
        self.order.push_back((topic, self.generation));
        while self.seqs.len() > self.cap() {
            let Some((oldest, generation)) = self.order.pop_front() else {
                break;
            };
            if self
                .seqs
                .get(&oldest)
                .is_some_and(|(_, g)| *g == generation)
                && let Some((seq, _)) = self.seqs.remove(&oldest)
            {
                self.base = self.base.max(seq);
            }
        }
        // Stale entries of revived topics don't pile up.
        if self.order.len() > 2 * self.cap() {
            let seqs = &self.seqs;
            self.order
                .retain(|(name, g)| seqs.get(name).is_some_and(|(_, kept)| kept == g));
        }
    }

    /// The seq of a topic without a live entry: its tombstone, else `base`.
    fn peek(&self, topic: &str) -> u64 {
        self.seqs.get(topic).map_or(self.base, |(seq, _)| *seq)
    }

    /// The seq a topic without a live entry starts from: its tombstone (taken), else `base`.
    fn take(&mut self, topic: &str) -> u64 {
        self.seqs.remove(topic).map_or(self.base, |(seq, _)| seq)
    }
}

/// `topic`'s current seq: its live entry's, else [`Forgotten::peek`]. A subscribe reads it so
/// and makes no entry: only a publish does (re-review 2 fix M-1).
fn seq_of(topics: &HashMap<String, Topic>, forgotten: &Forgotten, topic: &str) -> u64 {
    topics
        .get(topic)
        .map_or_else(|| forgotten.peek(topic), |t| t.seq)
}

/// `topic`'s live entry, made from its tombstone or the base when it has none.
fn live<'t>(
    topics: &'t mut HashMap<String, Topic>,
    forgotten: &mut Forgotten,
    topic: &str,
) -> &'t mut Topic {
    topics.entry(topic.to_string()).or_insert_with(|| Topic {
        seq: forgotten.take(topic),
        history: VecDeque::new(),
    })
}

/// One topic: its current seq and its retained events, oldest first, with consecutive seqs.
#[derive(Default)]
struct Topic {
    seq: u64,
    history: VecDeque<Retained>,
}

struct Retained {
    /// Monotonic time of the publish.
    at: Duration,
    seq: u64,
    /// The event's `lil/event` line, shared with every queue it is in.
    line: Arc<str>,
    /// `*` covers it: it isn't one of APP-134's leave-outs ([`Queued::everyone`]).
    everyone: bool,
}

/// A snapshot [`EventBus::subscribe`] computes outside the lock.
struct Wanted {
    topic: String,
    /// The topic's seq when the subscription began: the snapshot's label.
    s0: u64,
    /// Matches the client's pending mark only if nothing unsubscribed it meanwhile.
    token: u64,
    provider: Arc<dyn SnapshotProvider>,
}

/// One queued `lil/event`.
#[derive(Clone)]
struct Queued {
    topic: Arc<str>,
    line: Arc<str>,
    /// An event (published or replayed from the history), which a full queue counts as lost;
    /// not a snapshot or a `resync_required` (module docs).
    event: bool,
    /// A published event a subscriber of every topic gets (module docs, "Every topic").
    everyone: bool,
}

struct Client {
    topics: BTreeSet<String>,
    /// Topics whose snapshot a `subscribe` is computing, with that call's token: their live
    /// events wait in the history until the snapshot is queued.
    snapshots: HashMap<String, u64>,
    pending: Arc<Pending>,
    /// Stops the forwarder, once one is attached.
    forwarder: Option<CancellationToken>,
}

/// A client's queued events and the bytes of their lines.
#[derive(Default)]
struct EventQueue {
    items: VecDeque<Queued>,
    bytes: usize,
}

impl EventQueue {
    fn len(&self) -> usize {
        self.items.len()
    }

    fn push_back(&mut self, item: Queued) {
        self.bytes += item.line.len();
        self.items.push_back(item);
    }

    fn pop_front(&mut self) -> Option<Queued> {
        let item = self.items.pop_front()?;
        self.bytes -= item.line.len();
        Some(item)
    }

    fn clear(&mut self) {
        self.items.clear();
        self.bytes = 0;
    }

    fn retain(&mut self, keep: impl FnMut(&Queued) -> bool) {
        self.items.retain(keep);
        self.bytes = self.items.iter().map(|q| q.line.len()).sum();
    }

    #[cfg(test)]
    fn iter(&self) -> impl Iterator<Item = &Queued> {
        self.items.iter()
    }
}

/// A client's queue, shared with its forwarder.
#[derive(Default)]
struct Pending {
    queue: Mutex<EventQueue>,
    wake: Notify,
}

impl Pending {
    fn lock(&self) -> MutexGuard<'_, EventQueue> {
        // Every update is a single push, pop or clear: a panicking holder leaves it usable.
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Client {
    fn new() -> Client {
        Client {
            topics: BTreeSet::new(),
            snapshots: HashMap::new(),
            pending: Arc::new(Pending::default()),
            forwarder: None,
        }
    }

    fn stop_forwarder(&mut self) {
        if let Some(stop) = self.forwarder.take() {
            stop.cancel();
        }
    }
}

impl std::fmt::Debug for EventBus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // `try_lock`: formatting must not deadlock when the bus lock is already held.
        let mut out = f.debug_struct("EventBus");
        if let Ok(inner) = self.inner.try_lock() {
            out.field("topics", &inner.topics.len())
                .field("clients", &inner.clients.len());
        }
        out.finish_non_exhaustive()
    }
}

impl Drop for EventBus {
    fn drop(&mut self) {
        let inner = self.inner.get_mut().unwrap_or_else(PoisonError::into_inner);
        for client in inner.clients.values_mut() {
            client.stop_forwarder();
        }
    }
}

impl EventBus {
    /// A bus whose history is timed by `clock`'s monotonic time.
    pub fn new(clock: Arc<dyn Clock>) -> EventBus {
        EventBus {
            clock,
            inner: Mutex::new(Inner {
                stable: BUILD_CHANNEL == "stable",
                ..Inner::default()
            }),
            budgeted: span::Budgeted::default(),
            diagnostics: DiagnosticsSink::default(),
            app_heartbeats: AppHeartbeats::default(),
        }
    }

    /// Apps' heartbeats ([`heartbeats`]): the router records them, Diagnostics reads them.
    pub fn app_heartbeats(&self) -> &AppHeartbeats {
        &self.app_heartbeats
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // Each operation leaves the maps consistent before it can panic (a provider is called
        // before anything is changed for its topic), so a poisoned lock is still usable.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Publishes `data` on `topic` (a valid topic name) and returns its new seq. Never waits:
    /// a client whose queue is full gets `resync_required` instead (module docs). An event on
    /// an asset's topic is followed by its `asset_changed` on `workspace`, under the same hold
    /// of the bus lock ([`asset_changed`]).
    pub fn publish(&self, topic: &str, data: Value) -> u64 {
        self.publish_announced(topic, data, Check::Registry)
    }

    /// Tests only: [`EventBus::publish`] of a marker a test reads back to know that every
    /// event published before it was delivered (a fence), or of filler for a queue. Its kind
    /// is no event's, so the registry isn't asked (module docs); its `asset_changed`
    /// announcement is.
    #[doc(hidden)]
    pub fn publish_marker(&self, topic: &str, data: Value) -> u64 {
        self.publish_announced(topic, data, Check::Skip)
    }

    fn publish_announced(&self, topic: &str, data: Value, check: Check) -> u64 {
        debug_assert!(lil_protocol::is_valid_topic(topic), "{topic:?}");
        let announcement = asset_changed(topic, &data);
        let span = span::current().map(|s| s.fields());
        let now = self.clock.monotonic();
        let mut guard = self.lock();
        let seq = publish_locked(&mut guard, now, topic, data, check, span.as_ref());
        if let Some(announcement) = announcement {
            publish_locked(
                &mut guard,
                now,
                WORKSPACE_TOPIC,
                announcement,
                Check::Registry,
                span.as_ref(),
            );
        }
        seq
    }

    /// [`EventBus::publish`] without the `asset_changed` announcement, for a copy of an event
    /// that another asset topic announces: `moved` on the old name's topic (Appendix J), so
    /// `workspace` hears of the move once, for the new name.
    pub fn publish_unannounced(&self, topic: &str, data: Value) -> u64 {
        debug_assert!(lil_protocol::is_valid_topic(topic), "{topic:?}");
        let span = span::current().map(|s| s.fields());
        let now = self.clock.monotonic();
        let mut guard = self.lock();
        publish_locked(&mut guard, now, topic, data, Check::Registry, span.as_ref())
    }

    /// How many events published so far the registry doesn't declare (QA-117; module docs).
    pub fn unknown_count(&self) -> u64 {
        self.lock().unknown
    }

    /// The events dropped so far, by reason (QA-117; module docs).
    pub fn dropped(&self) -> Dropped {
        self.lock().dropped
    }

    /// Every topic's seq now (module docs, "Seqs").
    pub fn seqs(&self) -> Seqs {
        let inner = self.lock();
        Seqs {
            live: inner
                .topics
                .iter()
                .map(|(name, t)| (name.clone(), t.seq))
                .collect(),
            forgotten: inner
                .forgotten
                .seqs
                .iter()
                .map(|(name, (seq, _))| (name.clone(), *seq))
                .collect(),
            base: inner.forgotten.base,
        }
    }

    /// Hands every event published from now on to `sink` (module docs, "The sink"), in place
    /// of any sink set before.
    pub fn set_sink(&self, sink: Arc<dyn EventSink>) {
        self.lock().sink = Some(sink);
    }

    /// Tests only: this bus treats an undeclared event as a stable build does, delivering
    /// and counting it, never panicking (module docs). A stable build already does.
    #[doc(hidden)]
    pub fn behave_as_stable(&self) {
        self.lock().stable = true;
    }

    /// Starts `client`'s forwarder, which sends its queued events into `outbound` as
    /// `lil/event` lines. A forwarder attached earlier for the client is stopped. Must be
    /// called inside a tokio runtime.
    pub fn attach(&self, client: ClientId, outbound: mpsc::Sender<String>) {
        self.attach_to(client, outbound);
    }

    /// [`EventBus::attach`], into a channel of any line type made from a `String` (a
    /// connection's outbound lines).
    pub fn attach_to<L>(&self, client: ClientId, outbound: mpsc::Sender<L>)
    where
        L: From<String> + Send + 'static,
    {
        self.attach_shaped(client, outbound, None);
    }

    /// [`EventBus::attach_to`], each line going through `shape` (its topic and line) first, for
    /// a client that gets some events in another form: `shape` gives the line to send in its
    /// place, or `None` to send it as it is. The history and every other client are untouched.
    pub fn attach_shaped<L>(
        &self,
        client: ClientId,
        outbound: mpsc::Sender<L>,
        shape: Option<LineShape>,
    ) where
        L: From<String> + Send + 'static,
    {
        let mut inner = self.lock();
        let entry = inner.clients.entry(client).or_insert_with(Client::new);
        entry.stop_forwarder();
        let stop = CancellationToken::new();
        entry.forwarder = Some(stop.clone());
        tokio::spawn(forward(entry.pending.clone(), stop, outbound, shape));
    }

    /// Subscribes `client` to `topics` (valid names), replaying from the cursors in `since`
    /// (module docs). Returns each topic, once, in the order given, with its current seq.
    ///
    /// A topic the client already subscribes to keeps its subscription: its cursor is ignored
    /// (no replay, snapshot or resync), so nothing it has queued or received is repeated. All
    /// new topics join the client's set before any replay is queued, so if a replay overflows
    /// the queue, the `resync_required` events cover every one of them; nothing more of the
    /// replay is queued after that. Snapshots are awaited with no lock held, then queued at the
    /// seq the topic had when this call began, followed by what was published meanwhile.
    pub async fn subscribe(
        &self,
        client: ClientId,
        topics: &[String],
        since: &BTreeMap<String, u64>,
    ) -> Vec<TopicState> {
        let (states, wanted) = self.subscribe_locked(client, topics, since);
        if wanted.is_empty() {
            return states;
        }
        // 2. The providers, with no lock held.
        let mut taken = Vec::with_capacity(wanted.len());
        for want in wanted {
            let data = want.provider.snapshot(&want.topic).await;
            taken.push((want, data));
        }
        // 3. Queue each snapshot the client still waits for, then what came after it.
        let mut guard = self.lock();
        let inner = &mut *guard;
        let Some(entry) = inner.clients.get_mut(&client) else {
            return states; // dropped meanwhile
        };
        let mut queue = entry.pending.lock();
        let mut overflowed = false;
        for (want, data) in taken {
            if entry.snapshots.get(&want.topic) != Some(&want.token) {
                continue; // unsubscribed (and maybe subscribed again) meanwhile
            }
            entry.snapshots.remove(&want.topic);
            if overflowed || !entry.topics.contains(&want.topic) {
                continue;
            }
            let shared: Arc<str> = Arc::from(want.topic.as_str());
            let mut items = vec![Queued {
                topic: shared.clone(),
                line: event_line(
                    &want.topic,
                    want.s0,
                    EventKind::Snapshot,
                    data,
                    None,
                    &mut inner.dropped,
                ),
                event: false,
                everyone: false,
            }];
            let log = inner.topics.get(&want.topic);
            let current = seq_of(&inner.topics, &inner.forgotten, &want.topic);
            if current > want.s0 {
                let covered = log
                    .and_then(|l| l.history.front())
                    .is_some_and(|first| first.seq <= want.s0 + 1);
                if covered {
                    let history = log.map(|l| &l.history).into_iter().flatten();
                    // While the snapshot was pending, `*` got none of the topic's events
                    // either: those it covers stay its own when the topic is unsubscribed.
                    items.extend(history.filter(|r| r.seq > want.s0).map(|r| Queued {
                        topic: shared.clone(),
                        line: r.line.clone(),
                        event: true,
                        everyone: r.everyone,
                    }));
                } else {
                    items.push(Queued {
                        topic: shared.clone(),
                        line: resync_line(&want.topic, current),
                        event: false,
                        everyone: false,
                    });
                }
            }
            for item in items {
                if enqueue(
                    &mut queue,
                    item,
                    &entry.topics,
                    &inner.topics,
                    &inner.forgotten,
                    &mut inner.dropped,
                ) {
                    tracing::info!(
                        client,
                        topic = want.topic.as_str(),
                        "a client's event queue overflowed after a snapshot; it gets resync_required"
                    );
                    overflowed = true;
                    break;
                }
            }
        }
        drop(queue);
        entry.pending.wake.notify_one();
        states
    }

    /// [`EventBus::subscribe`]'s first step, under the bus lock: the states, the replays the
    /// history covers (queued), and the snapshots to compute (their topics marked pending).
    fn subscribe_locked(
        &self,
        client: ClientId,
        topics: &[String],
        since: &BTreeMap<String, u64>,
    ) -> (Vec<TopicState>, Vec<Wanted>) {
        let now = self.clock.monotonic();
        let mut guard = self.lock();
        let inner = &mut *guard;
        let entry = inner.clients.entry(client).or_insert_with(Client::new);
        // 1. Prune, report and subscribe; collect the topics that are new to the client.
        let mut states: Vec<TopicState> = Vec::with_capacity(topics.len());
        let mut fresh: Vec<&String> = Vec::new();
        for topic in topics {
            if states.iter().any(|s| &s.topic == topic) {
                continue;
            }
            // A topic without a live entry is answered from its tombstone or the base, so its
            // cursor is judged against its real seq (re-review fix I-1); no entry is made for
            // it (re-review 2 fix M-1).
            let current = match inner.topics.get_mut(topic) {
                _ if topic == ALL_TOPICS => 0,
                Some(log) => {
                    prune(&mut log.history, now, history_max(topic));
                    log.seq
                }
                None => inner.forgotten.peek(topic),
            };
            states.push(TopicState {
                topic: topic.clone(),
                seq: current,
            });
            if entry.topics.insert(topic.clone()) {
                fresh.push(topic);
            }
        }
        // 2. Replay from the cursors of the new topics, until the queue overflows; mark the
        // topics that need a snapshot as pending.
        let mut wanted = Vec::new();
        let mut queue = entry.pending.lock();
        'topics: for topic in fresh {
            let Some(&cursor) = since.get(topic) else {
                continue; // live events only
            };
            if topic == ALL_TOPICS {
                continue; // it takes no cursor
            }
            let log = inner.topics.get(topic);
            let current = seq_of(&inner.topics, &inner.forgotten, topic);
            if cursor == current {
                continue;
            }
            let covered = cursor < current
                && log
                    .and_then(|l| l.history.front())
                    .is_some_and(|first| first.seq <= cursor + 1);
            let shared_topic: Arc<str> = Arc::from(topic.as_str());
            let mut items = Vec::new();
            if covered {
                let history = log.map(|l| &l.history).into_iter().flatten();
                for retained in history.filter(|r| r.seq > cursor) {
                    items.push(Queued {
                        topic: shared_topic.clone(),
                        line: retained.line.clone(),
                        event: true,
                        everyone: false,
                    });
                }
            } else {
                let provider = inner
                    .providers
                    .iter()
                    .filter(|(prefix, _)| topic.starts_with(prefix.as_str()))
                    .max_by_key(|(prefix, _)| prefix.len());
                match provider {
                    Some((_, p)) => {
                        inner.tokens += 1;
                        entry.snapshots.insert(topic.clone(), inner.tokens);
                        wanted.push(Wanted {
                            topic: topic.clone(),
                            s0: current,
                            token: inner.tokens,
                            provider: p.clone(),
                        });
                    }
                    None => items.push(Queued {
                        topic: shared_topic,
                        line: resync_line(topic, current),
                        event: false,
                        everyone: false,
                    }),
                }
            }
            for item in items {
                if enqueue(
                    &mut queue,
                    item,
                    &entry.topics,
                    &inner.topics,
                    &inner.forgotten,
                    &mut inner.dropped,
                ) {
                    tracing::info!(
                        client,
                        topic = topic.as_str(),
                        "a client's event queue overflowed during a replay; it gets resync_required"
                    );
                    // The resyncs cover every subscribed topic, this call's included.
                    break 'topics;
                }
            }
        }
        drop(queue);
        entry.pending.wake.notify_one();
        (states, wanted)
    }

    /// Unsubscribes `client` from `topics` and drops its queued events of those topics.
    /// Returns the topics it had, once each, in the order given.
    pub fn unsubscribe(&self, client: ClientId, topics: &[String]) -> Vec<String> {
        let mut inner = self.lock();
        let Some(entry) = inner.clients.get_mut(&client) else {
            return Vec::new();
        };
        let removed: Vec<String> = topics
            .iter()
            .filter(|t| entry.topics.remove(t.as_str()))
            .cloned()
            .collect();
        for topic in &removed {
            entry.snapshots.remove(topic);
        }
        if !removed.is_empty() {
            // What a topic still followed covers stays: `*` covers what it got (module docs).
            let all = entry.topics.contains(ALL_TOPICS);
            let topics = &entry.topics;
            entry
                .pending
                .lock()
                .retain(|q| topics.contains(&*q.topic) || (all && q.everyone));
        }
        removed
    }

    /// Forgets `client`: its subscriptions, its queue and its forwarder.
    pub fn drop_client(&self, client: ClientId) {
        let gone = self.lock().clients.remove(&client);
        if let Some(mut gone) = gone {
            gone.stop_forwarder();
        }
    }

    /// Topics starting with `topic_prefix` get their snapshots from `p` (the longest
    /// matching prefix wins).
    pub fn register_snapshot(&self, topic_prefix: &str, p: Arc<dyn SnapshotProvider>) {
        self.lock().providers.push((topic_prefix.to_string(), p));
    }

    /// Whether `client` is subscribed to `topic` now (a subscription whose snapshot is still
    /// being computed counts).
    pub fn is_subscribed(&self, client: ClientId, topic: &str) -> bool {
        self.lock()
            .clients
            .get(&client)
            .is_some_and(|c| c.topics.contains(topic))
    }

    /// How many clients the bus knows (attached or subscribed, not yet dropped).
    pub fn clients(&self) -> usize {
        self.lock().clients.len()
    }

    /// How many events wait in `client`'s queue (not yet taken by its forwarder).
    pub fn queued(&self, client: ClientId) -> usize {
        let inner = self.lock();
        inner
            .clients
            .get(&client)
            .map_or(0, |c| c.pending.lock().len())
    }

    /// Keeps at most `n` tombstones (a test of their eviction).
    #[cfg(test)]
    fn keep_tombstones(&self, n: usize) {
        self.lock().forgotten.cap = n;
    }

    /// Whether the bus still keeps `topic` (its seq and history).
    #[cfg(test)]
    fn knows(&self, topic: &str) -> bool {
        self.lock().topics.contains_key(topic)
    }

    /// How many events `topic`'s history holds now.
    #[cfg(test)]
    fn retained(&self, topic: &str) -> usize {
        self.lock().topics.get(topic).map_or(0, |t| t.history.len())
    }

    /// The events waiting in `client`'s queue.
    #[cfg(test)]
    fn queued_events(&self, client: ClientId) -> Vec<EventParams> {
        let inner = self.lock();
        let Some(entry) = inner.clients.get(&client) else {
            return Vec::new();
        };
        let queue = entry.pending.lock();
        queue
            .iter()
            .map(|q| {
                let message: Value = serde_json::from_str(&q.line).expect("a queued line is JSON");
                let event: EventParams =
                    serde_json::from_value(message["params"].clone()).expect("EventParams");
                assert_eq!(event.topic, &*q.topic);
                event
            })
            .collect()
    }
}

/// The topic `asset_changed` is announced on (module docs).
const WORKSPACE_TOPIC: &str = "workspace";

/// The `workspace` announcement of the event `data` on `topic` (module docs):
/// `{kind: "asset_changed", project, asset_id, change}` when `topic` is
/// `asset:lil://<workspace id>/<project>/<asset_id>` (three non-empty segments) and `data` has a
/// string `kind`, which is `change`; `None` otherwise.
fn asset_changed(topic: &str, data: &Value) -> Option<Value> {
    let change = data.get("kind")?.as_str()?;
    let rest = topic.strip_prefix("asset:")?.strip_prefix(SCHEME)?;
    let mut parts = rest.split('/');
    let (Some(ws), Some(project), Some(asset_id), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    if ws.is_empty() || project.is_empty() || asset_id.is_empty() {
        return None;
    }
    Some(json!({
        "kind": "asset_changed",
        "project": project,
        "asset_id": asset_id,
        "change": change,
    }))
}

/// Whether a publish asks the registry (module docs).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Check {
    Registry,
    /// A test's marker, which the registry isn't asked about.
    Skip,
}

/// [`EventBus::publish`]'s body, with the bus lock held by the caller (`inner` is its state):
/// checks `data` against the registry (`check`), records it as `topic`'s next event (with the
/// registry version and `span`, module docs), prunes, and queues it for each subscriber.
/// Returns the new seq. It takes each client's queue lock after the bus lock, never the bus
/// lock.
fn publish_locked(
    inner: &mut Inner,
    now: Duration,
    topic: &str,
    data: Value,
    check: Check,
    span: Option<&SpanFields>,
) -> u64 {
    if check == Check::Registry {
        check_declared(inner, topic, &data);
    }
    // Taken before the data goes into the line (module docs, "Every topic"), once for `*`
    // and the sink.
    let kind = data.get("kind").and_then(Value::as_str).map(str::to_owned);
    let left_out = events_registry::left_out_of_event_log(topic, kind.as_deref());
    let log = live(&mut inner.topics, &mut inner.forgotten, topic);
    log.seq += 1;
    let seq = log.seq;
    let line = event_line(topic, seq, EventKind::Event, data, span, &mut inner.dropped);
    let topic_name: Arc<str> = Arc::from(topic);
    if let Some(sink) = &inner.sink
        && !sink.published(&topic_name, seq, kind.as_deref(), left_out, &line)
    {
        inner.dropped.store_queue_full = inner.dropped.store_queue_full.saturating_add(1);
    }
    log.history.push_back(Retained {
        at: now,
        seq,
        line: line.clone(),
        everyone: !left_out,
    });
    prune(&mut log.history, now, history_max(topic));
    if now.saturating_sub(inner.swept) >= SWEEP_EVERY {
        inner.swept = now;
        for (name, other) in &mut inner.topics {
            prune(&mut other.history, now, history_max(name));
        }
        // A per-job topic no client follows is forgotten once it is empty: a finished
        // job's topics would otherwise stay for the core's lifetime (review fix M-4). Its
        // seq stays as a tombstone (re-review fix I-1).
        let (clients, forgotten) = (&inner.clients, &mut inner.forgotten);
        inner.topics.retain(|name, t| {
            let forget = t.history.is_empty()
                && (name.starts_with("job:") || name.starts_with("preview:"))
                && !clients.values().any(|c| c.topics.contains(name));
            if forget {
                forgotten.keep(name.clone(), t.seq);
            }
            !forget
        });
    }

    let item = Queued {
        topic: topic_name,
        line,
        event: true,
        everyone: !left_out,
    };
    for (id, client) in &inner.clients {
        let follows =
            client.topics.contains(topic) || (!left_out && client.topics.contains(ALL_TOPICS));
        if follows && !client.snapshots.contains_key(topic) {
            let overflowed = {
                let mut queue = client.pending.lock();
                enqueue(
                    &mut queue,
                    item.clone(),
                    &client.topics,
                    &inner.topics,
                    &inner.forgotten,
                    &mut inner.dropped,
                )
            };
            if overflowed {
                tracing::info!(
                    client = id,
                    topic,
                    "a client's event queue overflowed; it gets resync_required"
                );
            }
            client.pending.wake.notify_one();
        }
    }
    seq
}

/// Counts an event the registry doesn't declare, or has retired, on `topic` (QA-117); a test
/// or dev build then panics (module docs). The panic leaves the bus as it was: nothing of the
/// event is recorded yet, and the poisoned lock stays usable ([`EventBus::lock`]).
fn check_declared(inner: &mut Inner, topic: &str, data: &Value) {
    let kind = data
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or(events_registry::NO_KIND);
    if events_registry::lookup(topic, kind).is_some_and(|k| k.retired.is_none()) {
        return;
    }
    inner.unknown += 1;
    debug_assert!(
        inner.stable,
        "an event the registry doesn't declare: topic {topic:?}, kind {kind:?} \
         (declare it in lil-protocol's events_registry.rs, PDF-R4)"
    );
}

/// Queues `item` unless the queue is full ([`CLIENT_QUEUE`] events, or `item` would take it
/// past [`CLIENT_QUEUE_BYTES`]); a full queue is cleared, the events it held and `item` (each
/// one that is an event, not a snapshot or a `resync_required`) are counted in `dropped`, and it
/// gets one `resync_required` per topic in `subscribed`, at its current seq in `logs`. Returns
/// whether it overflowed.
fn enqueue(
    queue: &mut EventQueue,
    item: Queued,
    subscribed: &BTreeSet<String>,
    logs: &HashMap<String, Topic>,
    forgotten: &Forgotten,
    dropped: &mut Dropped,
) -> bool {
    if queue.len() < CLIENT_QUEUE && queue.bytes + item.line.len() <= CLIENT_QUEUE_BYTES {
        queue.push_back(item);
        return false;
    }
    let lost = queue
        .items
        .iter()
        .chain([&item])
        .filter(|q| q.event)
        .count();
    let lost = u64::try_from(lost).unwrap_or(u64::MAX);
    dropped.client_queue_full = dropped.client_queue_full.saturating_add(lost);
    queue.clear();
    for topic in subscribed {
        // Every topic's has no seq of its own.
        let seq = if topic == ALL_TOPICS {
            0
        } else {
            seq_of(logs, forgotten, topic)
        };
        queue.push_back(Queued {
            topic: Arc::from(topic.as_str()),
            line: resync_line(topic, seq),
            event: false,
            everyone: false,
        });
    }
    true
}

/// The most events `topic`'s history keeps: [`PREVIEW_HISTORY`] for a `preview:` topic, else
/// [`HISTORY_MAX_EVENTS`].
fn history_max(topic: &str) -> usize {
    if topic.starts_with("preview:") {
        PREVIEW_HISTORY
    } else {
        HISTORY_MAX_EVENTS
    }
}

/// Drops the events older than [`HISTORY_SECS`] of monotonic time at `now`, then the oldest
/// beyond `max`.
fn prune(history: &mut VecDeque<Retained>, now: Duration, max: usize) {
    let keep = Duration::from_secs(HISTORY_SECS);
    while history
        .front()
        .is_some_and(|r| now.saturating_sub(r.at) > keep)
    {
        history.pop_front();
    }
    while history.len() > max {
        history.pop_front();
    }
}

/// The `lil/event` notification line of one event. A line that would pass the 4 MiB cap
/// (ARCH-025) is never sent: it is logged, counted in `dropped` and replaced by
/// `resync_required` for the same topic and seq, so the subscriber knows it missed something.
/// An event (`kind` [`EventKind::Event`]) carries the registry version and `span`.
fn event_line(
    topic: &str,
    seq: u64,
    kind: EventKind,
    data: Value,
    span: Option<&SpanFields>,
    dropped: &mut Dropped,
) -> Arc<str> {
    let line = encode_event(topic, seq, kind, data, span);
    if fits_line(&line) {
        return Arc::from(line);
    }
    dropped.payload_too_large = dropped.payload_too_large.saturating_add(1);
    tracing::warn!(
        topic,
        seq,
        bytes = line.len(),
        "an event was too large to send; subscribers get resync_required instead"
    );
    resync_line(topic, seq)
}

/// The `lil/event` line of a `resync_required` for `topic` at `seq` (it always fits).
fn resync_line(topic: &str, seq: u64) -> Arc<str> {
    Arc::from(encode_event(
        topic,
        seq,
        EventKind::ResyncRequired,
        Value::Null,
        None,
    ))
}

/// The `lil/event` line of `data`; an event (`kind` [`EventKind::Event`]) carries `v` and
/// `span` (module docs), a snapshot and a `resync_required` neither.
fn encode_event(
    topic: &str,
    seq: u64,
    kind: EventKind,
    data: Value,
    span: Option<&SpanFields>,
) -> String {
    let is_event = kind == EventKind::Event;
    let params = EventParams {
        topic: topic.to_string(),
        seq,
        kind,
        data,
        v: is_event.then_some(events_registry::REGISTRY_VERSION),
        span: span.filter(|_| is_event).cloned(),
    };
    let params = serde_json::to_value(&params).expect("EventParams serialise");
    encode_notification(method::EVENT, &params)
}

/// A client's forwarder: moves its queued events into `outbound`, in order, until `stop` is
/// cancelled or `outbound` closes. No lock is held across an `.await`.
async fn forward<L>(
    pending: Arc<Pending>,
    stop: CancellationToken,
    outbound: mpsc::Sender<L>,
    shape: Option<LineShape>,
) where
    L: From<String> + Send + 'static,
{
    loop {
        let next = pending.lock().pop_front();
        match next {
            Some(item) => {
                let line = shape
                    .as_ref()
                    .and_then(|s| s(&item.topic, &item.line))
                    .unwrap_or_else(|| item.line.to_string());
                tokio::select! {
                    biased;
                    () = stop.cancelled() => return,
                    sent = outbound.send(line.into()) => {
                        if sent.is_err() {
                            return; // the connection's writer is gone
                        }
                    }
                }
            }
            None => {
                tokio::select! {
                    biased;
                    () = stop.cancelled() => return,
                    () = outbound.closed() => return,
                    () = pending.wake.notified() => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use lil_protocol::{CLIENT_QUEUE, CLIENT_QUEUE_BYTES, EventKind, EventParams, method};
    use lil_testkit::FakeClock;
    use serde_json::{Value, json};
    use tokio::sync::mpsc;

    use super::*;

    /// A failure deadline only, never a measurement (QA-031).
    const DEADLINE: Duration = Duration::from_secs(30);

    /// A bus for the tests of the bus itself, which publish any data on any topic: an
    /// undeclared event is counted, not fatal (module docs).
    fn bus() -> (Arc<FakeClock>, EventBus) {
        let clock = FakeClock::new();
        let bus = EventBus::new(clock.clone());
        bus.behave_as_stable();
        (clock, bus)
    }

    fn names(topics: &[&str]) -> Vec<String> {
        topics.iter().map(|t| (*t).to_string()).collect()
    }

    fn cursors(pairs: &[(&str, u64)]) -> BTreeMap<String, u64> {
        pairs.iter().map(|(t, s)| ((*t).to_string(), *s)).collect()
    }

    fn state(topic: &str, seq: u64) -> TopicState {
        TopicState {
            topic: topic.into(),
            seq,
        }
    }

    /// An event as the bus sends it outside any span: an event (not a snapshot or a
    /// `resync_required`) carries the registry version.
    fn event(topic: &str, seq: u64, kind: EventKind, data: Value) -> EventParams {
        EventParams {
            topic: topic.into(),
            seq,
            kind,
            data,
            v: (kind == EventKind::Event).then_some(events_registry::REGISTRY_VERSION),
            span: None,
        }
    }

    /// The `lil/event` params of an outbound line.
    fn parse_line(line: &str) -> EventParams {
        let message: Value = serde_json::from_str(line).expect("a JSON line");
        assert_eq!(message["method"], method::EVENT, "{line}");
        serde_json::from_value(message["params"].clone()).expect("EventParams")
    }

    /// The next line on `rx`; the timeout is a hang guard only.
    async fn next_line(rx: &mut mpsc::Receiver<String>) -> Option<String> {
        tokio::time::timeout(DEADLINE, rx.recv())
            .await
            .expect("no outbound line within the deadline")
    }

    /// Waits (yielding, no sleeps) until `client`'s bus queue is empty: its forwarder has
    /// taken everything queued.
    async fn drained(bus: &EventBus, client: ClientId) {
        tokio::time::timeout(DEADLINE, async {
            while bus.queued(client) > 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the forwarder did not take the queued events");
    }

    struct Fixed(&'static str);

    impl SnapshotProvider for Fixed {
        fn snapshot<'a>(
            &'a self,
            topic: &'a str,
        ) -> Pin<Box<dyn Future<Output = Value> + Send + 'a>> {
            Box::pin(async move { json!({"provider": self.0, "topic": topic}) })
        }
    }

    #[tokio::test] // spec: ARCH-032
    async fn seq_is_per_topic_and_monotonic() {
        let (_clock, bus) = bus();
        assert_eq!(bus.publish("test:a", json!(1)), 1);
        assert_eq!(bus.publish("test:a", json!(2)), 2);
        assert_eq!(bus.publish("test:b", json!(1)), 1);
        assert_eq!(bus.publish("test:a", json!(3)), 3);
        assert_eq!(bus.publish("test:b", json!(2)), 2);
        // `lil/subscribe` reports each topic's current seq; a topic never published is at 0.
        let states = bus
            .subscribe(1, &names(&["test:a", "test:b", "jobs"]), &cursors(&[]))
            .await;
        assert_eq!(
            states,
            [state("test:a", 3), state("test:b", 2), state("jobs", 0)]
        );
        // Live events only: nothing was queued, and the next one continues the sequence.
        assert_eq!(bus.queued(1), 0);
        assert_eq!(bus.publish("jobs", json!("x")), 1);
        assert_eq!(bus.publish("test:a", json!(4)), 4);
        assert_eq!(
            bus.queued_events(1),
            [
                event("jobs", 1, EventKind::Event, json!("x")),
                event("test:a", 4, EventKind::Event, json!(4)),
            ]
        );
    }

    #[tokio::test] // spec: ARCH-032, CORE-012
    async fn replay_from_cursor() {
        let (clock, bus) = bus();
        for n in 1..=3 {
            bus.publish("test:a", json!({"n": n}));
            clock.advance(Duration::from_secs(10));
        }
        // A cursor inside the history replays what came after it, in order.
        let states = bus
            .subscribe(1, &names(&["test:a"]), &cursors(&[("test:a", 1)]))
            .await;
        assert_eq!(states, [state("test:a", 3)]);
        assert_eq!(
            bus.queued_events(1),
            [
                event("test:a", 2, EventKind::Event, json!({"n": 2})),
                event("test:a", 3, EventKind::Event, json!({"n": 3})),
            ]
        );
        // A cursor of 0 replays everything retained.
        bus.subscribe(2, &names(&["test:a"]), &cursors(&[("test:a", 0)]))
            .await;
        let seqs: Vec<u64> = bus.queued_events(2).iter().map(|e| e.seq).collect();
        assert_eq!(seqs, [1, 2, 3]);
        // A cursor at the current seq replays nothing; neither does no cursor.
        bus.subscribe(3, &names(&["test:a"]), &cursors(&[("test:a", 3)]))
            .await;
        bus.subscribe(4, &names(&["test:a"]), &cursors(&[])).await;
        assert_eq!(bus.queued(3), 0);
        assert_eq!(bus.queued(4), 0);
        // Live events follow the replay.
        bus.publish("test:a", json!({"n": 4}));
        let seqs: Vec<u64> = bus.queued_events(1).iter().map(|e| e.seq).collect();
        assert_eq!(seqs, [2, 3, 4]);
        assert_eq!(bus.queued(3), 1);
        assert_eq!(bus.queued(4), 1);
    }

    #[tokio::test] // spec: ARCH-032, CORE-012
    async fn cursor_older_than_ten_minutes_gets_snapshot() {
        let (clock, bus) = bus();
        bus.register_snapshot("test:", Arc::new(Fixed("test")));
        bus.register_snapshot("test:a", Arc::new(Fixed("test:a")));
        bus.publish("test:a", json!(1));
        bus.publish("test:a", json!(2));
        bus.publish("test:b", json!(1));
        clock.advance(Duration::from_secs(601));
        // The history no longer covers seq 2: one snapshot, at the current seq, from the
        // provider with the longest matching prefix.
        let states = bus
            .subscribe(
                1,
                &names(&["test:a", "test:b"]),
                &cursors(&[("test:a", 1), ("test:b", 0)]),
            )
            .await;
        assert_eq!(states, [state("test:a", 2), state("test:b", 1)]);
        assert_eq!(
            bus.queued_events(1),
            [
                event(
                    "test:a",
                    2,
                    EventKind::Snapshot,
                    json!({"provider": "test:a", "topic": "test:a"})
                ),
                event(
                    "test:b",
                    1,
                    EventKind::Snapshot,
                    json!({"provider": "test", "topic": "test:b"})
                ),
            ]
        );
        // The sequence goes on after the history expired.
        assert_eq!(bus.publish("test:a", json!(3)), 3);
    }

    #[tokio::test] // spec: ARCH-032, CORE-012
    async fn cursor_older_without_provider_gets_resync_required() {
        let (clock, bus) = bus();
        bus.register_snapshot("other:", Arc::new(Fixed("other")));
        bus.publish("jobs", json!(1));
        bus.publish("jobs", json!(2));
        clock.advance(Duration::from_secs(601));
        bus.publish("jobs", json!(3));
        // Seq 3 is retained, seq 2 is not: the cursor 1 is not covered.
        bus.subscribe(1, &names(&["jobs"]), &cursors(&[("jobs", 1)]))
            .await;
        assert_eq!(
            bus.queued_events(1),
            [event("jobs", 3, EventKind::ResyncRequired, Value::Null)]
        );
        // The cursor 2 is: seq 3 is replayed.
        bus.subscribe(2, &names(&["jobs"]), &cursors(&[("jobs", 2)]))
            .await;
        assert_eq!(
            bus.queued_events(2),
            [event("jobs", 3, EventKind::Event, json!(3))]
        );
    }

    #[tokio::test] // spec: ARCH-032
    async fn cursor_from_the_future_gets_resync_required() {
        let (_clock, bus) = bus();
        bus.publish("test:a", json!(1));
        // A cursor from an earlier core instance: beyond the current seq.
        let states = bus
            .subscribe(
                1,
                &names(&["test:a", "test:new"]),
                &cursors(&[("test:a", 5), ("test:new", 2)]),
            )
            .await;
        assert_eq!(states, [state("test:a", 1), state("test:new", 0)]);
        assert_eq!(
            bus.queued_events(1),
            [
                event("test:a", 1, EventKind::ResyncRequired, Value::Null),
                event("test:new", 0, EventKind::ResyncRequired, Value::Null),
            ]
        );
    }

    #[tokio::test] // spec: ARCH-032
    async fn overflow_clears_queue_and_sends_resync_required_once_per_topic() {
        let (_clock, bus) = bus();
        // An outbound channel of capacity 1 whose receiver is never read.
        let (tx, _rx) = mpsc::channel(1);
        bus.attach(7, tx);
        bus.subscribe(7, &names(&["test:a", "test:b"]), &cursors(&[]))
            .await;
        // Two events leave the bus queue: one fills the channel, the forwarder holds the other
        // in a `send` that never completes.
        bus.publish("test:a", json!(1));
        bus.publish("test:b", json!(1));
        drained(&bus, 7).await;
        // The bus queue fills up...
        for n in 0..CLIENT_QUEUE {
            let topic = if n % 2 == 0 { "test:a" } else { "test:b" };
            bus.publish(topic, json!(n));
        }
        assert_eq!(bus.queued(7), CLIENT_QUEUE);
        // ...and one more event overflows it (CLIENT_QUEUE + 1 + 2 published in all).
        bus.publish("test:a", json!("overflow"));
        // Only `resync_required`, exactly one per subscribed topic, at its current seq (P9).
        assert_eq!(bus.queued(7), 2);
        assert_eq!(
            bus.queued_events(7),
            [
                event("test:a", 514, EventKind::ResyncRequired, Value::Null),
                event("test:b", 513, EventKind::ResyncRequired, Value::Null),
            ]
        );
        // Later events queue normally behind them.
        bus.publish("test:b", json!("after"));
        assert_eq!(bus.queued(7), 3);
        // The events the full queue held and the one that didn't fit are counted (QA-117).
        assert_eq!(
            bus.dropped(),
            Dropped {
                client_queue_full: u64::try_from(CLIENT_QUEUE).unwrap() + 1,
                payload_too_large: 0,
                store_queue_full: 0,
            }
        );
        // A second overflow counts only the events it loses, not the two resyncs it held.
        for n in 0..CLIENT_QUEUE - 3 {
            bus.publish("test:a", json!(n));
        }
        assert_eq!(bus.queued(7), CLIENT_QUEUE);
        bus.publish("test:a", json!("overflow again"));
        let events_lost = u64::try_from(CLIENT_QUEUE - 2).unwrap() + 1;
        assert_eq!(
            bus.dropped().client_queue_full,
            u64::try_from(CLIENT_QUEUE).unwrap() + 1 + events_lost
        );
    }

    /// The queue is bounded in bytes as well as in events: large events overflow it long
    /// before 1,024 of them are queued (ARCH-025's "bounded in bytes").
    #[tokio::test] // spec: ARCH-032, ARCH-025
    async fn a_queue_of_large_events_overflows_by_bytes() {
        let (_clock, bus) = bus();
        let (tx, _rx) = mpsc::channel(1);
        bus.attach(7, tx);
        bus.subscribe(7, &names(&["test:a"]), &cursors(&[])).await;
        bus.publish("test:a", json!(1));
        bus.publish("test:a", json!(2));
        drained(&bus, 7).await;
        let big = "x".repeat(1024 * 1024);
        let fit = CLIENT_QUEUE_BYTES / (big.len() + 100);
        assert!(fit < CLIENT_QUEUE, "the byte bound comes first here");
        for _ in 0..fit - 1 {
            bus.publish("test:a", json!(big));
        }
        assert_eq!(bus.queued(7), fit - 1);
        // The events whose bytes pass the bound overflow it: only `resync_required` is left.
        bus.publish("test:a", json!(big));
        bus.publish("test:a", json!(big));
        let queued = bus.queued_events(7);
        assert!(
            queued.len() <= 2 && queued.iter().any(|e| e.kind == EventKind::ResyncRequired),
            "{} queued",
            queued.len()
        );
    }

    #[tokio::test] // spec: ARCH-032
    async fn responses_are_not_dropped_by_event_overflow() {
        let (_clock, bus) = bus();
        let (tx, mut rx) = mpsc::channel(1);
        // The connection's own sender, which responses use.
        let responses = tx.clone();
        bus.attach(3, tx);
        bus.subscribe(3, &names(&["test:a"]), &cursors(&[])).await;
        bus.publish("test:a", json!(0));
        drained(&bus, 3).await;
        // Seq 1 fills the channel. Overflow the client's bus queue with seqs 2..=1026;
        // `publish` never waits on the slow client.
        for n in 1..=CLIENT_QUEUE + 1 {
            bus.publish("test:a", json!(n));
        }
        assert_eq!(
            bus.queued_events(3),
            [event(
                "test:a",
                1026,
                EventKind::ResyncRequired,
                Value::Null
            )]
        );
        // A response queued meanwhile reaches the writer.
        let response = tokio::spawn(async move {
            responses
                .send(r#"{"jsonrpc":"2.0","id":1,"result":{"status":"ok"}}"#.to_string())
                .await
        });
        let mut events = Vec::new();
        let mut saw_response = false;
        while !(saw_response && events.len() == 2) {
            let line = next_line(&mut rx).await.expect("the channel stays open");
            if line.contains(r#""id":1"#) {
                assert!(!saw_response, "the response arrived twice");
                saw_response = true;
            } else {
                events.push(parse_line(&line));
            }
        }
        response.await.unwrap().expect("the response was queued");
        // The events the client got: the one already out of the bus, then the resync.
        let kinds: Vec<(u64, EventKind)> = events.iter().map(|e| (e.seq, e.kind)).collect();
        assert_eq!(
            kinds,
            [(1, EventKind::Event), (1026, EventKind::ResyncRequired)]
        );
    }

    #[tokio::test] // spec: ARCH-032
    async fn unsubscribe_stops_delivery_and_returns_removed_topics() {
        let (_clock, bus) = bus();
        let (tx, mut rx) = mpsc::channel(16);
        bus.attach(5, tx);
        bus.subscribe(5, &names(&["test:a", "test:b"]), &cursors(&[]))
            .await;
        bus.publish("test:a", json!("a1"));
        assert_eq!(parse_line(&next_line(&mut rx).await.unwrap()).seq, 1);

        // Only topics the client had are reported, in the order asked.
        let removed = bus.unsubscribe(5, &names(&["test:c", "test:a", "test:a"]));
        assert_eq!(removed, ["test:a"]);
        assert!(bus.unsubscribe(5, &names(&["test:a"])).is_empty());

        // `test:a` is no longer delivered; `test:b`, published after it, still is, so the next
        // line on the connection shows that `test:a` was skipped.
        bus.publish("test:a", json!("a2"));
        bus.publish("test:b", json!("b1"));
        let next = parse_line(&next_line(&mut rx).await.unwrap());
        assert_eq!(next, event("test:b", 1, EventKind::Event, json!("b1")));
        assert_eq!(bus.queued(5), 0);
    }

    #[tokio::test] // spec: ARCH-025, ARCH-032
    async fn oversized_event_becomes_resync_required() {
        let (_clock, bus) = bus();
        let (tx, mut rx) = mpsc::channel(16);
        bus.attach(6, tx);
        bus.subscribe(6, &names(&["test:a"]), &cursors(&[])).await;

        // An event whose line would pass the 4 MiB cap is never sent: the subscriber gets
        // resync_required for its topic and seq instead, and later events flow as usual.
        let seq = bus.publish("test:a", json!("x".repeat(lil_protocol::MAX_LINE_BYTES)));
        assert_eq!(bus.dropped().payload_too_large, 1, "counted (QA-117)");
        let line = next_line(&mut rx).await.unwrap();
        assert!(lil_protocol::fits_line(&line), "{} bytes", line.len());
        assert_eq!(
            parse_line(&line),
            event("test:a", seq, EventKind::ResyncRequired, Value::Null)
        );
        bus.publish("test:a", json!("small"));
        assert_eq!(
            parse_line(&next_line(&mut rx).await.unwrap()),
            event("test:a", seq + 1, EventKind::Event, json!("small"))
        );

        // A replay from the history gets the same replacement.
        bus.subscribe(7, &names(&["test:a"]), &cursors(&[("test:a", 0)]))
            .await;
        assert_eq!(
            bus.queued_events(7),
            [
                event("test:a", seq, EventKind::ResyncRequired, Value::Null),
                event("test:a", seq + 1, EventKind::Event, json!("small")),
            ]
        );
        // The replay reuses the replaced line: still one event dropped, none by a full queue.
        assert_eq!(
            bus.dropped(),
            Dropped {
                client_queue_full: 0,
                payload_too_large: 1,
                store_queue_full: 0,
            }
        );
    }

    #[tokio::test] // spec: ARCH-032
    async fn unsubscribe_drops_queued_events_of_removed_topics() {
        let (_clock, bus) = bus();
        bus.subscribe(1, &names(&["test:a", "test:b"]), &cursors(&[]))
            .await;
        bus.publish("test:a", json!(1));
        bus.publish("test:b", json!(1));
        bus.unsubscribe(1, &names(&["test:a"]));
        assert_eq!(
            bus.queued_events(1),
            [event("test:b", 1, EventKind::Event, json!(1))]
        );
    }

    #[tokio::test] // spec: ARCH-032
    async fn dropped_client_is_forgotten() {
        let (_clock, bus) = bus();
        let (tx, mut rx) = mpsc::channel(16);
        bus.attach(9, tx);
        bus.subscribe(9, &names(&["test:a"]), &cursors(&[("test:a", 0)]))
            .await;
        bus.drop_client(9);
        // Its forwarder has stopped: it dropped the only sender, so the channel ends.
        assert_eq!(next_line(&mut rx).await, None);
        // Nothing is queued for it any more, and publishing goes on.
        assert_eq!(bus.publish("test:a", json!(1)), 1);
        assert_eq!(bus.queued(9), 0);
        assert!(bus.unsubscribe(9, &names(&["test:a"])).is_empty());
        // Dropping an unknown client is harmless.
        bus.drop_client(9);
        bus.drop_client(10);
    }

    #[tokio::test] // spec: ARCH-032
    async fn forwarder_ends_when_the_outbound_channel_closes() {
        let (_clock, bus) = bus();
        let (tx, rx) = mpsc::channel(16);
        let watch = tx.clone();
        bus.attach(2, tx);
        drop(rx);
        // The forwarder notices the closed channel while idle and drops its sender.
        tokio::time::timeout(DEADLINE, async {
            while watch.strong_count() > 1 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the forwarder did not end");
    }

    #[tokio::test] // spec: ARCH-032
    async fn replay_overflow_leaves_only_resync_required_once_per_topic() {
        let (_clock, bus) = bus();
        // The queue is 3 short of full with live `test:b` events.
        bus.subscribe(1, &names(&["test:b"]), &cursors(&[])).await;
        for n in 0..CLIENT_QUEUE - 3 {
            bus.publish("test:b", json!(n));
        }
        for n in 1..=10 {
            bus.publish("test:a", json!(n));
        }
        bus.publish("test:c", json!(1));
        bus.publish("test:c", json!(2));
        assert_eq!(bus.queued(1), CLIENT_QUEUE - 3);
        // Replaying ten `test:a` events overflows it on the fourth; the replay stops there,
        // and `test:c`, later in the same call, replays nothing either (P9).
        let states = bus
            .subscribe(
                1,
                &names(&["test:a", "test:c"]),
                &cursors(&[("test:a", 0), ("test:c", 0)]),
            )
            .await;
        assert_eq!(states, [state("test:a", 10), state("test:c", 2)]);
        assert_eq!(
            bus.queued_events(1),
            [
                event("test:a", 10, EventKind::ResyncRequired, Value::Null),
                event("test:b", 1021, EventKind::ResyncRequired, Value::Null),
                event("test:c", 2, EventKind::ResyncRequired, Value::Null),
            ]
        );
        // Live events queue normally behind the resyncs.
        bus.publish("test:a", json!(11));
        assert_eq!(bus.queued(1), 4);
    }

    #[tokio::test] // spec: ARCH-032
    async fn resubscribing_does_not_replay_a_topic_already_subscribed() {
        let (_clock, bus) = bus();
        bus.subscribe(1, &names(&["test:a"]), &cursors(&[])).await;
        for n in 1..=3 {
            bus.publish("test:a", json!(n));
        }
        bus.publish("test:b", json!(1));
        assert_eq!(bus.queued(1), 3);
        // `test:a` is subscribed already: its cursor (and a future one) replays nothing, but its
        // state is reported. `test:b` is new and replays from its cursor.
        let states = bus
            .subscribe(
                1,
                &names(&["test:a", "test:b"]),
                &cursors(&[("test:a", 0), ("test:b", 0)]),
            )
            .await;
        assert_eq!(states, [state("test:a", 3), state("test:b", 1)]);
        let seen: Vec<(String, u64, EventKind)> = bus
            .queued_events(1)
            .into_iter()
            .map(|e| (e.topic, e.seq, e.kind))
            .collect();
        assert_eq!(
            seen,
            [
                ("test:a".to_string(), 1, EventKind::Event),
                ("test:a".to_string(), 2, EventKind::Event),
                ("test:a".to_string(), 3, EventKind::Event),
                ("test:b".to_string(), 1, EventKind::Event),
            ]
        );
        let states = bus
            .subscribe(1, &names(&["test:a"]), &cursors(&[("test:a", 99)]))
            .await;
        assert_eq!(states, [state("test:a", 3)]);
        assert_eq!(bus.queued(1), 4);
    }

    /// Checkpoint A I1: a topic nothing publishes to any more is pruned by the sweep a publish
    /// on another topic runs; its seq stays.
    #[tokio::test] // spec: ARCH-032, CORE-012
    async fn a_quiet_topics_history_is_swept_by_a_publish_elsewhere() {
        let (clock, bus) = bus();
        for n in 0..5 {
            bus.publish("test:quiet", json!(n));
        }
        assert_eq!(bus.retained("test:quiet"), 5);
        clock.advance(Duration::from_secs(HISTORY_SECS + 1));
        bus.publish("jobs", json!("elsewhere"));
        assert_eq!(
            bus.retained("test:quiet"),
            0,
            "swept without a publish of its own"
        );
        assert_eq!(bus.retained("jobs"), 1);
        let states = bus
            .subscribe(1, &names(&["test:quiet"]), &cursors(&[]))
            .await;
        assert_eq!(states, [state("test:quiet", 5)], "the seq is kept");
        assert_eq!(bus.publish("test:quiet", json!(5)), 6);
    }

    /// Review M-4: a per-job topic (`job:`, `preview:`) that no client follows is forgotten
    /// once the sweep empties it; one a client follows, and any other topic, keeps its seq.
    #[tokio::test] // spec: ARCH-032, CORE-012
    async fn an_emptied_per_job_topic_nobody_follows_is_forgotten() {
        let (clock, bus) = bus();
        bus.subscribe(1, &names(&["job:j_2"]), &cursors(&[])).await;
        for topic in ["job:j_1", "preview:j_1", "job:j_2", "test:other"] {
            bus.publish(topic, json!(1));
        }
        clock.advance(Duration::from_secs(HISTORY_SECS + 1));
        bus.publish("jobs", json!("elsewhere"));
        assert!(!bus.knows("job:j_1"));
        assert!(!bus.knows("preview:j_1"));
        assert!(bus.knows("job:j_2"), "a client follows it");
        assert!(bus.knows("test:other"), "not a per-job topic");
        // Its seq stays as a tombstone: a cursor at it has missed nothing, one ahead of it is
        // resynced (re-review fix I-1).
        let states = bus
            .subscribe(2, &names(&["job:j_1"]), &cursors(&[("job:j_1", 1)]))
            .await;
        assert_eq!(states, [state("job:j_1", 1)]);
        assert!(bus.queued_events(2).is_empty());
        bus.subscribe(3, &names(&["preview:j_1"]), &cursors(&[("preview:j_1", 7)]))
            .await;
        assert_eq!(
            bus.queued_events(3),
            [event(
                "preview:j_1",
                1,
                EventKind::ResyncRequired,
                Value::Null
            )]
        );
    }

    /// Re-review I-1: once a forgotten topic's tombstone is evicted, an old cursor of it gets
    /// `resync_required`, never a replay: while the topic isn't live, after it is published
    /// again (its numbering starts above every evicted seq), and for a topic never seen.
    #[tokio::test] // spec: ARCH-032, CORE-012
    async fn an_evicted_tombstone_falls_back_to_resync() {
        let (clock, bus) = bus();
        bus.keep_tombstones(1);
        let sweep = || {
            clock.advance(Duration::from_secs(HISTORY_SECS + 1));
            bus.publish("jobs", json!("elsewhere"));
        };
        for n in 1..=3 {
            bus.publish("job:j_1", json!(n));
        }
        sweep();
        bus.publish("job:j_2", json!(1));
        sweep(); // j_2's tombstone evicts j_1's
        let resynced = |client: ClientId, topic: &str, seq: u64| {
            assert_eq!(
                bus.queued_events(client),
                [event(topic, seq, EventKind::ResyncRequired, Value::Null)],
                "client {client}"
            );
        };
        // Not live, no tombstone.
        bus.subscribe(1, &names(&["job:j_1"]), &cursors(&[("job:j_1", 2)]))
            .await;
        resynced(1, "job:j_1", 3);
        bus.drop_client(1);
        // Published again: on from the evicted seqs, so the old cursor is older than it.
        for n in 1..=2 {
            bus.publish("job:j_1", json!({"new": n}));
        }
        bus.subscribe(2, &names(&["job:j_1"]), &cursors(&[("job:j_1", 2)]))
            .await;
        resynced(2, "job:j_1", 5);
        // A cursor at the old end has missed nothing: it gets the new events.
        bus.subscribe(3, &names(&["job:j_1"]), &cursors(&[("job:j_1", 3)]))
            .await;
        let seqs: Vec<u64> = bus.queued_events(3).iter().map(|e| e.seq).collect();
        assert_eq!(seqs, [4, 5]);
        // A topic never seen starts at the base too.
        bus.subscribe(4, &names(&["job:j_9"]), &cursors(&[("job:j_9", 1)]))
            .await;
        resynced(4, "job:j_9", 3);
    }

    /// Re-review I-1 (the reviewer's probe): a client follows `job:j_1` to seq 3 and leaves;
    /// the topic is forgotten; the job then publishes five events. A client coming back with
    /// cursor 3 gets all five, numbered on from 3, never just the tail of a new numbering.
    #[tokio::test] // spec: ARCH-032, CORE-012
    async fn a_returning_cursor_of_a_forgotten_topic_misses_nothing() {
        let (clock, bus) = bus();
        bus.subscribe(1, &names(&["job:j_1"]), &cursors(&[])).await;
        for n in 1..=3 {
            bus.publish("job:j_1", json!({"old": n}));
        }
        bus.drop_client(1);
        clock.advance(Duration::from_secs(HISTORY_SECS + 1));
        bus.publish("jobs", json!("elsewhere"));
        assert!(!bus.knows("job:j_1"), "forgotten");
        for n in 1..=5 {
            bus.publish("job:j_1", json!({"new": n}));
        }
        let states = bus
            .subscribe(2, &names(&["job:j_1"]), &cursors(&[("job:j_1", 3)]))
            .await;
        assert_eq!(states, [state("job:j_1", 8)]);
        let got: Vec<(u64, Value)> = bus
            .queued_events(2)
            .into_iter()
            .map(|e| (e.seq, e.data))
            .collect();
        let want: Vec<(u64, Value)> = (1..=5).map(|n| (3 + n, json!({"new": n}))).collect();
        assert_eq!(got, want);
    }

    /// Re-review 2 M-1: a subscribe makes no lasting entry for a topic nothing publishes on:
    /// it is answered from the tombstones and the base, and the entry is made by the first
    /// publish, which continues from the tombstone.
    #[tokio::test] // spec: ARCH-032
    async fn a_subscribe_makes_no_entry_for_a_topic_nothing_publishes_on() {
        let (clock, bus) = bus();
        bus.publish("job:j_1", json!(1));
        clock.advance(Duration::from_secs(HISTORY_SECS + 1));
        bus.publish("jobs", json!("elsewhere"));
        let states = bus
            .subscribe(
                1,
                &names(&["x:never", "job:never", "job:j_1"]),
                &cursors(&[]),
            )
            .await;
        assert_eq!(
            states,
            [
                state("x:never", 0),
                state("job:never", 0),
                state("job:j_1", 1)
            ]
        );
        bus.drop_client(1);
        for topic in ["x:never", "job:never", "job:j_1"] {
            assert!(!bus.knows(topic), "{topic}");
        }
        assert_eq!(bus.publish("job:j_1", json!(2)), 2, "on from its tombstone");
        assert!(bus.knows("job:j_1"));
    }

    /// Checkpoint A I1: a `preview:<job_id>` topic keeps only its newest frame.
    #[tokio::test] // spec: ARCH-032
    async fn a_preview_topic_keeps_only_its_newest_frame() {
        let (_clock, bus) = bus();
        for n in 1..=3 {
            bus.publish("preview:j_1", json!({"n": n}));
        }
        assert_eq!(bus.retained("preview:j_1"), 1);
        bus.subscribe(1, &names(&["preview:j_1"]), &cursors(&[("preview:j_1", 2)]))
            .await;
        assert_eq!(
            bus.queued_events(1),
            [event("preview:j_1", 3, EventKind::Event, json!({"n": 3}))]
        );
        // Other topics keep their whole history.
        for n in 1..=3 {
            bus.publish("job:j_1", json!(n));
        }
        assert_eq!(bus.retained("job:j_1"), 3);
    }

    #[tokio::test] // spec: CORE-012, QA-031
    async fn utc_jump_does_not_expire_history() {
        let (clock, bus) = bus();
        bus.publish("test:a", json!(1));
        clock.advance(Duration::from_secs(599));
        // The wall clock jumps back, then far ahead; only monotonic time counts.
        clock.shift_utc(-3600);
        bus.subscribe(1, &names(&["test:a"]), &cursors(&[("test:a", 0)]))
            .await;
        assert_eq!(
            bus.queued_events(1),
            [event("test:a", 1, EventKind::Event, json!(1))]
        );
        clock.shift_utc(7200);
        bus.publish("test:b", json!(1));
        bus.subscribe(2, &names(&["test:a"]), &cursors(&[("test:a", 0)]))
            .await;
        assert_eq!(
            bus.queued_events(2),
            [event("test:a", 1, EventKind::Event, json!(1))]
        );
        // Past 600 s of monotonic time it is gone.
        clock.advance(Duration::from_secs(2));
        bus.subscribe(3, &names(&["test:a"]), &cursors(&[("test:a", 0)]))
            .await;
        assert_eq!(
            bus.queued_events(3),
            [event("test:a", 1, EventKind::ResyncRequired, Value::Null)]
        );
    }

    /// An asset's topic, as the core names it.
    const KITE_TOPIC: &str = "asset:lil://0123456789abcdef/sketchbook/prop_kite";

    /// The `asset_changed` announcement of a `change` on [`KITE_TOPIC`].
    fn kite_changed(change: &str) -> Value {
        json!({"kind": "asset_changed", "project": "sketchbook", "asset_id": "prop_kite",
               "change": change})
    }

    /// `(topic, kind, data)` of each event waiting in `client`'s queue; `seq` is left out (it
    /// is per topic and says nothing about the order across topics).
    fn queued_data(bus: &EventBus, client: ClientId) -> Vec<(String, EventKind, Value)> {
        bus.queued_events(client)
            .into_iter()
            .map(|e| (e.topic, e.kind, e.data))
            .collect()
    }

    #[tokio::test] // spec: ARCH-032, ARCH-044
    async fn an_asset_event_is_followed_by_asset_changed_on_workspace() {
        let (_clock, bus) = bus();
        // One client follows both topics, one only `workspace`, one only the asset.
        bus.subscribe(1, &names(&[KITE_TOPIC, "workspace"]), &cursors(&[]))
            .await;
        bus.subscribe(2, &names(&["workspace"]), &cursors(&[]))
            .await;
        bus.subscribe(3, &names(&[KITE_TOPIC]), &cursors(&[])).await;
        // Each kind the core publishes on an asset's topic today, and one it doesn't yet.
        let kinds = [
            "created",
            "candidate_run",
            "version_sealed",
            "restored",
            "status",
            "deprecated",
            "manifest",
            "mark",
            "moved",
            "trashed",
            "untrashed",
            "human_edit",
            "missing",
            "needs_repair",
            "a_later_kind",
        ];
        let (mut both, mut workspace, mut asset) = (Vec::new(), Vec::new(), Vec::new());
        for (n, kind) in kinds.iter().enumerate() {
            let data = json!({"kind": kind, "detail": n});
            let seq = bus.publish(KITE_TOPIC, data.clone());
            assert_eq!(seq, n as u64 + 1, "publish returns the asset topic's seq");
            let mirrored = (
                "workspace".to_string(),
                EventKind::Event,
                kite_changed(kind),
            );
            let own = (KITE_TOPIC.to_string(), EventKind::Event, data);
            // The asset's event, then its announcement, back to back.
            both.extend([own.clone(), mirrored.clone()]);
            workspace.push(mirrored);
            asset.push(own);
        }
        assert_eq!(queued_data(&bus, 1), both);
        assert_eq!(queued_data(&bus, 2), workspace);
        assert_eq!(queued_data(&bus, 3), asset);
        // Each announcement is an event of `workspace` itself, kept in its history.
        assert_eq!(bus.retained("workspace"), kinds.len());
    }

    #[tokio::test] // spec: ARCH-032
    async fn an_event_without_a_kind_is_not_mirrored() {
        let (_clock, bus) = bus();
        bus.subscribe(1, &names(&[KITE_TOPIC, "workspace"]), &cursors(&[]))
            .await;
        let without = [
            json!(1),
            json!("created"),
            Value::Null,
            json!(["created"]),
            json!({"n": 1}),
            json!({"kind": 5}),
            json!({"kind": null}),
            json!({"kind": {"name": "created"}}),
        ];
        for data in &without {
            bus.publish(KITE_TOPIC, data.clone());
        }
        let expected: Vec<(String, EventKind, Value)> = without
            .iter()
            .map(|d| (KITE_TOPIC.to_string(), EventKind::Event, d.clone()))
            .collect();
        assert_eq!(queued_data(&bus, 1), expected);
        assert!(!bus.knows("workspace"), "nothing was published on it");
    }

    #[tokio::test] // spec: ARCH-032
    async fn a_thousand_asset_events_do_not_overflow_a_draining_subscriber() {
        const EVENTS: usize = 1000;
        let (_clock, bus) = bus();
        let (tx, mut rx) = mpsc::channel(16);
        bus.attach(1, tx);
        bus.subscribe(1, &names(&[KITE_TOPIC, "workspace"]), &cursors(&[]))
            .await;
        // The subscriber reads everything its forwarder sends.
        let reader = tokio::spawn(async move {
            let mut got = Vec::with_capacity(2 * EVENTS);
            while got.len() < 2 * EVENTS {
                match next_line(&mut rx).await {
                    Some(line) => got.push(parse_line(&line)),
                    None => break,
                }
            }
            got
        });
        // With their announcements, more events than a queue holds: only a client that keeps
        // up gets them all.
        const _: () = assert!(2 * EVENTS > CLIENT_QUEUE);
        for n in 0..EVENTS {
            bus.publish(KITE_TOPIC, json!({"kind": "mark", "n": n}));
            tokio::task::yield_now().await;
        }
        let got = tokio::time::timeout(DEADLINE, reader)
            .await
            .expect("the reader got every event")
            .unwrap();
        assert_eq!(got.len(), 2 * EVENTS);
        assert!(
            got.iter().all(|e| e.kind == EventKind::Event),
            "nothing overflowed into resync_required"
        );
        for (n, pair) in got.chunks(2).enumerate() {
            assert_eq!(
                (&pair[0].topic, pair[0].seq, &pair[0].data),
                (
                    &KITE_TOPIC.to_string(),
                    n as u64 + 1,
                    &json!({"kind": "mark", "n": n})
                )
            );
            assert_eq!(
                (&pair[1].topic, pair[1].seq, &pair[1].data),
                (
                    &"workspace".to_string(),
                    n as u64 + 1,
                    &kite_changed("mark")
                )
            );
        }
    }

    #[tokio::test] // spec: ARCH-032
    async fn other_topics_are_not_mirrored() {
        let (_clock, bus) = bus();
        let topics = ["jobs", "project:sketchbook", "workspace", "thumbs"];
        bus.subscribe(1, &names(&topics), &cursors(&[])).await;
        for topic in topics {
            bus.publish(topic, json!({"kind": "status", "asset_id": "prop_kite"}));
        }
        // `workspace` holds the one event published on it, and no announcement.
        let expected: Vec<(String, EventKind, Value)> = topics
            .iter()
            .map(|t| {
                (
                    (*t).to_string(),
                    EventKind::Event,
                    json!({"kind": "status", "asset_id": "prop_kite"}),
                )
            })
            .collect();
        assert_eq!(queued_data(&bus, 1), expected);
        assert_eq!(bus.retained("workspace"), 1);
    }

    #[tokio::test] // spec: ARCH-032
    async fn a_topic_that_is_not_an_asset_ref_is_left_alone() {
        let (_clock, bus) = bus();
        bus.subscribe(1, &names(&["workspace"]), &cursors(&[]))
            .await;
        for topic in [
            "asset:img/1.png",
            "asset:prop_kite",
            "asset:lil://0123456789abcdef/sketchbook",
            "asset:lil://0123456789abcdef/sketchbook/prop_kite/v1.0.0",
            "asset:lil://0123456789abcdef//prop_kite",
            "asset:lil:///sketchbook/prop_kite",
            "asset:lil://0123456789abcdef/sketchbook/",
            "asset:ref://0123456789abcdef/sketchbook/prop_kite",
            "assets:lil://0123456789abcdef/sketchbook/prop_kite",
            "project:lil://0123456789abcdef/sketchbook/prop_kite",
        ] {
            bus.publish(topic, json!({"kind": "manifest"}));
        }
        assert_eq!(bus.queued(1), 0);
        assert!(!bus.knows("workspace"));
    }

    /// Review M-1: an asset's event and its announcement are queued under one hold of the bus
    /// lock, so a publisher on another thread never gets between them.
    #[tokio::test] // spec: ARCH-032
    async fn concurrent_publishers_keep_each_pair_back_to_back() {
        const THREADS: usize = 4;
        const EACH: usize = 120;
        // Every pair stays queued: no forwarder takes them, and the queue never overflows.
        const _: () = assert!(2 * THREADS * EACH <= CLIENT_QUEUE);
        let (_clock, bus) = bus();
        let topic = |t: usize| format!("asset:lil://0123456789abcdef/sketchbook/prop_{t}");
        let mut topics: Vec<String> = (0..THREADS).map(topic).collect();
        topics.push("workspace".to_string());
        bus.subscribe(1, &topics, &cursors(&[])).await;

        let start = std::sync::Barrier::new(THREADS);
        std::thread::scope(|s| {
            for t in 0..THREADS {
                let (bus, start, topic) = (&bus, &start, topic(t));
                s.spawn(move || {
                    start.wait();
                    for n in 0..EACH {
                        bus.publish(&topic, json!({"kind": "mark", "n": n}));
                    }
                });
            }
        });

        let queued = bus.queued_events(1);
        assert_eq!(queued.len(), 2 * THREADS * EACH);
        for pair in queued.chunks(2) {
            let (own, mirror) = (&pair[0], &pair[1]);
            let asset_id = own
                .topic
                .rsplit('/')
                .next()
                .filter(|_| own.topic.starts_with("asset:"))
                .unwrap_or_else(|| panic!("an asset's event first, not {own:?}"));
            assert_eq!(
                (mirror.topic.as_str(), &mirror.data),
                (
                    "workspace",
                    &json!({"kind": "asset_changed", "project": "sketchbook",
                            "asset_id": asset_id, "change": "mark"})
                ),
                "{own:?} is followed by its own announcement"
            );
        }
    }

    /// A snapshot provider that waits for `release` after telling `started`.
    struct Gated {
        started: Arc<Notify>,
        release: Arc<Notify>,
    }

    impl SnapshotProvider for Gated {
        fn snapshot<'a>(
            &'a self,
            topic: &'a str,
        ) -> Pin<Box<dyn Future<Output = Value> + Send + 'a>> {
            Box::pin(async move {
                self.started.notify_one();
                self.release.notified().await;
                json!({"topic": topic})
            })
        }
    }

    /// `*` and a per-job topic by name: the job's `progress`, which `*` leaves out, still
    /// comes through the name, and an event both cover comes once (module docs, "Every topic").
    #[tokio::test] // spec: APP-134, ARCH-032
    async fn every_topic_and_a_named_job_topic_bring_its_progress_once() {
        let (_clock, bus) = bus();
        bus.subscribe(1, &names(&[ALL_TOPICS, "job:j_1"]), &cursors(&[]))
            .await;
        bus.publish("job:j_1", json!({"kind": "progress", "value": 1, "max": 2}));
        bus.publish(
            "job:j_1",
            json!({"kind": "watchdog", "watchdog": "stalled"}),
        );
        let seqs: Vec<(String, u64)> = bus
            .queued_events(1)
            .into_iter()
            .map(|e| (e.topic, e.seq))
            .collect();
        assert_eq!(
            seqs,
            [("job:j_1".to_string(), 1), ("job:j_1".to_string(), 2)]
        );
    }

    /// A full queue gives `*` its own `resync_required`, at seq 0 (it has none of its own).
    #[tokio::test] // spec: APP-134, ARCH-032
    async fn every_topic_overflows_to_one_resync_required_on_every_topic() {
        let (_clock, bus) = bus();
        let (tx, _rx) = mpsc::channel(1);
        bus.attach(7, tx);
        bus.subscribe(7, &names(&[ALL_TOPICS]), &cursors(&[])).await;
        bus.publish("test:a", json!(1));
        bus.publish("test:b", json!(1));
        drained(&bus, 7).await;
        for n in 0..=CLIENT_QUEUE {
            bus.publish(if n % 2 == 0 { "test:a" } else { "test:b" }, json!(n));
        }
        assert_eq!(
            bus.queued_events(7),
            [event(ALL_TOPICS, 0, EventKind::ResyncRequired, Value::Null)]
        );
    }

    /// While a topic's snapshot is pending, `*` gets none of its events either; the catch-up
    /// queued behind the snapshot holds them, and stays `*`'s when the topic is unsubscribed
    /// before it is sent.
    #[tokio::test] // spec: APP-134, ARCH-032, CORE-012
    async fn a_snapshot_catch_up_stays_with_every_topic_past_an_unsubscribe() {
        let (clock, bus) = bus();
        let (started, release) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        bus.register_snapshot(
            "test:a",
            Arc::new(Gated {
                started: started.clone(),
                release: release.clone(),
            }),
        );
        bus.publish("test:a", json!(1));
        bus.publish("test:a", json!(2));
        clock.advance(Duration::from_secs(601));
        bus.subscribe(1, &names(&[ALL_TOPICS]), &cursors(&[])).await;
        let named = names(&["test:a"]);
        let since = cursors(&[("test:a", 1)]);
        tokio::join!(bus.subscribe(1, &named, &since), async {
            started.notified().await;
            bus.publish("test:a", json!(3));
            bus.publish("test:a", json!(4));
            release.notify_one();
        });
        assert_eq!(
            bus.queued_events(1),
            [
                event("test:a", 2, EventKind::Snapshot, json!({"topic": "test:a"})),
                event("test:a", 3, EventKind::Event, json!(3)),
                event("test:a", 4, EventKind::Event, json!(4)),
            ]
        );
        bus.unsubscribe(1, &named);
        assert_eq!(
            bus.queued_events(1),
            [
                event("test:a", 3, EventKind::Event, json!(3)),
                event("test:a", 4, EventKind::Event, json!(4)),
            ]
        );
    }
}
