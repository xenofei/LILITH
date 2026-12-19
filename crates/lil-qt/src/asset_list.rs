//! The Asset browser's list, Qt-free (APP-157, APP-138; Appendix J "Asset browser"): the rows of
//! one browser source, kept in the server's order and kept live from events. The bridge's
//! `AssetListModel` serves it to QML.
//!
//! - **Sources** ([`Source`]): `project:<slug>`, `collection:<id>` (a collection or a saved
//!   search), `all` and `inbox`. A source asks `assets.query` (`project` or `collection` set from
//!   it, `deprecated: "hide"` unless the filters say otherwise, `limit` [`PAGE_LIMIT`]), or, for
//!   the Inbox, `inbox.list`. The filters are `assets.query`'s filter arguments; the keys the
//!   source and the paging own (`project`, `collection`, `sort`, `limit`, `cursor`, `facets`)
//!   are taken from them, never from the filters. The Inbox passes only a string `state`.
//! - **Rows** ([`Row`]) are parsed once, from `assets.query`'s `AssetSummary`, `asset.get`'s
//!   detail (the summary flattened into it) or an `inbox.list` entry. A row is keyed by its asset
//!   (`<project>/<asset_id>`, kept on the row; an Inbox row by its `import_id`), so one asset is
//!   one row whatever its `ref` (which names the approved version, and changes when one is
//!   sealed). [`AssetList::row_of`] finds a row by a ref the same way: by the asset the ref
//!   names, whatever version, when the row's `ref` names the same workspace (an Inbox row by its
//!   `import_id`); a ref that doesn't parse, or names no workspace, finds none. An Inbox row has `ref` = `import_id`, `asset_id` = the entry's name,
//!   `untrusted: true` and no marks.
//!   A row too large to list comes as a stub (`row_cut`, ARCH-025: an asset's `ref`, `project`
//!   and `asset_id`, an Inbox entry's `import_id`): it is listed with role `row_cut`, an asset's
//!   queued for a re-read (`asset.get` gives it whole) once it is committed; an Inbox stub is shown
//!   by its `import_id`.
//! - **Loads** ([`AssetList::start`]) read their pages aside, from the first, while the rows
//!   shown stay as they are, and swap them in as one reset ([`Change::reset`]) once the anchor
//!   (the selection's `ref`, by its asset) is listed, the last page is in, a page with a cursor
//!   added no row, or it has read as many pages as hold the rows shown when it started (rounded
//!   up to a page, at least one page; one page more when the anchor was among them, so a
//!   selection that new assets pushed down is still reached). A first load (nothing shown) swaps
//!   after its first page. Pages the view asks for after that ([`AssetList::ask_more`]) are appended (a row
//!   already listed is updated in place, never added twice). One page is out at a time; an answer
//!   to any other request (an older page, a page of a load that was superseded) is dropped. An
//!   answer that doesn't parse (no list, a list or cursor of the wrong type) is a failed page
//!   ([`Change::failed`]): the rows stay; a row in a page that doesn't parse is skipped.
//! - **Events** (P4c-R15), [`AssetList::apply_event`]: on `workspace`, `asset_changed` of a
//!   listed asset re-reads it through `asset.get`, in place, even when it no longer matches the
//!   filter (a tile never vanishes while you cull); `trashed` removes it (in the next frame,
//!   with the others of that frame: [`AssetList::take_removal_runs`]); `moved` reloads whatever
//!   the project; `created` and `untrashed` reload when the source covers the project (a project
//!   source its own, every other asset source all); any other change to an asset that isn't
//!   listed is ignored, and counted ([`AssetList::ignored_changes`], the browser's "n changes:
//!   refresh") when the source covers its project and no load or page is out (one that is reads
//!   it anew); a load's start clears the count. The shown collection's `collection` event,
//!   `rescan`, `git_resumed`, `default_changed` (P4c-R31) and a `snapshot` or `resync_required` of a topic followed
//!   ([`AssetList::apply_resync`]) reload. For the Inbox, `inbox`'s `new`, `kept` and `dismissed`
//!   reload (`inbox.list` has no read of one entry), and `asset_changed` and `collection` are not
//!   its rows.
//! - **Re-reads** are once a frame at most, at most [`REREAD_MAX_OUT`] out at once (the rest wait
//!   their turn): [`AssetList::take_rereads`] hands out each asset queued once, and an asset
//!   whose re-read is out is not asked twice; an event for it meanwhile asks once more after the
//!   answer. When more than [`REREAD_RELOAD_OVER`] listed assets wait, they are dropped and one
//!   reload takes their place; while a reload is wanted no re-read is queued (the reload reads
//!   every listed asset anew). A re-read answer older than the row (by `updated`) is dropped.
//!   `asset.unknown`, `asset.trashed` or `ref.redirect_broken` removes the row
//!   ([`AssetList::reread_failed`]); any other failure leaves it as it is.
//! - **Events during a load or a page**: an asset the source can hold (under a project source,
//!   one of its project) named by an event while a load reads its pages or a page is out may be
//!   in those pages in its state from before the event, so each such asset listed once they land
//!   is re-read (at most [`SINCE_ASK_MAX`] of them; past that, the list reloads instead).
//! - **Reloads** wanted by events start at most once a second ([`RELOAD_MIN_MS`]) and never while
//!   a load reads its pages (the next starts after its swap): a storm of events, a slow core or a
//!   `resync_required` loop gives at most one load a second, every load lands, and the rows
//!   shown keep the selection throughout. While a reload is wanted, a page appended out is
//!   dropped and no page is appended, so an asset seen under its old name is never joined by its
//!   new one ([`AssetList::can_fetch_more`]).
//! - **The stale mark**: a `snapshot` or `resync_required` marks the list
//!   ([`AssetList::marked`]) until a load started after it swaps in.
//! - **Removals** are gathered and applied once a frame, in runs of neighbouring rows, each row
//!   moved once and the index adjusted once for the whole frame (no rebuild, no allocation per
//!   row).
//! - **Facets** come with each load's first page (`facets: true`); after a re-read or a removal
//!   they are read again ([`AssetList::facets_due`]) at most once a second ([`FACETS_MIN_MS`]),
//!   with `limit: 1`; that answer's `total` is taken too. [`AssetList::facets_version`] changes
//!   when they do.
//! - **Thumbnails**: [`Row::thumb`] says what the `thumb` role holds for a size: a row with no
//!   display file (or an Inbox entry that was refused, so has no copy) shows its kind's icon and
//!   asks nothing; a row outside the visible range shows pending and asks nothing. A row whose
//!   display file keeps its path but changes its hash queues that path for
//!   [`AssetList::take_forgets`].
//!
//! Known limit: a page answer and an event reach the app on separate paths. A page computed after
//! an asset moved, landing before that asset's `moved` event, can list its new name beside the
//! old one until the event arrives (it then reloads); no answer carries the seq it stands for.
//! The same holds for the pages of one load that straddle the move: the load isn't dropped for
//! the event, so both names can show from its swap until the reload that follows it.

// Rows are held boxed on purpose: a removal or a swap moves pointers, not rows.
#![allow(clippy::vec_box)]

use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;

use lil_schema::display::media_kind_of;
use serde_json::{Map, Value, json};

use crate::thumbs::{ThumbKey, ThumbSize};

/// The rows a page asks for (`assets.query`'s default page).
pub const PAGE_LIMIT: u32 = 200;
/// The least time between two reloads wanted by events.
pub const RELOAD_MIN_MS: u64 = 1000;
/// The least time between two reads of the facets.
pub const FACETS_MIN_MS: u64 = 1000;
/// How many assets named by events while a load or a page is out are re-read when it lands.
pub const SINCE_ASK_MAX: usize = 1024;
/// At most this many `asset.get` re-reads are out at once; the rest wait their turn.
pub const REREAD_MAX_OUT: usize = 8;
/// More listed assets than this waiting for a re-read are dropped, and one reload is wanted.
pub const REREAD_RELOAD_OVER: usize = 100;
/// This many appended pages in a row that add no row (each with a cursor) end the paging until
/// the next load.
pub const EMPTY_PAGES_MAX: u32 = 2;
/// The tools asked.
pub const QUERY_TOOL: &str = "assets.query";
pub const INBOX_TOOL: &str = "inbox.list";
pub const GET_TOOL: &str = "asset.get";
/// The topics followed: `workspace` always, `inbox` for the Inbox source.
pub const WORKSPACE_TOPIC: &str = "workspace";
pub const INBOX_TOPIC: &str = "inbox";

/// The keys of `assets.query`'s arguments the source and the paging own.
const OWNED_KEYS: [&str; 6] = ["project", "collection", "sort", "limit", "cursor", "facets"];

/// The model's role names, in role order (`Qt::UserRole` + index).
pub const ROLES: [&str; 30] = [
    "ref",
    "project",
    "asset_id",
    "type",
    "status",
    "approved_version",
    "runs_waiting",
    "working_doc",
    "external",
    "needs_repair",
    "repair_kind",
    "tags",
    "rating",
    "label",
    "open_notes",
    "deprecated",
    "last_change_by",
    "display_path",
    "media_kind",
    "thumb",
    "untrusted",
    "name",
    "size",
    "detected_utc",
    "inbox_state",
    "refused",
    "kept_as",
    "metadata",
    "stale",
    "row_cut",
];
/// The index of `thumb` in [`ROLES`].
pub const THUMB_ROLE: usize = 19;

/// The error a page reports when the core's answer to `tool` can't be read (a protocol fault:
/// `core.bug`, as the client reports one).
pub fn bad_answer(tool: &str) -> Value {
    app_error(
        "core.bug",
        "bug",
        "never",
        &format!("The core's answer to {tool} couldn't be read."),
    )
}

/// The error a model reports when its property `name` (`filtersJson` or `sortJson`) holds
/// something other than a JSON object: nothing is asked until it does.
pub fn bad_property(name: &str) -> Value {
    app_error(
        "params.invalid",
        "user_fixable",
        "after_resolve",
        &format!("{name} isn't a JSON object, so nothing was asked."),
    )
}

/// An error body made in the app, in the shape of the core's (`ErrorBody`), with a fresh trace id.
fn app_error(code: &str, category: &str, retry: &str, message: &str) -> Value {
    json!({
        "code": code,
        "category": category,
        "message": message,
        "trace_id": lil_client::mint_id("tr"),
        "retry": retry,
    })
}

/// A `filtersJson` or `sortJson` text: `Some(Null)` when empty, `Some(object)` for a JSON object,
/// and `None` for anything else (the error state: [`bad_property`]).
pub fn object_arg(text: &str) -> Option<Value> {
    if text.trim().is_empty() {
        return Some(Value::Null);
    }
    serde_json::from_str::<Value>(text)
        .ok()
        .filter(Value::is_object)
}

/// A browser source (Appendix J "App state": a source key).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Project(String),
    Collection(String),
    All,
    Inbox,
}

impl Source {
    /// The source a key names: `project:<slug>`, `collection:<id>`, `all` or `inbox`.
    pub fn parse(key: &str) -> Option<Source> {
        match key {
            "all" => Some(Source::All),
            "inbox" => Some(Source::Inbox),
            _ => {
                if let Some(p) = key.strip_prefix("project:") {
                    (!p.is_empty()).then(|| Source::Project(p.to_string()))
                } else if let Some(id) = key.strip_prefix("collection:") {
                    (!id.is_empty()).then(|| Source::Collection(id.to_string()))
                } else {
                    None
                }
            }
        }
    }

    /// The source's key ([`Source::parse`]'s inverse).
    pub fn key(&self) -> String {
        match self {
            Source::Project(p) => format!("project:{p}"),
            Source::Collection(id) => format!("collection:{id}"),
            Source::All => "all".to_string(),
            Source::Inbox => "inbox".to_string(),
        }
    }

    /// Whether an asset of `project` may belong to the source: a project source covers its own
    /// project, every other asset source every project, the Inbox none.
    pub fn covers(&self, project: &str) -> bool {
        match self {
            Source::Project(p) => p == project,
            Source::Collection(_) | Source::All => true,
            Source::Inbox => false,
        }
    }

    /// The topics the source follows.
    pub fn topics(&self) -> &'static [&'static str] {
        match self {
            Source::Inbox => &[WORKSPACE_TOPIC, INBOX_TOPIC],
            _ => &[WORKSPACE_TOPIC],
        }
    }
}

/// An Inbox row's own fields.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InboxFields {
    pub name: String,
    pub size: u64,
    pub detected_utc: String,
    /// `new`, `kept` or `dismissed`.
    pub state: String,
    /// Why the file wasn't copied, or empty.
    pub refused: String,
    /// The ref it was kept as, or empty.
    pub kept_as: String,
    /// The entry's `metadata` as JSON text (untrusted), or empty.
    pub metadata: String,
}

/// One row, parsed (module docs). Text fields are empty where the core says `null`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Row {
    /// The row's identity: `<project>/<asset_id>`, or an Inbox row's `import_id`.
    pub key: String,
    pub r#ref: String,
    pub project: String,
    pub asset_id: String,
    pub asset_type: String,
    pub status: String,
    pub approved_version: String,
    pub runs_waiting: u64,
    pub working_doc: bool,
    pub external: bool,
    pub needs_repair: bool,
    /// The index's derived `stale` (CORE-048): made from an older version of an input.
    pub stale: bool,
    /// `repair.kind`.
    pub repair_kind: String,
    pub tags: Vec<String>,
    /// As the core gives it (0 to 5); not clamped here.
    pub rating: u64,
    pub label: String,
    /// The summary's `open_notes`; 0 while the core doesn't give it.
    pub open_notes: u64,
    /// `status` is `deprecated`.
    pub deprecated: bool,
    /// `last_change.by`.
    pub last_change_by: String,
    /// `display.path` (workspace-relative); an Inbox row's copy, `inbox/<import_id>/<name>`.
    pub display_path: String,
    /// `display.sha256`; an Inbox entry's `sha256`.
    pub display_sha256: String,
    /// `display.media_kind`; an Inbox entry's `media_kind`.
    pub media_kind: String,
    pub untrusted: bool,
    /// RFC 3339 UTC (an asset's; empty for an Inbox row).
    pub updated: String,
    pub inbox: Option<InboxFields>,
    /// The row came as a stub (`row_cut`, ARCH-025: too large to list): its ids only. An asset's
    /// is re-read whole through `asset.get` once it is listed; an Inbox entry's stays (no read of
    /// one entry), named by its `import_id`.
    pub row_cut: bool,
}

/// A role's value ([`Row::field`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Field<'a> {
    Text(&'a str),
    Number(u64),
    Bool(bool),
    List(&'a [String]),
}

fn text(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

fn number(v: &Value, key: &str) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn flag(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(false)
}

impl Row {
    /// An `AssetSummary` (or `asset.get`'s detail, the summary flattened into it); `None` without
    /// a string `ref`, `project` and `asset_id`.
    pub fn from_summary(v: &Value) -> Option<Row> {
        let r#ref = v.get("ref")?.as_str()?.to_string();
        let project = v.get("project")?.as_str()?.to_string();
        let asset_id = v.get("asset_id")?.as_str()?.to_string();
        let status = text(v, "status");
        let display = v.get("display").unwrap_or(&Value::Null);
        Some(Row {
            key: format!("{project}/{asset_id}"),
            r#ref,
            project,
            asset_id,
            asset_type: text(v, "type"),
            deprecated: status == "deprecated",
            status,
            approved_version: text(v, "approved_version"),
            runs_waiting: number(v, "runs_waiting"),
            working_doc: flag(v, "working_doc"),
            // `asset.get`'s `external` is the manifest's list: non-empty exactly when the
            // summary's would be `true`.
            external: match v.get("external") {
                Some(Value::Bool(b)) => *b,
                Some(Value::Array(a)) => !a.is_empty(),
                _ => false,
            },
            needs_repair: flag(v, "needs_repair"),
            stale: flag(v, "stale"),
            repair_kind: v
                .get("repair")
                .map_or_else(String::new, |r| text(r, "kind")),
            tags: v
                .get("tags")
                .and_then(Value::as_array)
                .map(|t| {
                    t.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default(),
            rating: number(v, "rating"),
            label: text(v, "label"),
            open_notes: number(v, "open_notes"),
            last_change_by: v
                .get("last_change")
                .map_or_else(String::new, |c| text(c, "by")),
            display_path: text(display, "path"),
            display_sha256: text(display, "sha256"),
            media_kind: text(display, "media_kind"),
            untrusted: false,
            updated: text(v, "updated"),
            inbox: None,
            row_cut: flag(v, "row_cut"),
        })
    }

    /// An `inbox.list` entry; `None` without a string `import_id`.
    pub fn from_inbox(v: &Value) -> Option<Row> {
        let import_id = v.get("import_id")?.as_str()?.to_string();
        let row_cut = flag(v, "row_cut");
        // A stub has no name: it is shown by its id.
        let name = if row_cut {
            import_id.clone()
        } else {
            text(v, "name")
        };
        let sha256 = text(v, "sha256");
        let refused = text(v, "refused");
        // Only a copied entry has a file the thumbnail service can read.
        let display_path = if sha256.is_empty() || !refused.is_empty() {
            String::new()
        } else {
            format!("inbox/{import_id}/{name}")
        };
        let metadata = match v.get("metadata") {
            Some(m @ Value::Object(_)) => m.to_string(),
            _ => String::new(),
        };
        Some(Row {
            key: import_id.clone(),
            r#ref: import_id,
            asset_id: name.clone(),
            display_path,
            display_sha256: sha256,
            media_kind: text(v, "media_kind"),
            untrusted: true,
            inbox: Some(InboxFields {
                name,
                size: number(v, "size"),
                detected_utc: text(v, "detected_utc"),
                state: text(v, "state"),
                refused,
                kept_as: text(v, "kept_as"),
                metadata,
            }),
            row_cut,
            ..Row::default()
        })
    }

    /// The row's identity: `<project>/<asset_id>`, or an Inbox row's `import_id`.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The value of role `role` ([`ROLES`]); `None` for `thumb` and past the end.
    pub fn field(&self, role: usize) -> Option<Field<'_>> {
        let inbox = self.inbox.as_ref();
        let inbox_text = |f: fn(&InboxFields) -> &str| Field::Text(inbox.map_or("", f));
        Some(match ROLES.get(role).copied()? {
            "ref" => Field::Text(&self.r#ref),
            "project" => Field::Text(&self.project),
            "asset_id" => Field::Text(&self.asset_id),
            "type" => Field::Text(&self.asset_type),
            "status" => Field::Text(&self.status),
            "approved_version" => Field::Text(&self.approved_version),
            "runs_waiting" => Field::Number(self.runs_waiting),
            "working_doc" => Field::Bool(self.working_doc),
            "external" => Field::Bool(self.external),
            "needs_repair" => Field::Bool(self.needs_repair),
            "repair_kind" => Field::Text(&self.repair_kind),
            "tags" => Field::List(&self.tags),
            "rating" => Field::Number(self.rating),
            "label" => Field::Text(&self.label),
            "open_notes" => Field::Number(self.open_notes),
            "deprecated" => Field::Bool(self.deprecated),
            "last_change_by" => Field::Text(&self.last_change_by),
            "display_path" => Field::Text(&self.display_path),
            "media_kind" => Field::Text(&self.media_kind),
            "untrusted" => Field::Bool(self.untrusted),
            "name" => inbox_text(|i| &i.name),
            "size" => Field::Number(inbox.map_or(0, |i| i.size)),
            "detected_utc" => inbox_text(|i| &i.detected_utc),
            "inbox_state" => inbox_text(|i| &i.state),
            "refused" => inbox_text(|i| &i.refused),
            "kept_as" => inbox_text(|i| &i.kept_as),
            "metadata" => inbox_text(|i| &i.metadata),
            "stale" => Field::Bool(self.stale),
            "row_cut" => Field::Bool(self.row_cut),
            _ => return None,
        })
    }

    /// Every role but `thumb`, as a JSON object (`get(row)`).
    pub fn to_json(&self) -> Value {
        let mut map = Map::new();
        for (i, name) in ROLES.iter().enumerate() {
            let value = match self.field(i) {
                Some(Field::Text(t)) => json!(t),
                Some(Field::Number(n)) => json!(n),
                Some(Field::Bool(b)) => json!(b),
                Some(Field::List(l)) => json!(l),
                None => continue,
            };
            map.insert((*name).to_string(), value);
        }
        Value::Object(map)
    }

    /// What the `thumb` role holds at `size` (none until the view names one), for a row
    /// `in_range` of the visible rows or not (module docs).
    pub fn thumb(&self, size: Option<ThumbSize>, in_range: bool) -> ThumbWant {
        if self.display_path.is_empty() {
            let kind = if self.media_kind.is_empty() {
                "other"
            } else {
                &self.media_kind
            };
            return ThumbWant::Fixed(thumb_value("icon", kind));
        }
        match size {
            Some(size) if in_range => ThumbWant::Ask(ThumbKey {
                path: self.display_path.clone(),
                size,
            }),
            _ => ThumbWant::Fixed(thumb_value(
                "pending",
                media_kind_of(&self.display_path).as_str(),
            )),
        }
    }
}

/// What a row's `thumb` role holds ([`Row::thumb`]).
#[derive(Debug, Clone, PartialEq)]
pub enum ThumbWant {
    /// Ask the thumbnail client for this key (`thumb_client::want_variant`).
    Ask(ThumbKey),
    /// This value, asking nothing.
    Fixed(Value),
}

/// The thumbnail value of a state that asks nothing: `Thumbs.request`'s seven keys
/// ([`crate::thumbs::thumb_map`]), with no URL, size or original.
pub fn thumb_value(state: &str, media_kind: &str) -> Value {
    crate::thumbs::thumb_map(state, "", 0, media_kind, None, false)
}

/// A request for the bridge to send: `tool` with `args`, answered to the call that has `serial`.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    pub serial: u64,
    pub tool: &'static str,
    pub args: Value,
}

/// What a page does to the rows ([`AssetList::add_page`]); [`AssetList::commit`] applies it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Change {
    /// The load's pages replace every row: wrap `commit` in a model reset.
    pub reset: bool,
    /// `commit` appends rows `first..=last`: wrap it in a row insert.
    pub insert: Option<(usize, usize)>,
    /// Rows already listed that the page updated in place, already applied.
    pub updated: Vec<usize>,
    /// The page was the one out but its answer couldn't be read: it failed ([`bad_answer`]), the
    /// rows stay, and [`AssetList::retry`] asks it again.
    pub failed: bool,
}

/// Rows let go of, and their index: what a swap replaced ([`AssetList::commit`]), a load given
/// up ([`AssetList::take_dropped`]) or a whole list ([`AssetList::into_retired`]). Dropping
/// 50,000 rows takes milliseconds, so the bridge drops many on another thread.
#[derive(Debug)]
pub struct Retired {
    rows: Vec<Box<Row>>,
    /// Held only to be dropped with the rows.
    _maps: Vec<HashMap<String, usize>>,
}

impl Retired {
    /// How many rows it holds.
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }
}

/// What an event asks of the model ([`AssetList::apply_event`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    None,
    /// The asset with this key is queued for a re-read.
    Reread(String),
    /// The asset with this key is removed in the next frame ([`AssetList::take_removal_runs`]).
    Remove(String),
    /// A reload is wanted ([`AssetList::reload_due`]).
    Reload,
}

/// What a page out is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PageKind {
    /// A page of the load under way, read aside.
    Load,
    /// A page the view asked for, appended.
    Append,
}

/// The page out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Out {
    serial: u64,
    kind: PageKind,
}

/// A load under way: its pages, read aside (module docs, "Loads").
#[derive(Debug)]
struct Load {
    /// The serial of its first page: a stale mark made before it isn't cleared by it.
    serial0: u64,
    rows: Vec<Box<Row>>,
    by_key: HashMap<String, usize>,
    cursor: Option<String>,
    pages: usize,
    /// The last page is in.
    done: bool,
    /// A page with a cursor added no row.
    stalled: bool,
    /// It stops after this many pages.
    max_pages: usize,
    /// It stops at the anchor only once it has read this many pages (the rows in view).
    min_pages: usize,
    /// The asset key it walks to.
    anchor: Option<String>,
    total: u64,
    facets: Option<Value>,
    /// The assets trashed since it started: left out at the swap, whatever its pages say.
    gone: HashSet<String>,
    /// Display files that kept their path and changed their hash, found as its pages came in:
    /// forgotten at the swap ([`AssetList::take_forgets`]).
    forgets: Vec<String>,
}

impl Load {
    fn finished(&self) -> bool {
        self.pages > 0
            && (self.done
                || self.stalled
                || self.pages >= self.max_pages
                || (self.pages >= self.min_pages
                    && self
                        .anchor
                        .as_ref()
                        .is_some_and(|a| self.by_key.contains_key(a))))
    }
}

/// A page parsed and not yet applied.
#[derive(Debug)]
enum Staged {
    Reset(Box<Load>),
    Append(Vec<Box<Row>>),
}

/// A page's answer, read.
struct Parsed {
    rows: Vec<Box<Row>>,
    next: Option<String>,
    total: Option<u64>,
    facets: Option<Value>,
}

/// One browser source's rows (module docs).
#[derive(Debug)]
pub struct AssetList {
    source: Source,
    filters: Value,
    sort: Value,
    /// Boxed: a removal or a swap moves pointers, not rows.
    rows: Vec<Box<Row>>,
    /// Each listed key's row (during a removal batch, its row before the batch).
    by_key: HashMap<String, usize>,
    serial: u64,
    out: Option<Out>,
    /// The page that failed, waiting for [`AssetList::retry`].
    failed: Option<PageKind>,
    load: Option<Load>,
    /// A load has swapped in since the list was made.
    committed: bool,
    cursor: Option<String>,
    done: bool,
    /// Appended pages in a row that added no row.
    empty_pages: u32,
    staged: Option<Staged>,
    /// A load given up for a newer one, for [`AssetList::take_dropped`].
    dropped: Option<Retired>,
    reload_wanted: bool,
    last_load_ms: Option<u64>,
    /// The serial when a `snapshot` or `resync_required` came, until a later load swaps in.
    stale_mark: Option<u64>,
    total: u64,
    facets: Option<Value>,
    facets_version: u64,
    facets_dirty: bool,
    facets_out: Option<u64>,
    last_facets_ms: Option<u64>,
    /// Assets named by events while a load or a page is out, and whether more came than it holds.
    since_ask: HashSet<String>,
    since_overflow: bool,
    /// Re-reads waiting, in order, and the set of them.
    rereads: VecDeque<String>,
    queued: HashSet<String>,
    /// Re-reads out, and whether an event asked once more meanwhile.
    rereads_out: HashMap<String, bool>,
    /// Keys to remove in the next frame.
    doomed: HashSet<String>,
    /// A removal batch: logical rows from `gap_at` on are `gap` places further in `rows`.
    gap_at: usize,
    gap: usize,
    /// The first row whose `by_key` entry the batch left stale.
    index_from: Option<usize>,
    /// A removal batch's rows, by their place before it, ascending, and how many of them the runs
    /// applied so far removed: `row_of` subtracts those above a row.
    batch_removed: Vec<usize>,
    batch_applied: usize,
    /// One past the last row in view, once the view has said.
    view_end: Option<usize>,
    forgets: Vec<String>,
    /// The `asset_changed` events ignored since the last load started (module docs, "Events").
    ignored: u64,
}

fn reload_ok(last: Option<u64>, now_ms: u64, min: u64) -> bool {
    last.is_none_or(|t| now_ms >= t.saturating_add(min))
}

/// The asset key a ref names, `lil://<ws>/<project>/<asset_id>[@version][#…]`.
/// A display file that kept its path and changed its hash, from `old` to `new`.
fn changed_in_place(old: &Row, new: &Row) -> bool {
    old.display_path == new.display_path
        && !old.display_sha256.is_empty()
        && !new.display_sha256.is_empty()
        && old.display_sha256 != new.display_sha256
}

fn key_of_ref(r: &str) -> Option<String> {
    let rest = r.strip_prefix(lil_schema::SCHEME)?;
    let rest = rest.split(['@', '#']).next()?;
    let mut parts = rest.split('/');
    let (Some(_ws), Some(project), Some(asset_id), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return None;
    };
    (!project.is_empty() && !asset_id.is_empty()).then(|| format!("{project}/{asset_id}"))
}

/// The workspace part of a ref, `lil://<ws>/…`; none when it is empty or there is no ref.
fn workspace_of_ref(r: &str) -> Option<&str> {
    let ws = r.strip_prefix(lil_schema::SCHEME)?.split('/').next()?;
    (!ws.is_empty()).then_some(ws)
}

impl AssetList {
    /// An empty list of `source` with `filters` (an object of `assets.query` filters; anything
    /// else counts as none) and `sort` (`{field, dir}`; anything else is the core's default).
    pub fn new(source: Source, filters: Value, sort: Value) -> AssetList {
        AssetList {
            source,
            filters,
            sort,
            rows: Vec::new(),
            by_key: HashMap::new(),
            serial: 0,
            out: None,
            failed: None,
            load: None,
            committed: false,
            cursor: None,
            done: false,
            empty_pages: 0,
            staged: None,
            dropped: None,
            reload_wanted: false,
            last_load_ms: None,
            stale_mark: None,
            total: 0,
            facets: None,
            facets_version: 0,
            facets_dirty: false,
            facets_out: None,
            last_facets_ms: None,
            since_ask: HashSet::new(),
            since_overflow: false,
            rereads: VecDeque::new(),
            queued: HashSet::new(),
            rereads_out: HashMap::new(),
            doomed: HashSet::new(),
            gap_at: 0,
            gap: 0,
            index_from: None,
            batch_removed: Vec::new(),
            batch_applied: 0,
            view_end: None,
            forgets: Vec::new(),
            ignored: 0,
        }
    }

    pub fn source(&self) -> &Source {
        &self.source
    }

    /// The rows shown (outside a removal batch).
    pub fn rows(&self) -> &[Box<Row>] {
        &self.rows
    }

    pub fn len(&self) -> usize {
        self.rows.len() - self.gap
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Row `i` as shown, during a removal batch too.
    pub fn row(&self, i: usize) -> Option<&Row> {
        if i >= self.len() {
            return None;
        }
        let at = if i < self.gap_at { i } else { i + self.gap };
        self.rows.get(at).map(|r| &**r)
    }

    /// The row of the asset ref `r` names, whatever version it names, in the workspace it names
    /// (an Inbox row: the one whose `import_id` is `r`); none for a ref that doesn't parse or
    /// names no workspace. Inside a removal batch, the row it has now, between runs too.
    pub fn row_of(&self, r: &str) -> Option<usize> {
        let at = if self.source == Source::Inbox {
            *self.by_key.get(r)?
        } else {
            *self.by_key.get(&key_of_ref(r)?)?
        };
        let removed = &self.batch_removed[..self.batch_applied];
        let row = at - removed.partition_point(|&p| p < at);
        if self.source == Source::Inbox {
            return Some(row);
        }
        let ws = workspace_of_ref(r)?;
        (workspace_of_ref(&self.row(row)?.r#ref) == Some(ws)).then_some(row)
    }

    /// One past the last row in view (`visibleRange`); none when no view has said. A reload stops
    /// at its anchor only once it holds the rows up to there (as far as the rows shown reach).
    pub fn set_view_end(&mut self, end: Option<usize>) {
        self.view_end = end;
    }

    /// `assets.query`'s `total`, less the rows removed since (the Inbox: the rows listed).
    pub fn total(&self) -> u64 {
        self.total
    }

    /// How many `asset_changed` events for assets not listed were ignored since the last load
    /// started (module docs, "Events"): what a reload would show.
    pub fn ignored_changes(&self) -> u64 {
        self.ignored
    }

    /// The last facets read, with `tags_more` beside them; `None` before any (and for the Inbox).
    pub fn facets(&self) -> Option<&Value> {
        self.facets.as_ref()
    }

    /// Changes each time the facets do.
    pub fn facets_version(&self) -> u64 {
        self.facets_version
    }

    /// A load is reading its pages.
    pub fn loading(&self) -> bool {
        self.load.is_some()
    }

    /// A load has swapped in.
    pub fn committed(&self) -> bool {
        self.committed
    }

    /// A `snapshot` or `resync_required` came and no load started after it has swapped in.
    pub fn marked(&self) -> bool {
        self.stale_mark.is_some()
    }

    /// The serial of the page out, if one is.
    pub fn page_out(&self) -> Option<u64> {
        self.out.map(|o| o.serial)
    }

    /// A page failed and waits for [`AssetList::retry`].
    pub fn has_failed(&self) -> bool {
        self.failed.is_some()
    }

    /// The tool a page asks: `inbox.list` for the Inbox, `assets.query` for the rest.
    pub fn tool(&self) -> &'static str {
        if self.source == Source::Inbox {
            INBOX_TOOL
        } else {
            QUERY_TOOL
        }
    }

    /// The asset key `r` (a ref, or an Inbox row's `import_id`) names.
    fn key_of(&self, r: &str) -> Option<String> {
        if self.source == Source::Inbox {
            Some(r.to_string())
        } else {
            key_of_ref(r)
        }
    }

    /// The tool and arguments of the page after `cursor` (the first without one), without
    /// `facets` (module docs, "Sources").
    pub fn page_request(&self, cursor: Option<&str>) -> (String, Value) {
        let mut args = Map::new();
        if self.source == Source::Inbox {
            if let Some(state) = self.filters.get("state").and_then(Value::as_str) {
                args.insert("state".into(), json!(state));
            }
        } else {
            if let Some(filters) = self.filters.as_object() {
                for (k, v) in filters {
                    if !OWNED_KEYS.contains(&k.as_str()) {
                        args.insert(k.clone(), v.clone());
                    }
                }
            }
            match &self.source {
                Source::Project(p) => {
                    args.insert("project".into(), json!(p));
                }
                Source::Collection(id) => {
                    args.insert("collection".into(), json!(id));
                }
                Source::All | Source::Inbox => {}
            }
            if args.get("deprecated").is_none_or(Value::is_null) {
                args.insert("deprecated".into(), json!("hide"));
            }
            if self.sort.is_object() {
                args.insert("sort".into(), self.sort.clone());
            }
        }
        args.insert("limit".into(), json!(PAGE_LIMIT));
        if let Some(c) = cursor {
            args.insert("cursor".into(), json!(c));
        }
        (self.tool().to_string(), Value::Object(args))
    }

    fn ask(&mut self, kind: PageKind) -> Ask {
        self.serial += 1;
        self.out = Some(Out {
            serial: self.serial,
            kind,
        });
        let (first, cursor) = match (kind, &self.load) {
            (PageKind::Load, Some(load)) => (load.pages == 0, load.cursor.clone()),
            _ => (false, self.cursor.clone()),
        };
        let (_, mut args) = self.page_request(cursor.as_deref());
        // A load's first page brings the facets.
        if first
            && self.source != Source::Inbox
            && let Some(map) = args.as_object_mut()
        {
            map.insert("facets".into(), json!(true));
        }
        Ask {
            serial: self.serial,
            tool: self.tool(),
            args,
        }
    }

    /// Starts a load at `now_ms`: its first page, which supersedes any page out and any load under
    /// way. The rows shown stay until it swaps in. `anchor` is the `ref` it walks to (module
    /// docs, "Loads").
    pub fn start(&mut self, now_ms: u64, anchor: Option<&str>) -> Ask {
        let anchor = anchor
            .filter(|a| !a.is_empty())
            .and_then(|a| self.key_of(a));
        let anchor_shown = anchor.as_ref().is_some_and(|k| self.by_key.contains_key(k));
        let (held, page) = (self.len(), PAGE_LIMIT as usize);
        let max_pages = held.div_ceil(page).max(1) + usize::from(anchor_shown);
        // The rows in view stay listed, as far as the rows shown reach.
        let min_pages = self.view_end.map_or(0, |end| end.min(held).div_ceil(page));
        let old = self.load.take();
        self.load = Some(Load {
            serial0: self.serial + 1,
            rows: Vec::new(),
            by_key: HashMap::new(),
            cursor: None,
            pages: 0,
            done: false,
            stalled: false,
            max_pages,
            min_pages,
            anchor,
            total: 0,
            facets: None,
            gone: HashSet::new(),
            forgets: Vec::new(),
        });
        if let Some(old) = old {
            self.dropped = Some(Retired {
                rows: old.rows,
                _maps: vec![old.by_key],
            });
        }
        self.failed = None;
        self.reload_wanted = false;
        self.last_load_ms = Some(now_ms);
        self.ignored = 0;
        self.since_ask.clear();
        self.since_overflow = false;
        self.staged = None;
        // The load's first page brings the facets.
        self.facets_out = None;
        self.facets_dirty = false;
        self.last_facets_ms = Some(now_ms);
        self.ask(PageKind::Load)
    }

    /// Whether a reload wanted by events may start at `now_ms`: one is wanted, no load is under
    /// way, and the last load started at least [`RELOAD_MIN_MS`] ago. The caller then calls
    /// [`AssetList::start`].
    pub fn reload_due(&self, now_ms: u64) -> bool {
        self.reload_wanted
            && self.load.is_none()
            && reload_ok(self.last_load_ms, now_ms, RELOAD_MIN_MS)
    }

    /// Whether a reload is wanted and not yet started.
    pub fn reload_wanted(&self) -> bool {
        self.reload_wanted
    }

    /// Wants a reload: it starts once [`AssetList::reload_due`] says so, after the load under way
    /// if one is.
    pub fn want_reload(&mut self) -> Action {
        self.reload_wanted = true;
        // A page of the old state is of no use now, and could join an asset's new name to its
        // old one (module docs, "Reloads"). A load under way goes on.
        if self.out.is_some_and(|o| o.kind == PageKind::Append) {
            self.out = None;
        }
        // The reload reads every listed asset anew.
        self.rereads.clear();
        self.queued.clear();
        Action::Reload
    }

    /// Whether the user may ask the next page now.
    pub fn can_fetch_more(&self) -> bool {
        self.committed
            && self.load.is_none()
            && self.out.is_none()
            && self.failed.is_none()
            && !self.reload_wanted
            && !self.done
            && self.cursor.is_some()
    }

    /// The next page to append, if [`AssetList::can_fetch_more`].
    pub fn ask_more(&mut self) -> Option<Ask> {
        self.can_fetch_more().then(|| self.ask(PageKind::Append))
    }

    /// The load's next page, once its last one landed and it hasn't swapped in.
    pub fn load_more(&mut self) -> Option<Ask> {
        let going = self.load.is_some() && self.out.is_none() && self.failed.is_none();
        going.then(|| self.ask(PageKind::Load))
    }

    /// The page `serial` failed: `Some(of a load)` when it was the page out. It is asked again
    /// by [`AssetList::retry`].
    pub fn page_failed(&mut self, serial: u64) -> Option<bool> {
        let out = self.out.filter(|o| o.serial == serial)?;
        self.out = None;
        self.failed = Some(out.kind);
        Some(out.kind == PageKind::Load)
    }

    /// Asks again the page that failed.
    pub fn retry(&mut self) -> Option<Ask> {
        match self.failed.take()? {
            PageKind::Load if self.load.is_some() => Some(self.ask(PageKind::Load)),
            PageKind::Append
                if self.load.is_none()
                    && !self.reload_wanted
                    && !self.done
                    && self.cursor.is_some() =>
            {
                Some(self.ask(PageKind::Append))
            }
            _ => None,
        }
    }

    /// A page's answer, or `None` when it doesn't parse (module docs, "Loads").
    fn parse(&self, result: &Value) -> Option<Parsed> {
        let inbox = self.source == Source::Inbox;
        let answer = result.as_object()?;
        let list = answer
            .get(if inbox { "entries" } else { "assets" })?
            .as_array()?;
        let next = match answer.get("next_cursor") {
            None | Some(Value::Null) => None,
            Some(Value::String(c)) => Some(c.clone()),
            Some(_) => return None,
        };
        let total = match answer.get("total") {
            None | Some(Value::Null) => None,
            Some(t) => Some(t.as_u64()?),
        };
        let facets = answer.get("facets").filter(|f| f.is_object()).map(|f| {
            let mut f = f.clone();
            if let Some(map) = f.as_object_mut() {
                map.insert("tags_more".into(), json!(flag(result, "tags_more")));
            }
            f
        });
        let rows = list
            .iter()
            .filter_map(|v| {
                if inbox {
                    Row::from_inbox(v)
                } else {
                    Row::from_summary(v)
                }
            })
            .map(Box::new)
            .collect();
        Some(Parsed {
            rows,
            next,
            total,
            facets,
        })
    }

    /// The answer (`structured`) to page `serial`. An answer to anything but the page out changes
    /// nothing. A load's page is read aside, and the load swaps in through
    /// [`AssetList::commit`] once it is finished; an appended page's rows already listed are
    /// updated in place now, and the rest wait for `commit`.
    pub fn add_page(&mut self, serial: u64, result: &Value) -> Change {
        let Some(out) = self.out.filter(|o| o.serial == serial) else {
            return Change::default();
        };
        self.out = None;
        let Some(page) = self.parse(result) else {
            self.failed = Some(out.kind);
            return Change {
                failed: true,
                ..Change::default()
            };
        };
        self.failed = None;
        match out.kind {
            PageKind::Load => self.add_load_page(page),
            PageKind::Append => self.add_appended_page(page),
        }
    }

    fn add_load_page(&mut self, page: Parsed) -> Change {
        let Some(load) = self.load.as_mut() else {
            return Change::default();
        };
        if load.pages == 0 {
            load.facets = page.facets;
        }
        if let Some(total) = page.total {
            load.total = total;
        }
        load.pages += 1;
        let before = load.rows.len();
        for row in page.rows {
            if !load.by_key.contains_key(&row.key) {
                // Compared with the row shown now, not at the swap: a row re-read between this
                // page and the swap is compared with its hash of this moment. A path forgotten
                // once too often is harmless, and a re-read that changes the hash forgets it
                // itself (`replace`).
                if let Some(&i) = self.by_key.get(&row.key)
                    && changed_in_place(&self.rows[i], &row)
                {
                    load.forgets.push(row.display_path.clone());
                }
                load.by_key.insert(row.key.clone(), load.rows.len());
                load.rows.push(row);
            }
        }
        load.done = page.next.is_none();
        load.stalled = !load.done && load.rows.len() == before;
        load.cursor = page.next;
        if !load.finished() {
            return Change::default();
        }
        self.staged = self.load.take().map(|load| Staged::Reset(Box::new(load)));
        Change {
            reset: true,
            ..Change::default()
        }
    }

    fn add_appended_page(&mut self, page: Parsed) -> Change {
        if self.source != Source::Inbox
            && let Some(total) = page.total
        {
            self.total = total;
        }
        let mut change = Change::default();
        let mut fresh = Vec::new();
        let mut seen = HashSet::new();
        for row in page.rows {
            if !seen.insert(row.key.clone()) {
                continue;
            }
            match self.by_key.get(&row.key).copied() {
                Some(i) => {
                    if self.replace(i, row) {
                        change.updated.push(i);
                    }
                }
                None => fresh.push(row),
            }
        }
        if fresh.is_empty() && page.next.is_some() {
            self.empty_pages += 1;
            if self.empty_pages >= EMPTY_PAGES_MAX {
                self.done = true;
            }
        } else {
            self.empty_pages = 0;
        }
        if page.next.is_none() {
            self.done = true;
        }
        self.cursor = page.next;
        if !fresh.is_empty() {
            let first = self.len();
            change.insert = Some((first, first + fresh.len() - 1));
        }
        self.staged = Some(Staged::Append(fresh));
        change
    }

    /// The rows of a load that [`AssetList::start`] gave up for a newer one, for the caller to
    /// drop where it likes. Call it after `start`.
    pub fn take_dropped(&mut self) -> Option<Retired> {
        self.dropped.take()
    }

    /// The list's rows, and those of a load under way, for the caller to drop where it likes; the
    /// rest of the list is dropped here.
    pub fn into_retired(mut self) -> Retired {
        let mut rows = std::mem::take(&mut self.rows);
        let mut maps = vec![std::mem::take(&mut self.by_key)];
        if let Some(load) = self.load.take() {
            rows.extend(load.rows);
            maps.push(load.by_key);
        }
        if let Some(dropped) = self.dropped.take() {
            rows.extend(dropped.rows);
            maps.extend(dropped._maps);
        }
        Retired { rows, _maps: maps }
    }

    /// Applies what [`AssetList::add_page`] staged (a load's swap, or an appended page), then,
    /// once nothing is out, re-reads what events named meanwhile. Call it after every `add_page`.
    /// A swap hands back the rows it replaced, for the caller to drop where it likes.
    pub fn commit(&mut self) -> Option<Retired> {
        let mut retired = None;
        let mut cut = Vec::new();
        match self.staged.take() {
            Some(Staged::Reset(load)) => {
                retired = Some(self.swap_in(*load));
                cut.extend(
                    self.rows
                        .iter()
                        .filter(|r| r.row_cut)
                        .map(|r| r.key.clone()),
                );
            }
            Some(Staged::Append(rows)) => {
                for row in rows {
                    if row.row_cut {
                        cut.push(row.key.clone());
                    }
                    self.by_key.insert(row.key.clone(), self.rows.len());
                    self.rows.push(row);
                }
                if self.source == Source::Inbox {
                    self.total = self.rows.len() as u64;
                }
            }
            None => {}
        }
        // A stub (too large to list, ARCH-025) is read whole by `asset.get`; the Inbox has no
        // read of one entry, so its stubs stay as they are.
        if self.source != Source::Inbox {
            for key in cut {
                self.queue_reread(key);
            }
        }
        if self.out.is_none() && self.load.is_none() {
            let named = std::mem::take(&mut self.since_ask);
            for key in named {
                if self.by_key.contains_key(&key) {
                    self.queue_reread(key);
                }
            }
            if std::mem::take(&mut self.since_overflow) {
                self.want_reload();
            }
        }
        retired
    }

    /// A finished load replaces the rows shown, which it hands back.
    fn swap_in(&mut self, mut load: Load) -> Retired {
        // The display files changed in place, found as the pages came in.
        self.forgets.append(&mut load.forgets);
        // An asset trashed since the load started may be in a page computed before.
        if !load.gone.is_empty() {
            let first = load
                .rows
                .iter()
                .position(|r| load.gone.contains(&r.key))
                .unwrap_or(load.rows.len());
            load.rows.retain(|r| !load.gone.contains(&r.key));
            for key in &load.gone {
                load.by_key.remove(key);
            }
            for (i, r) in load.rows.iter().enumerate().skip(first) {
                if let Some(at) = load.by_key.get_mut(&r.key) {
                    *at = i;
                }
            }
        }
        let retired = Retired {
            rows: std::mem::replace(&mut self.rows, load.rows),
            _maps: vec![std::mem::replace(&mut self.by_key, load.by_key)],
        };
        self.committed = true;
        self.cursor = load.cursor;
        self.done = load.done;
        self.empty_pages = u32::from(load.stalled);
        self.total = if self.source == Source::Inbox {
            self.rows.len() as u64
        } else {
            load.total
        };
        if let Some(facets) = load.facets {
            self.facets = Some(facets);
            self.facets_version += 1;
        }
        // The rows those named are gone; events during the load are re-read (`since_ask`).
        self.doomed.clear();
        if self.stale_mark.is_some_and(|mark| load.serial0 > mark) {
            self.stale_mark = None;
        }
        retired
    }

    /// Puts `row` at `i` unless it is older than the row there; whether it did. A display file
    /// that keeps its path and changes its hash is queued for [`AssetList::take_forgets`].
    fn replace(&mut self, i: usize, row: Box<Row>) -> bool {
        let old = &self.rows[i];
        if !row.updated.is_empty() && !old.updated.is_empty() && row.updated < old.updated {
            return false;
        }
        if changed_in_place(old, &row) {
            self.forgets.push(row.display_path.clone());
        }
        self.rows[i] = row;
        true
    }

    /// Whether rows wait to be removed in the next frame.
    pub fn has_removals(&self) -> bool {
        !self.doomed.is_empty()
    }

    /// The rows waiting to be removed, as runs `(first, last)` of neighbouring rows, ascending,
    /// each in the rows as they stand once the runs before it are removed: call
    /// [`AssetList::remove_run`] for each in order (each wrapped in a row removal), then
    /// [`AssetList::end_removals`].
    pub fn take_removal_runs(&mut self) -> Vec<(usize, usize)> {
        let by_key = &self.by_key;
        let mut at: Vec<usize> = self
            .doomed
            .drain()
            .filter_map(|k| by_key.get(&k).copied())
            .collect();
        at.sort_unstable();
        let mut runs: Vec<(usize, usize)> = Vec::new();
        for &i in &at {
            match runs.last_mut() {
                Some((_, last)) if *last + 1 == i => *last = i,
                _ => runs.push((i, i)),
            }
        }
        let mut removed = 0;
        for run in &mut runs {
            let n = run.1 - run.0 + 1;
            run.0 -= removed;
            run.1 -= removed;
            removed += n;
        }
        self.batch_removed = at;
        self.batch_applied = 0;
        runs
    }

    /// Removes rows `first..=last` of a removal batch ([`AssetList::take_removal_runs`]): the rows
    /// before them are moved once, into place.
    pub fn remove_run(&mut self, first: usize, last: usize) {
        if first > last || last >= self.len() || first < self.gap_at {
            return;
        }
        let write = self.gap_at;
        let read = write + self.gap;
        if self.gap > 0 {
            for k in 0..first - write {
                self.rows.swap(write + k, read + k);
            }
        }
        let start = read + (first - write);
        let n = last - first + 1;
        for p in start..start + n {
            self.by_key.remove(&self.rows[p].key);
        }
        self.gap_at = first;
        self.gap += n;
        self.batch_applied = (self.batch_applied + n).min(self.batch_removed.len());
        self.index_from = Some(self.index_from.map_or(first, |f| f.min(first)));
        self.total = self.total.saturating_sub(n as u64);
        self.facets_dirty = true;
    }

    /// Ends a removal batch: the rest of the rows move once, and the index is set right from the
    /// first row removed on.
    pub fn end_removals(&mut self) {
        if self.gap > 0 {
            let (write, read, n) = (self.gap_at, self.gap_at + self.gap, self.rows.len());
            for k in 0..n - read {
                self.rows.swap(write + k, read + k);
            }
            self.rows.truncate(n - self.gap);
        }
        self.gap = 0;
        self.gap_at = 0;
        self.batch_removed.clear();
        self.batch_applied = 0;
        if let Some(from) = self.index_from.take() {
            for i in from..self.rows.len() {
                if let Some(at) = self.by_key.get_mut(&self.rows[i].key) {
                    *at = i;
                }
            }
        }
    }

    /// An event of `topic` (its `data`), by P4c-R15 (module docs, "Events").
    pub fn apply_event(&mut self, topic: &str, event: &Value) -> Action {
        let kind = event.get("kind").and_then(Value::as_str).unwrap_or("");
        let inbox = self.source == Source::Inbox;
        match topic {
            WORKSPACE_TOPIC => match kind {
                "asset_changed" if !inbox => {
                    let (Some(project), Some(asset_id), Some(change)) = (
                        event.get("project").and_then(Value::as_str),
                        event.get("asset_id").and_then(Value::as_str),
                        event.get("change").and_then(Value::as_str),
                    ) else {
                        return Action::None;
                    };
                    let key = format!("{project}/{asset_id}");
                    let reading = self.out.is_some() || self.load.is_some();
                    if reading && self.source.covers(project) {
                        if self.since_ask.contains(&key) || self.since_ask.len() < SINCE_ASK_MAX {
                            self.since_ask.insert(key.clone());
                        } else {
                            self.since_overflow = true;
                        }
                    }
                    if self.source.covers(project)
                        && let Some(load) = self.load.as_mut()
                    {
                        match change {
                            "trashed" if load.gone.len() < SINCE_ASK_MAX => {
                                load.gone.insert(key.clone());
                            }
                            "trashed" => self.since_overflow = true,
                            "untrashed" => {
                                load.gone.remove(&key);
                            }
                            _ => {}
                        }
                    }
                    let listed = self.by_key.contains_key(&key) && !self.doomed.contains(&key);
                    match change {
                        "trashed" if listed => {
                            self.doomed.insert(key.clone());
                            Action::Remove(key)
                        }
                        "trashed" => Action::None,
                        "moved" => self.want_reload(),
                        "created" | "untrashed" if self.source.covers(project) => {
                            self.want_reload()
                        }
                        _ if listed => self.queue_reread(key),
                        _ => {
                            if !reading && self.source.covers(project) {
                                self.ignored += 1;
                            }
                            Action::None
                        }
                    }
                }
                "collection" => match (&self.source, event.get("id").and_then(Value::as_str)) {
                    (Source::Collection(shown), Some(id)) if shown == id => self.want_reload(),
                    _ => Action::None,
                },
                "rescan" | "git_resumed" | "default_changed" => self.want_reload(),
                _ => Action::None,
            },
            INBOX_TOPIC if inbox => match kind {
                "new" | "kept" | "dismissed" => self.want_reload(),
                _ => Action::None,
            },
            _ => Action::None,
        }
    }

    /// A `snapshot` or `resync_required` of `topic`: a topic the source follows marks the list
    /// stale and reloads.
    pub fn apply_resync(&mut self, topic: &str) -> Action {
        if self.source.topics().contains(&topic) {
            self.stale_mark = Some(self.serial);
            self.want_reload()
        } else {
            Action::None
        }
    }

    fn queue_reread(&mut self, key: String) -> Action {
        if self.reload_wanted {
            return Action::None;
        }
        if let Some(again) = self.rereads_out.get_mut(&key) {
            *again = true;
            return Action::Reread(key);
        }
        if self.queued.insert(key.clone()) {
            self.rereads.push_back(key.clone());
            if self.rereads.len() > REREAD_RELOAD_OVER {
                return self.want_reload();
            }
        }
        Action::Reread(key)
    }

    /// The assets to re-read now, each once, at most [`REREAD_MAX_OUT`] out at once (module docs,
    /// "Re-reads"); they count as out until [`AssetList::apply_reread`] or
    /// [`AssetList::reread_failed`].
    pub fn take_rereads(&mut self) -> Vec<String> {
        let room = REREAD_MAX_OUT.saturating_sub(self.rereads_out.len());
        let mut keys = Vec::new();
        while keys.len() < room {
            let Some(key) = self.rereads.pop_front() else {
                break;
            };
            self.queued.remove(&key);
            if self.by_key.contains_key(&key) && !self.doomed.contains(&key) {
                self.rereads_out.insert(key.clone(), false);
                keys.push(key);
            }
        }
        keys
    }

    /// Whether re-reads wait and may be sent now.
    pub fn has_rereads(&self) -> bool {
        !self.rereads.is_empty() && self.rereads_out.len() < REREAD_MAX_OUT
    }

    /// `asset.get`'s arguments for the asset `key`.
    pub fn reread_args(&self, key: &str) -> Value {
        match key.split_once('/') {
            Some((project, asset_id)) => json!({"project": project, "asset_id": asset_id}),
            None => json!({"asset_id": key}),
        }
    }

    fn reread_done(&mut self, key: &str) {
        if self.rereads_out.remove(key) == Some(true) && self.by_key.contains_key(key) {
            self.queue_reread(key.to_string());
        }
    }

    /// `asset.get`'s answer (`structured`) for the asset `r`: the row updated in place, unless it
    /// isn't listed any more, is to be removed, or the answer is older than it.
    pub fn apply_reread(&mut self, r: &str, asset: &Value) -> Option<usize> {
        self.reread_done(r);
        let row = Box::new(Row::from_summary(asset)?);
        if row.key != r || self.doomed.contains(r) {
            return None;
        }
        let i = *self.by_key.get(r)?;
        if !self.replace(i, row) {
            return None;
        }
        self.facets_dirty = true;
        Some(i)
    }

    /// `asset.get` for the asset `r` failed with `error` (an `ErrorBody`): whether its row is now
    /// to be removed (`asset.unknown`, `asset.trashed` or `ref.redirect_broken`), in the next
    /// frame.
    pub fn reread_failed(&mut self, r: &str, error: &Value) -> bool {
        let gone = matches!(
            error.get("code").and_then(Value::as_str),
            Some("asset.unknown" | "asset.trashed" | "ref.redirect_broken")
        );
        if gone {
            self.rereads_out.remove(r);
            if let Some(load) = self.load.as_mut() {
                load.gone.insert(r.to_string());
            }
            return self.by_key.contains_key(r) && self.doomed.insert(r.to_string());
        }
        self.reread_done(r);
        false
    }

    /// The display paths whose files changed in place, for `thumb_client::forget`.
    pub fn take_forgets(&mut self) -> Vec<String> {
        std::mem::take(&mut self.forgets)
    }

    /// Whether the facets should be read again at `now_ms` (module docs, "Facets"); if so the
    /// read counts as made now, and the caller sends [`AssetList::facets_ask`].
    pub fn facets_due(&mut self, now_ms: u64) -> bool {
        let due = self.source != Source::Inbox
            && self.facets_dirty
            && self.facets_out.is_none()
            && self.load.is_none()
            && self.committed
            && reload_ok(self.last_facets_ms, now_ms, FACETS_MIN_MS);
        if due {
            self.last_facets_ms = Some(now_ms);
        }
        due
    }

    /// The facets' read: the first page's query with `facets: true` and `limit: 1`.
    pub fn facets_ask(&mut self) -> Ask {
        self.serial += 1;
        self.facets_out = Some(self.serial);
        self.facets_dirty = false;
        let (_, mut args) = self.page_request(None);
        if let Some(map) = args.as_object_mut() {
            map.insert("facets".into(), json!(true));
            map.insert("limit".into(), json!(1));
        }
        Ask {
            serial: self.serial,
            tool: QUERY_TOOL,
            args,
        }
    }

    /// The facets' answer: whether it was the read out (`facets` and `total` are then new).
    pub fn add_facets(&mut self, serial: u64, result: &Value) -> bool {
        if self.facets_out != Some(serial) {
            return false;
        }
        self.facets_out = None;
        if let Some(f) = result.get("facets").filter(|f| f.is_object()) {
            let mut f = f.clone();
            if let Some(map) = f.as_object_mut() {
                map.insert("tags_more".into(), json!(flag(result, "tags_more")));
            }
            self.facets = Some(f);
            self.facets_version += 1;
        }
        if let Some(total) = result.get("total").and_then(Value::as_u64) {
            self.total = total;
        }
        true
    }

    /// The facets' read failed: the next change reads them again.
    pub fn facets_failed(&mut self, serial: u64) {
        if self.facets_out == Some(serial) {
            self.facets_out = None;
        }
    }

    /// When something is next due after `now_ms`, if anything: a frame later for removals and
    /// re-reads waiting, the reload's and the facets' times.
    pub fn next_due(&self, now_ms: u64, frame_ms: u64) -> Option<u64> {
        let mut due: Option<u64> = None;
        let mut at = |t: u64| due = Some(due.map_or(t, |d| d.min(t)));
        if self.has_rereads() || self.has_removals() {
            at(now_ms + frame_ms);
        }
        if self.reload_wanted && self.load.is_none() {
            at(self
                .last_load_ms
                .map_or(now_ms, |t| t + RELOAD_MIN_MS)
                .max(now_ms + frame_ms));
        }
        if self.source != Source::Inbox
            && self.facets_dirty
            && self.facets_out.is_none()
            && self.load.is_none()
            && self.committed
        {
            at(self
                .last_facets_ms
                .map_or(now_ms, |t| t + FACETS_MIN_MS)
                .max(now_ms + frame_ms));
        }
        due
    }

    /// The rows in `range` whose display file is one of `paths`, in order (for the `thumb`
    /// role's `dataChanged`).
    pub fn rows_showing(&self, paths: &HashSet<String>, range: Range<usize>) -> Vec<usize> {
        let end = range.end.min(self.rows.len());
        (range.start.min(end)..end)
            .filter(|&i| paths.contains(&self.rows[i].display_path))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WS: &str = "lil://0123456789abcdef";

    fn summary(project: &str, id: &str) -> Value {
        json!({
            "ref": format!("{WS}/{project}/{id}"), "project": project, "asset_id": id,
            "type": "image", "status": "draft", "version": null, "approved_version": null,
            "updated": "2026-12-01T00:00:00Z", "needs_repair": false, "tags": ["a"], "rating": 0,
            "label": null, "runs_waiting": 0, "external": false, "working_doc": false,
            "display": {"path": format!("projects/{project}/assets/{id}/x.png"),
                        "sha256": "a".repeat(64), "media_kind": "image"},
            "last_change": null, "repair": null,
        })
    }

    fn page(rows: Vec<Value>, next: Option<&str>, total: u64) -> Value {
        json!({"assets": rows, "next_cursor": next, "total": total,
               "facets": {"status": [{"value": "draft", "count": total}], "type": [], "tags": [],
                          "rating": [], "label": [], "flag": []},
               "tags_more": false})
    }

    fn ids(list: &AssetList) -> Vec<String> {
        list.rows().iter().map(|r| r.asset_id.clone()).collect()
    }

    fn land(list: &mut AssetList, ask: &Ask, result: &Value) -> Change {
        let change = list.add_page(ask.serial, result);
        list.commit();
        change
    }

    fn named(prefix: &str, range: Range<usize>) -> Vec<Value> {
        range
            .map(|i| summary("p", &format!("{prefix}{i}")))
            .collect()
    }

    /// The frame's removals, as the bridge applies them; the runs removed.
    fn flush(list: &mut AssetList) -> Vec<(usize, usize)> {
        let runs = list.take_removal_runs();
        for &(first, last) in &runs {
            list.remove_run(first, last);
        }
        list.end_removals();
        runs
    }

    /// `project:p`, loaded with three pages of two rows: a0 a1 | b0 b1 | c0 c1.
    fn three_pages() -> AssetList {
        let mut list = AssetList::new(Source::Project("p".into()), json!({}), Value::Null);
        let ask = list.start(0, None);
        land(&mut list, &ask, &page(named("a", 0..2), Some("c1"), 6));
        let ask = list.ask_more().expect("page 2");
        land(&mut list, &ask, &page(named("b", 0..2), Some("c2"), 6));
        let ask = list.ask_more().expect("page 3");
        land(&mut list, &ask, &page(named("c", 0..2), None, 6));
        assert_eq!(list.len(), 6);
        list
    }

    /// `source`, loaded with `n` rows `r0…` of project `p` in one page, a cursor after them.
    fn held(source: Source, n: usize) -> AssetList {
        let mut list = AssetList::new(source, json!({}), Value::Null);
        let ask = list.start(0, None);
        land(
            &mut list,
            &ask,
            &page(named("r", 0..n), Some("more"), n as u64 + 1),
        );
        assert_eq!(list.len(), n);
        list
    }

    /// A reload of `list` at `now` with `anchor`, its pages answered from `server` (cursors are
    /// offsets) until it swaps in; the pages it read.
    fn reload_over(
        list: &mut AssetList,
        now: u64,
        anchor: Option<&str>,
        server: &[Value],
    ) -> usize {
        let mut ask = list.start(now, anchor);
        for pages in 1.. {
            let at: usize = ask
                .args
                .get("cursor")
                .and_then(Value::as_str)
                .unwrap_or("0")
                .parse()
                .expect("cursor");
            let end = (at + PAGE_LIMIT as usize).min(server.len());
            let next = (end < server.len()).then(|| end.to_string());
            let answer = page(
                server[at..end].to_vec(),
                next.as_deref(),
                server.len() as u64,
            );
            if land(list, &ask, &answer).reset {
                return pages;
            }
            ask = list.load_more().expect("the next page");
        }
        unreachable!()
    }

    fn changed(project: &str, id: &str, change: &str) -> Value {
        json!({"kind": "asset_changed", "project": project, "asset_id": id, "change": change})
    }

    #[test]
    fn queries_for_each_source() {
        let filters = json!({"status": "draft", "project": "other", "limit": 5, "cursor": "x"});
        let sort = json!({"field": "updated", "dir": "desc"});
        let (tool, args) =
            AssetList::new(Source::Project("p".into()), filters.clone(), sort.clone())
                .page_request(None);
        assert_eq!(tool, "assets.query");
        assert_eq!(
            args,
            json!({"project": "p", "status": "draft", "deprecated": "hide", "sort": sort,
                   "limit": 200})
        );
        let (_, args) = AssetList::new(Source::Collection("c_1".into()), json!({}), Value::Null)
            .page_request(Some("k"));
        assert_eq!(
            args,
            json!({"collection": "c_1", "deprecated": "hide", "limit": 200, "cursor": "k"})
        );
        let (_, args) = AssetList::new(Source::All, json!({"deprecated": "only"}), Value::Null)
            .page_request(None);
        assert_eq!(args, json!({"deprecated": "only", "limit": 200}));
        let (tool, args) = AssetList::new(
            Source::Inbox,
            json!({"state": "new", "tags": ["x"]}),
            Value::Null,
        )
        .page_request(Some("k"));
        assert_eq!(tool, "inbox.list");
        assert_eq!(args, json!({"state": "new", "limit": 200, "cursor": "k"}));
        // The first page of a load asks for the facets too; the Inbox has none.
        let ask = AssetList::new(Source::All, json!({}), Value::Null).start(0, None);
        assert_eq!(ask.args["facets"], json!(true));
        let ask = AssetList::new(Source::Inbox, json!({}), Value::Null).start(0, None);
        assert!(ask.args.get("facets").is_none());
        for key in ["project:p", "collection:c_1", "all", "inbox"] {
            assert_eq!(Source::parse(key).expect(key).key(), key);
        }
        for bad in ["", "project:", "collection:", "projects:p", "All"] {
            assert_eq!(Source::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn pages_append_in_server_order() {
        let mut list = AssetList::new(Source::All, json!({}), Value::Null);
        assert!(!list.can_fetch_more(), "nothing before the first page");
        let ask = list.start(0, None);
        // The server's order, not sorted here.
        let change = land(
            &mut list,
            &ask,
            &page(vec![summary("p", "zz"), summary("q", "aa")], Some("c1"), 4),
        );
        assert!(change.reset);
        assert_eq!(ids(&list), ["zz", "aa"]);
        assert_eq!(list.total(), 4);
        assert_eq!(list.facets().expect("facets")["tags_more"], json!(false));
        let ask = list.ask_more().expect("page 2");
        assert!(list.ask_more().is_none(), "one page at a time");
        assert_eq!(ask.args["cursor"], json!("c1"));
        assert!(ask.args.get("facets").is_none());
        // A row the page holds already is updated in place, not added twice.
        let mut again = summary("p", "zz");
        again["rating"] = json!(4);
        again["updated"] = json!("2026-12-02T00:00:00Z");
        let change = land(
            &mut list,
            &ask,
            &page(vec![again, summary("p", "mm"), summary("p", "mm")], None, 4),
        );
        assert_eq!(change.updated, [0]);
        assert_eq!(change.insert, Some((2, 2)));
        assert_eq!(ids(&list), ["zz", "aa", "mm"]);
        assert_eq!(list.rows()[0].rating, 4);
        assert!(!list.can_fetch_more(), "next_cursor null: the last page");
        assert_eq!(list.row_of(&format!("{WS}/q/aa")), Some(1));
    }

    /// M-12: what the core guarantees isn't clamped here: a rating past 5 shows as given.
    #[test]
    fn a_rating_passes_through_as_the_core_gives_it() {
        let mut asset = summary("p", "a");
        asset["rating"] = json!(99);
        assert_eq!(Row::from_summary(&asset).expect("row").rating, 99);
    }

    /// The index's derived `stale` (CORE-048) is a role of its own, for the tile's "Out of date"
    /// label (APP-147); a summary without it reads as not stale.
    #[test]
    fn the_derived_stale_flag_is_carried() {
        let mut asset = summary("p", "a");
        assert_eq!(
            Row::from_summary(&asset).expect("row").to_json()["stale"],
            json!(false)
        );
        asset["stale"] = json!(true);
        let row = Row::from_summary(&asset).expect("row");
        assert_eq!(row.to_json()["stale"], json!(true));
        assert_eq!(row.to_json()["status"], json!("draft"), "not the status");
    }

    /// Round 3, M-1: inside a removal batch, `row_of` answers the row an asset has now, as `row`
    /// shows it, between runs too.
    #[test]
    fn row_of_is_right_inside_a_removal_batch() {
        let mut list = AssetList::new(Source::Project("p".into()), json!({}), Value::Null);
        let ask = list.start(0, None);
        land(&mut list, &ask, &page(named("a", 0..6), None, 6));
        list.apply_event("workspace", &changed("p", "a1", "trashed"));
        list.apply_event("workspace", &changed("p", "a3", "trashed"));
        let at = |list: &AssetList, id: &str| list.row_of(&format!("{WS}/p/{id}"));
        let check = |list: &AssetList, want: &[(&str, Option<usize>)]| {
            for &(id, row) in want {
                assert_eq!(at(list, id), row, "{id}");
                if let Some(i) = row {
                    assert_eq!(list.row(i).expect("row").asset_id, id, "row {i}");
                }
            }
        };
        let runs = list.take_removal_runs();
        assert_eq!(runs, [(1, 1), (2, 2)]);
        check(
            &list,
            &[
                ("a0", Some(0)),
                ("a2", Some(2)),
                ("a3", Some(3)),
                ("a4", Some(4)),
            ],
        );
        list.remove_run(1, 1);
        check(
            &list,
            &[
                ("a0", Some(0)),
                ("a1", None),
                ("a2", Some(1)),
                ("a3", Some(2)),
                ("a4", Some(3)),
                ("a5", Some(4)),
            ],
        );
        list.remove_run(2, 2);
        check(
            &list,
            &[
                ("a0", Some(0)),
                ("a2", Some(1)),
                ("a3", None),
                ("a4", Some(2)),
                ("a5", Some(3)),
            ],
        );
        list.end_removals();
        check(
            &list,
            &[
                ("a0", Some(0)),
                ("a2", Some(1)),
                ("a4", Some(2)),
                ("a5", Some(3)),
            ],
        );
        assert_eq!(list.len(), 4);
    }

    /// Round 3, L-1: `deprecated: null` in the filters counts as absent: `hide` is sent.
    #[test]
    fn a_null_deprecated_filter_is_hide() {
        let (_, args) = AssetList::new(Source::All, json!({"deprecated": null}), Value::Null)
            .page_request(None);
        assert_eq!(args, json!({"deprecated": "hide", "limit": 200}));
    }

    /// Round 3, N-2: `filtersJson` and `sortJson` are empty or a JSON object; anything else is
    /// the error state, with an error body made in the app.
    #[test]
    fn filters_and_sort_must_be_empty_or_an_object() {
        assert_eq!(object_arg(""), Some(Value::Null));
        assert_eq!(object_arg("  "), Some(Value::Null));
        assert_eq!(
            object_arg(r#"{"status": "draft"}"#),
            Some(json!({"status": "draft"}))
        );
        for bad in ["[1]", "x", "null", "3", r#""text""#, "{"] {
            assert_eq!(object_arg(bad), None, "{bad}");
        }
        let error = bad_property("filtersJson");
        assert_eq!(error["code"], json!("params.invalid"));
        assert_eq!(error["category"], json!("user_fixable"));
        assert_eq!(error["retry"], json!("after_resolve"));
        assert!(
            error["message"]
                .as_str()
                .is_some_and(|m| m.contains("filtersJson"))
        );
        assert!(
            error["trace_id"]
                .as_str()
                .is_some_and(|t| t.starts_with("tr_"))
        );
    }

    /// Round 3, L-4: an asset changed during a load, whose re-read lands before the swap, is read
    /// again after it: the load's page may hold it as it was before the event.
    #[test]
    fn an_asset_changed_during_a_load_is_reread_after_the_swap() {
        let mut list = three_pages();
        let ask = list.start(5000, None);
        list.apply_event("workspace", &changed("p", "a0", "mark"));
        assert_eq!(
            list.take_rereads(),
            ["p/a0"],
            "re-read at once, in the rows shown"
        );
        let mut now = summary("p", "a0");
        now["rating"] = json!(5);
        now["updated"] = json!("2026-12-02T00:00:00Z");
        assert_eq!(list.apply_reread("p/a0", &now), Some(0));
        // The load's page was computed before the event: a0 as it was.
        land(&mut list, &ask, &page(named("a", 0..2), None, 2));
        assert_eq!(list.rows()[0].rating, 0, "the page's older state");
        assert_eq!(list.take_rereads(), ["p/a0"], "read again after the swap");
    }

    /// Round 3, M-2: what the GUI thread spends at 5,000 and 50,000 rows (the median of 5): a
    /// reload's last page with its swap, one removal at row 0, 1,000 spread removals in a frame.
    /// The rows the swap hands back are dropped outside the timing (the bridge drops many on
    /// another thread). Run by hand, in release:
    /// `cargo nextest run -p lil_qt --release --run-ignored only -E 'test(/timing_probe/)' --no-capture`.
    #[test]
    #[ignore = "a timing probe, run by hand in release; it asserts no time"]
    fn timing_probe() {
        use std::time::{Duration, Instant};
        fn median(mut v: Vec<Duration>) -> Duration {
            v.sort();
            v[v.len() / 2]
        }
        for n in [5000usize, 50_000] {
            let server = named("r", 0..n);
            let (mut swap, mut first, mut spread) = (Vec::new(), Vec::new(), Vec::new());
            let (mut in_place, mut elsewhere) = (Vec::new(), Vec::new());
            for _ in 0..5 {
                let mut list = AssetList::new(Source::Project("p".into()), json!({}), Value::Null);
                let ask = list.start(0, None);
                land(&mut list, &ask, &page(server.clone(), None, n as u64));
                let mut ask = list.start(10_000, None);
                loop {
                    let at: usize = ask
                        .args
                        .get("cursor")
                        .and_then(Value::as_str)
                        .unwrap_or("0")
                        .parse()
                        .expect("cursor");
                    let end = (at + PAGE_LIMIT as usize).min(n);
                    let next = (end < n).then(|| end.to_string());
                    let answer = page(server[at..end].to_vec(), next.as_deref(), n as u64);
                    let started = Instant::now();
                    let change = list.add_page(ask.serial, &answer);
                    let handed_back = list.commit();
                    let took = started.elapsed();
                    drop(handed_back);
                    if change.reset {
                        swap.push(took);
                        break;
                    }
                    ask = list.load_more().expect("the next page");
                }
                assert_eq!(list.len(), n);
                list.apply_event("workspace", &changed("p", "r0", "trashed"));
                let started = Instant::now();
                flush(&mut list);
                first.push(started.elapsed());
                for i in (1..n).step_by(n / 1000) {
                    list.apply_event("workspace", &changed("p", &format!("r{i}"), "trashed"));
                }
                let started = Instant::now();
                flush(&mut list);
                spread.push(started.elapsed());
                assert_eq!(list.len(), n - 1001);
                // A change of sort: the old list goes and a new one is made, as `restart` does;
                // dropped in place, or its rows handed to a thread of their own.
                drop(list);
                let (doomed, mut other) = (
                    held(Source::Project("p".into()), n),
                    held(Source::Project("p".into()), n),
                );
                let started = Instant::now();
                drop(doomed);
                let fresh = AssetList::new(Source::Project("p".into()), json!({}), Value::Null);
                in_place.push(started.elapsed());
                drop(fresh);
                let started = Instant::now();
                let retired = std::mem::replace(
                    &mut other,
                    AssetList::new(Source::Project("p".into()), json!({}), Value::Null),
                )
                .into_retired();
                let dropper = std::thread::spawn(move || drop(retired));
                elsewhere.push(started.elapsed());
                dropper.join().expect("dropped");
            }
            eprintln!(
                "TIMING {n} rows: reload's last page + swap {:?}; one removal at row 0 {:?}; 1,000 spread removals {:?}; a change of sort, dropped in place {:?}, handed to a thread {:?}",
                median(swap),
                median(first),
                median(spread),
                median(in_place),
                median(elsewhere)
            );
        }
    }

    /// M19: an asset a load's page lists twice is one row.
    #[test]
    fn a_first_page_that_lists_an_asset_twice_gives_one_row() {
        let mut list = AssetList::new(Source::All, json!({}), Value::Null);
        let ask = list.start(0, None);
        let rows = vec![summary("p", "a"), summary("p", "b"), summary("p", "a")];
        assert!(land(&mut list, &ask, &page(rows, None, 2)).reset);
        assert_eq!(ids(&list), ["a", "b"], "one row an asset");
        assert_eq!(list.row_of(&format!("{WS}/p/b")), Some(1));
    }

    #[test]
    fn a_listed_assets_changes_are_reread_in_place_even_when_no_longer_matching() {
        for change in [
            "mark",
            "status",
            "deprecated",
            "manifest",
            "version_sealed",
            "candidate_run",
            "notes_changed",
        ] {
            let mut list = three_pages();
            assert_eq!(
                list.apply_event("workspace", &changed("p", "b1", change)),
                Action::Reread("p/b1".into()),
                "{change}"
            );
            assert_eq!(list.take_rereads(), ["p/b1"], "{change}");
            assert_eq!(
                list.reread_args("p/b1"),
                json!({"project": "p", "asset_id": "b1"})
            );
            // Deprecated now, so `deprecated: "hide"` no longer matches it: it stays.
            let mut asset = summary("p", "b1");
            asset["status"] = json!("deprecated");
            asset["approved_version"] = json!("1.0.0");
            asset["ref"] = json!(format!("{WS}/p/b1@1.0.0"));
            asset["open_notes"] = json!(2);
            asset["versions"] = json!([]);
            assert_eq!(list.apply_reread("p/b1", &asset), Some(3), "{change}");
            let row = &list.rows()[3];
            assert!(row.deprecated);
            assert_eq!(row.open_notes, 2);
            assert_eq!(list.row_of(&format!("{WS}/p/b1@1.0.0")), Some(3));
            // The ref from before the seal still finds its asset.
            assert_eq!(list.row_of(&format!("{WS}/p/b1")), Some(3));
            assert_eq!(list.len(), 6);
        }
    }

    /// I-1: a seal changes the row's `ref`; the selection, held as the old ref, still finds it,
    /// after a re-read and after a reload. A ref that doesn't parse finds nothing.
    #[test]
    fn a_seal_keeps_the_row_found_by_the_old_ref() {
        let old = format!("{WS}/p/b1");
        let new = format!("{WS}/p/b1@1.0.0");
        let mut sealed = summary("p", "b1");
        sealed["ref"] = json!(new);
        sealed["approved_version"] = json!("1.0.0");
        sealed["updated"] = json!("2026-12-02T00:00:00Z");
        // By a re-read.
        let mut list = three_pages();
        list.apply_event("workspace", &changed("p", "b1", "version_sealed"));
        assert_eq!(list.take_rereads(), ["p/b1"]);
        assert_eq!(list.apply_reread("p/b1", &sealed), Some(3));
        assert_eq!(
            list.row_of(&old),
            Some(3),
            "the old ref finds the asset's row"
        );
        assert_eq!(list.row(3).expect("row").r#ref, new);
        assert_eq!(list.row_of(&format!("{WS}/p/b1@0.9.0#notes")), Some(3));
        // By a resync's reload, anchored on the old ref.
        let mut list = three_pages();
        list.apply_resync("workspace");
        let ask = list.start(1000, Some(&old));
        let mut rows = named("a", 0..2);
        rows.extend([summary("p", "b0"), sealed.clone(), summary("p", "c0")]);
        assert!(land(&mut list, &ask, &page(rows, Some("k"), 6)).reset);
        assert_eq!(list.row_of(&old), Some(3));
        assert_eq!(list.row(3).expect("row").r#ref, new);
        // Not a ref: nothing.
        for bad in [
            "p/b1",
            "b1",
            "",
            "lil://ws/p",
            "lil://ws/p/b1/x",
            "lil://ws//b1",
        ] {
            assert_eq!(list.row_of(bad), None, "{bad}");
        }
    }

    /// Branch audit L-1 (R4-N4): a ref finds its row only in its own workspace; a ref with no
    /// workspace part finds none.
    #[test]
    fn row_of_counts_the_refs_workspace() {
        const OTHER: &str = "lil://fedcba9876543210";
        let list = three_pages();
        assert_eq!(list.row_of(&format!("{WS}/p/b1")), Some(3));
        assert_eq!(list.row_of(&format!("{OTHER}/p/b1")), None);
        assert_eq!(list.row_of(&format!("{OTHER}/p/b1@1.0.0#notes")), None);
        assert_eq!(list.row_of("lil:///p/b1"), None, "no workspace part");
        // A list of the other workspace's rows: its refs find them, this one's don't.
        let mut list = AssetList::new(Source::Project("p".into()), json!({}), Value::Null);
        let ask = list.start(0, None);
        let rows = named("a", 0..2)
            .into_iter()
            .map(|mut row| {
                let r = row["ref"].as_str().expect("ref").replacen(WS, OTHER, 1);
                row["ref"] = json!(r);
                row
            })
            .collect();
        land(&mut list, &ask, &page(rows, None, 2));
        assert_eq!(list.row_of(&format!("{OTHER}/p/a1")), Some(1));
        assert_eq!(list.row_of(&format!("{WS}/p/a1")), None);
    }

    #[test]
    fn trashed_removes_a_listed_asset() {
        let mut list = three_pages();
        assert_eq!(
            list.apply_event("workspace", &changed("p", "b0", "trashed")),
            Action::Remove("p/b0".into())
        );
        assert!(list.has_removals());
        assert_eq!(list.len(), 6, "in the next frame");
        assert_eq!(flush(&mut list), [(2, 2)]);
        assert_eq!(ids(&list), ["a0", "a1", "b1", "c0", "c1"]);
        assert_eq!(list.row_of(&format!("{WS}/p/c1")), Some(4));
        assert_eq!(list.total(), 5);
        assert_eq!(
            list.apply_event("workspace", &changed("p", "zz", "trashed")),
            Action::None
        );
    }

    /// I-3: one frame's removals move each row once and set the index once, in runs.
    #[test]
    fn a_frames_removals_go_in_runs_and_keep_the_order_and_the_index() {
        let mut list = three_pages();
        for id in ["a1", "b0", "c1", "a0"] {
            list.apply_event("workspace", &changed("p", id, "trashed"));
        }
        // a0 a1 b0 are neighbours: one run; c1, three rows on, is another (at 5 - 3).
        assert_eq!(flush(&mut list), [(0, 2), (2, 2)]);
        assert_eq!(ids(&list), ["b1", "c0"]);
        assert_eq!(list.row_of(&format!("{WS}/p/c0")), Some(1));
        assert_eq!(list.row_of(&format!("{WS}/p/a0")), None);
        assert!(!list.has_removals());

        let n = 50_000;
        let mut list = held(Source::Project("p".into()), n);
        let started = std::time::Instant::now();
        for i in (0..n).step_by(50) {
            list.apply_event("workspace", &changed("p", &format!("r{i}"), "trashed"));
        }
        let runs = list.take_removal_runs();
        assert_eq!(runs.len(), 1000);
        for (k, &(first, last)) in runs.iter().enumerate() {
            // During the batch, rows read as they stand once the runs before are removed.
            assert_eq!(
                list.row(first).expect("row").asset_id,
                format!("r{}", first + k)
            );
            list.remove_run(first, last);
        }
        list.end_removals();
        eprintln!(
            "AFTER: 1000 trashed of {n} rows took {:?}",
            started.elapsed()
        );
        let want: Vec<String> = (0..n)
            .filter(|i| i % 50 != 0)
            .map(|i| format!("r{i}"))
            .collect();
        assert_eq!(ids(&list), want, "the rows and their order");
        for (i, id) in want.iter().enumerate() {
            assert_eq!(list.row_of(&format!("{WS}/p/{id}")), Some(i), "{id}");
        }
        for i in (0..n).step_by(50) {
            assert_eq!(list.row_of(&format!("{WS}/p/r{i}")), None);
        }
        assert_eq!(list.total(), (n as u64 + 1) - 1000);
    }

    #[test]
    fn a_reread_that_answers_unknown_or_trashed_removes_the_row() {
        for code in ["asset.unknown", "asset.trashed"] {
            let mut list = three_pages();
            list.apply_event("workspace", &changed("p", "c0", "status"));
            assert_eq!(list.take_rereads(), ["p/c0"]);
            assert!(list.reread_failed("p/c0", &json!({"code": code})), "{code}");
            assert_eq!(flush(&mut list), [(4, 4)]);
            assert_eq!(list.len(), 5);
        }
        // Any other failure leaves the row, and asks nothing more.
        let mut list = three_pages();
        list.apply_event("workspace", &changed("p", "c0", "status"));
        list.take_rereads();
        assert!(!list.reread_failed("p/c0", &json!({"code": "store.io"})));
        assert!(!list.has_rereads());
        assert!(!list.has_removals());
        assert_eq!(list.len(), 6);
    }

    /// A re-read that answers `ref.redirect_broken` removes the row, as `asset.unknown` does:
    /// a name whose redirect chain ends nowhere isn't there for the browser (fix round 2, m3).
    #[test]
    fn a_reread_that_answers_redirect_broken_removes_the_row() {
        let mut list = three_pages();
        list.apply_event("workspace", &changed("p", "c0", "status"));
        assert_eq!(list.take_rereads(), ["p/c0"]);
        assert!(list.reread_failed("p/c0", &json!({"code": "ref.redirect_broken"})));
        assert_eq!(flush(&mut list), [(4, 4)]);
        assert_eq!(list.len(), 5);
    }

    /// M23: a row to be removed, or removed, is not re-read.
    #[test]
    fn rows_removed_or_to_be_removed_are_not_reread() {
        let mut list = three_pages();
        list.apply_event("workspace", &changed("p", "a0", "status"));
        list.apply_event("workspace", &changed("p", "b0", "status"));
        list.apply_event("workspace", &changed("p", "a0", "trashed"));
        assert_eq!(list.take_rereads(), ["p/b0"], "a0 is to be removed");
        list.apply_event("workspace", &changed("p", "c0", "status"));
        list.apply_event("workspace", &changed("p", "c0", "trashed"));
        flush(&mut list);
        assert!(list.take_rereads().is_empty(), "c0 is removed");
    }

    #[test]
    fn created_and_untrashed_reload_when_the_source_covers_the_project() {
        for change in ["created", "untrashed"] {
            let mut list = three_pages();
            assert_eq!(
                list.apply_event("workspace", &changed("p", "new", change)),
                Action::Reload
            );
            assert!(list.reload_wanted());
        }
    }

    #[test]
    fn a_created_asset_of_another_project_is_ignored_by_a_project_source() {
        let mut list = three_pages();
        for change in ["created", "untrashed", "status", "trashed"] {
            assert_eq!(
                list.apply_event("workspace", &changed("q", "new", change)),
                Action::None,
                "{change}"
            );
        }
        assert!(!list.reload_wanted());
        assert!(list.take_rereads().is_empty());
    }

    /// M-3: events of assets the source can't hold, during a page, aren't kept to re-read: a
    /// project source isn't sent reloading by another project's storm.
    #[test]
    fn events_of_another_project_during_a_page_are_not_kept() {
        for (source, reloads) in [
            (Source::Project("p".into()), false),
            (Source::All, true),
            (Source::Collection("c_1".into()), true),
        ] {
            let mut list = held(source.clone(), 2);
            let more = list.ask_more().expect("page 2");
            for i in 0..=SINCE_ASK_MAX {
                list.apply_event("workspace", &changed("q", &format!("x{i}"), "status"));
            }
            land(&mut list, &more, &page(named("b", 0..2), None, 4));
            assert_eq!(list.reload_wanted(), reloads, "{source:?}");
        }
    }

    /// M22: more assets named during a page than are kept: a reload instead.
    #[test]
    fn too_many_assets_named_during_a_page_reload_instead() {
        let mut list = held(Source::Project("p".into()), 2);
        let more = list.ask_more().expect("page 2");
        for i in 0..SINCE_ASK_MAX {
            list.apply_event("workspace", &changed("p", &format!("x{i}"), "status"));
        }
        land(&mut list, &more, &page(named("b", 0..2), Some("k"), 4));
        assert!(!list.reload_wanted(), "as many as are kept");
        let more = list.ask_more().expect("page 3");
        for i in 0..=SINCE_ASK_MAX {
            list.apply_event("workspace", &changed("p", &format!("x{i}"), "status"));
        }
        land(&mut list, &more, &page(named("c", 0..2), None, 4));
        assert!(list.reload_wanted(), "one more than are kept");
    }

    #[test]
    fn a_collection_source_reloads_on_created_in_any_project() {
        for source in [Source::Collection("c_1".into()), Source::All] {
            let mut list = AssetList::new(source, json!({}), Value::Null);
            let ask = list.start(0, None);
            land(&mut list, &ask, &page(named("a", 0..2), None, 2));
            for change in ["created", "untrashed"] {
                assert_eq!(
                    list.apply_event("workspace", &changed("elsewhere", "x", change)),
                    Action::Reload
                );
            }
        }
    }

    #[test]
    fn moved_reloads_whatever_the_project() {
        let mut list = three_pages();
        assert_eq!(
            list.apply_event("workspace", &changed("elsewhere", "x", "moved")),
            Action::Reload
        );
        assert!(list.reload_wanted());
    }

    #[test]
    fn any_other_change_to_an_asset_not_listed_is_ignored() {
        let mut list = three_pages();
        for change in [
            "mark",
            "status",
            "manifest",
            "notes_changed",
            "some_later_kind",
        ] {
            assert_eq!(
                list.apply_event("workspace", &changed("p", "zz", change)),
                Action::None
            );
        }
        assert!(list.take_rereads().is_empty());
        assert!(!list.reload_wanted());
    }

    /// Appendix J "Following events": the ignored changes are counted for "n changes: refresh";
    /// a reload clears the count.
    #[test] // spec: APP-157
    fn the_ignored_changes_are_counted_until_a_reload() {
        let mut list = three_pages();
        assert_eq!(list.ignored_changes(), 0);
        for change in ["mark", "status", "mark"] {
            list.apply_event("workspace", &changed("p", "zz", change));
        }
        assert_eq!(list.ignored_changes(), 3, "each event");
        // Not counted: a listed asset (re-read), another project's asset (no reload shows it), a
        // trashed one (a reload doesn't list it).
        list.apply_event("workspace", &changed("p", "a0", "mark"));
        list.apply_event("workspace", &changed("other", "zz", "mark"));
        list.apply_event("workspace", &changed("p", "zy", "trashed"));
        assert_eq!(list.ignored_changes(), 3);
        // A load that starts reads them all: the count is cleared, and an event while it is out
        // isn't counted (the load's pages, or a re-read after the swap, show it).
        let ask = list.start(5000, None);
        assert_eq!(list.ignored_changes(), 0);
        list.apply_event("workspace", &changed("p", "zz", "mark"));
        assert_eq!(list.ignored_changes(), 0);
        land(&mut list, &ask, &page(named("a", 0..2), None, 2));
        list.apply_event("workspace", &changed("p", "zz", "mark"));
        assert_eq!(list.ignored_changes(), 1);
        // All covers every project.
        let mut all = held(Source::All, 2);
        all.apply_event("workspace", &changed("other", "zz", "mark"));
        assert_eq!(all.ignored_changes(), 1);
    }

    #[test]
    fn the_shown_collection_rescan_git_resumed_and_resync_reload() {
        let mut list = AssetList::new(Source::Collection("c_1".into()), json!({}), Value::Null);
        let ask = list.start(0, None);
        land(&mut list, &ask, &page(named("a", 0..2), None, 2));
        let other = json!({"kind": "collection", "id": "c_2"});
        assert_eq!(list.apply_event("workspace", &other), Action::None);
        assert!(!list.reload_wanted());
        let shown = json!({"kind": "collection", "id": "c_1"});
        assert_eq!(list.apply_event("workspace", &shown), Action::Reload);
        let mut project = three_pages();
        assert_eq!(project.apply_event("workspace", &shown), Action::None);
        for kind in ["rescan", "git_resumed", "default_changed"] {
            let mut list = three_pages();
            assert_eq!(
                list.apply_event("workspace", &json!({"kind": kind})),
                Action::Reload,
                "{kind}"
            );
        }
        let mut list = three_pages();
        assert_eq!(list.apply_resync("jobs"), Action::None);
        assert_eq!(list.apply_resync("workspace"), Action::Reload);
    }

    // spec: APP-157 (Review Focus 1: a core restart or an index rebuild while the browser is open)
    #[test]
    fn resync_required_reloads_keeps_the_anchor_and_never_shows_an_asset_twice() {
        let mut list = three_pages();
        assert_eq!(list.apply_resync("workspace"), Action::Reload);
        assert!(!list.reload_due(500), "at most once a second");
        assert!(list.reload_due(1000));
        // The selection is b1, on the old list's second page.
        let ask = list.start(1000, Some(&format!("{WS}/p/b1")));
        assert_eq!(
            list.len(),
            6,
            "the rows stay while the load reads its pages"
        );
        // The rebuilt index lists one more asset before it.
        let mut first = named("a", 0..2);
        first.insert(0, summary("p", "a0new"));
        let change = land(&mut list, &ask, &page(first, Some("c1"), 7));
        assert_eq!(change, Change::default(), "b1 isn't read yet");
        assert_eq!(ids(&list), ["a0", "a1", "b0", "b1", "c0", "c1"]);
        assert_eq!(list.row_of(&format!("{WS}/p/b1")), Some(3));
        let ask = list.load_more().expect("page 2");
        // Page 2 overlaps page 1 by one row: it isn't added twice.
        let change = land(
            &mut list,
            &ask,
            &page(
                vec![summary("p", "a1"), summary("p", "b0"), summary("p", "b1")],
                Some("c2"),
                7,
            ),
        );
        assert!(change.reset, "the anchor is read: one reset");
        assert!(list.load_more().is_none());
        assert_eq!(ids(&list), ["a0new", "a0", "a1", "b0", "b1"]);
        assert_eq!(list.row_of(&format!("{WS}/p/b1")), Some(4));
        let keys: HashSet<&str> = list.rows().iter().map(|r| r.key()).collect();
        assert_eq!(keys.len(), list.len(), "one row an asset");
    }

    #[test]
    fn reload_keeps_the_anchor_ref() {
        let mut list = three_pages();
        // An anchor not listed any more stops at the pages that held the rows shown: one.
        let ask = list.start(0, Some(&format!("{WS}/p/gone")));
        assert!(land(&mut list, &ask, &page(named("a", 0..200), Some("k1"), 1000)).reset);
        assert!(list.load_more().is_none());
        // An anchor found on the first page asks nothing more.
        let ask = list.start(0, Some(&format!("{WS}/p/a1")));
        assert!(land(&mut list, &ask, &page(named("a", 0..200), Some("k1"), 1000)).reset);
        assert_eq!(list.row_of(&format!("{WS}/p/a1")), Some(1));
        // An anchor shown, pushed down by new assets, is read one page past the rows shown; it is
        // found by its asset, whatever version its ref names now.
        let ask = list.start(0, Some(&format!("{WS}/p/a150@1.0.0")));
        assert_eq!(
            land(&mut list, &ask, &page(named("b", 0..200), Some("k1"), 1000)),
            Change::default()
        );
        let ask = list.load_more().expect("page 2");
        assert!(
            land(
                &mut list,
                &ask,
                &page(named("a", 140..160), Some("k2"), 1000)
            )
            .reset
        );
        assert_eq!(list.row_of(&format!("{WS}/p/a150@2.0.0")), Some(210));
    }

    /// M-2: a reload reads as many pages as held the rows shown, whatever the anchor: six reloads
    /// for an anchor that is gone keep the same number of rows.
    /// N-1: a reload stops at the anchor only once it holds the rows up to the end of the view,
    /// and reads no more pages than held the rows shown.
    #[test]
    fn a_reload_keeps_the_rows_in_view() {
        let server = named("r", 0..2200);
        let anchor = format!("{WS}/p/r50");
        // The view ends at row 2,000 of 2,200; the anchor is at row 50.
        let mut list = held(Source::Project("p".into()), 2200);
        list.set_view_end(Some(2001));
        let pages = reload_over(&mut list, 5000, Some(&anchor), &server);
        assert!(list.len() >= 2001, "{} rows after the swap", list.len());
        assert_eq!(pages, 11, "no more pages than the rows shown needed");
        assert_eq!(list.row_of(&anchor), Some(50));
        // A view past the rows shown: no more than they needed.
        list.set_view_end(Some(9000));
        assert_eq!(reload_over(&mut list, 10_000, Some(&anchor), &server), 11);
        // A view above the anchor: the anchor still stops it, past the view.
        list.set_view_end(Some(500));
        let anchor = format!("{WS}/p/r300");
        assert_eq!(reload_over(&mut list, 15_000, Some(&anchor), &server), 3);
        // The anchor beyond the view, pushed down a page by new assets: one page more, as before.
        let mut pushed = named("n", 0..100);
        pushed.extend(server.iter().cloned());
        let mut list = held(Source::Project("p".into()), 2200);
        list.set_view_end(Some(500));
        let anchor = format!("{WS}/p/r2150");
        assert_eq!(reload_over(&mut list, 20_000, Some(&anchor), &pushed), 12);
        assert_eq!(list.row_of(&anchor), Some(2250));
        // No view told: the anchor's page, as before.
        let mut list = held(Source::Project("p".into()), 2200);
        let anchor = format!("{WS}/p/r50");
        assert_eq!(reload_over(&mut list, 5000, Some(&anchor), &server), 1);
        assert_eq!(list.len(), 200);
    }

    /// N-2: an asset trashed while a load reads its pages stays out at the swap, even when the
    /// page that lists it was computed before.
    #[test]
    fn an_asset_trashed_during_a_load_stays_out_at_the_swap() {
        let mut list = three_pages();
        let ask = list.start(5000, None);
        list.apply_event("workspace", &changed("p", "a1", "trashed"));
        land(&mut list, &ask, &page(named("a", 0..2), None, 2));
        flush(&mut list);
        assert_eq!(
            ids(&list),
            ["a0"],
            "a1 was trashed after its page was computed"
        );
        // A re-read that answers asset.trashed during the load: the same.
        let mut list = three_pages();
        list.apply_event("workspace", &changed("p", "a0", "status"));
        assert_eq!(list.take_rereads(), ["p/a0"]);
        let ask = list.start(5000, None);
        assert!(list.reread_failed("p/a0", &json!({"code": "asset.trashed"})));
        land(&mut list, &ask, &page(named("a", 0..2), None, 2));
        flush(&mut list);
        assert_eq!(ids(&list), ["a1"]);
        // Trashed and untrashed again before the swap: it stays.
        let mut list = three_pages();
        let ask = list.start(5000, None);
        list.apply_event("workspace", &changed("p", "a1", "trashed"));
        list.apply_event("workspace", &changed("p", "a1", "untrashed"));
        land(&mut list, &ask, &page(named("a", 0..2), None, 2));
        flush(&mut list);
        assert_eq!(ids(&list), ["a0", "a1"], "untrashed: listed after the swap");
    }

    /// The rows after one left out at the swap are found at the rows they have then.
    #[test]
    fn rows_after_one_left_out_at_the_swap_keep_their_place() {
        let mut list = AssetList::new(Source::Project("p".into()), json!({}), Value::Null);
        let ask = list.start(0, None);
        land(&mut list, &ask, &page(named("a", 0..4), None, 4));
        let ask = list.start(5000, None);
        list.apply_event("workspace", &changed("p", "a1", "trashed"));
        land(&mut list, &ask, &page(named("a", 0..4), None, 4));
        flush(&mut list);
        assert_eq!(ids(&list), ["a0", "a2", "a3"]);
        for (row, id) in ["a0", "a2", "a3"].into_iter().enumerate() {
            assert_eq!(list.row_of(&format!("{WS}/p/{id}")), Some(row), "{id}");
        }
        assert_eq!(list.row_of(&format!("{WS}/p/a1")), None);
    }

    #[test]
    fn reloads_read_no_more_rows_than_were_shown() {
        let mut list = held(Source::Project("p".into()), 200);
        let anchor = format!("{WS}/p/gone");
        let mut shown = Vec::new();
        for n in 0..6 {
            let mut ask = list.start(10_000 * n, Some(&anchor));
            loop {
                let cursor = ask
                    .args
                    .get("cursor")
                    .and_then(Value::as_str)
                    .unwrap_or("0");
                let at: usize = cursor.parse().expect("cursor");
                let rows = named("r", at..at + 200);
                let next = (at + 200).to_string();
                if land(&mut list, &ask, &page(rows, Some(&next), 100_000)).reset {
                    break;
                }
                ask = list.load_more().expect("the next page");
            }
            shown.push(list.len());
        }
        assert_eq!(shown, [200; 6]);
        // An anchor shown, then gone: one page more, once.
        let mut list = held(Source::Project("p".into()), 200);
        let anchor = format!("{WS}/p/r10");
        let mut shown = Vec::new();
        for n in 0..6 {
            let mut ask = list.start(10_000 * n, Some(&anchor));
            loop {
                let cursor = ask
                    .args
                    .get("cursor")
                    .and_then(Value::as_str)
                    .unwrap_or("0");
                let at: usize = cursor.parse().expect("cursor");
                let rows = named("s", at..at + 200);
                let next = (at + 200).to_string();
                if land(&mut list, &ask, &page(rows, Some(&next), 100_000)).reset {
                    break;
                }
                ask = list.load_more().expect("the next page");
            }
            shown.push(list.len());
        }
        assert_eq!(shown, [400; 6]);
    }

    /// M-10: a page with a cursor that adds no row ends a load; for appended pages, a second
    /// in a row ends the paging until the next load.
    #[test]
    fn pages_that_add_no_row_end_the_paging() {
        let mut list = held(Source::Project("p".into()), 1000);
        let ask = list.start(5000, Some(&format!("{WS}/p/gone")));
        assert!(land(&mut list, &ask, &page(vec![], Some("k1"), 1000)).reset);
        assert!(list.load_more().is_none(), "one empty page ends the load");
        assert!(list.is_empty());
        // The view may ask once more; a second empty page in a row ends it.
        let ask = list.ask_more().expect("one more page");
        assert_eq!(ask.args["cursor"], json!("k1"));
        land(&mut list, &ask, &page(vec![], Some("k2"), 1000));
        assert!(!list.can_fetch_more(), "two empty pages in a row");
        // Appended pages: one empty page is skipped, a page with rows starts the count again.
        let mut list = held(Source::Project("p".into()), 2);
        let ask = list.ask_more().expect("page 2");
        land(&mut list, &ask, &page(named("r", 0..2), Some("k2"), 10));
        let ask = list.ask_more().expect("page 3");
        land(&mut list, &ask, &page(named("b", 0..2), Some("k3"), 10));
        let ask = list.ask_more().expect("page 4");
        land(&mut list, &ask, &page(vec![], Some("k4"), 10));
        let ask = list.ask_more().expect("page 5");
        land(&mut list, &ask, &page(vec![], Some("k5"), 10));
        assert!(list.ask_more().is_none());
        assert_eq!(list.len(), 4);
    }

    /// M-7: an answer that doesn't parse is a failed page; a row that doesn't parse is skipped.
    #[test]
    fn a_page_that_does_not_parse_fails_and_a_bad_row_is_skipped() {
        for bad in [
            json!({"assets": "x", "next_cursor": null, "total": 1}),
            json!({"next_cursor": null, "total": 1}),
            json!({"assets": [], "next_cursor": 5}),
            json!({"assets": [], "next_cursor": null, "total": "many"}),
            json!(["not", "an", "object"]),
            Value::Null,
        ] {
            // An appended page.
            let mut list = held(Source::Project("p".into()), 3);
            let more = list.ask_more().expect("page 2");
            let change = land(&mut list, &more, &bad);
            assert!(change.failed, "{bad}");
            assert_eq!(list.len(), 3, "the rows stay: {bad}");
            assert!(list.has_failed());
            assert!(!list.can_fetch_more());
            let again = list.retry().expect("asked again");
            assert_eq!(again.args["cursor"], json!("more"));
            // A load's page.
            let mut list = held(Source::Project("p".into()), 3);
            let ask = list.start(5000, None);
            let change = land(&mut list, &ask, &bad);
            assert_eq!(
                change,
                Change {
                    failed: true,
                    ..Change::default()
                },
                "{bad}"
            );
            assert_eq!(list.len(), 3, "the rows stay: {bad}");
            assert!(list.loading());
            let again = list.retry().expect("the first page again");
            assert_eq!(again.args["facets"], json!(true));
        }
        // The Inbox's list is `entries`.
        let mut list = AssetList::new(Source::Inbox, json!({}), Value::Null);
        let ask = list.start(0, None);
        assert!(land(&mut list, &ask, &page(vec![], None, 0)).failed);
        // A row that doesn't parse is skipped; the page lands.
        let mut list = AssetList::new(Source::All, json!({}), Value::Null);
        let ask = list.start(0, None);
        let rows = vec![
            summary("p", "a"),
            json!({"ref": 5, "project": "p", "asset_id": "x"}),
            json!("a row"),
            summary("p", "b"),
        ];
        let change = land(&mut list, &ask, &page(rows, None, 2));
        assert!(change.reset && !change.failed);
        assert_eq!(ids(&list), ["a", "b"]);
        assert_eq!(bad_answer("assets.query")["code"], json!("core.bug"));
        let trace = bad_answer("assets.query")["trace_id"].clone();
        assert!(
            trace.as_str().is_some_and(|t| t.starts_with("tr_")),
            "a trace id, minted: {trace}"
        );
    }

    #[test]
    fn two_events_for_one_asset_in_a_frame_give_one_reread() {
        let mut list = three_pages();
        list.apply_event("workspace", &changed("p", "a0", "mark"));
        list.apply_event("workspace", &changed("p", "a0", "status"));
        list.apply_event("workspace", &changed("p", "b0", "mark"));
        assert_eq!(list.take_rereads(), ["p/a0", "p/b0"]);
        assert!(list.take_rereads().is_empty());
        // An event while its re-read is out asks once more, after the answer, once.
        list.apply_event("workspace", &changed("p", "a0", "mark"));
        list.apply_event("workspace", &changed("p", "a0", "mark"));
        assert!(
            list.take_rereads().is_empty(),
            "never two out for one asset"
        );
        assert_eq!(list.apply_reread("p/a0", &summary("p", "a0")), Some(0));
        assert_eq!(list.take_rereads(), ["p/a0"]);
        assert_eq!(list.apply_reread("p/a0", &summary("p", "a0")), Some(0));
        assert!(list.take_rereads().is_empty());
        // An answer older than the row is dropped.
        list.apply_event("workspace", &changed("p", "b0", "mark"));
        let mut old = summary("p", "b0");
        old["updated"] = json!("2026-11-01T00:00:00Z");
        old["rating"] = json!(5);
        assert_eq!(list.apply_reread("p/b0", &old), None);
        assert_eq!(list.rows()[2].rating, 0);
    }

    /// I-4: at most REREAD_MAX_OUT re-reads out; the rest wait their turn.
    #[test]
    fn at_most_eight_rereads_are_out_at_once() {
        let mut list = held(Source::Project("p".into()), 50);
        for i in 0..20 {
            list.apply_event("workspace", &changed("p", &format!("r{i}"), "status"));
        }
        let out = list.take_rereads();
        assert_eq!(out.len(), REREAD_MAX_OUT);
        assert_eq!(out[0], "p/r0", "in the order asked");
        assert!(!list.has_rereads(), "the rest wait");
        assert!(list.take_rereads().is_empty());
        list.apply_reread("p/r0", &summary("p", "r0"));
        assert!(list.reread_failed("p/r1", &json!({"code": "asset.unknown"})));
        assert!(!list.reread_failed("p/r2", &json!({"code": "store.io"})));
        assert_eq!(list.take_rereads(), ["p/r8", "p/r9", "p/r10"]);
        assert!(!list.reload_wanted());
    }

    /// I-4: more than REREAD_RELOAD_OVER listed assets waiting: one reload instead; and a storm
    /// of 5,000 events gives at most eight re-reads out and one reload.
    #[test]
    fn too_many_rereads_waiting_reload_instead() {
        let mut list = held(Source::Project("p".into()), 300);
        for i in 0..REREAD_RELOAD_OVER {
            assert_eq!(
                list.apply_event("workspace", &changed("p", &format!("r{i}"), "status")),
                Action::Reread(format!("p/r{i}"))
            );
        }
        assert!(!list.reload_wanted(), "as many as may wait");
        assert_eq!(
            list.apply_event("workspace", &changed("p", "r200", "status")),
            Action::Reload
        );
        assert!(
            list.take_rereads().is_empty(),
            "the waiting ones are dropped"
        );
        assert_eq!(
            list.apply_event("workspace", &changed("p", "r201", "status")),
            Action::None,
            "none queued while the reload is wanted"
        );

        let mut list = held(Source::Project("p".into()), 5000);
        let (mut out, mut reloads) = (0, 0);
        for i in 0..5000 {
            let action = list.apply_event("workspace", &changed("p", &format!("r{i}"), "mark"));
            reloads += usize::from(action == Action::Reload);
            if i % 10 == 9 {
                out += list.take_rereads().len();
            }
        }
        assert!(out <= REREAD_MAX_OUT, "{out} re-reads out");
        assert_eq!(reloads, 1);
        assert!(list.reload_due(1000));
        list.start(1000, None);
        assert!(!list.reload_wanted());
    }

    #[test]
    fn a_reload_during_a_fetch_drops_the_old_page() {
        let mut list = AssetList::new(Source::Project("p".into()), json!({}), Value::Null);
        let ask = list.start(0, None);
        land(&mut list, &ask, &page(named("a", 0..2), Some("c1"), 4));
        let more = list.ask_more().expect("page 2");
        let reload = list.start(10, None);
        assert!(list.ask_more().is_none(), "nothing more during a load");
        // The old page lands late: nothing changes.
        assert_eq!(
            list.add_page(more.serial, &page(named("b", 0..2), None, 4)),
            Change::default()
        );
        list.commit();
        assert_eq!(ids(&list), ["a0", "a1"]);
        let change = land(&mut list, &reload, &page(named("x", 0..1), None, 1));
        assert!(change.reset);
        assert_eq!(ids(&list), ["x0"]);
        // A reload wanted by an event drops the page out too, and blocks the next.
        let mut list = three_pages();
        let ask = list.start(5000, None);
        land(&mut list, &ask, &page(named("a", 0..2), Some("c1"), 4));
        let more = list.ask_more().expect("page 2");
        list.apply_event("workspace", &json!({"kind": "rescan"}));
        assert_eq!(
            list.add_page(more.serial, &page(named("b", 0..2), None, 4)),
            Change::default()
        );
        assert!(!list.can_fetch_more());
        // A late answer to a superseded load's first page is dropped as well.
        let old = list.start(7000, None);
        let new = list.start(7001, None);
        assert_eq!(
            list.add_page(old.serial, &page(named("z", 0..2), None, 2)),
            Change::default()
        );
        assert!(land(&mut list, &new, &page(named("y", 0..1), None, 1)).reset);
        assert_eq!(ids(&list), ["y0"]);
    }

    #[test]
    fn an_event_during_a_page_rereads_its_rows_once_it_lands() {
        let mut list = AssetList::new(Source::Project("p".into()), json!({}), Value::Null);
        let ask = list.start(0, None);
        land(&mut list, &ask, &page(named("a", 0..2), Some("c1"), 4));
        let more = list.ask_more().expect("page 2");
        // b0 is in the page out, in its state from before these.
        list.apply_event("workspace", &changed("p", "b0", "status"));
        list.apply_event("workspace", &changed("p", "b1", "trashed"));
        list.apply_event("workspace", &changed("p", "zz", "mark"));
        assert!(list.take_rereads().is_empty(), "not listed yet");
        land(&mut list, &more, &page(named("b", 0..2), None, 4));
        let mut got = list.take_rereads();
        got.sort();
        // The trashed one is re-read too: its answer (asset.trashed) removes it.
        assert_eq!(got, ["p/b0", "p/b1"]);
        assert!(list.reread_failed("p/b1", &json!({"code": "asset.trashed"})));
        assert_eq!(flush(&mut list), [(3, 3)]);
        // The same during a reload's pages.
        let reload = list.start(5000, None);
        list.apply_event("workspace", &changed("p", "a0", "mark"));
        land(&mut list, &reload, &page(named("a", 0..2), None, 2));
        assert_eq!(list.take_rereads(), ["p/a0"]);
    }

    /// M-11: an appended page asked before an asset moved, landing after the `moved` event, is
    /// dropped, and no page is appended until the reload.
    #[test]
    fn a_page_out_when_an_asset_moves_is_dropped_until_the_reload() {
        // `old` moved to `q/new`; the page out was asked before the event.
        let mut list = AssetList::new(Source::All, json!({}), Value::Null);
        let ask = list.start(0, None);
        land(
            &mut list,
            &ask,
            &page(vec![summary("p", "old"), summary("p", "x")], Some("c1"), 3),
        );
        let more = list.ask_more().expect("page 2");
        assert_eq!(
            list.apply_event("workspace", &changed("q", "new", "moved")),
            Action::Reload
        );
        // The page out lists the new name: it isn't appended beside the old one.
        assert_eq!(
            list.add_page(more.serial, &page(vec![summary("q", "new")], None, 3)),
            Change::default()
        );
        list.commit();
        assert_eq!(ids(&list), ["old", "x"]);
        assert!(!list.can_fetch_more(), "no page until the reload");
        assert!(list.reload_due(1000));
        let reload = list.start(1000, Some(&format!("{WS}/p/old")));
        land(
            &mut list,
            &reload,
            &page(vec![summary("p", "x"), summary("q", "new")], None, 2),
        );
        assert_eq!(ids(&list), ["x", "new"]);
        assert!(list.load_more().is_none(), "the last page is in");
    }

    /// M-11, the known window (module docs): a page computed after a move that lands before the
    /// `moved` event shows the asset under both names until the event, then one reload.
    #[test]
    fn a_page_computed_after_a_move_shows_both_names_until_the_event() {
        let mut list = AssetList::new(Source::All, json!({}), Value::Null);
        let ask = list.start(0, None);
        land(
            &mut list,
            &ask,
            &page(vec![summary("p", "old"), summary("p", "x")], Some("c1"), 3),
        );
        let more = list.ask_more().expect("page 2");
        // `old` moves to `q/new`; the page is computed after it and lands before the event.
        land(&mut list, &more, &page(vec![summary("q", "new")], None, 2));
        assert_eq!(
            ids(&list),
            ["old", "x", "new"],
            "both names, until the event"
        );
        assert_eq!(
            list.apply_event("workspace", &changed("q", "new", "moved")),
            Action::Reload
        );
        assert!(list.reload_due(1000));
        let reload = list.start(1000, None);
        land(
            &mut list,
            &reload,
            &page(vec![summary("p", "x"), summary("q", "new")], None, 2),
        );
        assert_eq!(ids(&list), ["x", "new"]);
        assert!(!list.reload_wanted(), "one reload");
    }

    #[test]
    fn reloads_wanted_by_events_come_at_most_once_a_second_and_always_land() {
        let mut list = three_pages();
        // A storm of events during a slow first page: one load at a time, then one more.
        list.apply_event("workspace", &json!({"kind": "rescan"}));
        assert!(list.reload_due(1000));
        let ask = list.start(1000, None);
        for t in 0..50 {
            list.apply_event("workspace", &changed("p", &format!("n{t}"), "created"));
            list.apply_resync("workspace");
            assert!(!list.reload_due(1000 + 100 * t), "its first page is out");
        }
        // The answer comes after five seconds: it still lands.
        assert!(land(&mut list, &ask, &page(named("a", 0..2), None, 2)).reset);
        assert!(list.reload_due(6000));
        assert_eq!(list.next_due(6000, 16), Some(6016));
        let ask = list.start(6000, None);
        land(&mut list, &ask, &page(named("a", 0..2), None, 2));
        assert!(!list.reload_wanted());
        assert_eq!(list.next_due(6100, 16), None);
    }

    /// I-2: a `created` every 100 ms for 20 s, 5,000 rows shown, the selection at row 4,000:
    /// after every tick the selection is listed and at least 4,001 rows are, each reload resets
    /// once, and reloads start at most once a second.
    #[test]
    fn a_steady_flow_of_events_keeps_the_selection_listed() {
        fn answer(server: &[String], ask: &Ask) -> Value {
            let at: usize = ask
                .args
                .get("cursor")
                .and_then(Value::as_str)
                .unwrap_or("0")
                .parse()
                .expect("cursor");
            let end = (at + PAGE_LIMIT as usize).min(server.len());
            let rows = server[at..end].iter().map(|id| summary("p", id)).collect();
            let next = (end < server.len()).then(|| end.to_string());
            page(rows, next.as_deref(), server.len() as u64)
        }
        let mut server: Vec<String> = (0..5000).map(|i| format!("a{i:05}")).collect();
        let mut list = AssetList::new(Source::Project("p".into()), json!({}), Value::Null);
        let mut ask = list.start(0, None);
        loop {
            land(&mut list, &ask, &answer(&server, &ask));
            match list.ask_more() {
                Some(next) => ask = next,
                None => break,
            }
        }
        assert_eq!(list.len(), 5000);
        let anchor = list.row(4000).expect("row 4000").r#ref.clone();
        let mut pending: Option<(u64, Ask)> = None;
        let (mut starts, mut resets): (Vec<u64>, Vec<u32>) = (Vec::new(), Vec::new());
        let mut t = 10_000;
        while t <= 30_000 {
            if t % 100 == 0 {
                let id = format!("n{t}");
                server.push(id.clone());
                list.apply_event("workspace", &changed("p", &id, "created"));
            }
            if let Some((_, ask)) = pending.take_if(|(due, _)| *due <= t) {
                if land(&mut list, &ask, &answer(&server, &ask)).reset {
                    *resets.last_mut().expect("a reload") += 1;
                }
                pending = list.load_more().map(|a| (t + 50, a));
            }
            if pending.is_none() && list.reload_due(t) {
                if let Some(last) = starts.last() {
                    assert!(t >= last + RELOAD_MIN_MS, "reloads {last} and {t}");
                }
                starts.push(t);
                resets.push(0);
                pending = Some((t + 50, list.start(t, Some(&anchor))));
            }
            assert!(
                list.row_of(&anchor).is_some(),
                "the selection is listed at {t}"
            );
            assert!(list.len() > 4000, "{} rows at {t}", list.len());
            t += 10;
        }
        assert!(starts.len() >= 10, "{} reloads", starts.len());
        assert!(resets.iter().all(|&r| r <= 1), "{resets:?}");
        assert!(
            resets[..resets.len() - 1].iter().all(|&r| r == 1),
            "{resets:?}"
        );
    }

    /// M-1: a snapshot or resync_required marks the list until a load started after it lands.
    #[test]
    fn the_stale_mark_is_cleared_only_by_a_load_started_after_it() {
        let mut list = three_pages();
        assert!(!list.marked());
        let before = list.start(1000, None);
        list.apply_resync("workspace");
        assert!(list.marked());
        land(&mut list, &before, &page(named("a", 0..2), None, 2));
        assert!(list.marked(), "its answer may be from before the resync");
        assert!(list.reload_due(2000));
        let after = list.start(2000, None);
        land(&mut list, &after, &page(named("a", 0..2), None, 2));
        assert!(!list.marked());
    }

    #[test]
    fn facets_are_reread_at_most_once_a_second() {
        let mut list = three_pages();
        assert!(!list.facets_due(5000), "nothing changed since the load");
        list.apply_event("workspace", &changed("p", "a0", "mark"));
        list.take_rereads();
        list.apply_reread("p/a0", &summary("p", "a0"));
        assert!(list.facets_due(5000));
        let ask = list.facets_ask();
        assert_eq!(ask.args["facets"], json!(true));
        assert_eq!(ask.args["limit"], json!(1));
        // More changes: due again only a second after the last read.
        list.apply_event("workspace", &changed("p", "a1", "trashed"));
        flush(&mut list);
        assert!(!list.facets_due(5100), "the last read is out");
        let version = list.facets_version();
        let mut answer = page(vec![], None, 4);
        answer["facets"]["status"] = json!([{"value": "draft", "count": 4}]);
        assert!(list.add_facets(ask.serial, &answer));
        assert_eq!(list.facets_version(), version + 1);
        assert_eq!(list.total(), 4);
        assert_eq!(
            list.facets().expect("facets")["status"][0]["count"],
            json!(4)
        );
        assert!(!list.facets_due(5999));
        assert_eq!(list.next_due(5500, 16), Some(6000));
        assert!(list.facets_due(6000));
        // A load brings its own facets: a read out meanwhile is dropped.
        let ask = list.facets_ask();
        let load = list.start(7000, None);
        assert!(!list.add_facets(ask.serial, &answer));
        land(&mut list, &load, &page(named("a", 0..2), None, 2));
        assert!(!list.facets_due(9000));
    }

    /// ARCH-025's backstop: an asset too large to list comes as a stub of its ids with
    /// `row_cut`: it is listed in its place by its id, with no status, picture or marks taken from
    /// what it lacks, and once committed is re-read whole through `asset.get`. An Inbox stub is
    /// shown by its `import_id` and stays (there is no read of one entry).
    #[test] // spec: ARCH-025
    fn a_stub_row_is_listed_by_its_ids_and_read_whole() {
        let mut list = AssetList::new(Source::All, json!({}), Value::Null);
        let ask = list.start(0, None);
        let stub = json!({"ref": format!("{WS}/p/big"), "project": "p", "asset_id": "big",
                          "row_cut": true});
        land(
            &mut list,
            &ask,
            &page(vec![summary("p", "a0"), stub], None, 2),
        );
        assert_eq!(ids(&list), ["a0", "big"]);
        let row = &list.rows()[1];
        assert!(row.row_cut && row.status.is_empty() && row.display_path.is_empty());
        assert_eq!(row.to_json()["row_cut"], true);
        assert_eq!(list.rows()[0].to_json()["row_cut"], false);
        assert_eq!(list.take_rereads(), ["p/big"]);
        assert_eq!(list.apply_reread("p/big", &summary("p", "big")), Some(1));
        assert!(!list.rows()[1].row_cut);
        assert_eq!(list.rows()[1].status, "draft");

        let mut inbox = AssetList::new(Source::Inbox, json!({}), Value::Null);
        let ask = inbox.start(0, None);
        let entries = json!({"entries": [{"import_id": "in_0123456789abcdef", "row_cut": true}],
                             "next_cursor": null});
        land(&mut inbox, &ask, &entries);
        let row = inbox.rows()[0].to_json();
        assert_eq!(row["row_cut"], true);
        assert_eq!(row["name"], "in_0123456789abcdef");
        assert_eq!(row["display_path"], "", "no copy to show");
        assert!(inbox.take_rereads().is_empty());
    }

    #[test]
    fn inbox_rows_map_to_the_same_roles() {
        let mut list = AssetList::new(Source::Inbox, json!({}), Value::Null);
        let ask = list.start(0, None);
        assert_eq!(ask.tool, "inbox.list");
        let sha = "b".repeat(64);
        let entries = json!({"entries": [
            {"import_id": "in_0123456789abcdef", "source": "comfyui_output", "name": "out_1.png",
             "original": "C:/x/out_1.png", "untrusted": true, "sha256": sha, "size": 1234,
             "detected_utc": "2026-12-01T00:00:00Z", "media_kind": "image",
             "metadata": {"prompt": "a cat", "seed": 7, "untrusted": true},
             "metadata_state": "read", "state": "kept", "state_utc": "2026-12-01T00:00:00Z",
             "kept_as": "lil://ws/p/a"},
            {"import_id": "in_fedcba9876543210", "source": "comfyui_output", "name": "big.mov",
             "original": "C:/x/big.mov", "untrusted": true, "sha256": null, "size": 2,
             "detected_utc": "2026-12-01T00:00:00Z", "media_kind": "video",
             "metadata_state": "none", "state": "new", "state_utc": "2026-12-01T00:00:00Z",
             "refused": "too_large"}],
            "next_cursor": null, "watch": {"state": "on"}});
        land(&mut list, &ask, &entries);
        assert_eq!(list.total(), 2);
        let kept = &list.rows()[0];
        assert_eq!(kept.r#ref, "in_0123456789abcdef");
        assert_eq!(kept.asset_id, "out_1.png");
        assert!(kept.untrusted);
        assert_eq!(kept.display_path, "inbox/in_0123456789abcdef/out_1.png");
        let fields = kept.to_json();
        assert_eq!(fields["name"], json!("out_1.png"));
        assert_eq!(fields["size"], json!(1234));
        assert_eq!(fields["inbox_state"], json!("kept"));
        assert_eq!(fields["kept_as"], json!("lil://ws/p/a"));
        assert_eq!(fields["refused"], json!(""));
        let meta: Value =
            serde_json::from_str(fields["metadata"].as_str().expect("text")).expect("json");
        assert_eq!(meta["prompt"], json!("a cat"));
        // No marks.
        for (role, empty) in [
            ("tags", json!([])),
            ("rating", json!(0)),
            ("label", json!("")),
            ("status", json!("")),
            ("project", json!("")),
            ("open_notes", json!(0)),
            ("deprecated", json!(false)),
        ] {
            assert_eq!(fields[role], empty, "{role}");
        }
        assert!(fields.get("thumb").is_none());
        assert_eq!(
            fields.as_object().expect("object").len(),
            ROLES.len() - 1,
            "every role but thumb"
        );
        // A refused entry has no copy: its icon, asking nothing.
        let refused = &list.rows()[1];
        assert_eq!(refused.to_json()["refused"], json!("too_large"));
        let tile = ThumbSize::Tier {
            tier: 256,
            scale_pct: 100,
        };
        let size = Some(tile);
        assert_eq!(
            refused.thumb(size, true),
            ThumbWant::Fixed(thumb_value("icon", "video"))
        );
        assert_eq!(
            kept.thumb(size, true),
            ThumbWant::Ask(ThumbKey {
                path: "inbox/in_0123456789abcdef/out_1.png".into(),
                size: tile,
            })
        );
        // Its events: inbox's reload, assets' aren't its rows.
        assert_eq!(
            list.apply_event("inbox", &json!({"kind": "dismissed", "import_id": "x"})),
            Action::Reload
        );
        assert_eq!(
            list.apply_event("inbox", &json!({"kind": "watching", "state": "on"})),
            Action::None
        );
        assert_eq!(
            list.apply_event("workspace", &changed("p", "a", "created")),
            Action::None
        );
        assert_eq!(list.apply_resync("inbox"), Action::Reload);
        assert!(!list.facets_due(10_000));
        assert_eq!(list.row_of("in_fedcba9876543210"), Some(1));
    }

    /// N-4: a refused entry has no copy, so no display path, even with a hash.
    #[test]
    fn a_refused_inbox_entry_has_no_display_path() {
        let entry = json!({"import_id": "in_0123456789abcdef", "name": "big.mov",
                           "sha256": "c".repeat(64), "size": 2, "media_kind": "video",
                           "state": "new", "refused": "too_large"});
        let row = Row::from_inbox(&entry).expect("row");
        assert_eq!(row.display_path, "");
        assert_eq!(
            row.thumb(
                Some(ThumbSize::Tier {
                    tier: 256,
                    scale_pct: 100
                }),
                true
            ),
            ThumbWant::Fixed(thumb_value("icon", "video"))
        );
    }

    /// M20: `asset_changed` isn't the Inbox's: not even `moved` reloads it.
    #[test]
    fn the_inbox_takes_no_asset_changed() {
        let mut list = AssetList::new(Source::Inbox, json!({}), Value::Null);
        let ask = list.start(0, None);
        land(
            &mut list,
            &ask,
            &json!({"entries": [], "next_cursor": null}),
        );
        for change in ["moved", "created", "status", "trashed"] {
            assert_eq!(
                list.apply_event("workspace", &changed("p", "a", change)),
                Action::None,
                "{change}"
            );
        }
        assert!(!list.reload_wanted());
    }

    #[test]
    fn thumbs_are_asked_only_in_the_visible_range_and_a_changed_file_is_forgotten() {
        let mut list = three_pages();
        let row = list.rows()[0].clone();
        let size = Some(ThumbSize::Tier {
            tier: 160,
            scale_pct: 150,
        });
        assert!(matches!(row.thumb(size, true), ThumbWant::Ask(_)));
        assert_eq!(
            row.thumb(size, false),
            ThumbWant::Fixed(thumb_value("pending", "image"))
        );
        assert_eq!(
            row.thumb(None, true),
            ThumbWant::Fixed(thumb_value("pending", "image"))
        );
        let mut bare = row.clone();
        bare.display_path.clear();
        bare.media_kind.clear();
        assert_eq!(
            bare.thumb(size, true),
            ThumbWant::Fixed(thumb_value("icon", "other"))
        );
        let paths: HashSet<String> = [list.rows()[1].display_path.clone()].into();
        assert_eq!(list.rows_showing(&paths, 0..100), [1]);
        assert!(list.rows_showing(&paths, 2..100).is_empty());
        // A re-read whose display file kept its path and changed its hash.
        list.apply_event("workspace", &changed("p", "a1", "manifest"));
        list.take_rereads();
        let mut asset = summary("p", "a1");
        asset["display"]["sha256"] = json!("f".repeat(64));
        list.apply_reread("p/a1", &asset);
        assert_eq!(list.take_forgets(), [row_path("a1")]);
        assert!(list.take_forgets().is_empty());
        // The same through a reload.
        let ask = list.start(5000, None);
        let mut changed_row = summary("p", "a0");
        changed_row["display"]["sha256"] = json!("e".repeat(64));
        land(&mut list, &ask, &page(vec![changed_row], None, 1));
        assert_eq!(list.take_forgets(), [row_path("a0")]);
    }

    fn row_path(id: &str) -> String {
        format!("projects/p/assets/{id}/x.png")
    }

    /// Round 4: a reload finds a display file changed in place as its pages come in, and forgets
    /// it at the swap; a load given up forgets nothing.
    #[test]
    fn a_hash_changed_in_the_first_of_two_pages_is_forgotten_at_the_swap() {
        let mut list = held(Source::Project("p".into()), 300);
        let mut first = named("r", 0..200);
        first[5]["display"]["sha256"] = json!("e".repeat(64));
        let ask = list.start(1000, None);
        assert!(!land(&mut list, &ask, &page(first.clone(), Some("c200"), 300)).reset);
        assert!(list.take_forgets().is_empty(), "not before the swap");
        let ask = list.load_more().expect("the second page");
        assert!(land(&mut list, &ask, &page(named("r", 200..300), None, 300)).reset);
        assert_eq!(list.take_forgets(), [row_path("r5")]);
        // A load given up for a newer one takes what it found with it.
        let mut again = named("r", 0..200);
        again[7]["display"]["sha256"] = json!("d".repeat(64));
        let ask = list.start(3000, None);
        land(&mut list, &ask, &page(again, Some("c200"), 300));
        let ask = list.start(5000, None);
        assert_eq!(list.take_dropped().map(|r| r.len()), Some(200));
        // As shown now: r5 with the hash its first swap brought.
        land(&mut list, &ask, &page(first, Some("c200"), 300));
        let ask = list.load_more().expect("the second page");
        assert!(land(&mut list, &ask, &page(named("r", 200..300), None, 300)).reset);
        assert!(
            list.take_forgets().is_empty(),
            "r7's change went with its load"
        );
    }

    /// Round 4: a whole list hands back its rows and those of a load under way.
    #[test]
    fn a_whole_list_hands_back_its_rows() {
        let mut list = held(Source::Project("p".into()), 300);
        let ask = list.start(1000, None);
        land(
            &mut list,
            &ask,
            &page(named("r", 0..200), Some("c200"), 300),
        );
        assert!(list.take_dropped().is_none(), "no load was given up");
        assert_eq!(list.into_retired().len(), 500);
    }

    #[test]
    fn a_failed_page_is_asked_again_by_retry() {
        let mut list = AssetList::new(Source::All, json!({}), Value::Null);
        let ask = list.start(0, None);
        assert_eq!(list.page_failed(ask.serial + 7), None);
        assert_eq!(list.page_failed(ask.serial), Some(true));
        assert!(list.loading());
        let again = list.retry().expect("the first page again");
        assert!(again.args.get("cursor").is_none());
        land(&mut list, &again, &page(named("a", 0..2), Some("c1"), 4));
        let more = list.ask_more().expect("page 2");
        assert_eq!(list.page_failed(more.serial), Some(false));
        assert!(!list.can_fetch_more(), "the retry asks it");
        let again = list.retry().expect("page 2 again");
        assert_eq!(again.args["cursor"], json!("c1"));
    }
}
