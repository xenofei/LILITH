//! One asset's full detail for the Inspector and Review (APP-145, APP-161, APP-163, APP-165;
//! Appendix H "`asset.get`", Appendix J "Notes in the manifest", "Review" and "Notes in Review
//! and the Inspector"), Qt-free: everything the bridge's `AssetDetail` shows, built once per read
//! from an `asset.get` result (or the `asset:` topic's snapshot, which is the same value).
//!
//! - **[`Detail::from_value`]** (or [`Detail::from_get`], which copies) reads the result: the
//!   header ([`Detail::summary`]: the summary's fields, `external`, `human_edits`, `trust` and
//!   `open_notes`), the versions, the runs, the stored notes, the status log, the inputs, the
//!   dependents and the file states. A result `{"error": body}` (a snapshot's error, or a failed
//!   call wrapped so) is gone for `asset.unknown`, `ref.redirect_broken` (reason unknown) and
//!   `asset.trashed` ([`GoneReason`]), and a failed read otherwise ([`Detail::failed`]), which the bridge shows without dropping what it
//!   holds. Anything else that isn't an object with a non-empty string `asset_id` (an array,
//!   null, a string, `{}`) is a failed read with `core.bug`. The runs are read once, each run's
//!   files indexed once and its `qa` names once, so a read is linear in its size.
//! - **Rounds and takes** (P4c-R24): every run in the manifest is numbered by `created`, oldest
//!   first (a run without `created` counts as oldest, manifest order breaking ties), as round 1,
//!   2, ...; its takes are `lil_schema::takes::takes_of`'s. A trashed run keeps its number but
//!   has no take rows: its files are gone. A take's `qa` is the run's entry for its primary
//!   file: the exact name first, else the first entry whose name matches without regard to case.
//! - **Notes** (P4c-R4): [`Detail::notes_for`] lists the notes shown on a target. On a version
//!   V: the notes placed on V, and the notes placed on an earlier version W that are open, or
//!   resolved with `resolved.in_version` at or after V, marked `from_version: W`; each with its
//!   `file`, `""` for its version's display file (the first `selected` name) and otherwise the
//!   file's path in its version's folder. `{version: V}` is the list: every note shown on V.
//!   `{version: V, file: F}` is the notes whose pin belongs on V's file F: for V's display file
//!   (named, or `""`), V's own display-file notes and the carried display-file notes, by role;
//!   for another F, V's own notes on F. A carried note on another file names its own version's
//!   file, so it is pinned on no file of V (Appendix J, "A later version"). On a candidate
//!   file: that run's notes on that file. File names compare without regard to case (full
//!   Unicode lowercasing, as the core's takes do). `counted` and `untrusted` are the core's;
//!   when it gives none (a core before region notes), a note counts when it is on a version or
//!   on a file of an open run, and is untrusted when its `by.kind` isn't `owner`. A `region`
//!   outside the picture (Appendix J: numbers from 0 to 1, `x + w ≤ 1` and `y + h ≤ 1`, within
//!   [`REGION_SLACK`]) is dropped: the note stays, on the whole file.
//! - **Rows** ([`Rows`]): each of the seven lists as its role values, with a key per row, so a
//!   re-read that changes one row is told as that row ([`diff`]); a changed key set is a reset.
//! - **Events** ([`event_effect`]): `trashed` makes the asset gone; `moved` makes it gone when it
//!   moved away from this name (`from` is this asset, `to` another); every other event re-reads.
//!
//! The bridge reads [`AssetName`] for the topic and the calls' arguments.

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use lil_schema::display::{media_kind_of, renderable};
use lil_schema::takes::{Take, file_takes, grouped, takes_of};
use lil_schema::{CandidateFile, CandidateRun, Manifest, SCHEME, Version, is_asset_id, is_slug};
use serde_json::{Map, Value, json};

use crate::thumbs::{ThumbKey, ThumbSize};

/// The read.
pub const GET_TOOL: &str = "asset.get";
/// A sealed version's detail, read on demand.
pub const GET_VERSION_TOOL: &str = "asset.get_version";
/// The status log's newest entries the timeline shows (the core keeps 50).
pub const TIMELINE_MAX: usize = 50;
/// How long a new `ref` waits before it is followed, so moving through the grid costs one read.
pub const REF_WAIT_MS: u64 = 100;
/// One frame: events re-read at most this often.
pub const FRAME_MS: u64 = 16;

/// `versions`' roles, newest version first.
pub const VERSION_ROLES: [&str; 8] = [
    "version",
    "ref",
    "date",
    "signed_off_by",
    "restored_from",
    "legacy",
    "cloud_only",
    "display_path",
];
/// `takes`' roles, by round, then take. `display_path` is the workspace-relative path of the
/// picture the take shows ([`TakeRow::thumb_path`]); reading it asks for no thumbnail. `source`,
/// `pass` and `profile` say how the take was made ([`MadeBy`]).
pub const TAKE_ROLES: [&str; 14] = [
    "run_id",
    "round",
    "open",
    "take",
    "file",
    "media_kind",
    "flag",
    "rating",
    "thumb",
    "qa",
    "display_path",
    "source",
    "pass",
    "profile",
];
/// The index of `thumb` in [`TAKE_ROLES`]: its value comes from the thumbnail client.
pub const TAKE_THUMB_ROLE: usize = 8;
/// `notes`' roles (and the keys of `notesFor`'s maps): a [`ShownNote`].
pub const NOTE_ROLES: [&str; 12] = [
    "id",
    "text",
    "state",
    "by_kind",
    "untrusted",
    "counted",
    "region",
    "from_version",
    "file",
    "version",
    "run_id",
    "utc",
];
/// `timeline`'s roles, newest first.
pub const TIMELINE_ROLES: [&str; 4] = ["from", "to", "by", "utc"];
/// `uses`' roles. `resolved_ref` is `<project>/<asset_id>` where the input resolves now (through
/// renames), or `""` when it doesn't resolve to an asset (a library or style input, one that
/// doesn't resolve, an Inbox item or an outside file).
pub const USE_ROLES: [&str; 4] = ["ref", "role", "state", "resolved_ref"];
/// `usedBy`'s roles.
pub const USED_BY_ROLES: [&str; 2] = ["ref", "kind"];
/// `files`' roles.
pub const FILE_ROLES: [&str; 2] = ["path", "state"];

/// The keys of `asset.get`'s result that are lists of their own, not the header's.
const DETAIL_KEYS: [&str; 11] = [
    "versions",
    "next_versions",
    "proposed_bump",
    "candidate_runs",
    "status_log",
    "files",
    "uses",
    "used_by",
    "notes",
    "notes_seq",
    "error",
];

/// The asset an `AssetDetail` shows, from its `ref`: `lil://<workspace>/<project>/<asset_id>`,
/// with or without `@<version>` and `#...` (a tile's ref names its approved version).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetName {
    pub ws: String,
    pub project: String,
    pub asset_id: String,
}

impl AssetName {
    /// `None` for anything else.
    pub fn parse(r: &str) -> Option<AssetName> {
        let rest = r.strip_prefix(SCHEME)?;
        let rest = rest.split('#').next().unwrap_or_default();
        let rest = rest.split('@').next().unwrap_or_default();
        let mut parts = rest.split('/');
        let (Some(ws), Some(project), Some(asset_id), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return None;
        };
        (!ws.is_empty() && is_slug(project) && is_asset_id(asset_id)).then(|| AssetName {
            ws: ws.to_string(),
            project: project.to_string(),
            asset_id: asset_id.to_string(),
        })
    }

    /// `asset:lil://<workspace>/<project>/<asset_id>`.
    pub fn topic(&self) -> String {
        format!(
            "asset:{SCHEME}{}/{}/{}",
            self.ws, self.project, self.asset_id
        )
    }

    /// `<project>/<asset_id>`, as `moved` events and redirects name an asset.
    pub fn name(&self) -> String {
        format!("{}/{}", self.project, self.asset_id)
    }

    /// `asset.get`'s arguments.
    pub fn get_args(&self) -> Value {
        json!({"project": self.project, "asset_id": self.asset_id})
    }

    /// `asset.get_version`'s arguments.
    pub fn version_args(&self, version: &str) -> Value {
        json!({"project": self.project, "asset_id": self.asset_id, "version": version})
    }
}

/// Why an asset is gone (Review Focus 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GoneReason {
    Trashed,
    Moved,
    Unknown,
}

impl GoneReason {
    /// `goneReason`'s value.
    pub fn as_str(self) -> &'static str {
        match self {
            GoneReason::Trashed => "trashed",
            GoneReason::Moved => "moved",
            GoneReason::Unknown => "unknown",
        }
    }
}

/// What an event on the asset's topic does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EventEffect {
    /// Read `asset.get` again (at most once a frame).
    Reread,
    /// The asset is gone; nothing is read.
    Gone(GoneReason),
}

/// What the event `data` on `name`'s topic does (module docs).
pub fn event_effect(data: &Value, name: &AssetName) -> EventEffect {
    match data.get("kind").and_then(Value::as_str) {
        Some("trashed") => EventEffect::Gone(GoneReason::Trashed),
        Some("moved") => {
            let own = name.name();
            let from = data.get("from").and_then(Value::as_str);
            let to = data.get("to").and_then(Value::as_str);
            if from == Some(own.as_str()) && to != Some(own.as_str()) {
                EventEffect::Gone(GoneReason::Moved)
            } else {
                EventEffect::Reread
            }
        }
        _ => EventEffect::Reread,
    }
}

/// How far past 1 a region's `x + w` or `y + h` may come from floating-point rounding alone
/// (`0.7 + 0.3` and the like); anything further is outside the picture.
pub const REGION_SLACK: f64 = 1e-9;

/// A note's region (Appendix J): numbers from 0 to 1, with `x + w ≤ 1` and `y + h ≤ 1`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Region {
    Point { x: f64, y: f64 },
    Rect { x: f64, y: f64, w: f64, h: f64 },
}

impl Region {
    /// `{kind: "point", x, y}` or `{kind: "rect", x, y, w, h}` inside the picture, as Appendix
    /// J bounds it: each number finite and from 0 to 1 (both included, so a zero size is one),
    /// with `x + w ≤ 1` and `y + h ≤ 1` (to within [`REGION_SLACK`], for the sum's rounding).
    /// `None` for anything else, which makes the note a whole-file note.
    pub fn parse(v: &Value) -> Option<Region> {
        let n = |k: &str| {
            v.get(k)
                .and_then(Value::as_f64)
                .filter(|x| x.is_finite() && (0.0..=1.0).contains(x))
        };
        match v.get("kind").and_then(Value::as_str)? {
            "point" => Some(Region::Point {
                x: n("x")?,
                y: n("y")?,
            }),
            "rect" => {
                let (x, y, w, h) = (n("x")?, n("y")?, n("w")?, n("h")?);
                (x + w <= 1.0 + REGION_SLACK && y + h <= 1.0 + REGION_SLACK)
                    .then_some(Region::Rect { x, y, w, h })
            }
            _ => None,
        }
    }

    /// The wire form.
    pub fn to_json(self) -> Value {
        match self {
            Region::Point { x, y } => json!({"kind": "point", "x": x, "y": y}),
            Region::Rect { x, y, w, h } => json!({"kind": "rect", "x": x, "y": y, "w": w, "h": h}),
        }
    }
}

/// What a note is on (Appendix J): a sealed version (its display file, or `file`, a path in the
/// version folder) or a candidate file (`file`, its path in the run folder).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Version {
        version: Version,
        file: Option<String>,
    },
    File {
        run_id: String,
        file: String,
    },
}

impl Target {
    /// `{version, file?}` or `{run_id, file}`; `None` for anything else, a `file` that isn't
    /// text among them (as the core reads a stored target: it names no file, and is never the
    /// whole version).
    pub fn parse(v: &Value) -> Option<Target> {
        let file = match v.get("file") {
            None => None,
            Some(Value::String(file)) => Some(file.clone()),
            Some(_) => return None,
        };
        if let Some(version) = v.get("version").and_then(Value::as_str) {
            return Some(Target::Version {
                version: version.parse().ok()?,
                file,
            });
        }
        let run_id = v.get("run_id").and_then(Value::as_str)?;
        Some(Target::File {
            run_id: run_id.to_string(),
            file: file?,
        })
    }
}

/// A stored note, as `asset.get` lists it.
#[derive(Debug, Clone, PartialEq)]
struct StoredNote {
    id: String,
    target: Target,
    region: Option<Region>,
    text: String,
    state: String,
    by_kind: String,
    utc: String,
    in_version: Option<Version>,
    counted: bool,
    untrusted: bool,
}

impl StoredNote {
    fn resolved(&self) -> bool {
        self.state == "resolved"
    }

    /// The note as shown, `from_version` set when it is carried to a later version.
    fn shown(&self, from_version: Option<&Version>) -> ShownNote {
        let (version, run_id, file) = match &self.target {
            Target::Version { version, file } => (Some(version.to_string()), None, file.clone()),
            Target::File { run_id, file } => (None, Some(run_id.clone()), Some(file.clone())),
        };
        ShownNote {
            id: self.id.clone(),
            text: self.text.clone(),
            state: self.state.clone(),
            by_kind: self.by_kind.clone(),
            untrusted: self.untrusted,
            counted: self.counted,
            region: self.region,
            from_version: from_version.map(ToString::to_string),
            file,
            version,
            run_id,
            utc: self.utc.clone(),
        }
    }
}

/// A note as a view shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct ShownNote {
    pub id: String,
    pub text: String,
    /// `open` or `resolved`.
    pub state: String,
    /// The note's `by.kind` (`owner`, `claude_code`, `tether`, `director`, `cli`, `core` or
    /// another id).
    pub by_kind: String,
    pub untrusted: bool,
    pub counted: bool,
    /// `None`: a whole-file note.
    pub region: Option<Region>,
    /// The version the note was placed on, when it is shown on a later one (carried forward).
    pub from_version: Option<String>,
    /// The target's file: a path in the version folder (none for a version's display file) or
    /// in the run folder.
    pub file: Option<String>,
    /// The note's own target: its version, or its run.
    pub version: Option<String>,
    pub run_id: Option<String>,
    pub utc: String,
}

impl ShownNote {
    /// The note's role values, in [`NOTE_ROLES`]' order; a missing text is `""`, a whole-file
    /// note's `region` is null.
    pub fn values(&self) -> Vec<Value> {
        let text = |s: &Option<String>| Value::from(s.clone().unwrap_or_default());
        vec![
            Value::from(self.id.as_str()),
            Value::from(self.text.as_str()),
            Value::from(self.state.as_str()),
            Value::from(self.by_kind.as_str()),
            Value::from(self.untrusted),
            Value::from(self.counted),
            self.region.map_or(Value::Null, Region::to_json),
            text(&self.from_version),
            text(&self.file),
            text(&self.version),
            text(&self.run_id),
            Value::from(self.utc.as_str()),
        ]
    }

    /// The note as a map with [`NOTE_ROLES`]' keys.
    pub fn to_json(&self) -> Value {
        Value::Object(
            NOTE_ROLES
                .iter()
                .map(|k| (*k).to_string())
                .zip(self.values())
                .collect(),
        )
    }
}

/// One round: a run, numbered by `created` (P4c-R24).
#[derive(Debug, Clone, PartialEq)]
pub struct Round {
    /// 1-based.
    pub n: u32,
    pub run_id: String,
    /// `open` (or no status) and not trashed.
    pub open: bool,
    /// The run's folder was moved to the trash (`trashed_utc`).
    pub trashed: bool,
    pub created: Option<String>,
    pub takes: Vec<Take>,
}

/// What a take row's `thumb` holds.
#[derive(Debug, Clone, PartialEq)]
pub enum ThumbWant {
    /// Ask the thumbnail client for this key (`thumb_client::want_variant`).
    Ask(ThumbKey),
    /// A value that asks nothing.
    Fixed(Value),
}

/// The workspace-relative path of an asset's file: `projects/<project>/assets/<asset_id>/<path>`,
/// `asset_relative` with `/` separators and no leading `./` (the exports' source file is formed
/// by this rule too, `exports::source_path`).
pub fn workspace_path(project: &str, asset_id: &str, asset_relative: &str) -> String {
    let path = asset_relative.replace('\\', "/");
    let path = path.trim_start_matches("./");
    format!("projects/{project}/assets/{asset_id}/{path}")
}

/// A thumbnail value that asks nothing, in `Thumbs.request`'s shape
/// ([`crate::thumbs::thumb_map`]).
pub fn thumb_value(state: &str, media_kind: &str) -> Value {
    crate::thumbs::thumb_map(state, "", 0, media_kind, None, false)
}

/// How a run was made, as its recipe says: the tool, the pass (`draft`, `finish`) and the model
/// profile's id, each `""` when the recipe doesn't say it as text. Nothing else of a recipe leaves
/// this module: it holds the prompt.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MadeBy {
    pub source: String,
    pub pass: String,
    pub profile: String,
}

impl MadeBy {
    fn new(recipe: Option<&Value>) -> MadeBy {
        let text = |at: &str| {
            recipe
                .and_then(|r| r.pointer(at))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        MadeBy {
            source: text("/source"),
            pass: text("/pass"),
            profile: text("/profile/id"),
        }
    }
}

/// One take, as the `takes` model shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct TakeRow {
    pub run_id: String,
    pub round: u32,
    pub open: bool,
    pub take: u32,
    /// The primary file's path in the run folder (a note's `{run_id, file}` names it so).
    pub file: String,
    /// The primary file's media kind.
    pub media_kind: String,
    /// `pick`, `reject` or `""`.
    pub flag: String,
    pub rating: u8,
    /// The run's `qa[<primary name>]`, `{}` when there is none (P4c-R25).
    pub qa: Value,
    /// The workspace-relative path the thumbnail is of: the primary, or its take's `preview`
    /// file when the primary has no renderer; `""` when there is no file.
    pub thumb_path: String,
    /// That file's recorded hash.
    pub thumb_sha256: Option<String>,
    /// How its run was made.
    pub made_by: MadeBy,
}

impl TakeRow {
    /// The role values, in [`TAKE_ROLES`]' order. At `thumb` it holds the thumbnail's path, so
    /// a re-read that changes only which file shows is told as a changed row; the role's value
    /// is the thumbnail client's ([`TakeRow::thumb`]).
    pub fn values(&self) -> Vec<Value> {
        vec![
            Value::from(self.run_id.as_str()),
            Value::from(self.round),
            Value::from(self.open),
            Value::from(self.take),
            Value::from(self.file.as_str()),
            Value::from(self.media_kind.as_str()),
            Value::from(self.flag.as_str()),
            Value::from(self.rating),
            Value::from(self.thumb_path.as_str()),
            self.qa.clone(),
            Value::from(self.thumb_path.as_str()),
            Value::from(self.made_by.source.as_str()),
            Value::from(self.made_by.pass.as_str()),
            Value::from(self.made_by.profile.as_str()),
        ]
    }

    /// The `thumb` of this row at `size`, when it is in view (`in_range`): rows out of view ask
    /// for nothing and show pending.
    pub fn thumb(&self, size: Option<ThumbSize>, in_range: bool) -> ThumbWant {
        if self.thumb_path.is_empty() {
            return ThumbWant::Fixed(thumb_value("icon", &self.media_kind));
        }
        match size {
            Some(size) if in_range => ThumbWant::Ask(ThumbKey {
                path: self.thumb_path.clone(),
                size,
            }),
            _ => ThumbWant::Fixed(thumb_value(
                "pending",
                media_kind_of(&self.thumb_path).as_str(),
            )),
        }
    }
}

/// The thumbnail paths whose file changed in place between two reads (same path, another
/// recorded hash): the bridge forgets them in the thumbnail client.
pub fn changed_thumbs(old: &[TakeRow], new: &[TakeRow]) -> Vec<String> {
    // The first old row of each path, as a scan would find it.
    let mut before: HashMap<PathKey, Option<&String>> = HashMap::with_capacity(old.len());
    for o in old {
        before
            .entry(PathKey(&o.thumb_path))
            .or_insert(o.thumb_sha256.as_ref());
    }
    let mut seen: HashSet<PathKey> = HashSet::with_capacity(new.len());
    let mut paths: Vec<String> = Vec::new();
    for n in new {
        let (Some(sha), false) = (&n.thumb_sha256, n.thumb_path.is_empty()) else {
            continue;
        };
        let was = before.get(&PathKey(&n.thumb_path)).copied().flatten();
        if was.is_some_and(|b| b != sha) && seen.insert(PathKey(&n.thumb_path)) {
            paths.push(n.thumb_path.clone());
        }
    }
    paths
}

/// A thumbnail path as a map or set key. Hashing or comparing one is counted under test, so
/// `take_rows_does_linear_work` can see that [`changed_thumbs`] does linear work.
#[derive(Clone, Copy)]
struct PathKey<'a>(&'a str);

impl PartialEq for PathKey<'_> {
    fn eq(&self, other: &Self) -> bool {
        #[cfg(test)]
        PATH_KEYS.with(|n| n.set(n.get() + 1));
        self.0 == other.0
    }
}

impl Eq for PathKey<'_> {}

impl std::hash::Hash for PathKey<'_> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        #[cfg(test)]
        PATH_KEYS.with(|n| n.set(n.get() + 1));
        self.0.hash(state);
    }
}

#[cfg(test)]
thread_local! {
    static PATH_KEYS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A list's rows: each row's role values, and its key (what a row is, for [`diff`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Rows {
    pub values: Vec<Vec<Value>>,
    pub keys: Vec<String>,
}

/// How a list changed between two reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowsChange {
    Same,
    /// The rows at these indices changed in place.
    Rows(Vec<usize>),
    /// Rows came, went or moved.
    Reset,
}

/// How `new` differs from `old`.
pub fn diff(old: &Rows, new: &Rows) -> RowsChange {
    if old.keys != new.keys {
        return RowsChange::Reset;
    }
    let changed: Vec<usize> = (0..new.values.len())
        .filter(|&i| old.values.get(i) != new.values.get(i))
        .collect();
    if changed.is_empty() {
        RowsChange::Same
    } else {
        RowsChange::Rows(changed)
    }
}

fn rows(items: impl IntoIterator<Item = (String, Vec<Value>)>) -> Rows {
    let (keys, values) = items.into_iter().unzip();
    Rows { values, keys }
}

/// A string field, `""` when it isn't one.
fn text(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// Equal without regard to case, by full Unicode lowercasing.
fn same_name(a: &str, b: &str) -> bool {
    a == b || lowered(a) == lowered(b)
}

/// A name lowercased for a comparison without regard to case: every such comparison in this
/// module goes through here, so a test can count them (`take_rows_does_linear_work`).
fn lowered(name: &str) -> String {
    #[cfg(test)]
    LOWERED.with(|n| n.set(n.get() + 1));
    name.to_lowercase()
}

#[cfg(test)]
thread_local! {
    static LOWERED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A run's `qa` map, looked up by a file name: the exact name, else the first name that is the
/// same without regard to case (P4c-R25). Built once per read, so each take's lookup is one or
/// two map lookups, whatever the map's size.
#[derive(Debug, Clone, Default, PartialEq)]
struct QaIndex {
    entries: Map<String, Value>,
    /// Each lowercased name, to the first name in `entries` that lowercases to it.
    lower: HashMap<String, String>,
}

impl QaIndex {
    fn new(qa: Option<&Value>) -> QaIndex {
        let entries = qa.and_then(Value::as_object).cloned().unwrap_or_default();
        let mut lower = HashMap::new();
        for name in entries.keys() {
            lower.entry(lowered(name)).or_insert_with(|| name.clone());
        }
        QaIndex { entries, lower }
    }

    /// The entry for `name` when it is a map, else `{}`.
    fn get(&self, name: &str) -> Value {
        self.entries
            .get(name)
            .or_else(|| {
                self.lower
                    .get(&lowered(name))
                    .and_then(|k| self.entries.get(k))
            })
            .filter(|v| v.is_object())
            .cloned()
            .unwrap_or_else(|| json!({}))
    }
}

fn bare(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// A run file's path in the run folder: the asset-relative path without the run folder.
fn in_run_folder(run: &CandidateRun, path: &str) -> String {
    let path = path.replace('\\', "/");
    let folders = [
        run.path.clone().unwrap_or_default(),
        format!("candidates/{}", run.run_id),
    ];
    for folder in folders {
        let folder = folder.trim_end_matches('/');
        if folder.is_empty() {
            continue;
        }
        if let Some(rest) = path.strip_prefix(folder).and_then(|r| r.strip_prefix('/')) {
            return rest.to_string();
        }
    }
    bare(&path).to_string()
}

/// One asset's detail (module docs).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Detail {
    project: String,
    asset_id: String,
    summary: Map<String, Value>,
    versions: Vec<Value>,
    next_versions: Value,
    proposed_bump: String,
    runs: Vec<CandidateRun>,
    /// Each run's `qa`, by run id.
    qa: HashMap<String, QaIndex>,
    /// How each run was made, by run id.
    made_by: HashMap<String, MadeBy>,
    /// Each run's `signed_off.auto_pick` as written, with the version it signed and the run's
    /// id, in the manifest's order (a run without a string `run_id` gives none).
    auto_picks: Vec<(String, String, Value)>,
    notes: Vec<StoredNote>,
    status_log: Vec<Value>,
    uses: Vec<Value>,
    used_by: Vec<Value>,
    files: Vec<Value>,
    gone: Option<GoneReason>,
    failed: Option<Value>,
}

impl Detail {
    /// Reads an `asset.get` result, a snapshot of the asset's topic, or `{"error": body}`
    /// (module docs).
    pub fn from_get(result: &Value) -> Detail {
        Detail::from_value(result.clone())
    }

    /// [`Detail::from_get`] of a result the caller owns (the bridge's parsed answer): its
    /// lists are moved, not copied.
    pub fn from_value(result: Value) -> Detail {
        if let Some(error) = result.get("error").filter(|e| e.is_object()) {
            return match error.get("code").and_then(Value::as_str) {
                // A name whose redirect chain ends nowhere is gone too.
                Some("asset.unknown" | "ref.redirect_broken") => {
                    Detail::gone_as(GoneReason::Unknown)
                }
                Some("asset.trashed") => Detail::gone_as(GoneReason::Trashed),
                _ => Detail {
                    failed: Some(error.clone()),
                    ..Detail::default()
                },
            };
        }
        // Anything but an asset's detail (not a map, or a map with no `asset_id`) is a read
        // that failed, never a panic: it came over the wire.
        let has_asset = |o: &Map<String, Value>| {
            o.get("asset_id")
                .and_then(Value::as_str)
                .is_some_and(|a| !a.is_empty())
        };
        let mut obj = match result {
            Value::Object(o) if has_asset(&o) => o,
            _ => {
                return Detail {
                    failed: Some(
                        json!({"code": "core.bug", "message": "asset.get answered with no asset"}),
                    ),
                    ..Detail::default()
                };
            }
        };
        let mut take_list = |key: &str| match obj.remove(key) {
            Some(Value::Array(items)) => items,
            _ => Vec::new(),
        };
        let raw_runs = take_list("candidate_runs");
        let versions = take_list("versions");
        let status_log = take_list("status_log");
        let uses = take_list("uses");
        let used_by = take_list("used_by");
        let files = take_list("files");
        let raw_notes = take_list("notes");
        let next_versions = obj.remove("next_versions").unwrap_or(Value::Null);
        let proposed_bump = match obj.remove("proposed_bump") {
            Some(Value::String(b)) => b,
            _ => String::new(),
        };
        // What is left is the header.
        let mut summary = obj;
        for key in DETAIL_KEYS {
            summary.remove(key);
        }
        let field = |k: &str| {
            summary
                .get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let (project, asset_id) = (field("project"), field("asset_id"));
        let mut qa = HashMap::new();
        let mut made_by = HashMap::new();
        let mut auto_picks = Vec::new();
        for raw in &raw_runs {
            if let Some(id) = raw.get("run_id").and_then(Value::as_str) {
                qa.entry(id.to_string())
                    .or_insert_with(|| QaIndex::new(raw.get("qa")));
                made_by
                    .entry(id.to_string())
                    .or_insert_with(|| MadeBy::new(raw.get("recipe")));
            }
            let signed = raw.get("signed_off");
            let version = signed
                .and_then(|s| s.get("version"))
                .and_then(Value::as_str);
            let pick = signed.and_then(|s| s.get("auto_pick"));
            let run_id = raw.get("run_id").and_then(Value::as_str);
            if let (Some(version), Some(run_id), Some(pick)) = (version, run_id, pick) {
                auto_picks.push((version.to_string(), run_id.to_string(), pick.clone()));
            }
        }
        let runs = read_runs(&project, &asset_id, raw_runs);
        let mut detail = Detail {
            project,
            asset_id,
            versions,
            next_versions,
            proposed_bump,
            notes: Vec::new(),
            status_log,
            uses,
            used_by,
            files,
            runs,
            qa,
            made_by,
            auto_picks,
            summary: Map::new(),
            gone: None,
            failed: None,
        };
        detail.notes = raw_notes
            .iter()
            .filter_map(|n| detail.read_note(n))
            .collect();
        if !summary.contains_key("open_notes") {
            let open = detail
                .notes
                .iter()
                .filter(|n| n.state == "open" && n.counted)
                .count();
            summary.insert("open_notes".into(), Value::from(open));
        }
        detail.summary = summary;
        detail
    }

    /// An asset that is gone: nothing but the reason.
    pub fn gone_as(reason: GoneReason) -> Detail {
        Detail {
            gone: Some(reason),
            ..Detail::default()
        }
    }

    /// Why the asset is gone, if it is.
    pub fn gone(&self) -> Option<GoneReason> {
        self.gone
    }

    /// The error body of a read that failed for another reason than the asset being gone.
    pub fn failed(&self) -> Option<&Value> {
        self.failed.as_ref()
    }

    /// The header: the summary's fields (`ref`, `project`, `asset_id`, `type`, `status`,
    /// `version`, `approved_version`, `updated`, `needs_repair`, `tags`, `rating`, `label`,
    /// `runs_waiting`, `working_doc`, `display`, `last_change`, `repair`, and `open_notes`,
    /// counted here when the core gives none), with `external`, `human_edits` and `trust` as the
    /// manifest has them.
    pub fn summary(&self) -> Value {
        Value::Object(self.summary.clone())
    }

    /// `{major, minor, patch}`: the version each bump would give.
    pub fn next_versions(&self) -> Value {
        self.next_versions.clone()
    }

    /// `minor` or `patch`.
    pub fn proposed_bump(&self) -> &str {
        &self.proposed_bump
    }

    /// The approved version's automatic pick (CORE-052): its run's `signed_off.auto_pick`, as
    /// written, with `version` and the run's `run_id`; null when that version wasn't picked
    /// automatically.
    pub fn auto_pick(&self) -> Value {
        let Some(approved) = self.summary.get("approved_version").and_then(Value::as_str) else {
            return Value::Null;
        };
        let pick = self
            .auto_picks
            .iter()
            .find(|(v, _, p)| v == approved && p.is_object())
            .map(|(_, run, p)| (run.clone(), p.clone()));
        match pick {
            Some((run, Value::Object(mut m))) => {
                m.insert("version".into(), Value::from(approved));
                m.insert("run_id".into(), Value::from(run));
                Value::Object(m)
            }
            _ => Value::Null,
        }
    }

    /// The runs as rounds, by round number (P4c-R24).
    pub fn rounds(&self) -> Vec<Round> {
        self.round_order()
            .into_iter()
            .zip(1u32..)
            .map(|(i, n)| {
                let run = &self.runs[i];
                Round {
                    n,
                    run_id: run.run_id.clone(),
                    open: run.is_open(),
                    trashed: run.trashed_utc.is_some(),
                    created: run.created.clone(),
                    takes: takes_of(run),
                }
            })
            .collect()
    }

    /// The runs' indices in round order (P4c-R24).
    fn round_order(&self) -> Vec<usize> {
        let mut order: Vec<usize> = (0..self.runs.len()).collect();
        // Stable: runs with the same `created` (or none) keep the manifest's order. `created`
        // compares as text: the core writes one fixed form, `YYYY-MM-DDTHH:MM:SSZ`
        // (`lil_schema::time::rfc3339`), which sorts as text in time order; `lil_schema::time`
        // has no parser, so a hand-written fraction or offset sorts by its text.
        order.sort_by(|&a, &b| {
            let (a, b) = (&self.runs[a].created, &self.runs[b].created);
            match (a, b) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Less,
                (Some(_), None) => Ordering::Greater,
                (Some(a), Some(b)) => a.cmp(b),
            }
        });
        order
    }

    /// Every take of every run that isn't trashed, by round, then take: one pass over the
    /// runs, each run's files indexed once.
    pub fn take_rows(&self) -> Vec<TakeRow> {
        let no_qa = QaIndex::default();
        let mut out = Vec::new();
        for (i, n) in self.round_order().into_iter().zip(1u32..) {
            let run = &self.runs[i];
            if run.trashed_utc.is_some() {
                continue;
            }
            let open = run.is_open();
            let qa = self.qa.get(&run.run_id).unwrap_or(&no_qa);
            let made_by = self.made_by.get(&run.run_id).cloned().unwrap_or_default();
            // Each take's files by name, for its preview (two subfolders may hold one name: the
            // first wins). The primary is the one the grouping chose, by its index.
            let mut files: HashMap<(u32, &str), &CandidateFile> = HashMap::new();
            for (f, take) in run.files.iter().zip(file_takes(run)) {
                if let Some(take) = take {
                    files.entry((take, bare(&f.path))).or_insert(f);
                }
            }
            for (take, p) in grouped(&run.files).0 {
                let file_of = |name: &str| files.get(&(take.n, name)).copied();
                let primary = run.files.get(p);
                let shown = match &take.preview {
                    Some(preview) if !renderable(&take.primary) => file_of(preview).or(primary),
                    _ => primary,
                };
                out.push(TakeRow {
                    run_id: run.run_id.clone(),
                    round: n,
                    open,
                    take: take.n,
                    file: primary
                        .map_or_else(|| take.primary.clone(), |f| in_run_folder(run, &f.path)),
                    media_kind: media_kind_of(&take.primary).as_str().to_string(),
                    flag: take
                        .flag
                        .map(|f| f.as_str().to_string())
                        .unwrap_or_default(),
                    rating: take.rating,
                    qa: qa.get(&take.primary),
                    thumb_path: shown.map_or_else(String::new, |f| self.workspace_path(&f.path)),
                    thumb_sha256: shown.and_then(|f| f.sha256.clone()),
                    made_by: made_by.clone(),
                });
            }
        }
        out
    }

    /// [`workspace_path`] of this asset.
    fn workspace_path(&self, asset_relative: &str) -> String {
        workspace_path(&self.project, &self.asset_id, asset_relative)
    }

    /// The run signed off as `version`.
    fn sealing_run(&self, version: &Version) -> Option<&CandidateRun> {
        self.runs
            .iter()
            .find(|r| r.signed_off.as_ref().is_some_and(|s| &s.version == version))
    }

    /// The name of `version`'s display file: the first `selected` name of the run that sealed it.
    fn display_name(&self, version: &Version) -> Option<String> {
        self.sealing_run(version)?
            .selected
            .first()
            .map(|n| bare(n).to_string())
    }

    /// The versions, newest first.
    pub fn version_rows(&self) -> Rows {
        rows(self.versions.iter().rev().map(|v| {
            let version = text(v, "version");
            let parsed = version.parse::<Version>().ok();
            let run = parsed.as_ref().and_then(|p| self.sealing_run(p));
            let signed = run.and_then(|r| r.signed_off.as_ref());
            let display_path = parsed
                .as_ref()
                .and_then(|p| self.version_display_path(p))
                .unwrap_or_default();
            let values = vec![
                Value::from(version.as_str()),
                Value::from(text(v, "ref")),
                Value::from(signed.map(|s| s.date.clone()).unwrap_or_default()),
                Value::from(signed.map(|s| s.by.clone()).unwrap_or_default()),
                Value::from(
                    run.and_then(|r| r.restored_from)
                        .map(|r| r.to_string())
                        .unwrap_or_default(),
                ),
                Value::from(v.get("legacy").and_then(Value::as_bool).unwrap_or(false)),
                Value::from(
                    v.get("cloud_only")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                ),
                Value::from(display_path),
            ];
            (version, values)
        }))
    }

    /// The workspace-relative path of the picture a version shows: its display file, or the
    /// take's `preview` file when that has no renderer.
    fn version_display_path(&self, version: &Version) -> Option<String> {
        let run = self.sealing_run(version)?;
        let name = self.display_name(version)?;
        let shown = if renderable(&name) {
            name
        } else {
            takes_of(run)
                .into_iter()
                .find(|t| same_name(&t.primary, &name))
                .and_then(|t| t.preview)
                .unwrap_or(name)
        };
        Some(self.workspace_path(&format!("v{version}/{shown}")))
    }

    /// The take rows as [`Rows`], keyed by run and take.
    pub fn take_rows_of(takes: &[TakeRow]) -> Rows {
        rows(
            takes
                .iter()
                .map(|t| (format!("{}#{}", t.run_id, t.take), t.values())),
        )
    }

    /// Every stored note on its own target, in the manifest's order.
    pub fn note_rows(&self) -> Rows {
        rows(
            self.notes
                .iter()
                .map(|n| (n.id.clone(), n.shown(None).values())),
        )
    }

    /// The status log's newest [`TIMELINE_MAX`] entries, newest first.
    pub fn timeline_rows(&self) -> Rows {
        let skip = self.status_log.len().saturating_sub(TIMELINE_MAX);
        rows(self.status_log.iter().skip(skip).rev().map(|e| {
            let values: Vec<Value> = TIMELINE_ROLES
                .iter()
                .map(|k| Value::from(text(e, k)))
                .collect();
            (values.iter().map(Value::to_string).collect(), values)
        }))
    }

    /// The inputs: `broken` when one doesn't resolve, `stale` when it is the input that made
    /// the asset stale (the newest status-log entry to `stale` names it), else `ok`; and where
    /// it resolves now, `<project>/<asset_id>` from `resolved` (`""` without both).
    pub fn use_rows(&self) -> Rows {
        let stale_by = (self.summary.get("status").and_then(Value::as_str) == Some("stale"))
            .then(|| {
                self.status_log
                    .iter()
                    .rev()
                    .find(|e| e.get("to").and_then(Value::as_str) == Some("stale"))
            })
            .flatten()
            .and_then(|e| e.get("reason"))
            .filter(|r| r.get("code").and_then(Value::as_str) == Some("input_changed"))
            .and_then(|r| r.get("ref"))
            .and_then(Value::as_str);
        rows(self.uses.iter().map(|u| {
            let r = text(u, "ref");
            let broken = u.get("error").is_some_and(|e| !e.is_null())
                || u.pointer("/resolved/sha256_ok") == Some(&Value::Bool(false));
            let state = if broken {
                "broken"
            } else if stale_by == Some(r.as_str()) {
                "stale"
            } else {
                "ok"
            };
            let resolved_ref = u
                .get("resolved")
                .filter(|v| v.is_object())
                .map(|v| (text(v, "project"), text(v, "asset_id")))
                .filter(|(p, a)| !p.is_empty() && !a.is_empty())
                .map(|(p, a)| format!("{p}/{a}"))
                .unwrap_or_default();
            let values = vec![
                Value::from(r.as_str()),
                Value::from(text(u, "role")),
                Value::from(state),
                Value::from(resolved_ref),
            ];
            (r, values)
        }))
    }

    /// The assets that use this one.
    pub fn used_by_rows(&self) -> Rows {
        rows(self.used_by.iter().map(|u| {
            let r = text(u, "ref");
            let values = vec![Value::from(r.as_str()), Value::from(text(u, "kind"))];
            (r, values)
        }))
    }

    /// The asset's files and their states (paths relative to the asset folder).
    pub fn file_rows(&self) -> Rows {
        rows(self.files.iter().map(|f| {
            let path = text(f, "path");
            let values = vec![Value::from(path.as_str()), Value::from(text(f, "state"))];
            (path, values)
        }))
    }

    /// A stored note from `asset.get`'s `notes`; `None` without an id or a target.
    fn read_note(&self, n: &Value) -> Option<StoredNote> {
        let id = n.get("id").and_then(Value::as_str)?.to_string();
        // A version target's file that names the version's display file is the version itself,
        // as the core stores it: `file` none.
        let target = match Target::parse(n.get("target")?)? {
            Target::Version { version, file } => Target::Version {
                file: self.version_file(&version, file.as_deref()),
                version,
            },
            file => file,
        };
        let by_kind = n
            .pointer("/by/kind")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let counted = n
            .get("counted")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| match &target {
                Target::Version { .. } => true,
                // A note on a run counts while the run is open ([`CandidateRun::is_open`]).
                Target::File { run_id, .. } => {
                    self.runs.iter().any(|r| &r.run_id == run_id && r.is_open())
                }
            });
        let untrusted = n
            .get("untrusted")
            .and_then(Value::as_bool)
            .unwrap_or(by_kind != "owner");
        Some(StoredNote {
            id,
            region: n.get("region").and_then(Region::parse),
            text: text(n, "text"),
            state: text(n, "state"),
            utc: text(n, "utc"),
            in_version: n
                .pointer("/resolved/in_version")
                .and_then(Value::as_str)
                .and_then(|v| v.parse().ok()),
            target,
            by_kind,
            counted,
            untrusted,
        })
    }

    /// A version target's file: none when it names the version's display file.
    fn version_file(&self, version: &Version, file: Option<&str>) -> Option<String> {
        let file = file?;
        match self.display_name(version) {
            Some(display) if same_name(&display, file) => None,
            _ => Some(file.to_string()),
        }
    }

    /// The notes shown on `target` (module docs; P4c-R4), in the manifest's order.
    ///
    /// - `{version: V}`: every note shown on V, on any of its files: the notes placed on V and
    ///   those carried forward from an earlier version (`from_version` set), each with its
    ///   `file` (none for its version's display file).
    /// - `{version: V, file: F}`: the notes whose pin belongs on V's file F (Appendix J, "A
    ///   later version"). F naming V's display file, or `""`: V's own display-file notes and
    ///   the carried display-file notes, by role, whatever the earlier version's display file
    ///   was called. Any other F: V's own notes on F (without regard to case). A carried note
    ///   on another file names its own version's file, so it is pinned on no file of V.
    /// - `{run_id, file}`: that run's notes on that file.
    pub fn notes_for(&self, target: &Target) -> Vec<ShownNote> {
        match target {
            Target::Version { version, file } => {
                // `None`: every file (the list); `Some(None)`: the display file, named or "";
                // `Some(Some(f))`: the other file f.
                let wanted = file.as_deref().map(|f| {
                    if f.is_empty() {
                        None
                    } else {
                        self.version_file(version, Some(f))
                    }
                });
                self.notes
                    .iter()
                    .filter_map(|n| {
                        let Target::Version {
                            version: placed,
                            file: on,
                        } = &n.target
                        else {
                            return None;
                        };
                        let carried = match placed.cmp(version) {
                            Ordering::Equal => false,
                            Ordering::Less
                                if !n.resolved() || n.in_version.is_some_and(|i| i >= *version) =>
                            {
                                true
                            }
                            _ => return None,
                        };
                        // A display-file note is pinned on the display file of every version
                        // it is shown on (by role); a note on another file names its own
                        // version's file, so it is pinned there alone.
                        let pinned_here = match (&wanted, on) {
                            (None, _) | (Some(None), None) => true,
                            (Some(Some(a)), Some(b)) => !carried && same_name(a, b),
                            _ => false,
                        };
                        pinned_here.then(|| n.shown(carried.then_some(placed)))
                    })
                    .collect()
            }
            Target::File { run_id, file } => self
                .notes
                .iter()
                .filter(|n| match &n.target {
                    Target::File { run_id: r, file: f } => r == run_id && same_name(f, file),
                    Target::Version { .. } => false,
                })
                .map(|n| n.shown(None))
                .collect(),
        }
    }

    /// The open notes that count, each with its target.
    pub fn open_counted_notes(&self) -> Vec<(Target, ShownNote)> {
        self.notes
            .iter()
            .filter(|n| n.state == "open" && n.counted)
            .map(|n| (n.target.clone(), n.shown(None)))
            .collect()
    }
}

/// The runs' typed read, through the manifest reader the core uses: one read of a manifest
/// that holds only them (no text round trip).
fn read_runs(project: &str, asset_id: &str, raw: Vec<Value>) -> Vec<CandidateRun> {
    let mut manifest = Manifest::new(project, asset_id, "", "");
    manifest.set("candidate_runs", Value::Array(raw));
    manifest.view().candidate_runs
}

#[cfg(test)]
mod tests {
    use super::*;

    const WS: &str = "0123456789abcdef";
    const SHA_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const SHA_B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    fn name() -> AssetName {
        AssetName::parse(&format!("lil://{WS}/sketchbook/img_dock@1.0.0")).unwrap()
    }

    /// An `asset.get` result as `pipeline::detail::AssetDetail` serialises it (the summary
    /// flattened, the manifest's lists as written), with `over` merged in.
    fn get(over: Value) -> Value {
        let mut v = json!({
            "ref": format!("lil://{WS}/sketchbook/img_dock@1.1.0"),
            "project": "sketchbook", "asset_id": "img_dock", "type": "image",
            "status": "approved", "version": "1.1.0", "approved_version": "1.1.0",
            "updated": "2026-12-01T10:00:00Z", "needs_repair": false, "tags": ["dock"],
            "rating": 3, "label": null, "runs_waiting": 1, "working_doc": false,
            "display": {"path": "projects/sketchbook/assets/img_dock/v1.1.0/b.png",
                        "sha256": SHA_B, "media_kind": "image"},
            "last_change": {"to": "approved", "by": "user", "utc": "2026-12-01T10:00:00Z"},
            "repair": null,
            "versions": [
                {"version": "1.0.0", "ref": format!("lil://{WS}/sketchbook/img_dock@1.0.0#sha256={SHA_A}"),
                 "legacy": false},
                {"version": "1.1.0", "ref": format!("lil://{WS}/sketchbook/img_dock@1.1.0#sha256={SHA_B}"),
                 "legacy": false}
            ],
            "next_versions": {"major": "2.0.0", "minor": "1.2.0", "patch": "1.1.1"},
            "proposed_bump": "minor",
            "human_edits": [], "external": [],
            "status_log": [
                {"from": "planned", "to": "draft", "by": "core", "utc": "2026-11-01T09:00:00Z"},
                {"from": "draft", "to": "approved", "by": "user", "utc": "2026-11-01T09:05:00Z"}
            ],
            "trust": {},
            "files": [{"path": "v1.0.0/a.png", "state": "ok"},
                      {"path": "v1.1.0/b.png", "state": "cloud_only"}],
            "uses": [{"ref": "sketchbook/img_sea@1.0.0", "role": "reference", "resolved": null,
                      "error": {"code": "asset.trashed", "message": "in the trash"}},
                     {"ref": "style@3", "role": "style", "resolved": null}],
            "used_by": [{"ref": "sketchbook/img_port", "kind": "input"}]
        });
        v["candidate_runs"] = runs();
        if let (Value::Object(base), Value::Object(over)) = (&mut v, over) {
            base.extend(over);
        }
        v
    }

    /// The manifest's runs: 1.0.0's (no `take` fields), 1.2.0's open one (with them), 1.1.0's
    /// (picked automatically, a restore), listed out of `created` order.
    fn runs() -> Value {
        json!([
                {"run_id": "r_20261101_0900", "path": "candidates/r_20261101_0900/",
                 "status": "selected", "created": "2026-11-01T09:00:00Z", "target_version": "1.0.0",
                 "files": [{"path": "candidates/r_20261101_0900/a.png", "role": "candidate",
                            "sha256": SHA_A}],
                 "selected": ["a.png"],
                 "signed_off": {"by": "user", "date": "2026-11-01", "version": "1.0.0"}},
                {"run_id": "r_20261201_0900", "path": "candidates/r_20261201_0900/",
                 "status": "open", "created": "2026-12-01T09:00:00Z", "target_version": "1.2.0",
                 "files": [
                     {"path": "candidates/r_20261201_0900/x.exr", "role": "candidate", "take": 1,
                      "primary": true, "flag": "pick", "rating": 4, "sha256": SHA_A},
                     {"path": "candidates/r_20261201_0900/x_prev.png", "role": "preview", "take": 1,
                      "from": "x.exr", "sha256": SHA_B},
                     {"path": "candidates/r_20261201_0900/y.png", "role": "candidate", "take": 2,
                      "primary": true, "sha256": SHA_B}
                 ],
                 "qa": {"y.png": {"size": "pass", "vision_score": 0.8}},
                 "selected": null, "signed_off": null},
                {"run_id": "r_20261115_0900", "path": "candidates/r_20261115_0900/",
                 "status": "selected", "created": "2026-11-15T09:00:00Z", "target_version": "1.1.0",
                 "files": [{"path": "candidates/r_20261115_0900/b.png", "role": "candidate",
                            "sha256": SHA_B}],
                 "selected": ["b.png"], "restored_from": "1.0.0",
                 "signed_off": {"by": "auto", "date": "2026-11-15", "version": "1.1.0",
                                "auto_pick": {"picked": "b.png", "reason": "lowest_seed",
                                              "candidates": [{"file": "b.png", "gates": {}}]}}}
        ])
    }

    fn note(id: &str, target: Value, state: &str, extra: Value) -> Value {
        let mut n = json!({"id": id, "target": target, "text": format!("note {id}"),
                           "state": state, "by": {"kind": "owner"}, "utc": "2026-12-01T00:00:00Z"});
        if let (Value::Object(n), Value::Object(extra)) = (&mut n, extra) {
            n.extend(extra);
        }
        n
    }

    fn version(v: &str) -> Target {
        Target::Version {
            version: v.parse().unwrap(),
            file: None,
        }
    }

    #[test] // spec: APP-161, CORE-023
    fn takes_with_and_without_take_fields() {
        let d = Detail::from_get(&get(json!({})));
        let takes = d.take_rows();
        // The legacy run (no `take`): one take per candidate file.
        let legacy: Vec<&TakeRow> = takes
            .iter()
            .filter(|t| t.run_id == "r_20261101_0900")
            .collect();
        assert_eq!(legacy.len(), 1);
        assert_eq!(legacy[0].take, 1);
        assert_eq!(legacy[0].file, "a.png");
        assert_eq!(
            legacy[0].thumb_path,
            "projects/sketchbook/assets/img_dock/candidates/r_20261101_0900/a.png"
        );
        assert!(!legacy[0].open);
        // The run with `take` fields: two takes, each by its primary; take 1's primary has no
        // renderer, so its thumbnail is its preview's.
        let open: Vec<&TakeRow> = takes
            .iter()
            .filter(|t| t.run_id == "r_20261201_0900")
            .collect();
        assert_eq!(open.len(), 2);
        let one = open[0];
        assert_eq!(
            (one.take, one.file.as_str(), one.media_kind.as_str()),
            (1, "x.exr", "image")
        );
        assert_eq!((one.flag.as_str(), one.rating, one.open), ("pick", 4, true));
        assert_eq!(
            one.thumb_path,
            "projects/sketchbook/assets/img_dock/candidates/r_20261201_0900/x_prev.png"
        );
        assert_eq!(one.thumb_sha256.as_deref(), Some(SHA_B));
        assert_eq!(one.qa, json!({}));
        let two = open[1];
        assert_eq!(
            (two.take, two.file.as_str(), two.flag.as_str()),
            (2, "y.png", "")
        );
        assert_eq!(two.qa, json!({"size": "pass", "vision_score": 0.8}));
        // The row's values, in the roles' order; at `thumb`, the path the client is asked for.
        let values = two.values();
        assert_eq!(values.len(), TAKE_ROLES.len());
        assert_eq!(values[TAKE_THUMB_ROLE], json!(two.thumb_path));
        assert_eq!(values[0], json!("r_20261201_0900"));
        // Out of view or before a size is named, nothing is asked for.
        let size = ThumbSize::Tier {
            tier: 256,
            scale_pct: 100,
        };
        assert_eq!(
            two.thumb(Some(size), false),
            ThumbWant::Fixed(thumb_value("pending", "image"))
        );
        assert_eq!(
            two.thumb(None, true),
            ThumbWant::Fixed(thumb_value("pending", "image"))
        );
        assert_eq!(
            two.thumb(Some(size), true),
            ThumbWant::Ask(ThumbKey {
                path: two.thumb_path.clone(),
                size
            })
        );
    }

    #[test] // spec: APP-038, APP-161
    fn a_takes_display_path_is_the_picture_it_shows() {
        let d = Detail::from_get(&get(json!({})));
        let takes = d.take_rows();
        let open: Vec<&TakeRow> = takes
            .iter()
            .filter(|t| t.run_id == "r_20261201_0900")
            .collect();
        let at = TAKE_ROLES
            .iter()
            .position(|r| *r == "display_path")
            .expect("a display_path role");
        assert_eq!(at, 10, "the role keeps its number");
        // Take 1's primary (x.exr) has no renderer: its preview is the picture.
        assert_eq!(
            open[0].values()[at],
            json!("projects/sketchbook/assets/img_dock/candidates/r_20261201_0900/x_prev.png")
        );
        // Take 2 has no preview: its primary is.
        assert_eq!(
            open[1].values()[at],
            json!("projects/sketchbook/assets/img_dock/candidates/r_20261201_0900/y.png")
        );
        assert_eq!(open[1].values().len(), TAKE_ROLES.len());
        // The other roles keep their numbers.
        assert_eq!(
            TAKE_ROLES[..10],
            [
                "run_id",
                "round",
                "open",
                "take",
                "file",
                "media_kind",
                "flag",
                "rating",
                "thumb",
                "qa"
            ]
        );
        assert_eq!(TAKE_ROLES[TAKE_THUMB_ROLE], "thumb");
    }

    #[test] // spec: APP-161
    fn a_take_says_how_it_was_made_and_never_the_prompt() {
        let mut result = get(json!({}));
        let at = result["candidate_runs"]
            .as_array()
            .expect("the runs")
            .iter()
            .position(|r| r["run_id"] == "r_20261201_0900")
            .expect("the open run");
        let mut made = |recipe: Value| {
            result["candidate_runs"][at]["recipe"] = recipe;
            let takes = Detail::from_get(&result).take_rows();
            let rows: Vec<Vec<Value>> = takes
                .iter()
                .filter(|t| t.run_id == "r_20261201_0900")
                .map(TakeRow::values)
                .collect();
            assert_eq!(rows.len(), 2);
            assert_eq!(rows[0][11..], rows[1][11..], "one recipe for the run");
            assert!(
                !Value::from(rows.concat())
                    .to_string()
                    .contains("a red cube"),
                "the prompt stays out of the rows"
            );
            rows[0][11..].to_vec()
        };
        assert_eq!(TAKE_ROLES[11..], ["source", "pass", "profile"]);
        assert_eq!(
            made(json!({
                "source": "image.generate", "pass": "draft", "prompt": "a red cube on a table",
                "profile": {"id": "anima", "hash": "00"}
            })),
            [json!("image.generate"), json!("draft"), json!("anima")]
        );
        assert_eq!(
            made(json!({
                "source": "image.finish", "pass": "finish", "prompt": "a red cube on a table",
                "profile": {"id": "anima", "hash": "00"}
            })),
            [json!("image.finish"), json!("finish"), json!("anima")]
        );
        // An imported run, and recipes that aren't as they should be: nothing is said.
        for recipe in [
            Value::Null,
            json!("a red cube"),
            json!({"source": ["a red cube"], "pass": 1, "profile": "a red cube"}),
        ] {
            assert_eq!(made(recipe), [json!(""), json!(""), json!("")]);
        }
    }

    #[test] // spec: APP-161, APP-163
    fn rounds_are_numbered_by_created_oldest_first() {
        // The manifest lists 11-01, 12-01, 11-15; a trashed run keeps its number.
        let mut result = get(json!({}));
        result["candidate_runs"][0]["trashed_utc"] = json!("2026-12-02T00:00:00Z");
        result["candidate_runs"][0]["status"] = json!("rejected");
        let d = Detail::from_get(&result);
        let rounds: Vec<(u32, String, bool, bool)> = d
            .rounds()
            .into_iter()
            .map(|r| (r.n, r.run_id, r.open, r.trashed))
            .collect();
        assert_eq!(
            rounds,
            [
                (1, "r_20261101_0900".to_string(), false, true),
                (2, "r_20261115_0900".to_string(), false, false),
                (3, "r_20261201_0900".to_string(), true, false),
            ]
        );
        // Take rows are by round, the trashed run's left out; a round keeps its number.
        let takes: Vec<(u32, u32)> = d.take_rows().iter().map(|t| (t.round, t.take)).collect();
        assert_eq!(takes, [(2, 1), (3, 1), (3, 2)]);
        // A run without `created` counts as the oldest.
        let mut result = get(json!({}));
        result["candidate_runs"][1]
            .as_object_mut()
            .unwrap()
            .remove("created");
        let first = Detail::from_get(&result).rounds()[0].run_id.clone();
        assert_eq!(first, "r_20261201_0900");
    }

    #[test] // spec: CORE-180, APP-165
    fn notes_carry_forward_until_resolved() {
        let versions: Vec<Value> = ["1.0.0", "1.1.0", "1.2.0", "1.3.0"]
            .iter()
            .map(|v| json!({"version": v, "ref": format!("lil://{WS}/sketchbook/img_dock@{v}"), "legacy": true}))
            .collect();
        let open = note("n_00000001", json!({"version": "1.0.0"}), "open", json!({}));
        let d = Detail::from_get(&get(json!({"versions": versions, "notes": [open]})));
        let shown = |d: &Detail, v: &str| -> Vec<(String, Option<String>)> {
            d.notes_for(&version(v))
                .into_iter()
                .map(|n| (n.state, n.from_version))
                .collect()
        };
        assert_eq!(shown(&d, "1.0.0"), [("open".to_string(), None)]);
        for later in ["1.1.0", "1.2.0", "1.3.0"] {
            assert_eq!(
                shown(&d, later),
                [("open".to_string(), Some("1.0.0".to_string()))],
                "{later}"
            );
        }
        // Resolved in 1.2.0: shown there resolved, and not on 1.3.0.
        let resolved = note(
            "n_00000001",
            json!({"version": "1.0.0"}),
            "resolved",
            json!({"resolved": {"by": {"kind": "owner"}, "utc": "2026-12-02T00:00:00Z",
                                "in_version": "1.2.0"}}),
        );
        let d = Detail::from_get(&get(json!({"notes": [resolved]})));
        assert_eq!(shown(&d, "1.0.0"), [("resolved".to_string(), None)]);
        let carried = [("resolved".to_string(), Some("1.0.0".to_string()))];
        assert_eq!(shown(&d, "1.1.0"), carried);
        assert_eq!(shown(&d, "1.2.0"), carried);
        assert!(shown(&d, "1.3.0").is_empty());
        // Resolved with no `in_version`: on its own version alone.
        let mut alone = d.notes[0].clone();
        alone.in_version = None;
        let d = Detail {
            notes: vec![alone],
            ..d
        };
        assert_eq!(shown(&d, "1.0.0"), [("resolved".to_string(), None)]);
        assert!(shown(&d, "1.1.0").is_empty());
        // A note on an earlier version's other file stays on that file.
        let on_file = note(
            "n_00000002",
            json!({"version": "1.0.0", "file": "a_cut.png"}),
            "open",
            json!({}),
        );
        let d = Detail::from_get(&get(json!({"notes": [on_file]})));
        // Listed on the later version with its file.
        assert_eq!(
            shown(&d, "1.1.0"),
            [("open".to_string(), Some("1.0.0".to_string()))]
        );
        // It names 1.0.0's file, so on 1.1.0 it is pinned on no file.
        let target = Target::Version {
            version: "1.1.0".parse().unwrap(),
            file: Some("A_CUT.png".into()),
        };
        assert!(d.notes_for(&target).is_empty());
        let target = Target::Version {
            version: "1.0.0".parse().unwrap(),
            file: Some("A_CUT.png".into()),
        };
        let own = d.notes_for(&target);
        assert_eq!(own.len(), 1);
        assert_eq!(own[0].from_version, None);
        assert_eq!(own[0].file.as_deref(), Some("a_cut.png"));
        // A target that names the version's display file is the version itself.
        let open = note("n_00000003", json!({"version": "1.0.0"}), "open", json!({}));
        let d = Detail::from_get(&get(json!({"notes": [open]})));
        let display = Target::Version {
            version: "1.0.0".parse().unwrap(),
            file: Some("A.PNG".into()),
        };
        assert_eq!(d.notes_for(&display).len(), 1);
    }

    #[test] // spec: CORE-180, APP-165
    fn notes_for_a_file_target() {
        let notes = json!([
            note(
                "n_00000001",
                json!({"run_id": "r_20261201_0900", "file": "y.png"}),
                "open",
                json!({"region": {"kind": "point", "x": 0.25, "y": 0.5}, "by": {"kind": "claude_code"}})
            ),
            note(
                "n_00000002",
                json!({"run_id": "r_20261201_0900", "file": "x.exr"}),
                "open",
                json!({})
            ),
            note(
                "n_00000003",
                json!({"run_id": "r_20261101_0900", "file": "a.png"}),
                "open",
                json!({"region": {"kind": "rect", "x": 0.1, "y": 0.1, "w": 0.5, "h": 0.25}})
            ),
            note("n_00000004", json!({"version": "1.1.0"}), "open", json!({}))
        ]);
        let d = Detail::from_get(&get(json!({"notes": notes})));
        let target = Target::parse(&json!({"run_id": "r_20261201_0900", "file": "Y.PNG"})).unwrap();
        let shown = d.notes_for(&target);
        assert_eq!(shown.len(), 1);
        let n = &shown[0];
        assert_eq!(n.id, "n_00000001");
        assert_eq!(n.region, Some(Region::Point { x: 0.25, y: 0.5 }));
        assert_eq!(
            (n.by_kind.as_str(), n.untrusted, n.counted),
            ("claude_code", true, true)
        );
        assert_eq!(n.run_id.as_deref(), Some("r_20261201_0900"));
        assert_eq!(n.file.as_deref(), Some("y.png"));
        assert_eq!(n.from_version, None);
        assert_eq!(
            n.to_json()["region"],
            json!({"kind": "point", "x": 0.25, "y": 0.5})
        );
        // The run matters: a note on another run's file of the same name isn't listed.
        let other_run = note(
            "n_00000009",
            json!({"run_id": "r_20261115_0900", "file": "a.png"}),
            "open",
            json!({}),
        );
        let mut with_other = notes.as_array().unwrap().clone();
        with_other.push(other_run);
        let both = Detail::from_get(&get(json!({"notes": with_other})));
        let ids: Vec<String> = both
            .notes_for(
                &Target::parse(&json!({"run_id": "r_20261101_0900", "file": "a.png"})).unwrap(),
            )
            .into_iter()
            .map(|n| n.id)
            .collect();
        assert_eq!(ids, ["n_00000003"]);
        // A note on a closed run's file doesn't count (OD-20); one on a version does.
        let closed = Target::parse(&json!({"run_id": "r_20261101_0900", "file": "a.png"})).unwrap();
        let shown = d.notes_for(&closed);
        assert_eq!(shown.len(), 1);
        assert!(!shown[0].counted);
        assert!(!shown[0].untrusted);
        assert_eq!(
            shown[0].region,
            Some(Region::Rect {
                x: 0.1,
                y: 0.1,
                w: 0.5,
                h: 0.25
            })
        );
        let open: Vec<String> = d
            .open_counted_notes()
            .into_iter()
            .map(|(_, n)| n.id)
            .collect();
        assert_eq!(open, ["n_00000001", "n_00000002", "n_00000004"]);
        assert_eq!(d.summary()["open_notes"], json!(3));
        // The core's own `counted` and `untrusted` win.
        let notes = json!([note(
            "n_00000001",
            json!({"version": "1.1.0"}),
            "open",
            json!({"counted": false, "untrusted": true})
        )]);
        let d = Detail::from_get(&get(json!({"notes": notes, "open_notes": 0})));
        let n = &d.notes_for(&version("1.1.0"))[0];
        assert!(!n.counted && n.untrusted);
        assert_eq!(d.summary()["open_notes"], json!(0));
        // The core's count is used when it gives one, even where the notes listed differ.
        let notes = json!([note(
            "n_00000001",
            json!({"version": "1.1.0"}),
            "open",
            json!({})
        )]);
        let d = Detail::from_get(&get(json!({"notes": notes, "open_notes": 7})));
        assert_eq!(d.open_counted_notes().len(), 1);
        assert_eq!(d.summary()["open_notes"], json!(7));
    }

    /// A read that answers `ref.redirect_broken` is gone, its reason unknown, as
    /// `asset.unknown` is: the name's redirect chain ends nowhere.
    #[test]
    fn a_read_that_answers_redirect_broken_is_gone_as_unknown() {
        let broken = json!({"error": {"code": "ref.redirect_broken", "message": "m",
                                      "trace_id": "t", "retry": "never"}});
        let detail = Detail::from_get(&broken);
        assert_eq!(detail.gone(), Some(GoneReason::Unknown));
        assert!(detail.failed().is_none());
    }

    #[test] // spec: APP-145, CORE-157
    fn gone_for_trashed_moved_and_unknown() {
        let error = |code: &str| json!({"error": {"code": code, "message": "m", "trace_id": "t", "retry": "never"}});
        assert_eq!(
            Detail::from_get(&error("asset.unknown")).gone(),
            Some(GoneReason::Unknown)
        );
        assert_eq!(
            Detail::from_get(&error("asset.trashed")).gone(),
            Some(GoneReason::Trashed)
        );
        // Another failure isn't gone.
        let failed = Detail::from_get(&error("store.io"));
        assert_eq!(failed.gone(), None);
        assert_eq!(failed.failed().unwrap()["code"], json!("store.io"));
        assert_eq!(Detail::from_get(&get(json!({}))).gone(), None);
        // Anything but an asset's detail is a failed read.
        for bad in [
            json!([1, 2]),
            Value::Null,
            json!("x"),
            json!({}),
            json!({"error": "text"}),
            // An empty `asset_id`, alone or in an otherwise whole detail.
            json!({"asset_id": ""}),
            get(json!({"asset_id": ""})),
        ] {
            let d = Detail::from_get(&bad);
            assert_eq!(d.gone(), None, "{bad}");
            assert_eq!(d.failed().unwrap()["code"], json!("core.bug"), "{bad}");
        }
        // Events: trashed, and moved away from this name, are gone; anything else re-reads.
        let n = name();
        let effect = |data: Value| event_effect(&data, &n);
        assert_eq!(
            effect(json!({"kind": "trashed", "entry_id": "e"})),
            EventEffect::Gone(GoneReason::Trashed)
        );
        assert_eq!(
            effect(
                json!({"kind": "moved", "from": "sketchbook/img_dock", "to": "harbor/img_dock"})
            ),
            EventEffect::Gone(GoneReason::Moved)
        );
        // `accept_move` and a restore under another id publish on the new place's topic.
        assert_eq!(
            effect(json!({"kind": "moved", "from": "old/img_dock", "to": "sketchbook/img_dock"})),
            EventEffect::Reread
        );
        for kind in ["untrashed", "status", "mark", "notes_changed", "created"] {
            assert_eq!(effect(json!({"kind": kind})), EventEffect::Reread, "{kind}");
        }
        assert_eq!(GoneReason::Moved.as_str(), "moved");
        // The ref names the topic and the calls.
        assert_eq!(n.topic(), format!("asset:lil://{WS}/sketchbook/img_dock"));
        assert_eq!(
            n.get_args(),
            json!({"project": "sketchbook", "asset_id": "img_dock"})
        );
        for bad in [
            "",
            "sketchbook/img_dock",
            "lil:///sketchbook/img_dock",
            "lil://w/Sketch/img_dock",
            "lil://w/sketchbook/img_dock/x",
        ] {
            assert_eq!(AssetName::parse(bad), None, "{bad}");
        }
    }

    #[test] // spec: APP-145, ARCH-044
    fn a_snapshot_replaces_everything() {
        let notes = json!([note(
            "n_00000001",
            json!({"version": "1.0.0"}),
            "open",
            json!({})
        )]);
        let first = Detail::from_get(&get(json!({"notes": notes})));
        assert_eq!(first.take_rows().len(), 4);
        assert_eq!(first.note_rows().values.len(), 1);
        // The next snapshot: one version, no runs, no notes, no log, no links, another file.
        let snapshot = get(json!({
            "versions": [{"version": "1.0.0", "ref": "r", "legacy": true}],
            "candidate_runs": [], "status_log": [], "uses": [], "used_by": [],
            "files": [{"path": "v1.0.0/c.png", "state": "ok"}],
            "status": "draft"
        }));
        let next = Detail::from_get(&snapshot);
        assert_eq!(next.summary()["status"], json!("draft"));
        let pairs = [
            (first.version_rows(), next.version_rows()),
            (
                Detail::take_rows_of(&first.take_rows()),
                Detail::take_rows_of(&next.take_rows()),
            ),
            (first.note_rows(), next.note_rows()),
            (first.timeline_rows(), next.timeline_rows()),
            (first.use_rows(), next.use_rows()),
            (first.used_by_rows(), next.used_by_rows()),
            (first.file_rows(), next.file_rows()),
        ];
        for (i, (old, new)) in pairs.iter().enumerate() {
            assert_eq!(diff(old, new), RowsChange::Reset, "list {i}");
        }
        assert!(next.take_rows().is_empty() && next.note_rows().values.is_empty());
        assert_eq!(next.auto_pick(), Value::Null);
        // A gone asset's snapshot brings it back, whole.
        let gone = Detail::gone_as(GoneReason::Trashed);
        assert_eq!(gone.version_rows(), Rows::default());
        assert_eq!(Detail::from_get(&snapshot), next);
        // A re-read that changes one take tells that row alone, and forgets its changed file.
        let before = first.take_rows();
        let mut result = get(json!({"notes": notes}));
        result["candidate_runs"][1]["files"][2]["rating"] = json!(5);
        result["candidate_runs"][1]["files"][2]["sha256"] = json!(SHA_A);
        let after = Detail::from_get(&result).take_rows();
        assert_eq!(
            diff(
                &Detail::take_rows_of(&before),
                &Detail::take_rows_of(&after)
            ),
            RowsChange::Rows(vec![3])
        );
        assert_eq!(
            changed_thumbs(&before, &after),
            ["projects/sketchbook/assets/img_dock/candidates/r_20261201_0900/y.png"]
        );
        assert_eq!(
            diff(&first.version_rows(), &first.version_rows()),
            RowsChange::Same
        );
    }

    #[test] // spec: CORE-156, APP-145
    fn the_timeline_is_the_status_logs_newest_50() {
        let log: Vec<Value> = (0..60)
            .map(|i| {
                json!({"from": "draft", "to": "in_progress", "by": "user",
                            "utc": format!("2026-12-01T00:{i:02}:00Z")})
            })
            .collect();
        let d = Detail::from_get(&get(json!({"status_log": log})));
        let rows = d.timeline_rows();
        assert_eq!(rows.values.len(), TIMELINE_MAX);
        // Newest first: the last entry, down to the eleventh.
        assert_eq!(rows.values[0][3], json!("2026-12-01T00:59:00Z"));
        assert_eq!(rows.values[49][3], json!("2026-12-01T00:10:00Z"));
        // A first entry has no `from`: it reads as "".
        let d = Detail::from_get(&get(json!({"status_log": [
            {"from": null, "to": "planned", "by": "core", "utc": "2026-11-01T00:00:00Z"}]})));
        assert_eq!(
            d.timeline_rows().values,
            [vec![
                json!(""),
                json!("planned"),
                json!("core"),
                json!("2026-11-01T00:00:00Z")
            ]]
        );
    }

    #[test] // spec: APP-148
    fn a_use_row_names_where_its_input_resolves_now() {
        let mut result = get(json!({}));
        result["uses"] = json!([
            // Renamed: written as img_old, resolved through the redirect to harbor/img_new.
            {"ref": "img_old@1.0.0", "role": "input",
             "resolved": {"kind": "sealed",
                          "ref": format!("lil://{WS}/harbor/img_new@1.0.0#sha256={SHA_B}"),
                          "project": "harbor", "asset_id": "img_new", "version": "1.0.0",
                          "read_only": true,
                          "redirected_from": ["sketchbook/img_old", "harbor/img_new"],
                          "sha256_ok": true}},
            // A library or style input.
            {"ref": "style@3", "role": "style", "resolved": null},
            // One that doesn't resolve.
            {"ref": "img_gone@1.0.0", "role": "reference", "resolved": null,
             "error": {"code": "asset.trashed", "message": "in the trash"}},
            // Resolved to something with no project or asset: an Inbox item, an outside file.
            {"ref": "inbox:in_0011223344556677", "role": "reference",
             "resolved": {"kind": "inbox", "file": "inbox/in_0011223344556677/a.png",
                          "read_only": true, "redirected_from": []}},
            {"ref": "lil://outside/x.png", "role": "reference",
             "resolved": {"kind": "outside", "read_only": true, "redirected_from": []}}
        ]);
        let d = Detail::from_get(&result);
        let rows = d.use_rows();
        let resolved: Vec<&Value> = rows.values.iter().map(|v| &v[3]).collect();
        assert_eq!(
            resolved,
            [
                &json!("harbor/img_new"),
                &json!(""),
                &json!(""),
                &json!(""),
                &json!("")
            ]
        );
        // The first three roles are as before.
        assert_eq!(
            rows.values[0][..3],
            [json!("img_old@1.0.0"), json!("input"), json!("ok")]
        );
        assert_eq!(rows.values[2][2], json!("broken"));
    }

    #[test] // spec: APP-145, APP-148, CORE-052
    fn the_header_versions_and_links() {
        let mut result = get(json!({"status": "stale"}));
        result["status_log"].as_array_mut().unwrap().push(
            json!({"from": "approved", "to": "stale", "by": "core",
                         "utc": "2026-12-02T00:00:00Z",
                         "reason": {"code": "input_changed", "ref": "style@3"}}),
        );
        let d = Detail::from_get(&result);
        // Versions, newest first, with their sign-off and display file.
        let v = d.version_rows();
        assert_eq!(v.keys, ["1.1.0", "1.0.0"]);
        assert_eq!(
            v.values[0],
            [
                json!("1.1.0"),
                json!(format!(
                    "lil://{WS}/sketchbook/img_dock@1.1.0#sha256={SHA_B}"
                )),
                json!("2026-11-15"),
                json!("auto"),
                json!("1.0.0"),
                json!(false),
                json!(false),
                json!("projects/sketchbook/assets/img_dock/v1.1.0/b.png"),
            ]
        );
        assert_eq!(
            d.auto_pick(),
            json!({"picked": "b.png", "reason": "lowest_seed",
                   "candidates": [{"file": "b.png", "gates": {}}], "version": "1.1.0",
                   "run_id": "r_20261115_0900"})
        );
        assert_eq!(d.next_versions()["minor"], json!("1.2.0"));
        assert_eq!(d.proposed_bump(), "minor");
        // The header holds the summary and the manifest's own lists, not the detail's.
        let s = d.summary();
        assert_eq!(s["tags"], json!(["dock"]));
        assert_eq!(s["trust"], json!({}));
        assert!(s.get("candidate_runs").is_none() && s.get("versions").is_none());
        // Inputs: one that doesn't resolve is broken, the one that made the asset stale is stale.
        assert_eq!(
            d.use_rows().values,
            [
                vec![
                    json!("sketchbook/img_sea@1.0.0"),
                    json!("reference"),
                    json!("broken"),
                    json!("")
                ],
                vec![json!("style@3"), json!("style"), json!("stale"), json!("")],
            ]
        );
        assert_eq!(
            d.used_by_rows().values,
            [vec![json!("sketchbook/img_port"), json!("input")]]
        );
        assert_eq!(
            d.file_rows().values[1],
            [json!("v1.1.0/b.png"), json!("cloud_only")]
        );
    }

    #[test] // spec: CORE-052, APP-112
    fn the_auto_pick_names_its_own_run() {
        // Two closed runs hold a file named as the pick; the older sealed 1.1.0 automatically,
        // the newer was signed off by hand as 1.0.1 and isn't the approved version's.
        let run = |id: &str, created: &str, signed: Value| {
            json!({"run_id": id, "path": format!("candidates/{id}/"), "status": "selected",
                   "created": created, "target_version": "1.1.0",
                   "files": [{"path": format!("candidates/{id}/b.png"), "role": "candidate",
                              "take": 1, "primary": true, "sha256": SHA_B}],
                   "selected": ["b.png"], "signed_off": signed})
        };
        let pick = json!({"picked": "b.png", "reason": "lowest_seed",
                          "candidates": [{"file": "b.png", "gates": {"size": "pass"}}]});
        let runs = json!([
            run(
                "r_20261115_0900",
                "2026-11-15T09:00:00Z",
                json!({"by": "auto", "date": "2026-11-15", "version": "1.1.0", "auto_pick": pick})
            ),
            run(
                "r_20261120_0900",
                "2026-11-20T09:00:00Z",
                json!({"by": "user", "date": "2026-11-20", "version": "1.0.1"})
            )
        ]);
        let d = Detail::from_get(&get(json!({"candidate_runs": runs.clone()})));
        assert_eq!(d.auto_pick()["run_id"], json!("r_20261115_0900"));
        assert_eq!(d.auto_pick()["version"], json!("1.1.0"));
        // A run without a string `run_id` gives no pick: Override couldn't name its run.
        let mut runs = runs;
        runs[0]["run_id"] = json!(7);
        let d = Detail::from_get(&get(json!({"candidate_runs": runs})));
        assert_eq!(d.auto_pick(), Value::Null);
    }
    #[test] // spec: CORE-180, APP-165
    fn notes_on_a_version_list_every_file() {
        // 1.0.0's display file is a.png and 1.1.0's is b.png (their runs' first `selected`).
        let notes = json!([
            note("n_00000001", json!({"version": "1.0.0"}), "open", json!({})),
            note(
                "n_00000002",
                json!({"version": "1.0.0", "file": "a_cut.png"}),
                "open",
                json!({})
            ),
            note(
                "n_00000003",
                json!({"version": "1.1.0", "file": "b_mask.png"}),
                "open",
                json!({"counted": false})
            ),
            note(
                "n_00000004",
                json!({"version": "1.1.0", "file": "B.PNG"}),
                "open",
                json!({})
            ),
            note(
                "n_00000005",
                json!({"run_id": "r_20261201_0900", "file": "y.png"}),
                "open",
                json!({})
            ),
        ]);
        let d = Detail::from_get(&get(json!({"notes": notes})));
        let shown = |t: Value| -> Vec<(String, String, Option<String>, bool)> {
            d.notes_for(&Target::parse(&t).unwrap())
                .into_iter()
                .map(|n| (n.id, n.file.unwrap_or_default(), n.from_version, n.counted))
                .collect()
        };
        let row = |id: &str, file: &str, from: Option<&str>, counted: bool| {
            (
                id.to_string(),
                file.to_string(),
                from.map(str::to_string),
                counted,
            )
        };
        // Every note shown on 1.1.0, in the manifest's order: its own and 1.0.0's carried ones,
        // on every file; `file` is "" for the display file (a stored `B.PNG` included).
        assert_eq!(
            shown(json!({"version": "1.1.0"})),
            [
                row("n_00000001", "", Some("1.0.0"), true),
                row("n_00000002", "a_cut.png", Some("1.0.0"), true),
                row("n_00000003", "b_mask.png", None, false),
                row("n_00000004", "", None, true),
            ]
        );
        // One file: only the notes pinned on it, compared without regard to case. 1.0.0's note
        // on `a_cut.png` names 1.0.0's file: listed above, pinned on no file of 1.1.0.
        assert_eq!(
            shown(json!({"version": "1.1.0", "file": "B_MASK.png"})),
            [row("n_00000003", "b_mask.png", None, false)]
        );
        assert!(shown(json!({"version": "1.1.0", "file": "A_CUT.png"})).is_empty());
        // The display file, by its name or as "": its own display-file notes and the carried ones
        // (the pins on the picture).
        for display in ["b.png", ""] {
            assert_eq!(
                shown(json!({"version": "1.1.0", "file": display})),
                [
                    row("n_00000001", "", Some("1.0.0"), true),
                    row("n_00000004", "", None, true),
                ],
                "{display:?}"
            );
        }
        assert_eq!(
            shown(json!({"version": "1.0.0"})),
            [
                row("n_00000001", "", None, true),
                row("n_00000002", "a_cut.png", None, true),
            ]
        );
        // The `notes` model lists each note on its own target, by the same `file` rule.
        let rows = d.note_rows();
        let file = NOTE_ROLES.iter().position(|r| *r == "file").unwrap();
        let files: Vec<&Value> = rows.values.iter().map(|r| &r[file]).collect();
        assert_eq!(
            files,
            [
                &json!(""),
                &json!("a_cut.png"),
                &json!("b_mask.png"),
                &json!(""),
                &json!("y.png")
            ]
        );
    }

    /// A stored target whose `file` isn't text (`null` included) is no target here either, as
    /// the core reads it: no pin on the version's display file, none carried to a later version.
    #[test] // spec: CORE-180, APP-165
    fn a_note_whose_file_isnt_text_is_pinned_nowhere() {
        for file in [json!(5), json!(null)] {
            assert_eq!(
                Target::parse(&json!({"version": "1.0.0", "file": file})),
                None
            );
            let notes = json!([note(
                "n_00000001",
                json!({"version": "1.0.0", "file": file}),
                "open",
                json!({})
            )]);
            let d = Detail::from_get(&get(json!({"notes": notes})));
            for version in ["1.0.0", "1.1.0"] {
                for target in [
                    json!({"version": version}),
                    json!({"version": version, "file": ""}),
                ] {
                    let pins = d.notes_for(&Target::parse(&target).unwrap()).len();
                    assert_eq!(pins, 0, "file {file}, {target}");
                }
            }
        }
        // Text still names a file.
        assert_eq!(
            Target::parse(&json!({"version": "1.0.0", "file": "a.png"})),
            Some(Target::Version {
                version: "1.0.0".parse().unwrap(),
                file: Some("a.png".into())
            })
        );
    }

    #[test] // spec: CORE-180, APP-165
    fn a_region_outside_the_picture_is_dropped() {
        let with = |region: Value| {
            note(
                "n_00000001",
                json!({"version": "1.1.0"}),
                "open",
                json!({"region": region}),
            )
        };
        let region_of = |region: Value| {
            let d = Detail::from_get(&get(json!({"notes": [with(region)]})));
            let shown = d.notes_for(&version("1.1.0"));
            assert_eq!(shown.len(), 1, "the note is still listed");
            shown[0].region
        };
        for bad in [
            json!({"kind": "point", "x": 1e308, "y": -5}),
            json!({"kind": "point", "x": 0.5, "y": 1.01}),
            json!({"kind": "rect", "x": 0.6, "y": 0.1, "w": 0.5, "h": 0.2}),
            json!({"kind": "rect", "x": 0.1, "y": 0.9, "w": 0.2, "h": 0.2}),
            json!({"kind": "rect", "x": 0.1, "y": 0.1, "w": -0.1, "h": 0.2}),
        ] {
            assert_eq!(region_of(bad.clone()), None, "{bad}");
        }
        // The bounds themselves are inside: 0 and 1, a zero size, `x + w` exactly 1.
        assert_eq!(
            region_of(json!({"kind": "point", "x": 0, "y": 1})),
            Some(Region::Point { x: 0.0, y: 1.0 })
        );
        assert_eq!(
            region_of(json!({"kind": "rect", "x": 0.5, "y": 1, "w": 0.5, "h": 0})),
            Some(Region::Rect {
                x: 0.5,
                y: 1.0,
                w: 0.5,
                h: 0.0
            })
        );
    }

    #[test] // spec: APP-161, APP-163
    fn qa_names_compare_without_regard_to_case() {
        let mut result = get(json!({}));
        result["candidate_runs"][1]["qa"] = json!({"Y.PNG": {"size": "pass"}});
        let takes = Detail::from_get(&result).take_rows();
        let y = takes.iter().find(|t| t.file == "y.png").unwrap();
        assert_eq!(y.qa, json!({"size": "pass"}));
        // The other way: a lower-case entry for an upper-case file.
        let mut result = get(json!({}));
        result["candidate_runs"][1]["files"][2]["path"] = json!("candidates/r_20261201_0900/Y.PNG");
        let takes = Detail::from_get(&result).take_rows();
        let y = takes.iter().find(|t| t.file == "Y.PNG").unwrap();
        assert_eq!(y.qa, json!({"size": "pass", "vision_score": 0.8}));
    }

    #[test] // spec: CORE-180, APP-165
    fn carried_notes_pin_on_the_display_file_only() {
        // 1.0.0 shows a.png and also holds a_cut.png; 1.1.0 shows a_cut.png and also holds a.png.
        let mut result = get(json!({}));
        let files = |run: &str, names: &[&str]| -> Value {
            names
                .iter()
                .map(|n| json!({"path": format!("candidates/{run}/{n}"), "role": "candidate", "sha256": SHA_A}))
                .collect()
        };
        result["candidate_runs"][0]["files"] = files("r_20261101_0900", &["a.png", "a_cut.png"]);
        result["candidate_runs"][0]["selected"] = json!(["a.png", "a_cut.png"]);
        result["candidate_runs"][2]["files"] = files("r_20261115_0900", &["a_cut.png", "a.png"]);
        result["candidate_runs"][2]["selected"] = json!(["a_cut.png", "a.png"]);
        let rect = json!({"kind": "rect", "x": 0.1, "y": 0.2, "w": 0.3, "h": 0.4});
        result["notes"] = json!([
            note(
                "n_00000001",
                json!({"version": "1.0.0"}),
                "open",
                json!({"region": rect})
            ),
            note(
                "n_00000002",
                json!({"version": "1.0.0", "file": "a_cut.png"}),
                "open",
                json!({})
            ),
            note(
                "n_00000003",
                json!({"version": "1.1.0", "file": "a.png"}),
                "open",
                json!({})
            ),
        ]);
        let d = Detail::from_get(&result);
        let on = |v: &str, file: Option<&str>| -> Vec<(String, String, Option<String>)> {
            let target = Target::Version {
                version: v.parse().unwrap(),
                file: file.map(str::to_string),
            };
            d.notes_for(&target)
                .into_iter()
                .map(|n| (n.id, n.file.unwrap_or_default(), n.from_version))
                .collect()
        };
        let row = |id: &str, file: &str, from: Option<&str>| {
            (id.to_string(), file.to_string(), from.map(str::to_string))
        };
        // On 1.1.0's display file, by name or as "": 1.0.0's display note, by its role, with
        // its region; never 1.0.0's note on the file that happens to share the name.
        for display in ["a_cut.png", ""] {
            assert_eq!(
                on("1.1.0", Some(display)),
                [row("n_00000001", "", Some("1.0.0"))],
                "{display:?}"
            );
            let target = Target::Version {
                version: "1.1.0".parse().unwrap(),
                file: Some(display.to_string()),
            };
            assert_eq!(
                d.notes_for(&target)[0].region,
                Some(Region::Rect {
                    x: 0.1,
                    y: 0.2,
                    w: 0.3,
                    h: 0.4
                })
            );
        }
        // 1.1.0's a.png: its own note only, not 1.0.0's display note written on 1.0.0's a.png.
        assert_eq!(
            on("1.1.0", Some("a.png")),
            [row("n_00000003", "a.png", None)]
        );
        // The list on 1.1.0 has both carried notes, each naming 1.0.0.
        assert_eq!(
            on("1.1.0", None),
            [
                row("n_00000001", "", Some("1.0.0")),
                row("n_00000002", "a_cut.png", Some("1.0.0")),
                row("n_00000003", "a.png", None),
            ]
        );
        // On 1.0.0 itself the file note is pinned on its file, the display note on a.png.
        assert_eq!(
            on("1.0.0", Some("a_cut.png")),
            [row("n_00000002", "a_cut.png", None)]
        );
        for display in ["a.png", ""] {
            assert_eq!(
                on("1.0.0", Some(display)),
                [row("n_00000001", "", None)],
                "{display:?}"
            );
        }
    }

    #[test] // spec: APP-161, APP-145
    fn the_display_file_is_the_first_selected_name() {
        let mut result = get(json!({}));
        let run = &mut result["candidate_runs"][2];
        run["selected"] = json!(["b.png", "c.png"]);
        run["files"]
            .as_array_mut()
            .unwrap()
            .push(json!({"path": "candidates/r_20261115_0900/c.png", "role": "candidate", "sha256": SHA_A}));
        result["notes"] = json!([
            note(
                "n_00000001",
                json!({"version": "1.1.0", "file": "c.png"}),
                "open",
                json!({})
            ),
            note(
                "n_00000002",
                json!({"version": "1.1.0", "file": "b.png"}),
                "open",
                json!({})
            ),
        ]);
        let d = Detail::from_get(&result);
        assert_eq!(
            d.version_rows().values[0][7],
            json!("projects/sketchbook/assets/img_dock/v1.1.0/b.png")
        );
        let files: Vec<String> = d
            .notes_for(&version("1.1.0"))
            .into_iter()
            .map(|n| n.file.unwrap_or_default())
            .collect();
        assert_eq!(files, ["c.png", ""]);
    }
    #[test] // spec: APP-161, CORE-023
    fn a_take_is_its_primary_not_a_same_named_companion() {
        // Take 2's companion `sub/y.png` is listed before its primary `y.png`.
        let mut result = get(json!({}));
        let files = result["candidate_runs"][1]["files"].as_array_mut().unwrap();
        files.insert(
            0,
            json!({"path": "candidates/r_20261201_0900/sub/y.png", "role": "derived", "take": 2,
                   "from": "y.png", "sha256": SHA_A}),
        );
        let takes = Detail::from_get(&result).take_rows();
        let y = takes
            .iter()
            .find(|t| t.run_id == "r_20261201_0900" && t.take == 2)
            .unwrap();
        assert_eq!(y.file, "y.png");
        assert_eq!(
            y.thumb_path,
            "projects/sketchbook/assets/img_dock/candidates/r_20261201_0900/y.png"
        );
        assert_eq!(y.thumb_sha256.as_deref(), Some(SHA_B));
    }

    #[test] // spec: CORE-180, APP-163
    fn a_note_on_a_run_counts_only_while_the_run_is_open() {
        // When the core gives no `counted`: the run is open by `CandidateRun::is_open`'s rule,
        // `status` absent or "open", and not trashed.
        let on_run = |status: Option<&str>, trashed: bool, extra: Value| -> bool {
            let mut result = get(json!({}));
            let run = result["candidate_runs"][1].as_object_mut().unwrap();
            match status {
                Some(s) => run.insert("status".into(), json!(s)),
                None => run.remove("status"),
            };
            if trashed {
                run.insert("trashed_utc".into(), json!("2026-12-02T00:00:00Z"));
            }
            result["notes"] = json!([note(
                "n_00000001",
                json!({"run_id": "r_20261201_0900", "file": "y.png"}),
                "open",
                extra
            )]);
            let target = Target::File {
                run_id: "r_20261201_0900".into(),
                file: "y.png".into(),
            };
            Detail::from_get(&result).notes_for(&target)[0].counted
        };
        assert!(on_run(Some("open"), false, json!({})));
        assert!(on_run(None, false, json!({})), "no status: open");
        assert!(!on_run(Some("selected"), false, json!({})));
        assert!(!on_run(None, true, json!({})), "a trashed run is not open");
        // The core's own `counted` is kept either way.
        assert!(!on_run(None, false, json!({"counted": false})));
        assert!(on_run(Some("selected"), false, json!({"counted": true})));
    }

    #[test] // spec: CORE-180
    fn a_run_with_no_status_is_waiting_as_an_open_run_is() {
        // The round's and the takes' `open`, by `CandidateRun::is_open`: a run with no
        // `status` is waiting exactly as one with `status: "open"`; trashed, it isn't.
        let waiting = |status: Option<&str>, trashed: bool| -> (bool, Vec<bool>) {
            let mut result = get(json!({}));
            let run = result["candidate_runs"][1].as_object_mut().unwrap();
            match status {
                Some(s) => run.insert("status".into(), json!(s)),
                None => run.remove("status"),
            };
            if trashed {
                run.insert("trashed_utc".into(), json!("2026-12-02T00:00:00Z"));
            }
            let detail = Detail::from_get(&result);
            let round = detail
                .rounds()
                .into_iter()
                .find(|r| r.run_id == "r_20261201_0900")
                .unwrap();
            let takes = detail
                .take_rows()
                .into_iter()
                .filter(|t| t.run_id == "r_20261201_0900")
                .map(|t| t.open)
                .collect();
            (round.open, takes)
        };
        let open = waiting(Some("open"), false);
        assert!(open.0, "{open:?}");
        assert!(!open.1.is_empty() && open.1.iter().all(|o| *o), "{open:?}");
        assert_eq!(waiting(None, false), open, "no status: waiting as open");
        assert_eq!(
            waiting(None, true),
            (false, Vec::new()),
            "trashed: not waiting"
        );
    }

    #[test] // spec: APP-161, APP-163
    fn take_rows_does_linear_work() {
        // One open run of 300 takes, each with a `qa` entry under an upper-case name, so no
        // lookup is exact. A comparison without regard to case lowercases through `lowered`:
        // with each run's names indexed once, that is once per name and once per take; a scan
        // of the map per take would be 300 × 300 × 2.
        let takes = 300;
        let files: Vec<Value> = (1..=takes)
            .map(|t| {
                json!({"path": format!("candidates/r_open/t{t}.png"), "role": "candidate",
                            "take": t, "primary": true, "sha256": SHA_A})
            })
            .collect();
        let qa: Map<String, Value> = (1..=takes)
            .map(|t| (format!("T{t}.PNG"), json!({"size": "pass"})))
            .collect();
        let run = json!({"run_id": "r_open", "path": "candidates/r_open/", "status": "open",
                         "created": "2026-12-01T00:00:00Z", "files": files, "qa": qa});
        let result = get(json!({"candidate_runs": [run]}));
        LOWERED.with(|n| n.set(0));
        let rows = Detail::from_get(&result).take_rows();
        let work = LOWERED.with(std::cell::Cell::get);
        assert_eq!(rows.len(), takes);
        assert!(rows.iter().all(|r| r.qa == json!({"size": "pass"})));
        assert!(work <= 2 * takes, "{work} lowercasings for {takes} takes");
        // Every take's file rewritten in place: each path is found and kept once, by hash,
        // so a few hashes and comparisons per take; a list scan per take would be 300 × 300 / 2.
        let changed: Vec<TakeRow> = rows
            .iter()
            .cloned()
            .map(|mut r| {
                r.thumb_sha256 = Some(SHA_B.to_string());
                r
            })
            .collect();
        PATH_KEYS.with(|n| n.set(0));
        let paths = changed_thumbs(&rows, &changed);
        let work = PATH_KEYS.with(std::cell::Cell::get);
        assert_eq!(paths.len(), takes);
        assert!(
            (takes..=6 * takes).contains(&work),
            "{work} path hashes and comparisons for {takes} changed thumbnails"
        );
    }
}
