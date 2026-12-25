//! `AssetListModel` (module `Lilith.Core`): the list model behind the Asset browser's grid and
//! the Inbox source (APP-157; Appendix J "Asset browser"). Its rows and every rule of how they
//! follow events are [`crate::asset_list`]'s; this is the Qt wrapper.
//!
//! - **Properties:** `core` (the `Core` singleton, or any object with its API), `source` (a
//!   source key: `project:<slug>`, `collection:<id>`, `all` or `inbox`; anything else lists
//!   nothing), `filtersJson` (an object of `assets.query` filters, or `{state}` for the Inbox),
//!   `sortJson` (`{field, dir}`, or empty; either one non-empty and not a JSON object lists
//!   nothing and asks nothing, with `error` a `params.invalid` body naming it), `anchorRef` (the `ref` a reload keeps listed: the
//!   selection, kept across a seal: see `rowOf`), and, read-only, `loaded` (rows of the current
//!   source, filters and sort are listed: false from a change of those, or the first load, until
//!   its first page is in; a reload that keeps the rows leaves it true), `error` (the last failed
//!   page's error body as a map, `core.bug` for an answer that couldn't be read, or the app's
//!   `params.invalid` for `filtersJson` or `sortJson` that isn't an object; none, which QML
//!   reads as `undefined`, once a page is in), `total` (`assets.query`'s `total`; for the Inbox,
//!   the rows listed), `facetsJson` (the last facets, with `tags_more` beside them, as JSON text,
//!   written when they change; empty before any and for the Inbox), `stale` (rows are shown
//!   that may be out of date: the core isn't connected, a `snapshot` or `resync_required` came
//!   and no load started after it is in, or the last page failed) and `ignoredChanges` (the
//!   `asset_changed` events for assets not listed that were ignored since the last load started,
//!   for the browser's "n changes: refresh": `crate::asset_list`, "Events").
//! - **Invokables:** `reload()`, `get(row)` (every role but `thumb`, as a map; null past the end),
//!   `rowOf(ref)` (the row of the asset `ref` names, whatever version it names, so a ref from
//!   before a seal still finds it, in the workspace it names; an Inbox row by its `import_id`;
//!   -1 when not listed, not a ref or of another workspace; inside a removal batch, in `rowsAboutToBeRemoved` and `rowsRemoved`, the row the asset
//!   has as the rows stand then, the runs before already removed) and
//!   `visibleRange(first, last, tier, scalePct)` (the rows in view and the thumbnail tier and
//!   scale their tiles use, kept as given: rows that come later inside it ask theirs, and every
//!   walk of it stops at the rows held; rows outside it ask for no thumbnail; rows that come into view, or all of them
//!   when the size changes, are told their `thumb` changed in the next frame).
//! - **Roles:** [`ROLES`]: every one a string, a number, a bool or (`tags`) a list of strings;
//!   `thumb` is the thumbnail value of `Thumbs.request` (`thumb_client::want_variant`), a map,
//!   never null.
//! - Changing `core`, `source`, `filtersJson` or `sortJson` lists anew: at the change the rows go
//!   and every request out is dropped (an answer to one is never listed under the new
//!   properties), and on the next turn of the event loop (once for several changes) the first
//!   page is asked. A reload (`reload()`, events, a resync) keeps the rows: its pages
//!   are read aside and swapped in as one reset (`crate::asset_list`, "Loads"); `reload()` during
//!   a load under way is remembered and starts after it.
//! - **Events.** It follows `workspace`, and `inbox` for the Inbox source, through `core`, before
//!   its first page is asked; never a `project:` topic (P4c-R15). One timer, at most once a frame,
//!   removes the rows trashed (in runs), sends the re-reads (`asset.get`), the reload and the
//!   facets' read when they are due, asks a failed page again (after 1 s, doubling up to 30 s;
//!   not when the core's error says `retry: never`: that page waits for `reload()`, a change of
//!   source, filters or sort, or `ready`; an answer that couldn't be read is asked again all the
//!   same; `JsonListModel` asks again whatever the error), and tells the views which rows'
//!   `thumb` changed (`dataChanged` of `thumb` only, once a row a frame at most).
//! - **Thumbnails.** It listens to the thumbnail client: the keys it hears are queued onto the
//!   model's thread, and each shown row whose display file is among them is told changed in the
//!   next frame; its `thumb` is then asked for again. A row whose display file changed in place
//!   is forgotten in the client (`thumb_client::forget`). It stops listening when it is destroyed.
//! - Becoming `ready` asks a failed page again at once, the wait starting over; otherwise, while
//!   nothing is loaded, it asks the first page again (as `JsonListModel` does). A loaded model
//!   never reloads on `ready`.
//! - The rows a load's swap replaced, a load given up for a newer one, and the whole list a
//!   change of `core`, `source`, `filtersJson` or `sortJson` replaces are dropped on a thread of
//!   their own from [`DROP_ELSEWHERE_ROWS`] rows on, in place below that. The model's own
//!   destruction drops its list in place.
//! - When the model goes, its requests out are cancelled and its topics left.

use core::pin::Pin;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::sync::OnceLock;
use std::time::Instant;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{
    QByteArray, QMap, QMapPair_QString_QVariant, QModelIndex, QString, QStringList, QVariant,
};
use serde_json::Value;

use super::core_object::qobject::json_variant;
use super::json_list_model::qobject::{
    core_bound, core_call, core_cancel, core_connection, core_subscribe, core_unsubscribe,
    new_core_link,
};
use super::thumb_client;
use crate::asset_list::{
    Ask, AssetList, Field, GET_TOOL, ROLES, Retired, Source, THUMB_ROLE, ThumbWant, bad_answer,
    bad_property, object_arg,
};
use crate::requests::Logged;
use crate::thumbs::{ListenerId, ThumbKey, ThumbSize};

/// One frame: how long events, re-reads and thumbnail changes gather before they are acted on.
pub const FRAME_MS: u64 = 16;
/// The first wait before a failed page is asked again, and the longest.
pub const RETRY_FIRST_MS: u64 = 1000;
pub const RETRY_MAX_MS: u64 = 30_000;
/// From this many rows on, rows let go of (a swap's, a load given up, a list replaced) are
/// dropped on a thread of their own, not the GUI thread; fewer are dropped in place.
pub const DROP_ELSEWHERE_ROWS: usize = 2000;
/// `Qt::UserRole`: the first role.
const USER_ROLE: i32 = 0x0100;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QAbstractListModel>);
        type QAbstractListModel;

        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qmodelindex.h");
        type QModelIndex = cxx_qt_lib::QModelIndex;
        include!("cxx-qt-lib/qhash.h");
        type QHash_i32_QByteArray = cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray>;
        include!("cxx-qt-lib/qlist.h");
        type QList_i32 = cxx_qt_lib::QList<i32>;
    }

    #[auto_cxx_name]
    unsafe extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        #[qproperty(QVariant, core)]
        #[qproperty(QString, source)]
        #[qproperty(QString, filters_json)]
        #[qproperty(QString, sort_json)]
        #[qproperty(QString, anchor_ref)]
        #[qproperty(bool, loaded, READ, NOTIFY)]
        #[qproperty(QVariant, error, READ, NOTIFY)]
        #[qproperty(i32, total, READ, NOTIFY)]
        #[qproperty(QString, facets_json, READ, NOTIFY)]
        #[qproperty(bool, stale, READ, NOTIFY)]
        #[qproperty(i32, ignored_changes, READ, NOTIFY)]
        type AssetListModel = super::AssetListModelRust;

        /// Asks the first page again (module docs).
        #[qinvokable]
        fn reload(self: Pin<&mut AssetListModel>);

        /// Row `row` as a map; null past the end.
        #[qinvokable]
        fn get(self: &AssetListModel, row: i32) -> QVariant;

        /// The row whose `ref` is `r`; -1 when none is.
        #[qinvokable]
        fn row_of(self: &AssetListModel, r: &QString) -> i32;

        /// The rows in view, `first` to `last`, and their tiles' thumbnail tier and scale.
        #[qinvokable]
        fn visible_range(
            self: Pin<&mut AssetListModel>,
            first: i32,
            last: i32,
            tier: i32,
            scale_pct: i32,
        );

        /// `core`'s signals (`src/qt/core_link.h`), not for QML.
        #[qinvokable]
        fn core_call_finished(self: Pin<&mut AssetListModel>, id: &QString, result_json: &QString);
        #[qinvokable]
        fn core_call_failed(self: Pin<&mut AssetListModel>, id: &QString, error_json: &QString);
        #[qinvokable]
        fn core_call_pending(self: Pin<&mut AssetListModel>, id: &QString, pending_json: &QString);
        #[qinvokable]
        fn core_connection_changed(self: Pin<&mut AssetListModel>);
        #[qinvokable]
        fn core_event_received(
            self: Pin<&mut AssetListModel>,
            topic: &QString,
            kind: &QString,
            seq: f64,
            data_json: &QString,
        );
        /// The frame timer (`src/qt/core_link.h`), not for QML.
        #[qinvokable]
        fn core_timer_due(self: Pin<&mut AssetListModel>, generation: u64);

        #[cxx_override]
        fn data(self: &AssetListModel, index: &QModelIndex, role: i32) -> QVariant;
        #[cxx_override]
        fn row_count(self: &AssetListModel, parent: &QModelIndex) -> i32;
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_hash(self: &AssetListModel) -> QHash_i32_QByteArray;
        #[cxx_override]
        fn can_fetch_more(self: &AssetListModel, parent: &QModelIndex) -> bool;
        #[cxx_override]
        fn fetch_more(self: Pin<&mut AssetListModel>, parent: &QModelIndex);

        #[inherit]
        unsafe fn begin_reset_model(self: Pin<&mut AssetListModel>);
        #[inherit]
        unsafe fn end_reset_model(self: Pin<&mut AssetListModel>);
        #[inherit]
        unsafe fn begin_insert_rows(
            self: Pin<&mut AssetListModel>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        unsafe fn end_insert_rows(self: Pin<&mut AssetListModel>);
        #[inherit]
        unsafe fn begin_remove_rows(
            self: Pin<&mut AssetListModel>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        unsafe fn end_remove_rows(self: Pin<&mut AssetListModel>);
        #[inherit]
        fn index(self: &AssetListModel, row: i32, column: i32, parent: &QModelIndex)
        -> QModelIndex;
        #[inherit]
        #[qsignal]
        fn data_changed(
            self: Pin<&mut AssetListModel>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QList_i32,
        );
    }

    impl cxx_qt::Threading for AssetListModel {}
    impl cxx_qt::Initialize for AssetListModel {}

    #[namespace = "lil_qt"]
    unsafe extern "C++" {
        include!("lil_qt/src/qt/core_link.h");
        // The list models' link (`json_list_model`), whose helpers are called from there: a
        // second declaration would define their shims twice.
        type CoreLink = crate::qt::json_list_model::qobject::CoreLink;

        #[cxx_name = "bindAssetListModel"]
        fn bind_asset_list_model(link: &CoreLink, model: &AssetListModel, core: &QVariant) -> bool;
        /// Calls `model.coreTimerDue(generation)` in `ms` ms, unless the model is gone by then.
        #[cxx_name = "assetListLater"]
        fn asset_list_later(model: &AssetListModel, ms: u32, generation: u64);
    }
}

pub use qobject::AssetListModel;

fn to_i32(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

fn row_index(index: &QModelIndex) -> Option<usize> {
    (!index.parent().is_valid())
        .then(|| usize::try_from(index.row()).ok())
        .flatten()
}

/// A flat JSON object (strings, numbers, bools) as a `QVariantMap`, without a JSON round trip.
fn flat_map(value: &Value) -> QVariant {
    let mut map = QMap::<QMapPair_QString_QVariant>::default();
    for (key, v) in value.as_object().into_iter().flatten() {
        let v = match v {
            Value::String(t) => QVariant::from(&QString::from(t.as_str())),
            Value::Bool(b) => QVariant::from(b),
            Value::Number(n) => QVariant::from(&n.as_f64().unwrap_or(0.0)),
            _ => QVariant::default(),
        };
        map.insert(QString::from(key.as_str()), v);
    }
    QVariant::from(&map)
}

/// The model's clock: ms since the first call, monotonic.
fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    u64::try_from(START.get_or_init(Instant::now).elapsed().as_millis()).unwrap_or(u64::MAX)
}

/// What a request out was for.
enum Req {
    Page(u64),
    Facets(u64),
    Reread(String),
}

/// `AssetListModel`'s Rust side (module docs).
pub struct AssetListModelRust {
    core: QVariant,
    source: QString,
    filters_json: QString,
    sort_json: QString,
    anchor_ref: QString,
    loaded: bool,
    error: QVariant,
    total: i32,
    facets_json: QString,
    stale: bool,
    ignored_changes: i32,
    /// The rows; none without a source.
    list: Option<AssetList>,
    /// The requests out, by request id.
    asked: HashMap<String, Req>,
    /// The topics followed through `core`.
    followed: Vec<&'static str>,
    query_queued: bool,
    /// The facets' version `facetsJson` was written from (none: write it).
    facets_seen: Option<u64>,
    /// The wait before the next retry (0: none failed since the last page came in), and when it
    /// is due.
    retry_ms: u64,
    retry_at: Option<u64>,
    /// When the timer is due, and its generation: a timer of another is stale.
    timer_at: Option<u64>,
    timer_generation: u64,
    /// The rows in view and their thumbnail size (none until `visibleRange` names a tier).
    range: Range<usize>,
    size: Option<ThumbSize>,
    /// One past the last row in view, once `visibleRange` has told it: a reload keeps the rows up
    /// to there.
    view_end: Option<usize>,
    /// Display paths whose thumbnail changed since the last frame.
    thumb_dirty: HashSet<String>,
    /// Rows that came into view (or all in view, at a new size) since the last frame.
    thumb_rows: BTreeSet<usize>,
    listener: Option<ListenerId>,
    link: cxx::UniquePtr<qobject::CoreLink>,
}

impl Default for AssetListModelRust {
    fn default() -> Self {
        Self {
            core: QVariant::default(),
            source: QString::default(),
            filters_json: QString::default(),
            sort_json: QString::default(),
            anchor_ref: QString::default(),
            loaded: false,
            error: QVariant::default(),
            total: 0,
            facets_json: QString::default(),
            stale: false,
            ignored_changes: 0,
            list: None,
            asked: HashMap::new(),
            followed: Vec::new(),
            query_queued: false,
            facets_seen: None,
            retry_ms: 0,
            retry_at: None,
            timer_at: None,
            timer_generation: 0,
            range: 0..0,
            view_end: None,
            size: None,
            thumb_dirty: HashSet::new(),
            thumb_rows: BTreeSet::new(),
            listener: None,
            link: new_core_link(),
        }
    }
}

impl Drop for AssetListModelRust {
    fn drop(&mut self) {
        if let Some(id) = self.listener.take() {
            thumb_client::unlisten(id);
        }
        for (id, _) in self.asked.drain() {
            core_cancel(&self.link, &QString::from(id.as_str()));
        }
        for topic in self.followed.drain(..) {
            core_unsubscribe(&self.link, &QString::from(topic));
        }
    }
}

impl cxx_qt::Initialize for AssetListModel {
    fn initialize(mut self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        let id = thumb_client::listen(Box::new(move |keys: &[ThumbKey]| {
            let keys = keys.to_vec();
            // Only queued: the listener runs with the client unlocked, maybe inside another
            // object's call. A model that is gone hears nothing (the queue fails).
            let _ = thread.queue(move |model| model.thumbs_changed(keys));
        }));
        self.as_mut().rust_mut().listener = Some(id);
        self.as_mut()
            .on_core_changed(AssetListModel::rebind)
            .release();
        self.as_mut()
            .on_source_changed(AssetListModel::queue_query)
            .release();
        self.as_mut()
            .on_filters_json_changed(AssetListModel::queue_query)
            .release();
        self.as_mut()
            .on_sort_json_changed(AssetListModel::queue_query)
            .release();
    }
}

impl qobject::AssetListModel {
    fn list_mut(self: Pin<&mut Self>) -> Option<&mut AssetList> {
        // SAFETY of the projection: `list` is plain Rust data, never pinned.
        self.rust_mut().get_mut().list.as_mut()
    }

    /// A new `core`: the old one's requests and topics are given up, and the model lists anew.
    fn rebind(mut self: Pin<&mut Self>) {
        self.as_mut().cancel_all();
        let followed = std::mem::take(&mut self.as_mut().rust_mut().followed);
        for topic in followed {
            core_unsubscribe(&self.link, &QString::from(topic));
        }
        qobject::bind_asset_list_model(&self.link, &self, &self.core);
        self.queue_query();
    }

    fn cancel_all(mut self: Pin<&mut Self>) {
        let ids: Vec<String> = self
            .as_mut()
            .rust_mut()
            .asked
            .drain()
            .map(|(id, _)| id)
            .collect();
        for id in ids {
            core_cancel(&self.link, &QString::from(id.as_str()));
        }
    }

    fn queue_query(mut self: Pin<&mut Self>) {
        // The old list goes at once, with what it asked: an answer to it that came before the
        // restart would otherwise list its rows under the new source, filters or sort.
        self.as_mut().drop_list();
        if self.query_queued {
            return;
        }
        self.as_mut().rust_mut().query_queued = true;
        // A model that is gone lists nothing.
        let _ = self.qt_thread().queue(|mut model| {
            model.as_mut().rust_mut().query_queued = false;
            model.restart();
        });
    }

    /// Drops the list and its requests out: no rows, nothing loaded, no facets, no error (the old
    /// list's error isn't the new one's).
    fn drop_list(mut self: Pin<&mut Self>) {
        self.as_mut().cancel_all();
        self.as_mut().set_error_to(QVariant::default());
        if self.list.is_none() {
            return;
        }
        // SAFETY: the reset is begun and ended around the change, on the GUI thread.
        unsafe { self.as_mut().begin_reset_model() };
        let old = self.as_mut().rust_mut().list.take();
        unsafe { self.as_mut().end_reset_model() };
        retire(old.map(AssetList::into_retired));
        self.as_mut().rust_mut().facets_seen = None;
        self.after_change();
    }

    /// Lists anew from the properties: the rows go at once, the topics are followed, and the
    /// first page is asked.
    fn restart(mut self: Pin<&mut Self>) {
        self.as_mut().cancel_all();
        let source = Source::parse(&self.source.to_string());
        let filters = object_arg(&self.filters_json.to_string());
        let sort = object_arg(&self.sort_json.to_string());
        // Filters or a sort that aren't an object list nothing and ask nothing: the error says which.
        let bad = match (&filters, &sort) {
            (None, _) => Some(bad_property("filtersJson")),
            (_, None) => Some(bad_property("sortJson")),
            _ => None,
        };
        // SAFETY: the reset is begun and ended around the change, on the GUI thread.
        unsafe { self.as_mut().begin_reset_model() };
        let view_end = self.view_end;
        let old = self.as_mut().rust_mut().list.take();
        self.as_mut().rust_mut().list = match (source, filters, sort) {
            (Some(s), Some(filters), Some(sort)) => {
                let mut list = AssetList::new(s, filters, sort);
                list.set_view_end(view_end);
                Some(list)
            }
            _ => None,
        };
        unsafe { self.as_mut().end_reset_model() };
        retire(old.map(AssetList::into_retired));
        {
            let mut rust = self.as_mut().rust_mut();
            rust.facets_seen = None;
            rust.retry_ms = 0;
            rust.retry_at = None;
            rust.thumb_dirty.clear();
            rust.thumb_rows.clear();
        }
        let error = bad.map_or_else(QVariant::default, |b| json_variant(&b.to_string()));
        self.as_mut().set_error_to(error);
        self.as_mut().sync_list_props();
        self.as_mut().follow();
        self.as_mut().start_load();
        self.after_change();
    }

    /// Follows the source's topics, and leaves the rest.
    fn follow(mut self: Pin<&mut Self>) {
        let wanted: Vec<&'static str> = match &self.list {
            Some(list) if core_bound(&self.link) => list.source().topics().to_vec(),
            _ => Vec::new(),
        };
        let followed = std::mem::take(&mut self.as_mut().rust_mut().followed);
        for topic in &followed {
            if !wanted.contains(topic) {
                core_unsubscribe(&self.link, &QString::from(*topic));
            }
        }
        for topic in &wanted {
            if !followed.contains(topic) {
                core_subscribe(&self.link, &QString::from(*topic));
            }
        }
        self.as_mut().rust_mut().followed = wanted;
    }

    /// Starts a load now, keeping the rows until it swaps in.
    fn start_load(mut self: Pin<&mut Self>) {
        if !core_bound(&self.link) {
            return;
        }
        let anchor = self.anchor_ref.to_string();
        let now = now_ms();
        let Some(ask) = self
            .as_mut()
            .list_mut()
            .map(|list| (list.start(now, Some(anchor.as_str())), list.take_dropped()))
        else {
            return;
        };
        let (ask, dropped) = ask;
        retire(dropped);
        self.send_page(ask);
    }

    pub fn reload(mut self: Pin<&mut Self>) {
        // A load under way that hasn't failed goes on; the reload starts after it.
        let going = self
            .as_mut()
            .list_mut()
            .filter(|list| list.loading() && !list.has_failed())
            .map(AssetList::want_reload);
        if going.is_none() {
            {
                let mut rust = self.as_mut().rust_mut();
                rust.retry_ms = 0;
                rust.retry_at = None;
            }
            self.as_mut().start_load();
        }
        self.after_change();
    }

    /// Sends a page (or the facets' read, `facets`); a page that can't be sent fails at once.
    fn send(mut self: Pin<&mut Self>, ask: Ask, req: Req) {
        let id = core_call(
            &self.link,
            &QString::from(ask.tool),
            &QString::from(ask.args.to_string()),
        );
        if id.is_empty() {
            // No core: nothing is asked again until there is one (`rebind`, `ready`).
            match req {
                Req::Page(serial) => {
                    if let Some(list) = self.as_mut().list_mut() {
                        list.page_failed(serial);
                    }
                }
                Req::Facets(serial) => {
                    if let Some(list) = self.as_mut().list_mut() {
                        list.facets_failed(serial);
                    }
                }
                Req::Reread(_) => {}
            }
            return;
        }
        self.as_mut().rust_mut().asked.insert(id.to_string(), req);
    }

    fn send_page(self: Pin<&mut Self>, ask: Ask) {
        let serial = ask.serial;
        self.send(ask, Req::Page(serial));
    }

    fn set_loaded_to(mut self: Pin<&mut Self>, loaded: bool) {
        if self.loaded != loaded {
            self.as_mut().rust_mut().loaded = loaded;
            self.loaded_changed();
        }
    }

    fn set_error_to(mut self: Pin<&mut Self>, error: QVariant) {
        if self.error.is_null() && error.is_null() {
            return;
        }
        self.as_mut().rust_mut().error = error;
        self.error_changed();
    }

    /// `loaded`, `total`, `ignoredChanges` and `facetsJson` from the list (the facets only when
    /// they changed).
    fn sync_list_props(mut self: Pin<&mut Self>) {
        let loaded = self.list.as_ref().is_some_and(AssetList::committed);
        self.as_mut().set_loaded_to(loaded);
        let total = self
            .list
            .as_ref()
            .map_or(0, |list| i32::try_from(list.total()).unwrap_or(i32::MAX));
        if self.total != total {
            self.as_mut().rust_mut().total = total;
            self.as_mut().total_changed();
        }
        let ignored = self.list.as_ref().map_or(0, |list| {
            i32::try_from(list.ignored_changes()).unwrap_or(i32::MAX)
        });
        if self.ignored_changes != ignored {
            self.as_mut().rust_mut().ignored_changes = ignored;
            self.as_mut().ignored_changes_changed();
        }
        let version = self.list.as_ref().map(AssetList::facets_version);
        if self.facets_seen.is_some() && self.facets_seen == version {
            return;
        }
        let facets = self
            .list
            .as_ref()
            .and_then(AssetList::facets)
            .map_or_else(QString::default, |f| QString::from(f.to_string()));
        self.as_mut().rust_mut().facets_seen = version;
        if self.facets_json != facets {
            self.as_mut().rust_mut().facets_json = facets;
            self.facets_json_changed();
        }
    }

    /// What every change ends with: forgotten files, `stale`, `total`, and the timer.
    fn after_change(mut self: Pin<&mut Self>) {
        let forgets = self
            .as_mut()
            .list_mut()
            .map(AssetList::take_forgets)
            .unwrap_or_default();
        for path in forgets {
            thumb_client::forget(&path);
        }
        self.as_mut().sync_list_props();
        let stale = self.list.as_ref().is_some_and(AssetList::committed)
            && (core_connection(&self.link) != QString::from("ready")
                || self.list.as_ref().is_some_and(AssetList::marked)
                || !self.error.is_null());
        if self.stale != stale {
            self.as_mut().rust_mut().stale = stale;
            self.as_mut().stale_changed();
        }
        self.reschedule();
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
        qobject::asset_list_later(
            &self,
            u32::try_from(delay_ms).unwrap_or(u32::MAX),
            generation,
        );
    }

    /// Sets the timer for what is due next.
    fn reschedule(self: Pin<&mut Self>) {
        let now = now_ms();
        let mut due = self
            .list
            .as_ref()
            .and_then(|list| list.next_due(now, FRAME_MS));
        let mut at = |t: u64| due = Some(due.map_or(t, |d| d.min(t)));
        if let Some(t) = self.retry_at {
            at(t);
        }
        if !self.thumb_dirty.is_empty() || !self.thumb_rows.is_empty() {
            at(now + FRAME_MS);
        }
        if let Some(due) = due {
            self.schedule(due.saturating_sub(now));
        }
    }

    pub fn core_timer_due(mut self: Pin<&mut Self>, generation: u64) {
        if generation != self.timer_generation {
            return;
        }
        self.as_mut().rust_mut().timer_at = None;
        let now = now_ms();
        // The thumbnails first: their rows are counted as they stand before the removals.
        self.as_mut().flush_thumbs();
        self.as_mut().flush_removals();
        if self.retry_at.is_some_and(|t| now >= t) {
            self.as_mut().rust_mut().retry_at = None;
            if let Some(ask) = self.as_mut().list_mut().and_then(AssetList::retry) {
                self.as_mut().send_page(ask);
            }
        }
        let anchor = self.anchor_ref.to_string();
        let reload = self
            .as_mut()
            .list_mut()
            .filter(|list| list.reload_due(now))
            .map(|list| (list.start(now, Some(anchor.as_str())), list.take_dropped()));
        if let Some((ask, dropped)) = reload {
            retire(dropped);
            self.as_mut().send_page(ask);
        }
        let rereads = self
            .as_mut()
            .list_mut()
            .map(AssetList::take_rereads)
            .unwrap_or_default();
        for key in rereads {
            let Some(args) = self.list.as_ref().map(|list| list.reread_args(&key)) else {
                break;
            };
            let id = core_call(
                &self.link,
                &QString::from(GET_TOOL),
                &QString::from(args.to_string()),
            );
            if id.is_empty() {
                if let Some(list) = self.as_mut().list_mut() {
                    list.reread_failed(&key, &Value::Null);
                }
            } else {
                self.as_mut()
                    .rust_mut()
                    .asked
                    .insert(id.to_string(), Req::Reread(key));
            }
        }
        let facets = self
            .as_mut()
            .list_mut()
            .and_then(|list| list.facets_due(now).then(|| list.facets_ask()));
        if let Some(ask) = facets {
            let serial = ask.serial;
            self.as_mut().send(ask, Req::Facets(serial));
        }
        self.after_change();
    }

    /// Removes the rows trashed since the last frame, one run of neighbours at a time.
    fn flush_removals(mut self: Pin<&mut Self>) {
        let runs = self
            .as_mut()
            .list_mut()
            .filter(|list| list.has_removals())
            .map(AssetList::take_removal_runs);
        let Some(runs) = runs else {
            return;
        };
        for (first, last) in runs {
            // SAFETY: each removal is begun and ended around the change, on the GUI thread.
            unsafe {
                self.as_mut().begin_remove_rows(
                    &QModelIndex::default(),
                    to_i32(first),
                    to_i32(last),
                );
            }
            if let Some(list) = self.as_mut().list_mut() {
                list.remove_run(first, last);
            }
            unsafe { self.as_mut().end_remove_rows() };
        }
        if let Some(list) = self.as_mut().list_mut() {
            list.end_removals();
        }
    }

    /// A page failed, or couldn't be had: `error` is set, and it is asked again later, unless the
    /// error's `retry` is `never`: then it waits for `reload()`, a change of the query, or `ready`.
    fn page_failed(mut self: Pin<&mut Self>, serial: u64, error_json: &QString) {
        if self
            .as_mut()
            .list_mut()
            .and_then(|list| list.page_failed(serial))
            .is_none()
        {
            return;
        }
        let text = error_json.to_string();
        let never = serde_json::from_str::<Value>(&text)
            .is_ok_and(|e| e.get("retry").and_then(Value::as_str) == Some("never"));
        if never {
            self.as_mut().set_error_to(json_variant(&text));
            self.as_mut().rust_mut().retry_at = None;
            return;
        }
        self.page_error(json_variant(&text));
    }

    /// The page out failed with `error`: it is asked again later, each wait twice the last.
    fn page_error(mut self: Pin<&mut Self>, error: QVariant) {
        self.as_mut().set_error_to(error);
        let ms = match self.retry_ms {
            0 => RETRY_FIRST_MS,
            ms => ms.saturating_mul(2).min(RETRY_MAX_MS),
        };
        let mut rust = self.as_mut().rust_mut();
        rust.retry_ms = ms;
        rust.retry_at = Some(now_ms() + ms);
    }

    pub fn core_call_finished(mut self: Pin<&mut Self>, id: &QString, result_json: &QString) {
        let Some(req) = self.as_mut().rust_mut().asked.remove(&id.to_string()) else {
            return;
        };
        let mut result: Value = serde_json::from_str(&result_json.to_string()).unwrap_or_default();
        let structured = result
            .get_mut("structured")
            .map(Value::take)
            .unwrap_or_default();
        match req {
            Req::Page(serial) => self.as_mut().page_in(serial, &structured),
            Req::Facets(serial) => {
                if let Some(list) = self.as_mut().list_mut() {
                    list.add_facets(serial, &structured);
                }
            }
            Req::Reread(key) => {
                let at = self
                    .as_mut()
                    .list_mut()
                    .and_then(|list| list.apply_reread(&key, &structured));
                if let Some(i) = at {
                    let index = self.index(to_i32(i), 0, &QModelIndex::default());
                    self.as_mut()
                        .data_changed(&index, &index, &cxx_qt_lib::QList::default());
                }
            }
        }
        self.after_change();
    }

    /// The page `serial` came in with `structured`.
    fn page_in(mut self: Pin<&mut Self>, serial: u64, structured: &Value) {
        let Some(list) = self.as_mut().list_mut() else {
            return;
        };
        if list.page_out() != Some(serial) {
            return; // superseded
        }
        let change = list.add_page(serial, structured);
        if change.failed {
            let tool = list.tool();
            tracing::warn!(tool, "an asset list page's answer couldn't be read");
            self.page_error(json_variant(&bad_answer(tool).to_string()));
            return;
        }
        if change.reset {
            // SAFETY: each change is begun and ended around it, on the GUI thread.
            unsafe { self.as_mut().begin_reset_model() };
            if let Some(list) = self.as_mut().list_mut() {
                retire(list.commit());
            }
            self.as_mut().rust_mut().thumb_rows.clear();
            unsafe { self.as_mut().end_reset_model() };
        } else {
            for i in &change.updated {
                let index = self.index(to_i32(*i), 0, &QModelIndex::default());
                self.as_mut()
                    .data_changed(&index, &index, &cxx_qt_lib::QList::default());
            }
            match change.insert {
                Some((first, last)) => {
                    unsafe {
                        self.as_mut().begin_insert_rows(
                            &QModelIndex::default(),
                            to_i32(first),
                            to_i32(last),
                        );
                    }
                    if let Some(list) = self.as_mut().list_mut() {
                        retire(list.commit());
                    }
                    unsafe { self.as_mut().end_insert_rows() };
                }
                None => {
                    if let Some(list) = self.as_mut().list_mut() {
                        retire(list.commit());
                    }
                }
            }
        }
        {
            let mut rust = self.as_mut().rust_mut();
            rust.retry_ms = 0;
            rust.retry_at = None;
        }
        self.as_mut().set_error_to(QVariant::default());
        // A load goes on until it is finished (`crate::asset_list`, "Loads").
        let more = self.as_mut().list_mut().and_then(AssetList::load_more);
        if let Some(ask) = more {
            self.send_page(ask);
        }
    }

    pub fn core_call_failed(mut self: Pin<&mut Self>, id: &QString, error_json: &QString) {
        let Some(req) = self.as_mut().rust_mut().asked.remove(&id.to_string()) else {
            return;
        };
        self.as_mut().failed(req, error_json);
        self.after_change();
    }

    /// The model's calls never wait on a confirmation: as a failure.
    pub fn core_call_pending(mut self: Pin<&mut Self>, id: &QString, pending_json: &QString) {
        let Some(req) = self.as_mut().rust_mut().asked.remove(&id.to_string()) else {
            return;
        };
        core_cancel(&self.link, id);
        let said = Logged::of(&pending_json.to_string());
        tracing::warn!(
            confirmation = said.confirmation_id,
            "an asset list call asked for a confirmation"
        );
        self.as_mut().failed(req, pending_json);
        self.after_change();
    }

    fn failed(mut self: Pin<&mut Self>, req: Req, error_json: &QString) {
        match req {
            Req::Page(serial) => {
                let said = Logged::of(&error_json.to_string());
                tracing::warn!(
                    code = said.code,
                    trace_id = said.trace_id,
                    "an asset list page failed"
                );
                self.page_failed(serial, error_json);
            }
            Req::Facets(serial) => {
                if let Some(list) = self.as_mut().list_mut() {
                    list.facets_failed(serial);
                }
            }
            Req::Reread(key) => {
                let error: Value =
                    serde_json::from_str(&error_json.to_string()).unwrap_or_default();
                // A row gone is removed in the next frame.
                if let Some(list) = self.as_mut().list_mut() {
                    list.reread_failed(&key, &error);
                }
            }
        }
    }

    pub fn core_connection_changed(mut self: Pin<&mut Self>) {
        if core_connection(&self.link) == QString::from("ready") {
            let failed = self.list.as_ref().is_some_and(AssetList::has_failed);
            let again = if failed {
                {
                    let mut rust = self.as_mut().rust_mut();
                    rust.retry_ms = 0;
                    rust.retry_at = None;
                }
                self.as_mut().list_mut().and_then(AssetList::retry)
            } else {
                None
            };
            match again {
                Some(ask) => self.as_mut().send_page(ask),
                None if !self.loaded => self.as_mut().start_load(),
                None => {}
            }
        }
        self.after_change();
    }

    pub fn core_event_received(
        mut self: Pin<&mut Self>,
        topic: &QString,
        kind: &QString,
        _seq: f64,
        data_json: &QString,
    ) {
        let topic = topic.to_string();
        if !self.followed.iter().any(|t| *t == topic) {
            return;
        }
        // What an event asks (a re-read, a removal, a reload) is done by the timer.
        match kind.to_string().as_str() {
            "event" => {
                let data: Value = serde_json::from_str(&data_json.to_string()).unwrap_or_default();
                if let Some(list) = self.as_mut().list_mut() {
                    list.apply_event(&topic, &data);
                }
            }
            "snapshot" | "resync_required" => {
                if let Some(list) = self.as_mut().list_mut() {
                    list.apply_resync(&topic);
                }
            }
            _ => {}
        }
        self.after_change();
    }

    pub fn visible_range(
        mut self: Pin<&mut Self>,
        first: i32,
        last: i32,
        tier: i32,
        scale_pct: i32,
    ) {
        let size = match (u16::try_from(tier), u16::try_from(scale_pct)) {
            (Ok(tier), Ok(scale_pct)) if tier > 0 => Some(ThumbSize::Tier { tier, scale_pct }),
            _ => None,
        };
        // Kept as given, so rows that come later in it are in view; every walk of it is bounded
        // by the rows held.
        let first = usize::try_from(first).unwrap_or(0);
        let range = match usize::try_from(last) {
            Ok(last) if last >= first => first..last.saturating_add(1),
            _ => first..first,
        };
        if range == self.range && size == self.size {
            return;
        }
        // The rows that came into view, or all in view at a new size, read their `thumb` again
        // (it asks now), in the next frame.
        let resized = size != self.size;
        let old = self.range.clone();
        let len = self.list.as_ref().map_or(0, AssetList::len);
        let held = range.start.min(len)..range.end.min(len);
        {
            let mut rust = self.as_mut().rust_mut();
            rust.range = range.clone();
            rust.size = size;
            rust.view_end = Some(range.end);
            if let Some(list) = rust.list.as_mut() {
                list.set_view_end(Some(range.end));
            }
            rust.thumb_rows
                .extend(held.filter(|i| resized || !old.contains(i)));
        }
        if !self.thumb_rows.is_empty() {
            self.schedule(FRAME_MS);
        }
    }

    /// `dataChanged` of `thumb` alone for rows `first..=last`.
    fn thumb_changed_rows(mut self: Pin<&mut Self>, first: usize, last: usize) {
        let mut roles = cxx_qt_lib::QList::<i32>::default();
        roles.append(USER_ROLE + to_i32(THUMB_ROLE));
        let top = self.index(to_i32(first), 0, &QModelIndex::default());
        let bottom = self.index(to_i32(last), 0, &QModelIndex::default());
        self.as_mut().data_changed(&top, &bottom, &roles);
    }

    /// The thumbnail client changed `keys` (queued from its listener).
    fn thumbs_changed(mut self: Pin<&mut Self>, keys: Vec<ThumbKey>) {
        let Some(size) = self.size else {
            return;
        };
        let dirty = {
            let mut rust = self.as_mut().rust_mut();
            for key in keys {
                if key.size == size {
                    rust.thumb_dirty.insert(key.path);
                }
            }
            !rust.thumb_dirty.is_empty()
        };
        if dirty {
            self.schedule(FRAME_MS);
        }
    }

    /// Tells the views which shown rows' `thumb` changed since the last frame, once each.
    fn flush_thumbs(mut self: Pin<&mut Self>) {
        if self.thumb_dirty.is_empty() && self.thumb_rows.is_empty() {
            return;
        }
        let paths = std::mem::take(&mut self.as_mut().rust_mut().thumb_dirty);
        let mut rows = std::mem::take(&mut self.as_mut().rust_mut().thumb_rows);
        let len = self.list.as_ref().map_or(0, AssetList::len);
        let range = self.range.start..self.range.end.min(len);
        rows.retain(|&i| i < len);
        if !paths.is_empty()
            && let Some(list) = self.list.as_ref()
        {
            rows.extend(list.rows_showing(&paths, range));
        }
        // One signal per run of neighbouring rows.
        let mut run: Option<(usize, usize)> = None;
        for i in rows {
            run = match run {
                Some((a, b)) if b + 1 == i => Some((a, i)),
                Some((a, b)) => {
                    self.as_mut().thumb_changed_rows(a, b);
                    Some((i, i))
                }
                None => Some((i, i)),
            };
        }
        if let Some((a, b)) = run {
            self.thumb_changed_rows(a, b);
        }
    }

    pub fn get(&self, row: i32) -> QVariant {
        usize::try_from(row)
            .ok()
            .and_then(|r| self.list.as_ref()?.row(r))
            .map_or_else(QVariant::default, |r| {
                json_variant(&r.to_json().to_string())
            })
    }

    pub fn row_of(&self, r: &QString) -> i32 {
        self.list
            .as_ref()
            .and_then(|list| list.row_of(&r.to_string()))
            .map_or(-1, to_i32)
    }

    pub fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let Some(i) = row_index(index) else {
            return QVariant::default();
        };
        let Some(row) = self.list.as_ref().and_then(|list| list.row(i)) else {
            return QVariant::default();
        };
        let Ok(role) = usize::try_from(role - USER_ROLE) else {
            return QVariant::default();
        };
        if role == THUMB_ROLE {
            return match row.thumb(self.size, self.range.contains(&i)) {
                ThumbWant::Ask(key) => thumb_client::want_variant(key),
                ThumbWant::Fixed(value) => flat_map(&value),
            };
        }
        match row.field(role) {
            Some(Field::Text(t)) => QVariant::from(&QString::from(t)),
            // Every number QML reads is a double.
            #[allow(clippy::cast_precision_loss)]
            Some(Field::Number(n)) => QVariant::from(&(n as f64)),
            Some(Field::Bool(b)) => QVariant::from(&b),
            Some(Field::List(l)) => QVariant::from(
                &l.iter()
                    .map(|t| QString::from(t.as_str()))
                    .collect::<QStringList>(),
            ),
            None => QVariant::default(),
        }
    }

    pub fn row_count(&self, parent: &QModelIndex) -> i32 {
        if parent.is_valid() {
            0
        } else {
            to_i32(self.list.as_ref().map_or(0, AssetList::len))
        }
    }

    pub fn role_hash(&self) -> cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray> {
        let mut hash = cxx_qt_lib::QHash::default();
        for (i, name) in ROLES.iter().enumerate() {
            hash.insert(USER_ROLE + to_i32(i), QByteArray::from(*name));
        }
        hash
    }

    pub fn can_fetch_more(&self, parent: &QModelIndex) -> bool {
        !parent.is_valid() && self.list.as_ref().is_some_and(AssetList::can_fetch_more)
    }

    pub fn fetch_more(mut self: Pin<&mut Self>, parent: &QModelIndex) {
        if parent.is_valid() {
            return;
        }
        if let Some(ask) = self.as_mut().list_mut().and_then(AssetList::ask_more) {
            self.send_page(ask);
        }
    }
}

/// Drops rows let go of (a swap's, a load given up, a whole list at `restart`): many on a thread
/// of their own, so the GUI thread doesn't free them; fewer in place.
fn retire(retired: Option<Retired>) {
    let Some(retired) = retired else {
        return;
    };
    if retired.len() < DROP_ELSEWHERE_ROWS {
        return;
    }
    // A thread that can't be had drops them here.
    let _ = std::thread::Builder::new()
        .name("asset-list-drop".into())
        .spawn(move || drop(retired));
}
