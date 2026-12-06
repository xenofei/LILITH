//! One asset's full detail for the Inspector and Review (APP-145, APP-161, APP-163, APP-165;
//! Appendix H "`asset.get`", Appendix J "Notes in the manifest", "Review" and "Notes in Review
//! and the Inspector"), Qt-free: everything the bridge's `AssetDetail` shows, built once per read
//! from an `asset.get` result (or the `asset:` topic's snapshot, which is the same value).
//!
//! - **[`Detail::from_get`]** reads the result: the header ([`Detail::summary`]: the summary's
//!   fields, `external`, `human_edits`, `trust` and `open_notes`), the versions, the runs, the
//!   stored notes, the status log, the inputs, the dependents and the file states. A result
//!   `{"error": body}` (a snapshot's error, or a failed call wrapped so) is gone for
//!   `asset.unknown` and `asset.trashed` ([`GoneReason`]), and a failed read otherwise
//!   ([`Detail::failed`]), which the bridge shows without dropping what it holds.
//! - **Rounds and takes** (P4c-R24): every run in the manifest is numbered by `created`, oldest
//!   first (a run without `created` counts as oldest, manifest order breaking ties), as round 1,
//!   2, ...; its takes are `lil_schema::takes::takes_of`'s. A trashed run keeps its number but
//!   has no take rows: its files are gone.
//! - **Notes** (P4c-R4): [`Detail::notes_for`] lists the notes shown on a target. On a version
//!   V: the notes placed on V, and the notes placed on an earlier version W that are open, or
//!   resolved with `resolved.in_version` at or after V, marked `from_version: W`. A version
//!   target's `file` that names V's display file is the version itself, as the core stores it.
//!   On a candidate file: that run's notes on that file. File names compare without regard to
//!   case (full Unicode lowercasing, as the core's takes do). `counted` and `untrusted` are the
//!   core's; when it gives none (a core before region notes), a note counts when it is on a
//!   version or on a file of an open run, and is untrusted when its `by.kind` isn't `owner`.
//! - **Rows** ([`Rows`]): each of the seven lists as its role values, with a key per row, so a
//!   re-read that changes one row is told as that row ([`diff`]); a changed key set is a reset.
//! - **Events** ([`event_effect`]): `trashed` makes the asset gone; `moved` makes it gone when it
//!   moved away from this name (`from` is this asset, `to` another); every other event re-reads.
//!
//! The bridge reads [`AssetName`] for the topic and the calls' arguments.

use std::cmp::Ordering;

use lil_schema::display::{media_kind_of, renderable};
use lil_schema::takes::{Take, file_takes, takes_of};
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
/// `takes`' roles, by round, then take.
pub const TAKE_ROLES: [&str; 10] = [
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
/// `uses`' roles.
pub const USE_ROLES: [&str; 3] = ["ref", "role", "state"];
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

/// A note's region (Appendix J): numbers from 0 to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Region {
    Point { x: f64, y: f64 },
    Rect { x: f64, y: f64, w: f64, h: f64 },
}

impl Region {
    /// `{kind: "point", x, y}` or `{kind: "rect", x, y, w, h}`; `None` for anything else.
    pub fn parse(v: &Value) -> Option<Region> {
        let n = |k: &str| v.get(k).and_then(Value::as_f64);
        match v.get("kind").and_then(Value::as_str)? {
            "point" => Some(Region::Point {
                x: n("x")?,
                y: n("y")?,
            }),
            "rect" => Some(Region::Rect {
                x: n("x")?,
                y: n("y")?,
                w: n("w")?,
                h: n("h")?,
            }),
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
    /// `{version, file?}` or `{run_id, file}`; `None` for anything else.
    pub fn parse(v: &Value) -> Option<Target> {
        let file = v.get("file").and_then(Value::as_str).map(str::to_string);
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

/// A thumbnail value that asks nothing, in `Thumbs.request`'s shape.
pub fn thumb_value(state: &str, media_kind: &str) -> Value {
    json!({"state": state, "url": "", "px": 0, "mediaKind": media_kind})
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
    let mut paths = Vec::new();
    for n in new {
        let (Some(sha), false) = (&n.thumb_sha256, n.thumb_path.is_empty()) else {
            continue;
        };
        let before = old
            .iter()
            .find(|o| o.thumb_path == n.thumb_path)
            .and_then(|o| o.thumb_sha256.as_ref());
        if before.is_some_and(|b| b != sha) && !paths.contains(&n.thumb_path) {
            paths.push(n.thumb_path.clone());
        }
    }
    paths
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

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// Equal without regard to case, by full Unicode lowercasing.
fn same_name(a: &str, b: &str) -> bool {
    a == b || a.to_lowercase() == b.to_lowercase()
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
    raw_runs: Vec<Value>,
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
        if let Some(error) = result.get("error").filter(|e| e.is_object()) {
            return match error.get("code").and_then(Value::as_str) {
                Some("asset.unknown") => Detail::gone_as(GoneReason::Unknown),
                Some("asset.trashed") => Detail::gone_as(GoneReason::Trashed),
                _ => Detail {
                    failed: Some(error.clone()),
                    ..Detail::default()
                },
            };
        }
        let Some(obj) = result.as_object() else {
            return Detail {
                failed: Some(
                    json!({"code": "core.bug", "message": "asset.get answered no object"}),
                ),
                ..Detail::default()
            };
        };
        let project = text(result, "project");
        let asset_id = text(result, "asset_id");
        let raw_runs = list(result, "candidate_runs").to_vec();
        let runs = read_runs(&project, &asset_id, &raw_runs);
        let mut summary: Map<String, Value> = obj
            .iter()
            .filter(|(k, _)| !DETAIL_KEYS.contains(&k.as_str()))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let mut detail = Detail {
            project,
            asset_id,
            versions: list(result, "versions").to_vec(),
            next_versions: result.get("next_versions").cloned().unwrap_or(Value::Null),
            proposed_bump: text(result, "proposed_bump"),
            notes: Vec::new(),
            status_log: list(result, "status_log").to_vec(),
            uses: list(result, "uses").to_vec(),
            used_by: list(result, "used_by").to_vec(),
            files: list(result, "files").to_vec(),
            runs,
            raw_runs,
            summary: Map::new(),
            gone: None,
            failed: None,
        };
        detail.notes = list(result, "notes")
            .iter()
            .filter_map(|n| detail.read_note(n))
            .collect();
        if !summary.contains_key("open_notes") {
            summary.insert(
                "open_notes".into(),
                Value::from(detail.open_counted_notes().len()),
            );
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
    /// written, with `version`; null when that version wasn't picked automatically.
    pub fn auto_pick(&self) -> Value {
        let Some(approved) = self.summary.get("approved_version").and_then(Value::as_str) else {
            return Value::Null;
        };
        let pick = self.raw_runs.iter().find_map(|r| {
            let signed = r.get("signed_off")?;
            (signed.get("version").and_then(Value::as_str) == Some(approved))
                .then(|| signed.get("auto_pick").filter(|p| p.is_object()).cloned())
                .flatten()
        });
        match pick {
            Some(Value::Object(mut m)) => {
                m.insert("version".into(), Value::from(approved));
                Value::Object(m)
            }
            _ => Value::Null,
        }
    }

    /// The runs as rounds, by round number (P4c-R24).
    pub fn rounds(&self) -> Vec<Round> {
        let mut order: Vec<usize> = (0..self.runs.len()).collect();
        // Stable: runs with the same `created` (or none) keep the manifest's order.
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
            .into_iter()
            .zip(1u32..)
            .map(|(i, n)| {
                let run = &self.runs[i];
                let trashed = run.trashed_utc.is_some();
                Round {
                    n,
                    run_id: run.run_id.clone(),
                    open: matches!(run.status.as_deref(), None | Some("open")) && !trashed,
                    trashed,
                    created: run.created.clone(),
                    takes: takes_of(run),
                }
            })
            .collect()
    }

    /// Every take of every run that isn't trashed, by round, then take.
    pub fn take_rows(&self) -> Vec<TakeRow> {
        let mut out = Vec::new();
        for round in self.rounds().into_iter().filter(|r| !r.trashed) {
            let Some(run) = self.runs.iter().find(|r| r.run_id == round.run_id) else {
                continue;
            };
            let numbers = file_takes(run);
            let raw = self
                .raw_runs
                .iter()
                .find(|r| r.get("run_id").and_then(Value::as_str) == Some(run.run_id.as_str()));
            for take in &round.takes {
                // The take's file of this name (two subfolders may hold one name).
                let file_of = |name: &str| -> Option<&CandidateFile> {
                    run.files
                        .iter()
                        .zip(&numbers)
                        .find(|(f, n)| **n == Some(take.n) && bare(&f.path) == name)
                        .map(|(f, _)| f)
                };
                let primary = file_of(&take.primary);
                let shown = match &take.preview {
                    Some(preview) if !renderable(&take.primary) => file_of(preview).or(primary),
                    _ => primary,
                };
                let qa = raw
                    .and_then(|r| r.get("qa"))
                    .and_then(Value::as_object)
                    .and_then(|qa| {
                        qa.get(&take.primary).or_else(|| {
                            qa.iter()
                                .find(|(k, _)| same_name(k, &take.primary))
                                .map(|(_, v)| v)
                        })
                    })
                    .filter(|v| v.is_object())
                    .cloned()
                    .unwrap_or_else(|| json!({}));
                out.push(TakeRow {
                    run_id: run.run_id.clone(),
                    round: round.n,
                    open: round.open,
                    take: take.n,
                    file: primary
                        .map_or_else(|| take.primary.clone(), |f| in_run_folder(run, &f.path)),
                    media_kind: media_kind_of(&take.primary).as_str().to_string(),
                    flag: take
                        .flag
                        .map(|f| f.as_str().to_string())
                        .unwrap_or_default(),
                    rating: take.rating,
                    qa,
                    thumb_path: shown.map_or_else(String::new, |f| self.workspace_path(&f.path)),
                    thumb_sha256: shown.and_then(|f| f.sha256.clone()),
                });
            }
        }
        out
    }

    /// `projects/<project>/assets/<asset_id>/<path>`.
    fn workspace_path(&self, asset_relative: &str) -> String {
        let path = asset_relative.replace('\\', "/");
        let path = path.trim_start_matches("./");
        format!("projects/{}/assets/{}/{path}", self.project, self.asset_id)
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
    /// the asset stale (the newest status-log entry to `stale` names it), else `ok`.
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
            let values = vec![
                Value::from(r.as_str()),
                Value::from(text(u, "role")),
                Value::from(state),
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
        let target = Target::parse(n.get("target")?)?;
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
                Target::File { run_id, .. } => self.runs.iter().any(|r| {
                    &r.run_id == run_id
                        && matches!(r.status.as_deref(), None | Some("open"))
                        && r.trashed_utc.is_none()
                }),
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

    /// The notes shown on `target` (module docs; P4c-R4).
    pub fn notes_for(&self, target: &Target) -> Vec<ShownNote> {
        match target {
            Target::Version { version, file } => {
                let file = self.version_file(version, file.as_deref());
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
                        let on = self.version_file(placed, on.as_deref());
                        let same_file = match (&file, &on) {
                            (None, None) => true,
                            (Some(a), Some(b)) => same_name(a, b),
                            _ => false,
                        };
                        if !same_file {
                            return None;
                        }
                        match placed.cmp(version) {
                            Ordering::Equal => Some(n.shown(None)),
                            Ordering::Less
                                if !n.resolved() || n.in_version.is_some_and(|i| i >= *version) =>
                            {
                                Some(n.shown(Some(placed)))
                            }
                            _ => None,
                        }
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

/// The runs' typed read, through the manifest reader the core uses.
fn read_runs(project: &str, asset_id: &str, raw: &[Value]) -> Vec<CandidateRun> {
    let text = json!({
        "schema_version": 1,
        "project": project,
        "asset_id": asset_id,
        "candidate_runs": raw,
    })
    .to_string();
    Manifest::parse(&text)
        .map(|(m, _)| m.view().candidate_runs)
        .unwrap_or_default()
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
        assert!(shown(&d, "1.1.0").is_empty());
        let target = Target::Version {
            version: "1.1.0".parse().unwrap(),
            file: Some("A_CUT.png".into()),
        };
        let carried = d.notes_for(&target);
        assert_eq!(carried.len(), 1);
        assert_eq!(carried[0].from_version.as_deref(), Some("1.0.0"));
        assert_eq!(carried[0].file.as_deref(), Some("a_cut.png"));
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
                   "candidates": [{"file": "b.png", "gates": {}}], "version": "1.1.0"})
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
                    json!("broken")
                ],
                vec![json!("style@3"), json!("style"), json!("stale")],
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
}
