//! `AssetModel`: the grid's list model over canned `assets.query` pages (S0.1, S0.2, S0.3).
//!
//! `prepare(total)` makes every page once (the core's work, never timed). `chooseSource()` parses
//! page 1 and resets the model with its rows (what choosing a source does once the core has
//! answered); `fetchMore` parses the next page and appends it. Each parse is timed in Rust and
//! kept, so the run can report it. Every parse runs where it is called: on the GUI thread.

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
    }

    #[auto_cxx_name]
    unsafe extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        #[qproperty(i32, total)]
        #[qproperty(i32, loaded)]
        #[qproperty(i32, fetches)]
        #[qproperty(QString, thumb_dir)]
        #[qproperty(i32, thumb_offset)]
        #[qproperty(i32, thumb_count)]
        #[qproperty(f64, last_parse_ms)]
        type AssetModel = super::AssetModelRust;

        /// Makes the pages of a source of `total` assets; returns page 1's size in bytes.
        #[qinvokable]
        fn prepare(self: Pin<&mut AssetModel>, total: i32) -> i32;

        /// Parses page 1 and resets the model with it; returns the parse's milliseconds.
        #[qinvokable]
        fn choose_source(self: Pin<&mut AssetModel>) -> f64;

        /// No source: no rows.
        #[qinvokable]
        fn clear(self: Pin<&mut AssetModel>);

        /// Fetches the next page now, if there is one.
        #[qinvokable]
        fn fetch_now(self: Pin<&mut AssetModel>) -> bool;

        /// Parses page 1 `n` times without touching the rows: a JSON array of milliseconds.
        #[qinvokable]
        fn parse_bench(self: &AssetModel, n: i32) -> QString;

        /// Every parse since the source was chosen (page 1 first): a JSON array of milliseconds.
        #[qinvokable]
        fn parse_times_json(self: &AssetModel) -> QString;

        #[cxx_override]
        fn data(self: &AssetModel, index: &QModelIndex, role: i32) -> QVariant;
        #[cxx_override]
        fn row_count(self: &AssetModel, parent: &QModelIndex) -> i32;
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_hash(self: &AssetModel) -> QHash_i32_QByteArray;
        #[cxx_override]
        fn can_fetch_more(self: &AssetModel, parent: &QModelIndex) -> bool;
        #[cxx_override]
        fn fetch_more(self: Pin<&mut AssetModel>, parent: &QModelIndex);

        #[inherit]
        unsafe fn begin_reset_model(self: Pin<&mut AssetModel>);
        #[inherit]
        unsafe fn end_reset_model(self: Pin<&mut AssetModel>);
        #[inherit]
        unsafe fn begin_insert_rows(
            self: Pin<&mut AssetModel>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        unsafe fn end_insert_rows(self: Pin<&mut AssetModel>);
    }
}

use crate::canned::{self, PAGE_ROWS, Summary};
use core::pin::Pin;
use cxx_qt::CxxQtType;
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};
use std::time::Instant;

const ROLE_NAME: i32 = 0x0100; // Qt::UserRole
const ROLE_STATUS: i32 = 0x0101;
const ROLE_VERSION: i32 = 0x0102;
const ROLE_RUNS_WAITING: i32 = 0x0103;
const ROLE_OPEN_NOTES: i32 = 0x0104;
const ROLE_RATING: i32 = 0x0105;
const ROLE_LABEL: i32 = 0x0106;
const ROLE_THUMB: i32 = 0x0107;
const ROLE_REF: i32 = 0x0108;

pub struct AssetModelRust {
    total: i32,
    loaded: i32,
    fetches: i32,
    thumb_dir: QString,
    thumb_offset: i32,
    thumb_count: i32,
    last_parse_ms: f64,
    pages: Vec<String>,
    rows: Vec<Summary>,
    parse_ms: Vec<f64>,
    // thumb_dir as Rust text, kept with it.
    dir: String,
}

impl Default for AssetModelRust {
    fn default() -> Self {
        Self {
            total: 0,
            loaded: 0,
            fetches: 0,
            thumb_dir: QString::default(),
            thumb_offset: 0,
            thumb_count: 10_000,
            last_parse_ms: 0.0,
            pages: Vec::new(),
            rows: Vec::new(),
            parse_ms: Vec::new(),
            dir: String::new(),
        }
    }
}

fn ms_since(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

fn json_list(v: &[f64]) -> QString {
    let items: Vec<String> = v.iter().map(|x| format!("{x:.4}")).collect();
    QString::from(&format!("[{}]", items.join(",")))
}

impl qobject::AssetModel {
    pub fn prepare(mut self: Pin<&mut Self>, total: i32) -> i32 {
        let pages = canned::make_pages(total.max(0) as usize);
        let first = pages.first().map(|p| p.len() as i32).unwrap_or(0);
        self.as_mut().rust_mut().pages = pages;
        first
    }

    /// Parses page `index`, keeps its time; None past the end.
    fn parse_page(mut self: Pin<&mut Self>, index: usize) -> Option<Vec<Summary>> {
        let started = Instant::now();
        let page = canned::parse(self.pages.get(index)?).expect("a canned page parses");
        let ms = ms_since(started);
        self.as_mut().rust_mut().parse_ms.push(ms);
        self.as_mut().set_last_parse_ms(ms);
        let total = page.total as i32;
        if *self.total() != total {
            self.as_mut().set_total(total);
        }
        Some(page.assets)
    }

    pub fn choose_source(mut self: Pin<&mut Self>) -> f64 {
        self.as_mut().rust_mut().parse_ms.clear();
        let rows = self.as_mut().parse_page(0).unwrap_or_default();
        let dir = self.thumb_dir().to_string().replace('\\', "/");
        unsafe { self.as_mut().begin_reset_model() };
        {
            let mut inner = self.as_mut().rust_mut();
            inner.dir = dir;
            inner.loaded = rows.len() as i32;
            inner.rows = rows;
        }
        unsafe { self.as_mut().end_reset_model() };
        self.as_mut().set_fetches(0);
        self.as_mut().loaded_changed();
        *self.last_parse_ms()
    }

    pub fn clear(mut self: Pin<&mut Self>) {
        unsafe { self.as_mut().begin_reset_model() };
        {
            let mut inner = self.as_mut().rust_mut();
            inner.rows.clear();
            inner.loaded = 0;
        }
        unsafe { self.as_mut().end_reset_model() };
        self.as_mut().set_total(0);
        self.as_mut().loaded_changed();
    }

    pub fn fetch_now(self: Pin<&mut Self>) -> bool {
        if !self.can_fetch_more(&QModelIndex::default()) {
            return false;
        }
        self.fetch_more(&QModelIndex::default());
        true
    }

    pub fn parse_bench(&self, n: i32) -> QString {
        let mut times = Vec::new();
        if let Some(text) = self.pages.first() {
            for _ in 0..n.max(0) {
                let started = Instant::now();
                let page = canned::parse(text).expect("a canned page parses");
                times.push(ms_since(started));
                std::hint::black_box(page);
            }
        }
        json_list(&times)
    }

    pub fn parse_times_json(&self) -> QString {
        json_list(&self.parse_ms)
    }

    pub fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let Some(row) = usize::try_from(index.row())
            .ok()
            .and_then(|r| self.rows.get(r))
        else {
            return QVariant::default();
        };
        match role {
            ROLE_NAME => QVariant::from(&QString::from(&row.asset_id)),
            ROLE_STATUS => QVariant::from(&QString::from(
                &row.status.as_deref().unwrap_or("").replace('_', " "),
            )),
            ROLE_VERSION => QVariant::from(&QString::from(
                &row.approved_version
                    .as_deref()
                    .map(|v| format!("v{v}"))
                    .unwrap_or_default(),
            )),
            ROLE_RUNS_WAITING => QVariant::from(&(row.runs_waiting as i32)),
            ROLE_OPEN_NOTES => QVariant::from(&(row.open_notes as i32)),
            ROLE_RATING => QVariant::from(&(row.rating as i32)),
            ROLE_LABEL => QVariant::from(&QString::from(row.label.as_deref().unwrap_or(""))),
            ROLE_THUMB => {
                let count = (*self.thumb_count()).max(1) as usize;
                let n = (row.number() + (*self.thumb_offset()).max(0) as usize) % count;
                QVariant::from(&QString::from(&format!("file:///{}/{n:05}.png", self.dir)))
            }
            ROLE_REF => QVariant::from(&QString::from(&row.r#ref)),
            _ => QVariant::default(),
        }
    }

    pub fn row_count(&self, parent: &QModelIndex) -> i32 {
        if parent.is_valid() {
            0
        } else {
            self.rows.len() as i32
        }
    }

    pub fn role_hash(&self) -> QHash<QHashPair_i32_QByteArray> {
        let mut roles = QHash::<QHashPair_i32_QByteArray>::default();
        for (role, name) in [
            (ROLE_NAME, "name"),
            (ROLE_STATUS, "status"),
            (ROLE_VERSION, "version"),
            (ROLE_RUNS_WAITING, "runsWaiting"),
            (ROLE_OPEN_NOTES, "openNotes"),
            (ROLE_RATING, "rating"),
            (ROLE_LABEL, "label"),
            (ROLE_THUMB, "thumb"),
            (ROLE_REF, "ref"),
        ] {
            roles.insert(role, QByteArray::from(name));
        }
        roles
    }

    pub fn can_fetch_more(&self, parent: &QModelIndex) -> bool {
        !parent.is_valid() && !self.rows.is_empty() && self.rows.len() < self.pages.len() * PAGE_ROWS
            && (self.rows.len() as i32) < *self.total()
    }

    pub fn fetch_more(mut self: Pin<&mut Self>, parent: &QModelIndex) {
        if !self.can_fetch_more(parent) {
            return;
        }
        let page = self.rows.len() / PAGE_ROWS;
        let Some(rows) = self.as_mut().parse_page(page) else {
            return;
        };
        if rows.is_empty() {
            return;
        }
        let first = self.rows.len() as i32;
        let last = first + rows.len() as i32 - 1;
        unsafe { self.as_mut().begin_insert_rows(&QModelIndex::default(), first, last) };
        {
            let mut inner = self.as_mut().rust_mut();
            inner.rows.extend(rows);
            inner.loaded = last + 1;
        }
        unsafe { self.as_mut().end_insert_rows() };
        let fetches = *self.fetches() + 1;
        self.as_mut().set_fetches(fetches);
        self.as_mut().loaded_changed();
    }
}
