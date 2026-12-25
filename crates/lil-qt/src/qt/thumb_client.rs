//! `Thumbs`, the QML singleton of module `Lilith.Core` that every panel's pictures come through
//! (APP-038; Appendix J "Thumbnails in the panels"): the process's one
//! [`ThumbClient`](crate::thumbs::ThumbClient), private to this module, and the only part that
//! calls the core for thumbnails.
//!
//! - **Properties:** `core` (the `Core` singleton, set by the shell at start, or a test's
//!   FakeCore; setting it forgets every thumbnail) and `fallbackMs` (how long a thumbnail stays
//!   pending before it shows its icon, [`FALLBACK_MS`] by default). `fallbackMs` is a test seam:
//!   product QML never sets it, only `tst_thumb_image` does.
//! - **`request(path, tier, scalePct)`** and **`requestLarge(path, px)`** answer the known state
//!   at once, as a map of seven keys, always present (`crate::thumbs::thumb_map`): `state` is
//!   `ready` (`url` is the PNG's `file:` URL, `px` its size), `icon` (`mediaKind` names the icon)
//!   or `pending`; `mediaKind` is always set (by the path's extension until the core names it);
//!   `originalWidth` and `originalHeight` are the original picture's pixel size a `ready` answer
//!   above 512 px named (0 when not known); `late` is true while the key shows its fallback icon
//!   (no answer within the fallback, or a failed batch) and no answer has settled it: `state` is
//!   then `icon` too, so a reader that ignores `late` behaves as before. A thumbnail not known yet
//!   is asked for in the next frame's batch. QML never passes a bare pixel size: 768 is 384 at
//!   200 %, and no large size. A refused size (another tier, a scale outside 100 to 400, another
//!   large size) answers the icon, and so does a path the core would refuse. A model's `thumb`
//!   role holds the same map ([`want_variant`]).
//! - **`held(path, tier, scalePct)`** and **`heldLarge(path, px)`**: the same map for what the
//!   client already holds of that key, or `state: "none"` (every other key empty) for a key it
//!   doesn't hold. A look-up only: it never asks the core, queues nothing and starts no timer.
//! - **`changed(path)`**: a thumbnail of `path` changed; ask again.
//! - **`forget(path)`**: forgets every size of `path` (its file changed in place), so the next
//!   request asks the core again; `changed(path)` follows.
//! - **`reset()`**: forgets every thumbnail (the shell calls it when the core's default
//!   workspace changes, P4c-R31); a batch still out is dropped, so its late answer changes
//!   nothing.
//!
//! It follows the `thumbs` topic once, for as long as it has a core. Each batch is one
//! `app/thumbs.request` per size, sent [`BATCH_MS`] after the first thumbnail queued (one frame),
//! while `core.connection` is `ready`; a new connection, a snapshot and a `resync_required` ask
//! again for what is pending or shows its icon by fallback. A timer wakes it at the next
//! fallback. A batch that fails (or can't be sent) shows its thumbnails' icons until one of
//! those asks again.
//!
//! **The models** (Tasks 12 and 13) reach the same client only through this module's functions,
//! each of which wakes the batch when it queues a key: [`want`] (the state) or [`want_variant`]
//! (the state as the `thumb` role's value, which a grid's `ThumbImage` takes as its `thumb`), and
//! [`listen`] with a listener that queues the changed keys onto the model through its
//! `qt_thread()`, and [`unlisten`] when the model is destroyed; [`forget`] when a row's file
//! hash changes. Listeners are called on the GUI thread with the client's mutex released.

use core::pin::Pin;
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Instant;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use lil_protocol::codes::APP_CORE_CALL_FAILED;
use serde_json::{Value, json};

use super::core_object::qobject::json_variant;
use super::json_list_model::qobject::{
    core_bound, core_cancel, core_connection, core_subscribe, core_unsubscribe, new_core_link,
};
use crate::diagnostics;
use crate::requests::Logged;
use crate::thumbs::{
    FALLBACK_MS, Listener, ListenerId, ThumbClient, ThumbKey, ThumbSize, ThumbState, notify,
    state_map,
};

/// The topic the core announces finished thumbnails on.
pub const TOPIC: &str = "thumbs";
/// The method asked.
pub const METHOD: &str = "app/thumbs.request";
/// How long the first thumbnail queued waits for the rest of its batch: one frame.
pub const BATCH_MS: u64 = 16;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QVariant, core)]
        #[qproperty(i32, fallback_ms)]
        type Thumbs = super::ThumbsRust;

        /// `path` at `tier` (96, 160, 256, 384 or 512) and `scale_pct` (100 to 400).
        #[qinvokable]
        fn request(self: Pin<&mut Thumbs>, path: &QString, tier: i32, scale_pct: i32) -> QVariant;

        /// `path` at a large size (1024, 2048 or 4096).
        #[qinvokable]
        fn request_large(self: Pin<&mut Thumbs>, path: &QString, px: i32) -> QVariant;

        /// What the client holds of `path` at `tier` and `scale_pct`; asks nothing.
        #[qinvokable]
        fn held(self: &Thumbs, path: &QString, tier: i32, scale_pct: i32) -> QVariant;

        /// What the client holds of `path` at a large size; asks nothing.
        #[qinvokable]
        fn held_large(self: &Thumbs, path: &QString, px: i32) -> QVariant;

        /// Forgets every thumbnail.
        #[qinvokable]
        fn reset(self: Pin<&mut Thumbs>);

        /// Forgets every size of `path`, so it is asked for again.
        #[qinvokable]
        fn forget(self: Pin<&mut Thumbs>, path: &QString);

        /// A thumbnail of `path` changed.
        #[qsignal]
        fn changed(self: Pin<&mut Thumbs>, path: QString);

        /// `core`'s signals (`src/qt/core_link.h`), not for QML.
        #[qinvokable]
        fn core_call_finished(self: Pin<&mut Thumbs>, id: &QString, result_json: &QString);
        #[qinvokable]
        fn core_call_failed(self: Pin<&mut Thumbs>, id: &QString, error_json: &QString);
        #[qinvokable]
        fn core_call_pending(self: Pin<&mut Thumbs>, id: &QString, pending_json: &QString);
        #[qinvokable]
        fn core_connection_changed(self: Pin<&mut Thumbs>);
        #[qinvokable]
        fn core_event_received(
            self: Pin<&mut Thumbs>,
            topic: &QString,
            kind: &QString,
            seq: f64,
            data_json: &QString,
        );
        /// The batch and fallback timer (`src/qt/core_link.h`), not for QML.
        #[qinvokable]
        fn core_timer_due(self: Pin<&mut Thumbs>, generation: u64);
    }

    impl cxx_qt::Threading for Thumbs {}
    impl cxx_qt::Initialize for Thumbs {}

    #[namespace = "lil_qt"]
    unsafe extern "C++" {
        include!("lil_qt/src/qt/core_link.h");
        // The list models' link (`json_list_model`), whose helpers (`newCoreLink`, `coreBound`, ...)
        // are called from there: a second declaration would define their shims twice.
        type CoreLink = crate::qt::json_list_model::qobject::CoreLink;

        #[cxx_name = "bindThumbs"]
        fn bind_thumbs(link: &CoreLink, thumbs: &Thumbs, core: &QVariant) -> bool;
        #[cxx_name = "coreAppCall"]
        fn core_app_call(link: &CoreLink, method: &QString, params_json: &QString) -> QString;
        /// Calls `thumbs.coreTimerDue(generation)` in `ms` ms, unless it is gone by then.
        #[cxx_name = "thumbsLater"]
        fn thumbs_later(thumbs: &Thumbs, ms: u32, generation: u64);
    }
}

pub use qobject::Thumbs;

/// Where a thumbnail batch that failed is reported (`app.core_call_failed`, Appendix M "App
/// reports"); an answered batch passes.
fn thumbs_at() -> diagnostics::At {
    diagnostics::At::process("thumbs.request")
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The process's one thumbnail client. Private: a caller outside that wanted a key through it
/// would never wake the batch.
fn shared() -> &'static Mutex<ThumbClient> {
    static CLIENT: OnceLock<Mutex<ThumbClient>> = OnceLock::new();
    CLIENT.get_or_init(|| Mutex::new(ThumbClient::new()))
}

/// The client's clock: ms since the first call, monotonic.
fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    u64::try_from(START.get_or_init(Instant::now).elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// The newest `Thumbs`: woken when a model's [`want`] queues a key.
static NEWEST: Mutex<Option<cxx_qt::CxxQtThread<Thumbs>>> = Mutex::new(None);

/// What `key` shows now, for a model; a key not known yet is asked for in the next frame's batch
/// (module docs).
pub fn want(key: ThumbKey) -> ThumbState {
    let state = lock(shared()).want(key);
    if state == ThumbState::Pending
        && let Some(thread) = lock(&NEWEST).clone()
    {
        // A `Thumbs` that is gone sends nothing.
        let _ = thread.queue(Thumbs::reschedule);
    }
    state
}

/// [`want`]`(key)` as QML reads it: the map `Thumbs.request` returns (module docs), for a
/// model's `thumb` role and `ThumbImage.thumb`.
pub fn want_variant(key: ThumbKey) -> QVariant {
    let state = want(key.clone());
    shown(&lock(shared()), &key, Some(&state))
}

/// Adds a listener to the client (module docs).
pub fn listen(f: Listener) -> ListenerId {
    lock(shared()).listen(f)
}

/// Removes a listener; call it when the model is destroyed.
pub fn unlisten(id: ListenerId) {
    lock(shared()).unlisten(id);
}

/// Forgets every size of `path`, for a model whose row's file hash changed: the next [`want`]
/// asks the core again. The listeners hear the keys forgotten, and QML `Thumbs.changed(path)`,
/// on the GUI thread; while no `Thumbs` object exists, the listeners hear them on the caller's
/// thread.
pub fn forget(path: &str) {
    let keys = lock(shared()).forget(path);
    if keys.is_empty() {
        return;
    }
    let thread = lock(&NEWEST).clone();
    let told = thread.is_some_and(|thread| {
        let keys = keys.clone();
        thread
            .queue(move |mut thumbs: Pin<&mut Thumbs>| {
                thumbs.as_mut().reschedule();
                thumbs.tell(keys);
            })
            .is_ok()
    });
    if !told {
        notify(shared(), &keys);
    }
}

/// `Thumbs`'s Rust side.
pub struct ThumbsRust {
    core: QVariant,
    fallback_ms: i32,
    /// The batches asked for: request id to the client's batch serial. An answer to any other
    /// id is ignored.
    asked: HashMap<String, u64>,
    /// Whether `thumbs` is followed through `link`.
    followed: bool,
    /// When the timer is due ([`now_ms`]), and its generation: a timer of another is stale.
    timer_at: Option<u64>,
    timer_generation: u64,
    link: cxx::UniquePtr<qobject::CoreLink>,
}

impl Default for ThumbsRust {
    fn default() -> Self {
        Self {
            core: QVariant::default(),
            fallback_ms: i32::try_from(FALLBACK_MS).unwrap_or(i32::MAX),
            asked: HashMap::new(),
            followed: false,
            timer_at: None,
            timer_generation: 0,
            link: new_core_link(),
        }
    }
}

impl Drop for ThumbsRust {
    fn drop(&mut self) {
        for (id, _) in self.asked.drain() {
            core_cancel(&self.link, &QString::from(id.as_str()));
        }
        if self.followed {
            core_unsubscribe(&self.link, &QString::from(TOPIC));
        }
    }
}

impl cxx_qt::Initialize for Thumbs {
    fn initialize(mut self: Pin<&mut Self>) {
        *lock(&NEWEST) = Some(self.qt_thread());
        self.as_mut().on_core_changed(Thumbs::rebind).release();
        self.as_mut()
            .on_fallback_ms_changed(|thumbs| {
                let ms = u64::try_from(thumbs.fallback_ms).unwrap_or(0);
                lock(shared()).set_fallback_ms(ms);
            })
            .release();
    }
}

/// `state` of `key` as QML reads it (module docs), with the original's size and the late mark
/// `client` holds for it; `None` (a look-up of a key not held) is `state: "none"`.
fn shown(client: &ThumbClient, key: &ThumbKey, state: Option<&ThumbState>) -> QVariant {
    let value = state_map(&key.path, state, client.original(key), client.late(key));
    json_variant(&value.to_string())
}

impl qobject::Thumbs {
    /// A new `core`: the old one's batches and topic are given up, every thumbnail is
    /// forgotten, and `thumbs` is followed on the new one.
    fn rebind(mut self: Pin<&mut Self>) {
        self.as_mut().leave();
        qobject::bind_thumbs(&self.link, &self, &self.core);
        if core_bound(&self.link) {
            core_subscribe(&self.link, &QString::from(TOPIC));
            self.as_mut().rust_mut().followed = true;
        }
        self.reset();
    }

    /// Gives up the batches asked for and the topic followed.
    fn leave(mut self: Pin<&mut Self>) {
        let asked: Vec<String> = self
            .as_mut()
            .rust_mut()
            .asked
            .drain()
            .map(|(id, _)| id)
            .collect();
        for id in asked {
            core_cancel(&self.link, &QString::from(id.as_str()));
        }
        if std::mem::take(&mut self.as_mut().rust_mut().followed) {
            core_unsubscribe(&self.link, &QString::from(TOPIC));
        }
    }

    pub fn reset(mut self: Pin<&mut Self>) {
        let asked: Vec<String> = self
            .as_mut()
            .rust_mut()
            .asked
            .drain()
            .map(|(id, _)| id)
            .collect();
        for id in asked {
            core_cancel(&self.link, &QString::from(id.as_str()));
        }
        let forgotten = lock(shared()).reset();
        self.tell(forgotten);
    }

    pub fn forget(mut self: Pin<&mut Self>, path: &QString) {
        let forgotten = lock(shared()).forget(&path.to_string());
        self.as_mut().reschedule();
        self.tell(forgotten);
    }

    pub fn request(self: Pin<&mut Self>, path: &QString, tier: i32, scale_pct: i32) -> QVariant {
        let size = ThumbSize::Tier {
            tier: u16::try_from(tier).unwrap_or(0),
            scale_pct: u16::try_from(scale_pct).unwrap_or(0),
        };
        self.ask(path, size)
    }

    pub fn request_large(self: Pin<&mut Self>, path: &QString, px: i32) -> QVariant {
        self.ask(path, ThumbSize::Large(u32::try_from(px).unwrap_or(0)))
    }

    pub fn held(&self, path: &QString, tier: i32, scale_pct: i32) -> QVariant {
        let size = ThumbSize::Tier {
            tier: u16::try_from(tier).unwrap_or(0),
            scale_pct: u16::try_from(scale_pct).unwrap_or(0),
        };
        Self::look_up(path, size)
    }

    pub fn held_large(&self, path: &QString, px: i32) -> QVariant {
        Self::look_up(path, ThumbSize::Large(u32::try_from(px).unwrap_or(0)))
    }

    /// What the client holds of `path` at `size`, through `ThumbClient::peek` only: never
    /// `want`, so nothing is queued, scheduled or sent.
    fn look_up(path: &QString, size: ThumbSize) -> QVariant {
        let key = ThumbKey {
            path: path.to_string(),
            size,
        };
        let client = lock(shared());
        let state = client.peek(&key);
        shown(&client, &key, state.as_ref())
    }

    fn ask(self: Pin<&mut Self>, path: &QString, size: ThumbSize) -> QVariant {
        let key = ThumbKey {
            path: path.to_string(),
            size,
        };
        let (state, value) = {
            let mut client = lock(shared());
            let state = client.want(key.clone());
            let value = shown(&client, &key, Some(&state));
            (state, value)
        };
        if state == ThumbState::Pending {
            self.reschedule();
        }
        value
    }

    /// Wakes the timer in `delay_ms` at the latest.
    fn schedule(mut self: Pin<&mut Self>, delay_ms: u64) {
        let at = now_ms().saturating_add(delay_ms);
        if self.timer_at.is_some_and(|due| due <= at) {
            return;
        }
        let generation = {
            let mut rust = self.as_mut().rust_mut();
            rust.timer_generation += 1;
            rust.timer_at = Some(at);
            rust.timer_generation
        };
        qobject::thumbs_later(
            &self,
            u32::try_from(delay_ms).unwrap_or(u32::MAX),
            generation,
        );
    }

    /// Sets the timer for what is left: the next batch, the next fallback.
    fn reschedule(mut self: Pin<&mut Self>) {
        let (queued, deadline) = {
            let client = lock(shared());
            (client.has_queued(), client.next_deadline())
        };
        if queued && self.sendable() {
            self.as_mut().schedule(BATCH_MS);
        }
        if let Some(deadline) = deadline {
            self.schedule(deadline.saturating_sub(now_ms()));
        }
    }

    /// Whether a batch can be sent now: a core, connected.
    fn sendable(&self) -> bool {
        core_bound(&self.link) && core_connection(&self.link) == QString::from("ready")
    }

    pub fn core_timer_due(mut self: Pin<&mut Self>, generation: u64) {
        if generation != self.timer_generation {
            return;
        }
        self.as_mut().rust_mut().timer_at = None;
        // The fallbacks due first: a batch sent now counts its own from now (review N-4).
        let mut changed = lock(shared()).tick(now_ms());
        changed.extend(self.as_mut().send());
        self.as_mut().reschedule();
        self.tell(changed);
    }

    /// Sends the queued thumbnails, one request a batch. Returns the keys of the batches that
    /// couldn't be sent: they show their icon until a new connection or a resync.
    fn send(mut self: Pin<&mut Self>) -> Vec<ThumbKey> {
        if !self.sendable() {
            return Vec::new();
        }
        let batches = lock(shared()).take_batch(now_ms());
        let method = QString::from(METHOD);
        let mut failed = Vec::new();
        for batch in batches {
            let params = QString::from(batch.params.to_string());
            let id = qobject::core_app_call(&self.link, &method, &params);
            if id.is_empty() {
                tracing::warn!(
                    items = batch.keys.len(),
                    "a thumbnail batch could not be sent"
                );
                diagnostics::report(
                    &APP_CORE_CALL_FAILED,
                    &thumbs_at(),
                    "A batch of thumbnails couldn't be asked for.",
                    json!({"items": batch.keys.len()}),
                );
                failed.extend(lock(shared()).on_failed(batch.serial));
                continue;
            }
            self.as_mut()
                .rust_mut()
                .asked
                .insert(id.to_string(), batch.serial);
        }
        failed
    }

    /// The batch `id` was asked for as, if it was: it is then no longer asked.
    fn answered(mut self: Pin<&mut Self>, id: &QString) -> Option<u64> {
        self.as_mut().rust_mut().asked.remove(&id.to_string())
    }

    pub fn core_call_finished(mut self: Pin<&mut Self>, id: &QString, result_json: &QString) {
        let Some(serial) = self.as_mut().answered(id) else {
            return;
        };
        let result: Value = serde_json::from_str(&result_json.to_string()).unwrap_or_default();
        diagnostics::passed(&APP_CORE_CALL_FAILED, &thumbs_at());
        let changed = lock(shared()).on_answer(serial, &result, now_ms());
        self.as_mut().reschedule();
        self.tell(changed);
    }

    /// A failed batch: its thumbnails show their icon, asked again on a new connection, a
    /// snapshot or a `resync_required` (never in a loop).
    pub fn core_call_failed(mut self: Pin<&mut Self>, id: &QString, error_json: &QString) {
        if let Some(serial) = self.as_mut().answered(id) {
            let said = Logged::of(&error_json.to_string());
            tracing::warn!(
                code = said.code,
                trace_id = said.trace_id,
                "a thumbnail batch failed"
            );
            diagnostics::report(
                &APP_CORE_CALL_FAILED,
                &thumbs_at(),
                "A batch of thumbnails failed.",
                json!({"code": said.code}),
            );
            self.failed(serial);
        }
    }

    /// `app/thumbs.request` never waits on a confirmation: as a failure.
    pub fn core_call_pending(mut self: Pin<&mut Self>, id: &QString, pending_json: &QString) {
        if let Some(serial) = self.as_mut().answered(id) {
            let said = Logged::of(&pending_json.to_string());
            tracing::warn!(
                confirmation = said.confirmation_id,
                "a thumbnail batch asked for a confirmation"
            );
            diagnostics::report(
                &APP_CORE_CALL_FAILED,
                &thumbs_at(),
                "A batch of thumbnails asked for a confirmation, which it never waits on.",
                json!({}),
            );
            self.failed(serial);
        }
    }

    fn failed(mut self: Pin<&mut Self>, serial: u64) {
        let changed = lock(shared()).on_failed(serial);
        self.as_mut().reschedule();
        self.tell(changed);
    }

    /// Connected again: what is pending, or shows its icon by fallback, is asked again.
    pub fn core_connection_changed(self: Pin<&mut Self>) {
        if self.sendable() {
            lock(shared()).on_resync();
            self.reschedule();
        }
    }

    pub fn core_event_received(
        mut self: Pin<&mut Self>,
        topic: &QString,
        kind: &QString,
        _seq: f64,
        data_json: &QString,
    ) {
        if *topic != QString::from(TOPIC) {
            return;
        }
        match kind.to_string().as_str() {
            "event" => {
                let data: Value = serde_json::from_str(&data_json.to_string()).unwrap_or_default();
                let changed = lock(shared()).on_event(&data);
                self.as_mut().reschedule();
                self.tell(changed);
            }
            "snapshot" | "resync_required" => {
                lock(shared()).on_resync();
                self.reschedule();
            }
            _ => {}
        }
    }

    /// Tells the listeners, then QML (one `changed` a path), that `keys` changed. Last, since a
    /// handler may call back into this object.
    fn tell(mut self: Pin<&mut Self>, keys: Vec<ThumbKey>) {
        if keys.is_empty() {
            return;
        }
        notify(shared(), &keys);
        let mut paths = HashSet::new();
        for key in keys {
            if paths.insert(key.path.clone()) {
                self.as_mut().changed(QString::from(key.path.as_str()));
            }
        }
    }
}
