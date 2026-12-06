//! `AssetDetail` (module `Lilith.Core`): one asset's full detail for the Inspector and Review
//! (APP-145, APP-161, APP-165; Appendix J "Inspector", "Review"). What it shows, and every rule
//! of how a read becomes rows, is [`crate::asset_detail`]'s; this is the Qt wrapper.
//!
//! - **Properties:** `core` (the `Core` singleton, or any object with its API), `assetRef` (the
//!   asset, `lil://<workspace>/<project>/<asset_id>`, with or without `@<version>`; anything else
//!   shows nothing), `active` (default true: the panel is shown) and, read-only, `loaded` (a
//!   read of the current `assetRef` is in, or it is gone), `gone` and `goneReason` (`trashed`,
//!   `moved` or `unknown`; `""` while not gone), `error` (the last failed read's error body as a
//!   map; none, which QML reads as `undefined`, once a read is in), `summary` (the header, a
//!   map), `nextVersions` (`{major, minor, patch}`), `proposedBump` (`minor` or `patch`),
//!   `autoPick` (the approved version's automatic pick as written, with `version`; null when it
//!   wasn't picked automatically), and the seven list models `versions`, `takes`, `notes`,
//!   `timeline`, `uses`, `usedBy` and `files` (`DetailRows`, whose roles are
//!   [`crate::asset_detail`]'s `*_ROLES`).
//! - **Invokables:** `notesFor(targetJson)` (the notes shown on a target, `{version, file?}` or
//!   `{run_id, file}`, as a list of maps with the `notes` roles' keys; empty for a target that
//!   doesn't parse) and `version(v)` (the sealed version's `asset.get_version` result as a map,
//!   read on demand: null until it is in, which `versionRead(v)` says. A failed read is
//!   `{error}`. Either is kept, and asking again reads nothing, until a reset: a read of the
//!   asset that lands (an event's re-read or a snapshot), `core.connection` becoming `ready`,
//!   `active` turning on, or `assetRef` naming another asset. A reset other than `assetRef`
//!   tells each version dropped with `versionRead(v)`, so a panel that still shows it asks
//!   again; an `asset.get` out at a reset doesn't reset again when it lands. At most one read of
//!   a version is out at once, and none while `active` is false).
//! - **Following the asset.** While `active`, it follows the asset's topic and reads `asset.get`
//!   once; a snapshot is a read. A change of `assetRef` waits [`REF_WAIT_MS`] before it does (so
//!   moving through a grid costs one read); the old topic is left and its rows go at once. The
//!   same asset under another ref (another `@version`, or none) changes nothing.
//!   Turning `active` on follows and reads at once; turning it off leaves the topic, gives up
//!   what is asked and keeps what is shown. Any event, and `resync_required`, re-reads, at most
//!   once a frame and never two reads at once; `trashed`, and `moved` away from this name, make
//!   it gone with no read (`untrashed` and every other event read again). An answer or event of
//!   a previous `assetRef`, or of anyone else's call, changes nothing (it isn't even parsed). A
//!   failed read, or an answer that is no asset (an array, null, a string, `{}`), sets `error`
//!   and keeps what is shown; while nothing is loaded, `core.connection` becoming `ready` reads
//!   again.
//! - **Rows.** Each read replaces the rows: a list whose rows stayed the same rows is told as
//!   the rows that changed (`dataChanged`), any other as a reset.
//! - **Thumbnails** (`takes`' `thumb`): `takes.visibleRange(first, last, tier, scalePct)` names
//!   the rows in view and their tiles' tier and scale, as `AssetListModel.visibleRange` does;
//!   rows outside it ask for nothing. The object listens to the thumbnail client: each key it
//!   hears is queued onto its thread, and each row in view showing it is told changed
//!   (`dataChanged` of `thumb` only) and asks again. A take whose file changed in place (same
//!   path, another hash) is forgotten in the client. It stops listening when it is destroyed.
//! - When it goes, its requests out are cancelled and its topic left.

use core::pin::Pin;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QMap, QMapPair_QString_QVariant, QModelIndex, QString, QVariant};
use serde_json::{Value, json};

use super::core_object::qobject::json_variant;
use super::json_list_model::qobject::{
    core_bound, core_call, core_cancel, core_connection, core_subscribe, core_unsubscribe,
    new_core_link,
};
use super::thumb_client;
use crate::asset_detail::{
    AssetName, Detail, EventEffect, FILE_ROLES, FRAME_MS, GET_TOOL, GET_VERSION_TOOL, NOTE_ROLES,
    REF_WAIT_MS, Rows, RowsChange, TAKE_ROLES, TAKE_THUMB_ROLE, TIMELINE_ROLES, TakeRow, Target,
    ThumbWant, USE_ROLES, USED_BY_ROLES, VERSION_ROLES, changed_thumbs, diff, event_effect,
};
use crate::thumbs::{ListenerId, ThumbKey, ThumbSize};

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

    // First: `AssetDetail`'s properties hold pointers to it, and Qt wants the type complete.
    #[auto_cxx_name]
    unsafe extern "RustQt" {
        /// One of `AssetDetail`'s lists; made by it, never by QML.
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        #[qml_uncreatable]
        type DetailRows = super::DetailRowsRust;

        /// Row `row` as a map of its roles; null past the end.
        #[qinvokable]
        fn get(self: &DetailRows, row: i32) -> QVariant;

        /// The rows in view, `first` to `last`, and their tiles' thumbnail tier and scale
        /// (`takes` only; the other lists have no `thumb`).
        #[qinvokable]
        fn visible_range(
            self: Pin<&mut DetailRows>,
            first: i32,
            last: i32,
            tier: i32,
            scale_pct: i32,
        );

        #[cxx_override]
        fn data(self: &DetailRows, index: &QModelIndex, role: i32) -> QVariant;
        #[cxx_override]
        fn row_count(self: &DetailRows, parent: &QModelIndex) -> i32;
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_hash(self: &DetailRows) -> QHash_i32_QByteArray;

        #[inherit]
        unsafe fn begin_reset_model(self: Pin<&mut DetailRows>);
        #[inherit]
        unsafe fn end_reset_model(self: Pin<&mut DetailRows>);
        #[inherit]
        fn index(self: &DetailRows, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
        #[inherit]
        #[qsignal]
        fn data_changed(
            self: Pin<&mut DetailRows>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QList_i32,
        );
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qproperty(QVariant, core)]
        #[qproperty(QString, asset_ref)]
        #[qproperty(bool, active)]
        #[qproperty(bool, loaded, READ, NOTIFY)]
        #[qproperty(bool, gone, READ, NOTIFY)]
        #[qproperty(QString, gone_reason, READ, NOTIFY)]
        #[qproperty(QVariant, error, READ, NOTIFY)]
        #[qproperty(QVariant, summary, READ, NOTIFY)]
        #[qproperty(QVariant, next_versions, READ, NOTIFY)]
        #[qproperty(QString, proposed_bump, READ, NOTIFY)]
        #[qproperty(QVariant, auto_pick, READ, NOTIFY)]
        #[qproperty(*mut DetailRows, versions, READ, CONSTANT)]
        #[qproperty(*mut DetailRows, takes, READ, CONSTANT)]
        #[qproperty(*mut DetailRows, notes, READ, CONSTANT)]
        #[qproperty(*mut DetailRows, timeline, READ, CONSTANT)]
        #[qproperty(*mut DetailRows, uses, READ, CONSTANT)]
        #[qproperty(*mut DetailRows, used_by, READ, CONSTANT)]
        #[qproperty(*mut DetailRows, files, READ, CONSTANT)]
        type AssetDetail = super::AssetDetailRust;

        /// The notes shown on the target `target_json` (module docs).
        #[qinvokable]
        fn notes_for(self: &AssetDetail, target_json: &QString) -> QVariant;

        /// The sealed version `version`'s detail, read on demand (module docs).
        #[qinvokable]
        fn version(self: Pin<&mut AssetDetail>, version: &QString) -> QVariant;

        /// `version(version)` has its answer.
        #[qsignal]
        fn version_read(self: Pin<&mut AssetDetail>, version: QString);

        /// `core`'s signals (`src/qt/core_link.h`), not for QML.
        #[qinvokable]
        fn core_call_finished(self: Pin<&mut AssetDetail>, id: &QString, result_json: &QString);
        #[qinvokable]
        fn core_call_failed(self: Pin<&mut AssetDetail>, id: &QString, error_json: &QString);
        #[qinvokable]
        fn core_call_pending(self: Pin<&mut AssetDetail>, id: &QString, pending_json: &QString);
        #[qinvokable]
        fn core_connection_changed(self: Pin<&mut AssetDetail>);
        #[qinvokable]
        fn core_event_received(
            self: Pin<&mut AssetDetail>,
            topic: &QString,
            kind: &QString,
            seq: f64,
            data_json: &QString,
        );
        /// The ref wait and frame timer (`src/qt/core_link.h`), not for QML.
        #[qinvokable]
        fn core_timer_due(self: Pin<&mut AssetDetail>, generation: u64);
    }

    impl cxx_qt::Threading for AssetDetail {}
    impl cxx_qt::Initialize for AssetDetail {}

    #[namespace = "lil_qt"]
    unsafe extern "C++" {
        include!("lil_qt/src/qt/core_link.h");
        // The list models' link (`json_list_model`), whose helpers are called from there.
        type CoreLink = crate::qt::json_list_model::qobject::CoreLink;

        #[cxx_name = "bindAssetDetail"]
        fn bind_asset_detail(link: &CoreLink, detail: &AssetDetail, core: &QVariant) -> bool;
        /// Calls `detail.coreTimerDue(generation)` in `ms` ms, unless it is gone by then.
        #[cxx_name = "assetDetailLater"]
        fn asset_detail_later(detail: &AssetDetail, ms: u32, generation: u64);
        /// A new list of `detail`'s, owned by it (its Qt parent): the pointer lives only as long
        /// as `detail` does.
        #[cxx_name = "newDetailRows"]
        fn new_detail_rows(detail: Pin<&mut AssetDetail>) -> *mut DetailRows;
    }
}

pub use qobject::{AssetDetail, DetailRows};

/// A JSON value as a delegate reads it: text, a number, a bool, a map, a list or null.
fn to_variant(value: &Value) -> QVariant {
    match value {
        Value::Null => QVariant::default(),
        Value::Bool(b) => QVariant::from(b),
        Value::Number(n) => QVariant::from(&n.as_f64().unwrap_or_default()),
        Value::String(s) => QVariant::from(&QString::from(s.as_str())),
        Value::Array(_) | Value::Object(_) => json_variant(&value.to_string()),
    }
}

fn to_i32(n: usize) -> i32 {
    i32::try_from(n).unwrap_or(i32::MAX)
}

fn row_index(index: &QModelIndex) -> Option<usize> {
    (!index.parent().is_valid())
        .then(|| usize::try_from(index.row()).ok())
        .flatten()
}

/// `DetailRows`' Rust side: one list of the detail.
pub struct DetailRowsRust {
    roles: &'static [&'static str],
    rows: Rows,
    /// The `takes` list's rows (empty for the others), for `thumb`.
    takes: Vec<TakeRow>,
    /// Whether this is `takes`.
    thumbs: bool,
    /// The rows in view and their thumbnail size (none until `visibleRange` names a tier).
    range: Range<usize>,
    size: Option<ThumbSize>,
}

impl Default for DetailRowsRust {
    fn default() -> Self {
        Self {
            roles: &[],
            rows: Rows::default(),
            takes: Vec::new(),
            thumbs: false,
            range: 0..0,
            size: None,
        }
    }
}

impl qobject::DetailRows {
    /// Row `i`'s value at role `role` (counted from 0), as `data` gives it.
    fn value(&self, i: usize, role: usize) -> QVariant {
        if self.thumbs && role == TAKE_THUMB_ROLE {
            return match self.takes.get(i) {
                Some(take) => match take.thumb(self.size, self.range.contains(&i)) {
                    ThumbWant::Ask(key) => thumb_client::want_variant(key),
                    ThumbWant::Fixed(value) => json_variant(&value.to_string()),
                },
                None => QVariant::default(),
            };
        }
        self.rows
            .values
            .get(i)
            .and_then(|r| r.get(role))
            .map_or_else(QVariant::default, to_variant)
    }

    pub fn get(&self, row: i32) -> QVariant {
        let Some(i) = usize::try_from(row)
            .ok()
            .filter(|&i| i < self.rows.values.len())
        else {
            return QVariant::default();
        };
        let mut map = QMap::<QMapPair_QString_QVariant>::default();
        for (role, name) in self.roles.iter().enumerate() {
            map.insert(QString::from(*name), self.value(i, role));
        }
        QVariant::from(&map)
    }

    pub fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        match (row_index(index), usize::try_from(role - USER_ROLE)) {
            (Some(i), Ok(role)) => self.value(i, role),
            _ => QVariant::default(),
        }
    }

    pub fn row_count(&self, parent: &QModelIndex) -> i32 {
        if parent.is_valid() {
            0
        } else {
            to_i32(self.rows.values.len())
        }
    }

    pub fn role_hash(&self) -> cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray> {
        let mut hash = cxx_qt_lib::QHash::default();
        for (i, name) in self.roles.iter().enumerate() {
            hash.insert(USER_ROLE + to_i32(i), QByteArray::from(*name));
        }
        hash
    }

    /// Replaces the rows (module docs, "Rows"); `takes` for the `takes` list.
    fn replace(mut self: Pin<&mut Self>, rows: Rows, takes: Vec<TakeRow>) {
        if self.thumbs {
            // A file rewritten in place: its thumbnail is asked for again.
            for path in changed_thumbs(&self.takes, &takes) {
                thumb_client::forget(&path);
            }
        }
        match diff(&self.rows, &rows) {
            RowsChange::Same => {
                self.as_mut().rust_mut().takes = takes;
            }
            RowsChange::Rows(changed) => {
                {
                    let mut rust = self.as_mut().rust_mut();
                    rust.rows = rows;
                    rust.takes = takes;
                }
                for i in changed {
                    let index = self.index(to_i32(i), 0, &QModelIndex::default());
                    self.as_mut()
                        .data_changed(&index, &index, &cxx_qt_lib::QList::default());
                }
            }
            RowsChange::Reset => {
                // SAFETY: the reset is begun and ended around the change, on the GUI thread.
                unsafe { self.as_mut().begin_reset_model() };
                {
                    let mut rust = self.as_mut().rust_mut();
                    rust.rows = rows;
                    rust.takes = takes;
                }
                unsafe { self.as_mut().end_reset_model() };
            }
        }
    }

    pub fn visible_range(
        mut self: Pin<&mut Self>,
        first: i32,
        last: i32,
        tier: i32,
        scale_pct: i32,
    ) {
        if !self.thumbs {
            return;
        }
        let size = match (u16::try_from(tier), u16::try_from(scale_pct)) {
            (Ok(tier), Ok(scale_pct)) if tier > 0 => Some(ThumbSize::Tier { tier, scale_pct }),
            _ => None,
        };
        let first = usize::try_from(first).unwrap_or(0);
        let range = match usize::try_from(last) {
            Ok(last) if last >= first => first..last + 1,
            _ => first..first,
        };
        if range == self.range && size == self.size {
            return;
        }
        {
            let mut rust = self.as_mut().rust_mut();
            rust.range = range.clone();
            rust.size = size;
        }
        // The rows in view read their `thumb` again (it asks now).
        let end = range.end.min(self.takes.len());
        for i in range.start..end {
            self.as_mut().thumb_changed(i);
        }
    }

    /// `dataChanged` of `thumb` alone for row `i`.
    fn thumb_changed(mut self: Pin<&mut Self>, i: usize) {
        let mut roles = cxx_qt_lib::QList::<i32>::default();
        roles.append(USER_ROLE + to_i32(TAKE_THUMB_ROLE));
        let index = self.index(to_i32(i), 0, &QModelIndex::default());
        self.as_mut().data_changed(&index, &index, &roles);
    }

    /// The thumbnail client changed `keys`: each row in view that shows one of them asks again.
    fn thumbs_changed(mut self: Pin<&mut Self>, keys: &[ThumbKey]) {
        let Some(size) = self.size else {
            return;
        };
        let paths: HashSet<&str> = keys
            .iter()
            .filter(|k| k.size == size)
            .map(|k| k.path.as_str())
            .collect();
        if paths.is_empty() {
            return;
        }
        let end = self.range.end.min(self.takes.len());
        let rows: Vec<usize> = (self.range.start..end)
            .filter(|&i| paths.contains(self.takes[i].thumb_path.as_str()))
            .collect();
        for i in rows {
            self.as_mut().thumb_changed(i);
        }
    }
}

/// `AssetDetail`'s Rust side (module docs).
pub struct AssetDetailRust {
    core: QVariant,
    asset_ref: QString,
    active: bool,
    loaded: bool,
    gone: bool,
    gone_reason: QString,
    error: QVariant,
    summary: QVariant,
    next_versions: QVariant,
    proposed_bump: QString,
    auto_pick: QVariant,
    versions: *mut qobject::DetailRows,
    takes: *mut qobject::DetailRows,
    notes: *mut qobject::DetailRows,
    timeline: *mut qobject::DetailRows,
    uses: *mut qobject::DetailRows,
    used_by: *mut qobject::DetailRows,
    files: *mut qobject::DetailRows,
    /// The asset `assetRef` names.
    name: Option<AssetName>,
    /// What is shown.
    detail: Detail,
    /// The topic followed through `core`.
    followed: Option<String>,
    /// The `asset.get` asked for, and whether an event wants another.
    reading: Option<String>,
    want_read: bool,
    /// The generation of the ref wait's timer and of the frame timer, when one is set; a timer
    /// of another generation is stale.
    ref_timer: Option<u64>,
    frame_timer: Option<u64>,
    timer_generation: u64,
    /// `asset.get_version` asked for (request id to version), what came back, and the failures
    /// kept (until a reset, [`AssetDetail::forget_versions`]).
    versions_asked: HashMap<String, String>,
    version_cache: HashMap<String, Value>,
    version_failed: HashMap<String, Value>,
    /// The `asset.get` asked for at a reset: its answer doesn't reset again.
    reset_read: Option<String>,
    listener: Option<ListenerId>,
    link: cxx::UniquePtr<qobject::CoreLink>,
}

impl Default for AssetDetailRust {
    fn default() -> Self {
        Self {
            core: QVariant::default(),
            asset_ref: QString::default(),
            active: true,
            loaded: false,
            gone: false,
            gone_reason: QString::default(),
            error: QVariant::default(),
            summary: QVariant::default(),
            next_versions: QVariant::default(),
            proposed_bump: QString::default(),
            auto_pick: QVariant::default(),
            versions: std::ptr::null_mut(),
            takes: std::ptr::null_mut(),
            notes: std::ptr::null_mut(),
            timeline: std::ptr::null_mut(),
            uses: std::ptr::null_mut(),
            used_by: std::ptr::null_mut(),
            files: std::ptr::null_mut(),
            name: None,
            detail: Detail::default(),
            followed: None,
            reading: None,
            want_read: false,
            ref_timer: None,
            frame_timer: None,
            timer_generation: 0,
            versions_asked: HashMap::new(),
            version_cache: HashMap::new(),
            version_failed: HashMap::new(),
            reset_read: None,
            listener: None,
            link: new_core_link(),
        }
    }
}

impl Drop for AssetDetailRust {
    fn drop(&mut self) {
        if let Some(id) = self.listener.take() {
            thumb_client::unlisten(id);
        }
        if let Some(id) = self.reading.take() {
            core_cancel(&self.link, &QString::from(id.as_str()));
        }
        for (id, _) in self.versions_asked.drain() {
            core_cancel(&self.link, &QString::from(id.as_str()));
        }
        if let Some(topic) = self.followed.take() {
            core_unsubscribe(&self.link, &QString::from(topic.as_str()));
        }
    }
}

/// One of the seven lists.
#[derive(Clone, Copy)]
enum List {
    Versions,
    Takes,
    Notes,
    Timeline,
    Uses,
    UsedBy,
    Files,
}

const LISTS: [List; 7] = [
    List::Versions,
    List::Takes,
    List::Notes,
    List::Timeline,
    List::Uses,
    List::UsedBy,
    List::Files,
];

impl List {
    fn roles(self) -> &'static [&'static str] {
        match self {
            List::Versions => &VERSION_ROLES,
            List::Takes => &TAKE_ROLES,
            List::Notes => &NOTE_ROLES,
            List::Timeline => &TIMELINE_ROLES,
            List::Uses => &USE_ROLES,
            List::UsedBy => &USED_BY_ROLES,
            List::Files => &FILE_ROLES,
        }
    }
}

impl cxx_qt::Initialize for AssetDetail {
    fn initialize(mut self: Pin<&mut Self>) {
        for list in LISTS {
            let ptr = qobject::new_detail_rows(self.as_mut());
            // SAFETY: a new QObject whose Qt parent is this object: it lives as long as this
            // object does, is used only on its thread, and nothing else holds it yet.
            if let Some(mut rows) =
                unsafe { ptr.as_mut() }.map(|r| unsafe { Pin::new_unchecked(r) })
            {
                let mut rust = rows.as_mut().rust_mut();
                rust.roles = list.roles();
                rust.thumbs = matches!(list, List::Takes);
            }
            *self.as_mut().list_ptr(list) = ptr;
        }
        let thread = self.qt_thread();
        let id = thumb_client::listen(Box::new(move |keys: &[ThumbKey]| {
            let keys = keys.to_vec();
            // Only queued: the listener runs with the client unlocked, maybe inside another
            // object's call. An object that is gone hears nothing (the queue fails).
            let _ = thread.queue(move |detail| detail.thumbs_changed(keys));
        }));
        self.as_mut().rust_mut().listener = Some(id);
        self.as_mut().on_core_changed(AssetDetail::rebind).release();
        self.as_mut()
            .on_asset_ref_changed(AssetDetail::ref_changed)
            .release();
        self.as_mut()
            .on_active_changed(AssetDetail::active_set)
            .release();
    }
}

impl qobject::AssetDetail {
    fn list_ptr(self: Pin<&mut Self>, list: List) -> &mut *mut qobject::DetailRows {
        // SAFETY of the projection: the pointers are plain Rust data, never pinned.
        let rust = unsafe { self.rust_mut().get_unchecked_mut() };
        match list {
            List::Versions => &mut rust.versions,
            List::Takes => &mut rust.takes,
            List::Notes => &mut rust.notes,
            List::Timeline => &mut rust.timeline,
            List::Uses => &mut rust.uses,
            List::UsedBy => &mut rust.used_by,
            List::Files => &mut rust.files,
        }
    }

    /// The list `list`, made in `initialize`.
    fn rows(self: Pin<&mut Self>, list: List) -> Option<Pin<&mut qobject::DetailRows>> {
        let ptr = match list {
            List::Versions => self.versions,
            List::Takes => self.takes,
            List::Notes => self.notes,
            List::Timeline => self.timeline,
            List::Uses => self.uses,
            List::UsedBy => self.used_by,
            List::Files => self.files,
        };
        // SAFETY: a child of this object (its Qt parent), alive while this object is and used
        // only on its thread; the borrow is this object's, so it is never taken twice.
        unsafe { ptr.as_mut() }.map(|r| unsafe { Pin::new_unchecked(r) })
    }

    /// A new `core`: the old one's requests and topic are given up, and the asset is followed
    /// on the new one at once.
    fn rebind(mut self: Pin<&mut Self>) {
        self.as_mut().leave();
        qobject::bind_asset_detail(&self.link, &self, &self.core);
        self.start();
    }

    /// A new `assetRef`: the old asset's topic, requests and rows go at once; the new one is
    /// followed after [`REF_WAIT_MS`].
    /// The same asset under another ref (another `@version`, or none) changes nothing: its
    /// topic keeps it current.
    fn ref_changed(mut self: Pin<&mut Self>) {
        let name = AssetName::parse(&self.asset_ref.to_string());
        if name == self.name {
            return;
        }
        self.as_mut().leave();
        {
            let mut rust = self.as_mut().rust_mut();
            rust.name = name;
            rust.version_cache.clear();
            rust.version_failed.clear();
        }
        self.as_mut().show(Detail::default(), false);
        self.as_mut().set_error_to(QVariant::default());
        if self.active && self.name.is_some() {
            let generation = self.as_mut().next_generation();
            self.as_mut().rust_mut().ref_timer = Some(generation);
            qobject::asset_detail_later(
                &self,
                u32::try_from(REF_WAIT_MS).unwrap_or(u32::MAX),
                generation,
            );
        }
    }

    fn active_set(mut self: Pin<&mut Self>) {
        if self.active {
            self.as_mut().start();
            self.forget_versions();
        } else {
            self.as_mut().leave();
        }
    }

    fn next_generation(mut self: Pin<&mut Self>) -> u64 {
        let mut rust = self.as_mut().rust_mut();
        rust.timer_generation += 1;
        rust.timer_generation
    }

    /// Gives up the topic followed, the reads asked for and the timers.
    fn leave(mut self: Pin<&mut Self>) {
        let (reading, asked, followed) = {
            let mut rust = self.as_mut().rust_mut();
            rust.want_read = false;
            rust.ref_timer = None;
            rust.frame_timer = None;
            let asked: Vec<String> = rust.versions_asked.drain().map(|(id, _)| id).collect();
            (rust.reading.take(), asked, rust.followed.take())
        };
        for id in reading.into_iter().chain(asked) {
            core_cancel(&self.link, &QString::from(id.as_str()));
        }
        if let Some(topic) = followed {
            core_unsubscribe(&self.link, &QString::from(topic.as_str()));
        }
    }

    /// Follows the asset's topic and reads it once, if it is shown and has a core.
    fn start(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().ref_timer = None;
        let Some(name) = self.name.clone() else {
            return;
        };
        if !self.active || !core_bound(&self.link) {
            return;
        }
        let topic = name.topic();
        if self.followed.as_deref() != Some(topic.as_str()) {
            if let Some(old) = self.as_mut().rust_mut().followed.take() {
                core_unsubscribe(&self.link, &QString::from(old.as_str()));
            }
            core_subscribe(&self.link, &QString::from(topic.as_str()));
            self.as_mut().rust_mut().followed = Some(topic);
        }
        self.read();
    }

    /// Asks `asset.get`, unless a read is out (then once more after it).
    fn read(mut self: Pin<&mut Self>) {
        if self.reading.is_some() {
            self.as_mut().rust_mut().want_read = true;
            return;
        }
        let Some(name) = self.name.clone() else {
            return;
        };
        self.as_mut().rust_mut().want_read = false;
        let args = QString::from(name.get_args().to_string());
        let id = core_call(&self.link, &QString::from(GET_TOOL), &args);
        if !id.is_empty() {
            self.as_mut().rust_mut().reading = Some(id.to_string());
        }
    }

    /// An event wants a read: at most once a frame, never two at once.
    fn want_reread(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().want_read = true;
        self.schedule_frame();
    }

    fn schedule_frame(mut self: Pin<&mut Self>) {
        if !self.want_read || self.reading.is_some() || self.frame_timer.is_some() {
            return;
        }
        let generation = self.as_mut().next_generation();
        self.as_mut().rust_mut().frame_timer = Some(generation);
        qobject::asset_detail_later(
            &self,
            u32::try_from(FRAME_MS).unwrap_or(u32::MAX),
            generation,
        );
    }

    pub fn core_timer_due(mut self: Pin<&mut Self>, generation: u64) {
        if self.ref_timer == Some(generation) {
            self.start();
        } else if self.frame_timer == Some(generation) {
            self.as_mut().rust_mut().frame_timer = None;
            if self.want_read && self.followed.is_some() {
                self.read();
            }
        }
    }

    /// Shows `detail`: every list and property from it.
    fn show(mut self: Pin<&mut Self>, detail: Detail, loaded: bool) {
        let takes = detail.take_rows();
        let lists = [
            detail.version_rows(),
            Detail::take_rows_of(&takes),
            detail.note_rows(),
            detail.timeline_rows(),
            detail.use_rows(),
            detail.used_by_rows(),
            detail.file_rows(),
        ];
        let mut takes = Some(takes);
        for (list, rows) in LISTS.into_iter().zip(lists) {
            let own = if matches!(list, List::Takes) {
                takes.take().unwrap_or_default()
            } else {
                Vec::new()
            };
            if let Some(model) = self.as_mut().rows(list) {
                model.replace(rows, own);
            }
        }
        let old = std::mem::replace(&mut self.as_mut().rust_mut().detail, detail);
        let new = &self.detail;
        let (summary, next, bump, pick) = (
            (old.summary() != new.summary()).then(|| new.summary()),
            (old.next_versions() != new.next_versions()).then(|| new.next_versions()),
            (old.proposed_bump() != new.proposed_bump()).then(|| new.proposed_bump().to_string()),
            (old.auto_pick() != new.auto_pick()).then(|| new.auto_pick()),
        );
        let gone = new.gone();
        if let Some(summary) = summary {
            self.as_mut().rust_mut().summary = json_variant(&summary.to_string());
            self.as_mut().summary_changed();
        }
        if let Some(next) = next {
            self.as_mut().rust_mut().next_versions = json_variant(&next.to_string());
            self.as_mut().next_versions_changed();
        }
        if let Some(bump) = bump {
            self.as_mut().rust_mut().proposed_bump = QString::from(bump.as_str());
            self.as_mut().proposed_bump_changed();
        }
        if let Some(pick) = pick {
            self.as_mut().rust_mut().auto_pick = json_variant(&pick.to_string());
            self.as_mut().auto_pick_changed();
        }
        let reason = QString::from(gone.map_or("", |g| g.as_str()));
        if self.gone_reason != reason {
            self.as_mut().rust_mut().gone_reason = reason;
            self.as_mut().gone_reason_changed();
        }
        if self.gone != gone.is_some() {
            self.as_mut().rust_mut().gone = gone.is_some();
            self.as_mut().gone_changed();
        }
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

    /// A read's answer (or a snapshot): shown, unless it failed, which keeps what is shown.
    /// A read that lands is a reset of the versions read (`reset`), unless it was asked at one.
    fn apply(mut self: Pin<&mut Self>, result: Value, reset: bool) {
        let detail = Detail::from_value(result);
        if let Some(error) = detail.failed() {
            tracing::warn!(error = %error, "an asset read failed");
            let error = json_variant(&error.to_string());
            self.set_error_to(error);
            return;
        }
        self.as_mut().set_error_to(QVariant::default());
        self.as_mut().show(detail, true);
        if reset {
            self.forget_versions();
        }
    }

    /// The read asked for has its answer: shown, then the read an event asked for meanwhile.
    fn read_answered(mut self: Pin<&mut Self>, result: Value) {
        let at_reset = {
            let mut rust = self.as_mut().rust_mut();
            let id = rust.reading.take();
            id.is_some() && rust.reset_read.take() == id
        };
        self.as_mut().apply(result, !at_reset);
        self.schedule_frame();
    }

    /// A reset (`assetRef` aside): the versions read and the failures kept are dropped, and
    /// `versionRead(v)` tells each version dropped once, so a panel that still shows it asks
    /// again; a version read still out is left to answer. An `asset.get` that is out now (one
    /// [`AssetDetail::start`] just asked) was asked at this reset, so it doesn't reset again.
    fn forget_versions(mut self: Pin<&mut Self>) {
        let dropped = {
            let mut rust = self.as_mut().rust_mut();
            rust.reset_read = rust.reading.clone();
            let mut dropped: Vec<String> = rust.version_cache.drain().map(|(v, _)| v).collect();
            dropped.extend(rust.version_failed.drain().map(|(v, _)| v));
            dropped.sort();
            dropped.dedup();
            dropped
        };
        for version in dropped {
            self.as_mut().version_read(QString::from(version.as_str()));
        }
    }

    /// Whether `id` is one of this object's own calls. The core's signals carry every request
    /// of the process: any other id is left alone, unparsed.
    fn asked(&self, id: &str) -> bool {
        self.reading.as_deref() == Some(id) || self.versions_asked.contains_key(id)
    }

    pub fn core_call_finished(self: Pin<&mut Self>, id: &QString, result_json: &QString) {
        let id = id.to_string();
        if !self.asked(&id) {
            return;
        }
        // A tool's answer is `{structured, ...}`; anything else holds no result.
        let structured = match serde_json::from_str::<Value>(&result_json.to_string()) {
            Ok(Value::Object(mut answer)) => answer.remove("structured").unwrap_or(Value::Null),
            _ => Value::Null,
        };
        self.answered(&id, Ok(structured));
    }

    pub fn core_call_failed(self: Pin<&mut Self>, id: &QString, error_json: &QString) {
        let id = id.to_string();
        if !self.asked(&id) {
            return;
        }
        let error: Value = serde_json::from_str(&error_json.to_string()).unwrap_or(Value::Null);
        self.answered(&id, Err(error));
    }

    /// One of this object's calls has its answer: a result, or a failure's error body.
    fn answered(mut self: Pin<&mut Self>, id: &str, answer: Result<Value, Value>) {
        if self.reading.as_deref() == Some(id) {
            let result = match answer {
                Ok(result) => result,
                Err(error) => json!({ "error": error }),
            };
            self.read_answered(result);
            return;
        }
        let Some(version) = self.as_mut().rust_mut().versions_asked.remove(id) else {
            return;
        };
        {
            let mut rust = self.as_mut().rust_mut();
            match answer {
                Ok(result) if result.is_object() => {
                    rust.version_cache.insert(version.clone(), result);
                }
                Ok(_) => {
                    let error = json!({"code": "core.bug",
                                       "message": "asset.get_version answered no version"});
                    rust.version_failed
                        .insert(version.clone(), json!({ "error": error }));
                }
                Err(error) => {
                    rust.version_failed
                        .insert(version.clone(), json!({ "error": error }));
                }
            }
        }
        self.version_read(QString::from(version.as_str()));
    }

    /// A read never waits on a confirmation: it is given up as failed.
    pub fn core_call_pending(self: Pin<&mut Self>, id: &QString, pending_json: &QString) {
        let id_text = id.to_string();
        if !self.asked(&id_text) {
            return;
        }
        core_cancel(&self.link, id);
        let pending: Value = serde_json::from_str(&pending_json.to_string()).unwrap_or_default();
        let error = json!({"code": "core.bug", "message": "a read asked for a confirmation",
                           "pending": pending});
        self.answered(&id_text, Err(error));
    }

    /// A connection that becomes ready reads again while nothing is loaded, and is a reset of
    /// the versions read.
    pub fn core_connection_changed(mut self: Pin<&mut Self>) {
        let ready = core_connection(&self.link) == QString::from("ready");
        if !ready {
            return;
        }
        if self.active && !self.loaded && self.reading.is_none() && self.ref_timer.is_none() {
            self.as_mut().start();
        }
        self.forget_versions();
    }

    pub fn core_event_received(
        mut self: Pin<&mut Self>,
        topic: &QString,
        kind: &QString,
        _seq: f64,
        data_json: &QString,
    ) {
        // Another asset's topic, or a previous `assetRef`'s.
        if self.followed.as_deref() != Some(topic.to_string().as_str()) {
            return;
        }
        let Some(name) = self.name.clone() else {
            return;
        };
        let data: Value = serde_json::from_str(&data_json.to_string()).unwrap_or_default();
        match kind.to_string().as_str() {
            "snapshot" => self.apply(data, true),
            "resync_required" => self.want_reread(),
            "event" => match event_effect(&data, &name) {
                EventEffect::Reread => self.want_reread(),
                EventEffect::Gone(reason) => {
                    let reading = {
                        let mut rust = self.as_mut().rust_mut();
                        rust.want_read = false;
                        rust.frame_timer = None;
                        rust.reading.take()
                    };
                    if let Some(id) = reading {
                        core_cancel(&self.link, &QString::from(id.as_str()));
                    }
                    self.as_mut().set_error_to(QVariant::default());
                    self.show(Detail::gone_as(reason), true);
                }
            },
            _ => {}
        }
    }

    pub fn notes_for(&self, target_json: &QString) -> QVariant {
        let target = serde_json::from_str::<Value>(&target_json.to_string())
            .ok()
            .and_then(|v| Target::parse(&v));
        let shown: Vec<Value> = target
            .map(|t| {
                self.detail
                    .notes_for(&t)
                    .iter()
                    .map(crate::asset_detail::ShownNote::to_json)
                    .collect()
            })
            .unwrap_or_default();
        json_variant(&Value::Array(shown).to_string())
    }

    pub fn version(mut self: Pin<&mut Self>, version: &QString) -> QVariant {
        let version = version.to_string();
        if let Some(cached) = self.version_cache.get(&version) {
            return json_variant(&cached.to_string());
        }
        // A failure is kept until a reset: asking again reads nothing.
        if let Some(failed) = self.version_failed.get(&version) {
            return json_variant(&failed.to_string());
        }
        let Some(name) = self.name.clone() else {
            return QVariant::default();
        };
        let asked = self.versions_asked.values().any(|v| v == &version);
        if !self.active || asked || !core_bound(&self.link) {
            return QVariant::default();
        }
        let args = QString::from(name.version_args(&version).to_string());
        let id = core_call(&self.link, &QString::from(GET_VERSION_TOOL), &args);
        if !id.is_empty() {
            self.as_mut()
                .rust_mut()
                .versions_asked
                .insert(id.to_string(), version);
        }
        QVariant::default()
    }

    /// The thumbnail client changed `keys` (queued from its listener).
    fn thumbs_changed(self: Pin<&mut Self>, keys: Vec<ThumbKey>) {
        if let Some(takes) = self.rows(List::Takes) {
            takes.thumbs_changed(&keys);
        }
    }
}
