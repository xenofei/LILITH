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
//!   (`<project>/<asset_id>`; an Inbox row by its `import_id`), so one asset is one row whatever
//!   its `ref` (which names the approved version, and changes when one is sealed). `ref` finds a
//!   row too ([`AssetList::row_of`]). An Inbox row has `ref` = `import_id`, `asset_id` = the
//!   entry's name, `untrusted: true` and no marks.
//! - **Loads.** [`AssetList::start`] asks the first page; the rows held stay until it lands and
//!   replaces them ([`Change::reset`]). Later pages are appended (a row already listed is updated
//!   in place, never added twice). One page is out at a time; an answer to any other request (an
//!   older page, a page of a load that was superseded) is dropped. A reload keeps an **anchor**
//!   (the selection's `ref`): after the first page it asks the next ones until the anchor is
//!   listed, the last page is in, or it holds a page more than it held before.
//! - **Events** (P4c-R15), [`AssetList::apply_event`]: on `workspace`, `asset_changed` of a
//!   listed asset re-reads it through `asset.get`, in place, even when it no longer matches the
//!   filter (a tile never vanishes while you cull); `trashed` removes it; `moved` reloads
//!   whatever the project; `created` and `untrashed` reload when the source covers the project
//!   (a project source its own, every other asset source all); any other change to an asset
//!   that isn't listed is ignored. The shown collection's `collection` event, `rescan`,
//!   `git_resumed`, `default_changed` (P4c-R31) and a `snapshot` or `resync_required` of a topic
//!   followed ([`AssetList::apply_resync`]) reload. For the Inbox, `inbox`'s `new`, `kept` and
//!   `dismissed` reload (`inbox.list` has no read of one entry), and `asset_changed` and
//!   `collection` are not its rows.
//! - **Re-reads** are once a frame at most: [`AssetList::take_rereads`] hands out each asset
//!   queued since the last frame once, and an asset whose re-read is out is not asked twice; an
//!   event for it meanwhile asks once more after the answer. A re-read answer older than the row
//!   (by `updated`) is dropped. `asset.unknown` or `asset.trashed` removes the row
//!   ([`AssetList::reread_failed`]); any other failure leaves it as it is.
//! - **Events between a page request and its answer**: an asset named by an event while a page
//!   is out may be in that page in its state from before the event, so each such asset that the
//!   page lists is re-read once it lands (at most [`SINCE_ASK_MAX`] of them; past that, the list
//!   reloads instead).
//! - **Reloads** wanted by events happen at most once a second ([`RELOAD_MIN_MS`]): never while
//!   a load's first page is out (one more follows it), so a storm of events, a slow core or a
//!   `resync_required` loop gives at most one load a second and every load lands. While a reload
//!   is wanted, the page out (if it isn't a first page) is dropped and no page is appended, so an
//!   asset seen under its old name is never joined by its new one ([`AssetList::can_fetch_more`]).
//! - **Facets** come with each load's first page (`facets: true`); after a re-read or a removal
//!   they are read again ([`AssetList::facets_due`]) at most once a second ([`FACETS_MIN_MS`]),
//!   with `limit: 1`; that answer's `total` is taken too.
//! - **Thumbnails**: [`Row::thumb`] says what the `thumb` role holds for a size: a row with no
//!   display file (or an Inbox entry that was refused, so has no copy) shows its kind's icon and
//!   asks nothing; a row outside the visible range shows pending and asks nothing. A row whose
//!   display file keeps its path but changes its hash queues that path for
//!   [`AssetList::take_forgets`].
//!
//! Known limit: a page answer and an event reach the app on separate paths. A page computed after
//! an asset moved, landing before that asset's `moved` event, can list its new name beside the
//! old one until the event arrives (it then reloads); no answer carries the seq it stands for.

use std::collections::{HashMap, HashSet};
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
/// How many assets named by events while a page is out are re-read when it lands.
pub const SINCE_ASK_MAX: usize = 1024;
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
pub const ROLES: [&str; 28] = [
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
];
/// The index of `thumb` in [`ROLES`].
pub const THUMB_ROLE: usize = 19;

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

    /// Whether a new asset of `project` may belong to the source: a project source covers its
    /// own project, every other asset source every project, the Inbox none.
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
    /// `repair.kind`.
    pub repair_kind: String,
    pub tags: Vec<String>,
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
        })
    }

    /// An `inbox.list` entry; `None` without a string `import_id`.
    pub fn from_inbox(v: &Value) -> Option<Row> {
        let import_id = v.get("import_id")?.as_str()?.to_string();
        let name = text(v, "name");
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
            ..Row::default()
        })
    }

    /// The row's identity: `<project>/<asset_id>`, or an Inbox row's `import_id`.
    pub fn key(&self) -> String {
        if self.inbox.is_some() {
            self.r#ref.clone()
        } else {
            format!("{}/{}", self.project, self.asset_id)
        }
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

/// A thumbnail value that asks nothing, in `Thumbs.request`'s shape: `{state, url: "", px: 0,
/// mediaKind}`.
pub fn thumb_value(state: &str, media_kind: &str) -> Value {
    json!({"state": state, "url": "", "px": 0, "mediaKind": media_kind})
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
    /// The page replaces every row: wrap `commit` in a model reset.
    pub reset: bool,
    /// `commit` appends rows `first..=last`: wrap it in a row insert.
    pub insert: Option<(usize, usize)>,
    /// Rows already listed that the page updated in place, already applied.
    pub updated: Vec<usize>,
}

/// What an event asks of the model ([`AssetList::apply_event`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    None,
    /// The asset with this key is queued for a re-read in the next frame.
    Reread(String),
    /// Remove this row: wrap [`AssetList::remove`] in a row removal.
    Remove(usize),
    /// A reload is wanted ([`AssetList::reload_due`]).
    Reload,
}

/// The page out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Out {
    serial: u64,
    first: bool,
}

/// A page parsed and not yet applied.
#[derive(Debug)]
enum Staged {
    Reset(Vec<Row>),
    Append(Vec<Row>),
}

/// The anchor a load keeps listed (module docs, "Loads").
#[derive(Debug, Clone)]
struct Anchor {
    key: String,
    /// Stop once this many rows are listed.
    bound: usize,
}

/// One browser source's rows (module docs).
#[derive(Debug)]
pub struct AssetList {
    source: Source,
    filters: Value,
    sort: Value,
    rows: Vec<Row>,
    by_key: HashMap<String, usize>,
    by_ref: HashMap<String, usize>,
    serial: u64,
    out: Option<Out>,
    /// The page that failed, waiting for [`AssetList::retry`]: whether it was a first page.
    failed: Option<bool>,
    /// A load's first page isn't in yet.
    loading: bool,
    /// A first page has landed since the list was made.
    committed: bool,
    cursor: Option<String>,
    done: bool,
    staged: Option<Staged>,
    anchor: Option<Anchor>,
    reload_wanted: bool,
    last_load_ms: Option<u64>,
    total: u64,
    facets: Option<Value>,
    facets_dirty: bool,
    facets_out: Option<u64>,
    last_facets_ms: Option<u64>,
    /// Assets named by events while a page is out, and whether more came than it holds.
    since_ask: HashSet<String>,
    since_overflow: bool,
    /// Re-reads queued for the next frame, in order, and the set of them.
    rereads: Vec<String>,
    queued: HashSet<String>,
    /// Re-reads out, and whether an event asked once more meanwhile.
    rereads_out: HashMap<String, bool>,
    forgets: Vec<String>,
}

fn reload_ok(last: Option<u64>, now_ms: u64, min: u64) -> bool {
    last.is_none_or(|t| now_ms >= t.saturating_add(min))
}

/// The asset key a ref names, `lil://<ws>/<project>/<asset_id>[@version][#…]`.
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
            by_ref: HashMap::new(),
            serial: 0,
            out: None,
            failed: None,
            loading: false,
            committed: false,
            cursor: None,
            done: false,
            staged: None,
            anchor: None,
            reload_wanted: false,
            last_load_ms: None,
            total: 0,
            facets: None,
            facets_dirty: false,
            facets_out: None,
            last_facets_ms: None,
            since_ask: HashSet::new(),
            since_overflow: false,
            rereads: Vec::new(),
            queued: HashSet::new(),
            rereads_out: HashMap::new(),
            forgets: Vec::new(),
        }
    }

    pub fn source(&self) -> &Source {
        &self.source
    }

    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn row(&self, i: usize) -> Option<&Row> {
        self.rows.get(i)
    }

    /// The row whose `ref` is `r`.
    pub fn row_of(&self, r: &str) -> Option<usize> {
        self.by_ref.get(r).copied()
    }

    /// `assets.query`'s `total` (the Inbox: the rows listed).
    pub fn total(&self) -> u64 {
        self.total
    }

    /// The last facets read, with `tags_more` beside them; `None` before any (and for the Inbox).
    pub fn facets(&self) -> Option<&Value> {
        self.facets.as_ref()
    }

    /// A load's first page isn't in yet.
    pub fn loading(&self) -> bool {
        self.loading
    }

    /// A first page has landed.
    pub fn committed(&self) -> bool {
        self.committed
    }

    /// The serial of the page out, if one is.
    pub fn page_out(&self) -> Option<u64> {
        self.out.map(|o| o.serial)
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
            args.entry("deprecated").or_insert_with(|| json!("hide"));
            if self.sort.is_object() {
                args.insert("sort".into(), self.sort.clone());
            }
        }
        args.insert("limit".into(), json!(PAGE_LIMIT));
        if let Some(c) = cursor {
            args.insert("cursor".into(), json!(c));
        }
        let tool = if self.source == Source::Inbox {
            INBOX_TOOL
        } else {
            QUERY_TOOL
        };
        (tool.to_string(), Value::Object(args))
    }

    fn ask(&mut self, first: bool) -> Ask {
        self.serial += 1;
        self.out = Some(Out {
            serial: self.serial,
            first,
        });
        let cursor = if first { None } else { self.cursor.clone() };
        let (_, mut args) = self.page_request(cursor.as_deref());
        if first && self.source != Source::Inbox {
            args["facets"] = json!(true);
        }
        Ask {
            serial: self.serial,
            tool: if self.source == Source::Inbox {
                INBOX_TOOL
            } else {
                QUERY_TOOL
            },
            args,
        }
    }

    /// Starts a load at `now_ms`: its first page, which supersedes any page out. The rows held
    /// stay until it lands. `anchor` is the `ref` the load keeps listed (module docs).
    pub fn start(&mut self, now_ms: u64, anchor: Option<&str>) -> Ask {
        self.anchor = anchor.filter(|a| !a.is_empty()).and_then(|a| {
            let held = self.rows.len();
            let page = PAGE_LIMIT as usize;
            match self.by_ref.get(a) {
                Some(&i) => Some(Anchor {
                    key: self.rows[i].key(),
                    bound: held.max(i + 1) + page,
                }),
                None => {
                    let key = if self.source == Source::Inbox {
                        Some(a.to_string())
                    } else {
                        key_of_ref(a)
                    };
                    key.map(|key| Anchor {
                        key,
                        bound: held + page,
                    })
                }
            }
        });
        self.loading = true;
        self.failed = None;
        self.reload_wanted = false;
        self.last_load_ms = Some(now_ms);
        self.since_ask.clear();
        self.since_overflow = false;
        self.staged = None;
        // The load's first page brings the facets.
        self.facets_out = None;
        self.facets_dirty = false;
        self.last_facets_ms = Some(now_ms);
        self.ask(true)
    }

    /// Whether a reload wanted by events may start at `now_ms`: one is wanted, no load's first
    /// page is out, and the last load started at least [`RELOAD_MIN_MS`] ago. The caller then
    /// calls [`AssetList::start`].
    pub fn reload_due(&self, now_ms: u64) -> bool {
        self.reload_wanted && !self.loading && reload_ok(self.last_load_ms, now_ms, RELOAD_MIN_MS)
    }

    /// Whether a reload is wanted and not yet started.
    pub fn reload_wanted(&self) -> bool {
        self.reload_wanted
    }

    fn want_reload(&mut self) -> Action {
        self.reload_wanted = true;
        // A page of the old state is of no use now, and could join an asset's new name to its
        // old one (module docs, "Reloads").
        if self.out.is_some_and(|o| !o.first) {
            self.out = None;
        }
        Action::Reload
    }

    /// Whether the user may ask the next page now.
    pub fn can_fetch_more(&self) -> bool {
        self.committed
            && !self.loading
            && self.out.is_none()
            && self.failed.is_none()
            && !self.reload_wanted
            && !self.done
            && self.cursor.is_some()
    }

    /// The next page, if [`AssetList::can_fetch_more`].
    pub fn ask_more(&mut self) -> Option<Ask> {
        self.can_fetch_more().then(|| self.ask(false))
    }

    /// Whether the load still looks for its anchor: the caller then asks [`AssetList::ask_more`].
    pub fn wants_more(&self) -> bool {
        self.anchor.is_some() && self.can_fetch_more()
    }

    /// The page `serial` failed: `Some(first)` when it was the page out. It is asked again by
    /// [`AssetList::retry`].
    pub fn page_failed(&mut self, serial: u64) -> Option<bool> {
        let out = self.out.filter(|o| o.serial == serial)?;
        self.out = None;
        self.failed = Some(out.first);
        Some(out.first)
    }

    /// Asks again the page that failed.
    pub fn retry(&mut self) -> Option<Ask> {
        match self.failed.take()? {
            true => Some(self.ask(true)),
            false if !self.reload_wanted && !self.done && self.cursor.is_some() => {
                Some(self.ask(false))
            }
            false => None,
        }
    }

    /// The answer (`structured`) to page `serial`. An answer to anything but the page out changes
    /// nothing. Rows already listed are updated in place now; the rest waits for
    /// [`AssetList::commit`].
    pub fn add_page(&mut self, serial: u64, result: &Value) -> Change {
        let Some(out) = self.out.filter(|o| o.serial == serial) else {
            return Change::default();
        };
        self.out = None;
        self.failed = None;
        let inbox = self.source == Source::Inbox;
        let list = result
            .get(if inbox { "entries" } else { "assets" })
            .and_then(Value::as_array);
        let parsed: Vec<Row> = list
            .into_iter()
            .flatten()
            .filter_map(|v| {
                if inbox {
                    Row::from_inbox(v)
                } else {
                    Row::from_summary(v)
                }
            })
            .collect();
        self.cursor = result
            .get("next_cursor")
            .and_then(Value::as_str)
            .map(str::to_string);
        self.done = self.cursor.is_none();
        if !inbox {
            self.total = number(result, "total");
            if out.first {
                self.facets = result.get("facets").filter(|f| f.is_object()).map(|f| {
                    let mut f = f.clone();
                    f["tags_more"] = json!(flag(result, "tags_more"));
                    f
                });
            }
        }
        let mut seen = HashSet::new();
        if out.first {
            let rows: Vec<Row> = parsed
                .into_iter()
                .filter(|r| seen.insert(r.key()))
                .collect();
            self.loading = false;
            self.staged = Some(Staged::Reset(rows));
            return Change {
                reset: true,
                ..Change::default()
            };
        }
        let mut change = Change::default();
        let mut fresh = Vec::new();
        for row in parsed {
            let key = row.key();
            if !seen.insert(key.clone()) {
                continue;
            }
            match self.by_key.get(&key).copied() {
                Some(i) => {
                    if self.replace(i, row) {
                        change.updated.push(i);
                    }
                }
                None => fresh.push(row),
            }
        }
        if !fresh.is_empty() {
            let first = self.rows.len();
            change.insert = Some((first, first + fresh.len() - 1));
        }
        self.staged = Some(Staged::Append(fresh));
        change
    }

    /// Applies the page [`AssetList::add_page`] staged, then re-reads what events named while it
    /// was out and settles the anchor. Call it after every `add_page`.
    pub fn commit(&mut self) {
        match self.staged.take() {
            Some(Staged::Reset(rows)) => {
                let old: HashMap<&str, &str> = self
                    .rows
                    .iter()
                    .filter(|r| !r.display_sha256.is_empty())
                    .map(|r| (r.display_path.as_str(), r.display_sha256.as_str()))
                    .collect();
                for r in &rows {
                    if old
                        .get(r.display_path.as_str())
                        .is_some_and(|sha| !r.display_sha256.is_empty() && *sha != r.display_sha256)
                    {
                        self.forgets.push(r.display_path.clone());
                    }
                }
                self.rows = rows;
                self.reindex();
                self.committed = true;
                if self.source == Source::Inbox {
                    self.total = self.rows.len() as u64;
                }
            }
            Some(Staged::Append(rows)) => {
                for row in rows {
                    let at = self.rows.len();
                    self.by_key.insert(row.key(), at);
                    self.by_ref.insert(row.r#ref.clone(), at);
                    self.rows.push(row);
                }
                if self.source == Source::Inbox {
                    self.total = self.rows.len() as u64;
                }
            }
            None => {}
        }
        if self.out.is_none() {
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
        if let Some(anchor) = &self.anchor
            && (self.by_key.contains_key(&anchor.key)
                || self.done
                || self.rows.len() >= anchor.bound
                || self.reload_wanted)
        {
            self.anchor = None;
        }
    }

    fn reindex(&mut self) {
        self.by_key.clear();
        self.by_ref.clear();
        for (i, r) in self.rows.iter().enumerate() {
            self.by_key.insert(r.key(), i);
            self.by_ref.insert(r.r#ref.clone(), i);
        }
    }

    /// Puts `row` at `i` unless it is older than the row there; whether it did. A display file
    /// that keeps its path and changes its hash is queued for [`AssetList::take_forgets`].
    fn replace(&mut self, i: usize, row: Row) -> bool {
        let old = &self.rows[i];
        if !row.updated.is_empty() && !old.updated.is_empty() && row.updated < old.updated {
            return false;
        }
        if old.display_path == row.display_path
            && !old.display_sha256.is_empty()
            && !row.display_sha256.is_empty()
            && old.display_sha256 != row.display_sha256
        {
            self.forgets.push(row.display_path.clone());
        }
        if old.r#ref != row.r#ref {
            self.by_ref.remove(&old.r#ref);
            self.by_ref.insert(row.r#ref.clone(), i);
        }
        self.rows[i] = row;
        true
    }

    /// Removes row `i`; wrap it in a row removal.
    pub fn remove(&mut self, i: usize) {
        if i >= self.rows.len() {
            return;
        }
        self.rows.remove(i);
        self.reindex();
        self.total = self.total.saturating_sub(1);
        self.facets_dirty = true;
    }

    fn queue_reread(&mut self, key: String) -> Action {
        if let Some(again) = self.rereads_out.get_mut(&key) {
            *again = true;
        } else if self.queued.insert(key.clone()) {
            self.rereads.push(key.clone());
        }
        Action::Reread(key)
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
                    if self.out.is_some() {
                        if self.since_ask.len() < SINCE_ASK_MAX {
                            self.since_ask.insert(key.clone());
                        } else {
                            self.since_overflow = true;
                        }
                    }
                    let listed = self.by_key.get(&key).copied();
                    match change {
                        "trashed" => listed.map_or(Action::None, Action::Remove),
                        "moved" => self.want_reload(),
                        "created" | "untrashed" if self.source.covers(project) => {
                            self.want_reload()
                        }
                        _ => match listed {
                            Some(_) => self.queue_reread(key),
                            None => Action::None,
                        },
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

    /// A `snapshot` or `resync_required` of `topic`: a topic the source follows reloads.
    pub fn apply_resync(&mut self, topic: &str) -> Action {
        if self.source.topics().contains(&topic) {
            self.want_reload()
        } else {
            Action::None
        }
    }

    /// The assets to re-read this frame, each once (module docs, "Re-reads"); they count as out
    /// until [`AssetList::apply_reread`] or [`AssetList::reread_failed`].
    pub fn take_rereads(&mut self) -> Vec<String> {
        self.queued.clear();
        let keys: Vec<String> = std::mem::take(&mut self.rereads)
            .into_iter()
            .filter(|k| self.by_key.contains_key(k))
            .collect();
        for k in &keys {
            self.rereads_out.insert(k.clone(), false);
        }
        keys
    }

    /// Whether re-reads are queued for the next frame.
    pub fn has_rereads(&self) -> bool {
        !self.rereads.is_empty()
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
    /// isn't listed any more or the answer is older than it.
    pub fn apply_reread(&mut self, r: &str, asset: &Value) -> Option<usize> {
        self.reread_done(r);
        let row = Row::from_summary(asset)?;
        let i = *self.by_key.get(r)?;
        if row.key() != r || !self.replace(i, row) {
            return None;
        }
        self.facets_dirty = true;
        Some(i)
    }

    /// `asset.get` for the asset `r` failed with `error` (an `ErrorBody`): the row to remove for
    /// `asset.unknown` or `asset.trashed` (wrap [`AssetList::remove`] in a row removal).
    pub fn reread_failed(&mut self, r: &str, error: &Value) -> Option<usize> {
        let gone = matches!(
            error.get("code").and_then(Value::as_str),
            Some("asset.unknown" | "asset.trashed")
        );
        if gone {
            self.rereads_out.remove(r);
            return self.by_key.get(r).copied();
        }
        self.reread_done(r);
        None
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
            && !self.loading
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
        args["facets"] = json!(true);
        args["limit"] = json!(1);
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
            f["tags_more"] = json!(flag(result, "tags_more"));
            self.facets = Some(f);
        }
        self.total = number(result, "total");
        true
    }

    /// The facets' read failed: the next change reads them again.
    pub fn facets_failed(&mut self, serial: u64) {
        if self.facets_out == Some(serial) {
            self.facets_out = None;
        }
    }

    /// When something is next due after `now_ms`, if anything: a frame later for queued re-reads,
    /// the reload's and the facets' times.
    pub fn next_due(&self, now_ms: u64, frame_ms: u64) -> Option<u64> {
        let mut due: Option<u64> = None;
        let mut at = |t: u64| due = Some(due.map_or(t, |d| d.min(t)));
        if self.has_rereads() {
            at(now_ms + frame_ms);
        }
        if self.reload_wanted && !self.loading {
            at(self
                .last_load_ms
                .map_or(now_ms, |t| t + RELOAD_MIN_MS)
                .max(now_ms + frame_ms));
        }
        if self.source != Source::Inbox
            && self.facets_dirty
            && self.facets_out.is_none()
            && !self.loading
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
            assert_eq!(list.row_of(&format!("{WS}/p/b1")), None);
            assert_eq!(list.len(), 6);
        }
    }

    #[test]
    fn trashed_removes_a_listed_asset() {
        let mut list = three_pages();
        assert_eq!(
            list.apply_event("workspace", &changed("p", "b0", "trashed")),
            Action::Remove(2)
        );
        list.remove(2);
        assert_eq!(ids(&list), ["a0", "a1", "b1", "c0", "c1"]);
        assert_eq!(list.row_of(&format!("{WS}/p/c1")), Some(4));
        assert_eq!(
            list.apply_event("workspace", &changed("p", "zz", "trashed")),
            Action::None
        );
    }

    #[test]
    fn a_reread_that_answers_unknown_or_trashed_removes_the_row() {
        for code in ["asset.unknown", "asset.trashed"] {
            let mut list = three_pages();
            list.apply_event("workspace", &changed("p", "c0", "status"));
            assert_eq!(list.take_rereads(), ["p/c0"]);
            assert_eq!(
                list.reread_failed("p/c0", &json!({"code": code})),
                Some(4),
                "{code}"
            );
            list.remove(4);
            assert_eq!(list.len(), 5);
        }
        // Any other failure leaves the row, and asks nothing more.
        let mut list = three_pages();
        list.apply_event("workspace", &changed("p", "c0", "status"));
        list.take_rereads();
        assert_eq!(
            list.reread_failed("p/c0", &json!({"code": "store.io"})),
            None
        );
        assert!(!list.has_rereads());
        assert_eq!(list.len(), 6);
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
        assert_eq!(list.len(), 6, "the rows stay until the first page lands");
        // The rebuilt index lists one more asset before it.
        let mut first = named("a", 0..2);
        first.insert(0, summary("p", "a0new"));
        let change = land(&mut list, &ask, &page(first, Some("c1"), 7));
        assert!(change.reset);
        assert!(list.wants_more(), "b1 isn't listed yet");
        let ask = list.ask_more().expect("page 2");
        // Page 2 overlaps page 1 by one row: it isn't added twice.
        land(
            &mut list,
            &ask,
            &page(vec![summary("p", "a1"), summary("p", "b0")], Some("c2"), 7),
        );
        assert!(list.wants_more());
        let ask = list.ask_more().expect("page 3");
        land(
            &mut list,
            &ask,
            &page(vec![summary("p", "b1"), summary("p", "c0")], Some("c3"), 7),
        );
        assert!(!list.wants_more(), "the anchor is listed");
        assert_eq!(list.row_of(&format!("{WS}/p/b1")), Some(4));
        let keys: HashSet<String> = list.rows().iter().map(Row::key).collect();
        assert_eq!(keys.len(), list.len(), "one row an asset");
    }

    #[test]
    fn reload_keeps_the_anchor_ref() {
        let mut list = three_pages();
        // An anchor not listed any more stops at a page more than was held.
        let ask = list.start(0, Some(&format!("{WS}/p/gone")));
        land(&mut list, &ask, &page(named("a", 0..200), Some("k1"), 1000));
        assert!(list.wants_more());
        let ask = list.ask_more().expect("page 2");
        land(&mut list, &ask, &page(named("b", 0..200), Some("k2"), 1000));
        assert!(!list.wants_more(), "206 held: the bound is reached");
        // An anchor found on the first page asks nothing more.
        let ask = list.start(0, Some(&format!("{WS}/p/a1")));
        land(&mut list, &ask, &page(named("a", 0..200), Some("k1"), 1000));
        assert!(!list.wants_more());
        assert_eq!(list.row_of(&format!("{WS}/p/a1")), Some(1));
        // The anchor is found by its asset, whatever version its ref names now.
        let ask = list.start(0, Some(&format!("{WS}/p/b7@1.0.0")));
        land(&mut list, &ask, &page(named("a", 0..200), Some("k1"), 1000));
        assert!(list.wants_more());
        let ask = list.ask_more().expect("page 2");
        land(&mut list, &ask, &page(named("b", 0..10), Some("k2"), 1000));
        assert!(!list.wants_more());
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
        assert_eq!(
            list.reread_failed("p/b1", &json!({"code": "asset.trashed"})),
            Some(3)
        );
        // The same during a reload's first page.
        let reload = list.start(5000, None);
        list.apply_event("workspace", &changed("p", "a0", "mark"));
        land(&mut list, &reload, &page(named("a", 0..2), None, 2));
        assert_eq!(list.take_rereads(), ["p/a0"]);
    }

    #[test]
    fn a_moved_asset_never_shows_twice() {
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
        assert!(!list.wants_more(), "the last page is in");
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
        list.remove(1);
        assert!(!list.facets_due(5100), "the last read is out");
        let mut answer = page(vec![], None, 4);
        answer["facets"]["status"] = json!([{"value": "draft", "count": 4}]);
        assert!(list.add_facets(ask.serial, &answer));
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
