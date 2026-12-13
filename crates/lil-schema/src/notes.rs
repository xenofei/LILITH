//! Region notes (CORE-180; spec Appendix J "Notes in the manifest", "Note tools", "Notes in
//! results" and "Sign-off and maintenance"; P4c-R3, P4c-R4, P4c-R6, P4c-R10, P4c-R40).
//!
//! The manifest's optional `notes: [Note]` and, beside it, `notes_seq`. A [`Note`] is a view
//! over one stored object, which stays as written: every edit here changes only the keys it
//! names, in place, so a key this suite doesn't know stays where it is.
//!
//! - **Targets.** A note is on a sealed version (`{version}` for the version's display file, its
//!   first `selected` name; `{version, file}` for any other file the version holds, `file` its
//!   path in the version folder) or on a file of an open candidate run (`{run_id, file}`, `file`
//!   its path in the run folder with forward slashes). [`add_note`] resolves the target it is
//!   given: a `file` that names a version's display file is stored as `{version}`; a run's file
//!   is named by its bare name when exactly one file of the run has it, or by its path in the run
//!   folder or from the asset folder. File names in a target are compared, inside this module,
//!   after `str::to_lowercase` (and `\` read as `/`); the run's other tools compare names by the
//!   store's path key, and the two folds differ only for characters outside ASCII whose folds
//!   differ (one fold for both is carried to a later core task). Run ids are compared without
//!   regard to ASCII case. A version "holds" the files its `hashes` record under
//!   `v<version>/`; a version is sealed when a run was signed off as it, `hashes` record files
//!   under it, or it is `approved_version`.
//! - **Counted** ([`counted`], P4c-R6): a note on a sealed version, or on a file of an open run
//!   (not `selected`, not `rejected`, not trashed), counts; a note on a closed run's file is
//!   stored and readable but doesn't. The 500 limit ([`MAX_NOTES`]) counts counted notes only,
//!   and only [`add_note`] checks it: an override sign-off can move uncounted notes back onto a
//!   version and take the counted total past it.
//! - **Text** is stored trimmed (`str::trim`) and is 1 to 2,000 characters after trimming,
//!   counted in Unicode code points ([`MAX_NOTE_CHARS`]).
//! - **Regions**: `x`, `y`, `w` and `h` are finite and each from 0 to 1, and `x + w <= 1.0` and
//!   `y + h <= 1.0` compared as `f64`, with no slack ([`Region::check`]).
//! - **Ids** (P4c-R40): the next id is `n_` and one more than the larger of `notes_seq` and the
//!   highest stored id, as 8 lowercase hex digits; minting sets `notes_seq` to it. An id is never
//!   reused. Only a stored id of exactly that shape feeds the next number; when the next number
//!   would pass `0xffffffff` no id is minted ([`NoteError::NeedsRepair`]). An absent
//!   `notes_seq` is 0; a present one that is not a JSON `u64` (a float, a string, a negative,
//!   `null`, `1e20`) mints no id either ([`NoteError::NeedsRepair`] from [`add_note`]); reads,
//!   [`update_note`] and [`remove_note`] don't depend on it.
//! - **Duplicate ids** (stored by hand): [`update_note`] and [`remove_note`] act on the first
//!   note with the id; the others stay stored and listed.
//! - **Whose note** (P4c-R3): a caller owns a note when the note's `by.kind` is the caller's actor
//!   kind (`session_id` isn't compared). An `owner` caller (your own `ui:*` calls) may change
//!   anything; any caller may set `state`; only the owner kind may change `text` or `region`, or
//!   remove the note ([`NoteError::NotAllowed`] otherwise).
//! - **`in_version`** (P4c-R4): resolving sets `resolved.in_version` to `approved_version` when
//!   that is later than the note's version; never for a note on a candidate file.
//! - **An older `notes`** that is there and is not a list (nor `null`) is no region notes; the
//!   first note written moves it, unchanged, to `notes_text` in the same edit.
//! - **Sign-off and maintenance**: [`move_notes_to_version`] rewrites the notes of the files a
//!   sign-off seals (the core passes the chosen files and the derived files sealed with them) to
//!   the sealed version; [`drop_run_notes`] removes a run's notes when its files go to the trash;
//!   [`without_notes`] is the copy a version's `manifest.snapshot.json` holds (P4c-R10).

use std::fmt;

use serde_json::{Map, Value};

use crate::attribution::{Actor, ActorKind};
use crate::display::renderable;
use crate::manifest::{CandidateRun, Manifest, ManifestView, Obj, Reader};
use crate::takes::file_name;
use crate::version::Version;

/// The most counted notes an asset holds (CORE-180, OD-20).
pub const MAX_NOTES: usize = 500;
/// The most characters (Unicode code points) in a note's text, after trimming.
pub const MAX_NOTE_CHARS: usize = 2000;

const NOTES: &str = "notes";
const NOTES_SEQ: &str = "notes_seq";
const NOTES_TEXT: &str = "notes_text";
/// The largest id number, the most 8 hex digits hold.
const MAX_ID_NUMBER: u64 = 0xffff_ffff;

/// A note's region: fractions of the picture's width and height, origin at the top left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Region {
    Point { x: f64, y: f64 },
    Rect { x: f64, y: f64, w: f64, h: f64 },
}

/// Whether `n` is a finite number from 0 to 1.
fn unit(n: f64) -> bool {
    n.is_finite() && (0.0..=1.0).contains(&n)
}

/// A coordinate as JSON: 0 and 1 as whole numbers, anything else as written.
fn number(n: f64) -> Value {
    if n == 0.0 {
        Value::from(0)
    } else if n == 1.0 {
        Value::from(1)
    } else {
        Value::from(n)
    }
}

impl Region {
    /// The bounds of the module docs, exactly: every coordinate finite and from 0 to 1,
    /// `x + w <= 1.0` and `y + h <= 1.0` in `f64`.
    ///
    /// # Errors
    /// Why the region is out of bounds.
    pub fn check(&self) -> Result<(), String> {
        let ok = match *self {
            Region::Point { x, y } => unit(x) && unit(y),
            Region::Rect { x, y, w, h } => {
                unit(x) && unit(y) && unit(w) && unit(h) && x + w <= 1.0 && y + h <= 1.0
            }
        };
        if ok {
            Ok(())
        } else {
            Err(
                "a region's x, y, w and h are numbers from 0 to 1, with x + w and y + h at most 1"
                    .to_string(),
            )
        }
    }

    /// The JSON form: `{kind: "point", x, y}` or `{kind: "rect", x, y, w, h}`.
    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        match *self {
            Region::Point { x, y } => {
                m.insert("kind".into(), Value::from("point"));
                m.insert("x".into(), number(x));
                m.insert("y".into(), number(y));
            }
            Region::Rect { x, y, w, h } => {
                m.insert("kind".into(), Value::from("rect"));
                m.insert("x".into(), number(x));
                m.insert("y".into(), number(y));
                m.insert("w".into(), number(w));
                m.insert("h".into(), number(h));
            }
        }
        Value::Object(m)
    }

    /// A stored region, leniently: `None` unless it is an object with a known `kind` and number
    /// coordinates (whether they are in bounds isn't checked on read).
    fn read(value: &Value) -> Option<Region> {
        let n = |k: &str| value.get(k).and_then(Value::as_f64);
        match value.get("kind").and_then(Value::as_str)? {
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
}

/// What a note is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoteTarget {
    /// A sealed version: its display file (`file: None`), or another file it holds, by its path
    /// in the version folder.
    Version {
        version: Version,
        file: Option<String>,
    },
    /// A file of a candidate run, by its path in the run folder.
    File { run_id: String, file: String },
}

impl NoteTarget {
    /// The JSON form: `{version}`, `{version, file}` or `{run_id, file}`.
    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        match self {
            NoteTarget::Version { version, file } => {
                m.insert("version".into(), Value::from(version.to_string()));
                if let Some(file) = file {
                    m.insert("file".into(), Value::from(file.as_str()));
                }
            }
            NoteTarget::File { run_id, file } => {
                m.insert("run_id".into(), Value::from(run_id.as_str()));
                m.insert("file".into(), Value::from(file.as_str()));
            }
        }
        Value::Object(m)
    }

    /// A stored target, leniently: `{run_id, file}` with two strings, else `{version, file?}`
    /// with a version that parses; anything else is `None`, a `file` that isn't text among
    /// them (it names no file, and is never read as the whole version).
    fn read(value: &Value) -> Option<NoteTarget> {
        let s = |k: &str| value.get(k).and_then(Value::as_str);
        let file = match value.get("file") {
            None => None,
            Some(Value::String(file)) => Some(file.as_str()),
            Some(_) => return None,
        };
        if let (Some(run_id), Some(file)) = (s("run_id"), file) {
            return Some(NoteTarget::File {
                run_id: run_id.to_string(),
                file: file.to_string(),
            });
        }
        let version = s("version")?.parse().ok()?;
        Some(NoteTarget::Version {
            version,
            file: file.map(str::to_string),
        })
    }
}

/// A note's `state`. A stored value other than `resolved` reads as open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NoteState {
    Open,
    Resolved,
}

impl NoteState {
    /// The wire value.
    pub fn as_str(self) -> &'static str {
        match self {
            NoteState::Open => "open",
            NoteState::Resolved => "resolved",
        }
    }
}

/// `resolved: {by, utc, in_version?}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub by: Option<Actor>,
    pub utc: Option<String>,
    pub in_version: Option<Version>,
}

/// A stored note, read leniently: only `id` is required.
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub id: String,
    /// `None` when the stored target can't be read; such a note doesn't count.
    pub target: Option<NoteTarget>,
    pub region: Option<Region>,
    pub text: String,
    pub state: NoteState,
    pub by: Option<Actor>,
    pub utc: Option<String>,
    pub resolved: Option<Resolved>,
    /// The note as written, unknown keys included.
    pub fields: Map<String, Value>,
}

impl Note {
    /// The note an object reads as; `None` unless it has a string `id`.
    fn read(fields: &Map<String, Value>) -> Option<Note> {
        let id = fields.get("id")?.as_str()?.to_string();
        let mut r = Reader::new();
        let o = Obj {
            map: fields,
            at: "",
        };
        let by = Actor::read(&mut r, o, "by");
        let resolved = match fields.get("resolved") {
            Some(Value::Object(rec)) => {
                let o = Obj { map: rec, at: "" };
                Some(Resolved {
                    by: Actor::read(&mut r, o, "by"),
                    utc: Reader::req_str(o, "utc"),
                    in_version: Reader::req_str(o, "in_version").and_then(|v| v.parse().ok()),
                })
            }
            _ => None,
        };
        Some(Note {
            id,
            target: fields.get("target").and_then(NoteTarget::read),
            region: fields.get("region").and_then(Region::read),
            text: Reader::req_str(o, "text").unwrap_or_default(),
            state: match fields.get("state").and_then(Value::as_str) {
                Some("resolved") => NoteState::Resolved,
                _ => NoteState::Open,
            },
            by,
            utc: Reader::req_str(o, "utc"),
            resolved,
            fields: fields.clone(),
        })
    }

    /// Whether the note was written by someone other than you (its `by.kind` isn't `owner`,
    /// or it has no readable `by`): its text is untrusted data (ARCH-060).
    pub fn untrusted(&self) -> bool {
        self.by.as_ref().is_none_or(|b| b.kind != ActorKind::Owner)
    }
}

/// A note to add.
#[derive(Debug, Clone, PartialEq)]
pub struct NewNote {
    /// As the caller gave it: [`add_note`] resolves it (module docs).
    pub target: NoteTarget,
    pub region: Option<Region>,
    /// Trimmed when stored.
    pub text: String,
    pub by: Actor,
    /// RFC 3339 UTC.
    pub utc: String,
}

/// A change to a note; `by` and `utc` are who makes it and when.
#[derive(Debug, Clone, PartialEq)]
pub struct NoteChange {
    pub text: Option<String>,
    /// `Some(None)` removes the region: a whole-file note.
    pub region: Option<Option<Region>>,
    pub state: Option<NoteState>,
    pub by: Actor,
    /// RFC 3339 UTC.
    pub utc: String,
}

/// Why a note change was refused. Nothing was changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoteError {
    /// A target, region or text the rules refuse (`params.invalid`).
    Invalid(String),
    /// No stored note has this id (`note.unknown`).
    Unknown { id: String },
    /// The asset holds [`MAX_NOTES`] counted notes (`note.limit`).
    Limit,
    /// The caller may not change the text or region of, or remove, another kind's note
    /// (`caller.not_allowed`).
    NotAllowed(String),
    /// The manifest can't take the change as written: it holds an older `notes` value and a
    /// `notes_text` both, so the older value has nowhere to go, or its `notes_seq` or a stored
    /// id leaves no next id (`manifest.needs_repair`).
    NeedsRepair(String),
}

impl fmt::Display for NoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NoteError::Invalid(why) | NoteError::NotAllowed(why) | NoteError::NeedsRepair(why) => {
                f.write_str(why)
            }
            NoteError::Unknown { id } => write!(f, "The asset has no note `{id}`."),
            NoteError::Limit => write!(
                f,
                "The asset holds {MAX_NOTES} notes, the most it can hold; resolve-and-remove or \
                 remove one first."
            ),
        }
    }
}

impl std::error::Error for NoteError {}

/// The readable notes of `m`, in stored order: the objects of a `notes` list that have a
/// string `id`. A `notes` that is not a list is no region notes.
pub fn notes(m: &Manifest) -> Vec<Note> {
    match m.get(NOTES) {
        Some(Value::Array(list)) => list
            .iter()
            .filter_map(Value::as_object)
            .filter_map(Note::read)
            .collect(),
        _ => Vec::new(),
    }
}

/// What decides whether a note counts, read once from the manifest.
struct Places {
    sealed: Vec<Version>,
    /// The open runs' ids, lowercase.
    open_runs: Vec<String>,
}

/// The version a `hashes` key names: `v<version>/…`.
fn hashed_version(key: &str) -> Option<Version> {
    let (folder, _) = key.split_once('/')?;
    folder.strip_prefix('v')?.parse().ok()
}

impl Places {
    fn of(view: &ManifestView) -> Places {
        let mut sealed: Vec<Version> = view.approved_version.into_iter().collect();
        sealed.extend(
            view.candidate_runs
                .iter()
                .filter_map(|r| r.signed_off.as_ref().map(|s| s.version)),
        );
        sealed.extend(view.hashes.keys().filter_map(|k| hashed_version(k)));
        sealed.sort_unstable();
        sealed.dedup();
        let open_runs = view
            .candidate_runs
            .iter()
            .filter(|r| r.is_open())
            .map(|r| r.run_id.to_lowercase())
            .collect();
        Places { sealed, open_runs }
    }

    fn counts(&self, note: &Note) -> bool {
        match &note.target {
            Some(NoteTarget::Version { version, .. }) => self.sealed.contains(version),
            Some(NoteTarget::File { run_id, .. }) => {
                self.open_runs.contains(&run_id.to_lowercase())
            }
            None => false,
        }
    }
}

/// Whether `note` counts (P4c-R6, OD-20): its target is a sealed version of `m`, or a file of an
/// open run of `m`.
pub fn counted(m: &Manifest, note: &Note) -> bool {
    Places::of(&m.view()).counts(note)
}

/// The counted open notes of `m`: `AssetSummary.open_notes` and the tools' `open_notes`.
///
/// The core's index stores this and [`any_counted`] per asset. A change to what counts (which
/// notes are open, which places count) must raise `INDEX_SCHEMA_VERSION` in `lil-core`, or an
/// index built before the change keeps the old counts for every manifest not written since.
pub fn open_count(m: &Manifest) -> usize {
    let places = Places::of(&m.view());
    notes(m)
        .iter()
        .filter(|n| n.state == NoteState::Open && places.counts(n))
        .count()
}

/// Whether `m` has a counted note, open or resolved (`assets.query {notes: "any"}`): what
/// [`listed`]'s `counted` says of any note, without building each note's shown form.
pub fn any_counted(m: &Manifest) -> bool {
    let places = Places::of(&m.view());
    notes(m).iter().any(|n| places.counts(n))
}

/// Every readable note of `m` as `asset.get` lists it: the note as written, with `state` as it
/// was read (`open` or `resolved`), plus `counted`, and `untrusted: true` on a note by anyone
/// but you ([`Note::untrusted`]; ARCH-060).
pub fn listed(m: &Manifest) -> Vec<Value> {
    let places = Places::of(&m.view());
    notes(m)
        .iter()
        .map(|n| shown(n, places.counts(n)))
        .collect()
}

/// `note` as a result shows it: as written, with `state` as it was read ([`NoteState`]: a
/// stored value other than `resolved`, or none, is `open`), plus `counted`, and
/// `untrusted: true` when [`Note::untrusted`] (otherwise no `untrusted` key). The stored note
/// is not changed.
pub fn shown(note: &Note, counted: bool) -> Value {
    let mut out = note.fields.clone();
    out.insert("state".into(), Value::from(note.state.as_str()));
    out.insert("counted".into(), Value::Bool(counted));
    if note.untrusted() {
        out.insert("untrusted".into(), Value::Bool(true));
    } else {
        out.shift_remove("untrusted");
    }
    Value::Object(out)
}

/// `note` (an id of `m`) as a result shows it ([`shown`]); `None` for an unknown id.
pub fn shown_by_id(m: &Manifest, id: &str) -> Option<Value> {
    let places = Places::of(&m.view());
    notes(m)
        .into_iter()
        .find(|n| n.id == id)
        .map(|n| shown(&n, places.counts(&n)))
}

/// The text as stored: trimmed, 1 to [`MAX_NOTE_CHARS`] code points.
fn checked_text(text: &str) -> Result<String, NoteError> {
    let t = text.trim();
    let chars = t.chars().count();
    if chars == 0 {
        return Err(NoteError::Invalid(
            "A note's text is 1 to 2,000 characters after trimming; this one is empty.".into(),
        ));
    }
    if chars > MAX_NOTE_CHARS {
        return Err(NoteError::Invalid(format!(
            "A note's text is 1 to 2,000 characters after trimming; this one has {chars}."
        )));
    }
    Ok(t.to_string())
}

fn checked_region(region: Option<&Region>) -> Result<(), NoteError> {
    region.map_or(Ok(()), |r| r.check().map_err(NoteError::Invalid))
}

/// `s` without `prefix`, compared without regard to ASCII case.
fn strip_prefix_ascii<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &s[prefix.len()..])
}

/// The run folder of `run`, ending in `/`.
fn run_dir(run: &CandidateRun) -> String {
    let mut dir = run
        .path
        .clone()
        .unwrap_or_else(|| format!("candidates/{}/", run.run_id))
        .replace('\\', "/");
    if !dir.ends_with('/') {
        dir.push('/');
    }
    dir
}

/// The files version `v` holds: the paths inside `v<v>/` that `hashes` records.
fn held_files(view: &ManifestView, v: Version) -> Vec<String> {
    let prefix = format!("v{v}/");
    view.hashes
        .keys()
        .filter_map(|k| k.strip_prefix(&prefix))
        .map(str::to_string)
        .collect()
}

/// The display file of version `v` (Appendix H): the first `selected` name of the run signed off
/// as it; for a version no run signed off, its first renderable file at the top of its folder.
fn display_name(view: &ManifestView, v: Version) -> Option<String> {
    let signed = view
        .candidate_runs
        .iter()
        .rev()
        .filter(|r| r.signed_off.as_ref().is_some_and(|s| s.version == v))
        .find_map(|r| r.selected.first());
    if let Some(name) = signed {
        return Some(file_name(name).to_string());
    }
    held_files(view, v)
        .into_iter()
        .find(|f| !f.contains('/') && renderable(f))
}

/// The target `given` names, as it is stored (module docs).
fn resolve(
    view: &ManifestView,
    places: &Places,
    given: &NoteTarget,
) -> Result<NoteTarget, NoteError> {
    let fold = |s: &str| s.replace('\\', "/").to_lowercase();
    match given {
        NoteTarget::Version { version, file } => {
            if !places.sealed.contains(version) {
                return Err(NoteError::Invalid(format!(
                    "{version} is not a sealed version of `{}`; asset.get lists its versions.",
                    view.asset_id
                )));
            }
            let Some(file) = file else {
                return Ok(NoteTarget::Version {
                    version: *version,
                    file: None,
                });
            };
            let want = fold(file);
            if display_name(view, *version).is_some_and(|d| fold(&d) == want) {
                return Ok(NoteTarget::Version {
                    version: *version,
                    file: None,
                });
            }
            match held_files(view, *version)
                .into_iter()
                .find(|h| fold(h) == want)
            {
                Some(held) => Ok(NoteTarget::Version {
                    version: *version,
                    file: Some(held),
                }),
                None => Err(NoteError::Invalid(format!(
                    "Version {version} holds no file `{file}`."
                ))),
            }
        }
        NoteTarget::File { run_id, file } => {
            let Some(run) = view
                .candidate_runs
                .iter()
                .find(|r| r.run_id.eq_ignore_ascii_case(run_id))
            else {
                return Err(NoteError::Invalid(format!(
                    "`{}` has no candidate run `{run_id}`.",
                    view.asset_id
                )));
            };
            if !run.is_open() {
                return Err(NoteError::Invalid(format!(
                    "The run `{}` is not open: a note goes on a sealed version or a file of an \
                     open run.",
                    run.run_id
                )));
            }
            let dir = run_dir(run);
            let want = fold(file);
            let hits: Vec<&str> = run
                .files
                .iter()
                .map(|f| f.path.as_str())
                .filter(|path| {
                    let path = fold(path);
                    if want.contains('/') {
                        path == want || path.strip_prefix(&dir.to_lowercase()) == Some(&want)
                    } else {
                        file_name(&path) == want
                    }
                })
                .collect();
            match hits.as_slice() {
                [one] => {
                    let path = one.replace('\\', "/");
                    let inside = strip_prefix_ascii(&path, &dir).unwrap_or(&path).to_string();
                    Ok(NoteTarget::File {
                        run_id: run.run_id.clone(),
                        file: inside,
                    })
                }
                [] => Err(NoteError::Invalid(format!(
                    "The run `{}` has no file `{file}`.",
                    run.run_id
                ))),
                _ => Err(NoteError::Invalid(format!(
                    "`{file}` names more than one file of the run `{}`: name the file's path in \
                     the run folder.",
                    run.run_id
                ))),
            }
        }
    }
}

/// The number in a stored id of the minted shape, `n_` and exactly 8 lowercase hex digits.
/// Any other id has none: it stays stored and listed but doesn't feed the next id.
fn id_number(id: &str) -> Option<u64> {
    let hex = id.strip_prefix("n_")?;
    (hex.len() == 8 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        .then(|| u64::from_str_radix(hex, 16).ok())
        .flatten()
}

/// The stored `notes` list, for an edit: a copy, put back with [`put_list`].
fn list_of(m: &Manifest) -> Vec<Value> {
    match m.get(NOTES) {
        Some(Value::Array(list)) => list.clone(),
        _ => Vec::new(),
    }
}

/// Writes `list` back as `notes`, in place.
fn put_list(m: &mut Manifest, list: Vec<Value>) {
    m.set(NOTES, Value::Array(list));
}

/// The index in `list` of the note `id`, and the note.
fn find(list: &[Value], id: &str) -> Result<(usize, Note), NoteError> {
    list.iter()
        .enumerate()
        .find_map(|(i, v)| {
            let note = Note::read(v.as_object()?)?;
            (note.id == id).then_some((i, note))
        })
        .ok_or_else(|| NoteError::Unknown { id: id.to_string() })
}

/// Whether `by` may change the text or region of, or remove, `note` (P4c-R3).
fn may_edit(by: &Actor, note: &Note) -> bool {
    by.kind == ActorKind::Owner || note.by.as_ref().is_some_and(|b| b.kind == by.kind)
}

fn not_allowed(note: &Note) -> NoteError {
    NoteError::NotAllowed(format!(
        "The note `{}` is another's: you may resolve or reopen it, not change its text or region \
         or remove it.",
        note.id
    ))
}

/// Adds `note` to `m` (module docs) and returns it as stored. Its id is minted from
/// `notes_seq` (P4c-R40).
///
/// # Errors
/// [`NoteError::Invalid`] for a target that is neither a sealed version nor a file of an open
/// run (or names a file the version or run doesn't hold, or more than one), a region out of
/// bounds, or text that is empty or over 2,000 characters after trimming; [`NoteError::Limit`]
/// when the asset holds [`MAX_NOTES`] counted notes; [`NoteError::NeedsRepair`] for an older
/// `notes` value beside a `notes_text`, or when the next id would pass `n_ffffffff`.
pub fn add_note(m: &mut Manifest, note: NewNote) -> Result<Note, NoteError> {
    let text = checked_text(&note.text)?;
    checked_region(note.region.as_ref())?;
    let view = m.view();
    let places = Places::of(&view);
    let target = resolve(&view, &places, &note.target)?;
    let held = notes(m);
    if held.iter().filter(|n| places.counts(n)).count() >= MAX_NOTES {
        return Err(NoteError::Limit);
    }
    // An older `notes` value goes to `notes_text`, unchanged.
    let older = match m.get(NOTES) {
        None | Some(Value::Null | Value::Array(_)) => None,
        Some(other) => Some(other.clone()),
    };
    if older.is_some() && m.get(NOTES_TEXT).is_some_and(|v| !v.is_null()) {
        return Err(NoteError::NeedsRepair(
            "The manifest's `notes` is not a list of notes and it has a `notes_text` too; move \
             the older text out of `notes` first."
                .into(),
        ));
    }
    // Absent: 0. Present, it is a JSON `u64` or no id is minted.
    let seq = match m.get(NOTES_SEQ) {
        None => 0,
        Some(v) => v.as_u64().ok_or_else(|| {
            NoteError::NeedsRepair(
                "The manifest's `notes_seq` is not a whole number from 0; repair it before adding \
                 a note."
                    .into(),
            )
        })?,
    };
    let highest = held
        .iter()
        .filter_map(|n| id_number(&n.id))
        .max()
        .unwrap_or(0);
    let Some(number) = seq
        .max(highest)
        .checked_add(1)
        .filter(|n| *n <= MAX_ID_NUMBER)
    else {
        return Err(NoteError::NeedsRepair(
            "The manifest's `notes_seq` or a stored note id is at the last id there is \
             (n_ffffffff); no new note id can be minted."
                .into(),
        ));
    };
    let mut fields = Map::new();
    fields.insert("id".into(), Value::from(format!("n_{number:08x}")));
    fields.insert("target".into(), target.to_value());
    if let Some(region) = &note.region {
        fields.insert("region".into(), region.to_value());
    }
    fields.insert("text".into(), Value::from(text));
    fields.insert("state".into(), Value::from(NoteState::Open.as_str()));
    fields.insert("by".into(), note.by.to_value());
    fields.insert("utc".into(), Value::from(note.utc));

    if let Some(older) = older {
        m.set(NOTES_TEXT, older);
        m.set(NOTES, Value::Array(Vec::new()));
    }
    let mut list = list_of(m);
    list.push(Value::Object(fields.clone()));
    put_list(m, list);
    m.set(NOTES_SEQ, Value::from(number));
    Ok(Note::read(&fields).expect("a minted note has an id"))
}

/// Changes the note `id` of `m` (module docs) and returns it as stored. A `state` the note
/// already has changes nothing of its state; resolving records `resolved: {by, utc,
/// in_version?}` (P4c-R4), reopening removes `resolved`. When every given field equals the
/// stored one (the text after trimming, the region field by field, `region: None` on a note
/// with none, the same state), `m` is left untouched.
///
/// # Errors
/// [`NoteError::Unknown`] for an id `m` doesn't hold; [`NoteError::NotAllowed`] for a change of
/// `text` or `region` by a caller who doesn't own the note; [`NoteError::Invalid`] for no change
/// at all, a region out of bounds, or text the rules refuse.
pub fn update_note(m: &mut Manifest, id: &str, change: NoteChange) -> Result<Note, NoteError> {
    let mut list = list_of(m);
    let (at, note) = find(&list, id)?;
    if change.text.is_none() && change.region.is_none() && change.state.is_none() {
        return Err(NoteError::Invalid(
            "note.update changes at least one of text, region and state.".into(),
        ));
    }
    if (change.text.is_some() || change.region.is_some()) && !may_edit(&change.by, &note) {
        return Err(not_allowed(&note));
    }
    let text = change.text.as_deref().map(checked_text).transpose()?;
    if let Some(region) = &change.region {
        checked_region(region.as_ref())?;
    }
    // Every given field equal to the stored one (the text trimmed, the region field by field):
    // nothing changes, and `m` is left as it is.
    let unchanged = text.as_ref().is_none_or(|t| *t == note.text)
        && change.region.as_ref().is_none_or(|r| *r == note.region)
        && change.state.is_none_or(|s| s == note.state);
    if unchanged {
        return Ok(note);
    }
    let approved = m.view().approved_version;
    let Some(Value::Object(fields)) = list.get_mut(at) else {
        unreachable!("`find` read an object there");
    };
    if let Some(text) = text {
        fields.insert("text".into(), Value::from(text));
    }
    match change.region {
        None => {}
        Some(None) => {
            fields.shift_remove("region");
        }
        Some(Some(region)) => {
            fields.insert("region".into(), region.to_value());
        }
    }
    match change.state {
        Some(NoteState::Resolved) if note.state != NoteState::Resolved => {
            fields.insert("state".into(), Value::from(NoteState::Resolved.as_str()));
            let mut rec = Map::new();
            rec.insert("by".into(), change.by.to_value());
            rec.insert("utc".into(), Value::from(change.utc.as_str()));
            let in_version = match (&note.target, approved) {
                (Some(NoteTarget::Version { version, .. }), Some(approved))
                    if approved > *version =>
                {
                    Some(approved)
                }
                _ => None,
            };
            if let Some(v) = in_version {
                rec.insert("in_version".into(), Value::from(v.to_string()));
            }
            fields.insert("resolved".into(), Value::Object(rec));
        }
        Some(NoteState::Open) if note.state != NoteState::Open => {
            fields.insert("state".into(), Value::from(NoteState::Open.as_str()));
            fields.shift_remove("resolved");
        }
        _ => {}
    }
    let out = Note::read(fields).expect("the note keeps its id");
    put_list(m, list);
    Ok(out)
}

/// Removes the note `id` from `m` for `by` and returns it as it was.
///
/// # Errors
/// [`NoteError::Unknown`] for an id `m` doesn't hold; [`NoteError::NotAllowed`] when `by`
/// doesn't own the note (P4c-R3).
pub fn remove_note(m: &mut Manifest, id: &str, by: &Actor) -> Result<Note, NoteError> {
    let mut list = list_of(m);
    let (at, note) = find(&list, id)?;
    if !may_edit(by, &note) {
        return Err(not_allowed(&note));
    }
    list.remove(at);
    put_list(m, list);
    Ok(note)
}

/// Sign-off (Appendix J "Sign-off and maintenance"): the notes on the files `files` of run
/// `run_id` (names in the run folder, in `selected` order; the first is the version's display
/// file) go to `version`: `{version}` for the first, `{version, file}` for the others, `file`
/// the name in `files`. Other notes stay as they are. Returns how many moved.
pub fn move_notes_to_version(
    m: &mut Manifest,
    run_id: &str,
    files: &[String],
    version: &Version,
) -> usize {
    let mut list = list_of(m);
    let mut moved = 0;
    for value in &mut list {
        let Some(fields) = value.as_object_mut() else {
            continue;
        };
        let Some(NoteTarget::File { run_id: run, file }) =
            fields.get("target").and_then(NoteTarget::read)
        else {
            continue;
        };
        if fields.get("id").and_then(Value::as_str).is_none() || !run.eq_ignore_ascii_case(run_id) {
            continue;
        }
        let file = file.to_lowercase();
        let Some(i) = files.iter().position(|f| f.to_lowercase() == file) else {
            continue;
        };
        let target = NoteTarget::Version {
            version: *version,
            file: (i > 0).then(|| files[i].clone()),
        };
        fields.insert("target".into(), target.to_value());
        moved += 1;
    }
    if moved > 0 {
        put_list(m, list);
    }
    moved
}

/// Maintenance (Appendix J "Sign-off and maintenance"): removes every note on a file of run
/// `run_id`, whose files go to the trash. Returns how many went.
pub fn drop_run_notes(m: &mut Manifest, run_id: &str) -> usize {
    let mut list = list_of(m);
    let before = list.len();
    list.retain(|v| {
        let on_run = v
            .as_object()
            .and_then(Note::read)
            .and_then(|n| n.target)
            .is_some_and(|t| {
                matches!(t, NoteTarget::File { run_id: run, .. } if run.eq_ignore_ascii_case(run_id))
            });
        !on_run
    });
    let dropped = before - list.len();
    if dropped > 0 {
        put_list(m, list);
    }
    dropped
}

/// The copy of `m` a sealed version's `manifest.snapshot.json` holds (P4c-R10): without a
/// `notes` list and without `notes_seq`. A `notes` that is not a list, and `notes_text`, stay.
pub fn without_notes(m: &Manifest) -> Manifest {
    let mut out = m.clone();
    if matches!(out.get(NOTES), Some(Value::Array(_))) {
        out.remove(NOTES);
    }
    out.remove(NOTES_SEQ);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const SELECTED: &str = "r_20261101_0900";
    const REJECTED: &str = "r_20261102_0900";
    const OPEN: &str = "r_20261103_0900";

    fn sha(c: char) -> String {
        format!("sha256:{}", c.to_string().repeat(64))
    }

    /// Version 1.0.0 sealed from [`SELECTED`] (`a.png` its display file, `b.png` its second
    /// file; `c.png` left in the run), [`REJECTED`] with `d.png`, and [`OPEN`] with `e.png`,
    /// `sub/f.png` and `g.png`.
    fn manifest() -> Manifest {
        let text = json!({
            "schema_version": 1, "asset_id": "img_dock", "project": "sketchbook",
            "version": "1.0.0", "approved_version": "1.0.0", "status": "approved",
            "candidate_runs": [
                {"run_id": SELECTED, "path": format!("candidates/{SELECTED}/"), "status": "selected",
                 "files": [
                    {"path": format!("candidates/{SELECTED}/a.png"), "role": "candidate"},
                    {"path": format!("candidates/{SELECTED}/b.png"), "role": "candidate"},
                    {"path": format!("candidates/{SELECTED}/c.png"), "role": "candidate"}],
                 "selected": ["a.png", "b.png"],
                 "signed_off": {"by": "user", "date": "2026-11-01", "version": "1.0.0"}},
                {"run_id": REJECTED, "path": format!("candidates/{REJECTED}/"), "status": "rejected",
                 "files": [{"path": format!("candidates/{REJECTED}/d.png"), "role": "candidate"}]},
                {"run_id": OPEN, "path": format!("candidates/{OPEN}/"), "status": "open",
                 "files": [
                    {"path": format!("candidates/{OPEN}/e.png"), "role": "candidate"},
                    {"path": format!("candidates/{OPEN}/sub/f.png"), "role": "candidate"},
                    {"path": format!("candidates/{OPEN}/g.png"), "role": "candidate"}]}
            ],
            "hashes": {"v1.0.0/a.png": sha('a'), "v1.0.0/b.png": sha('b')}
        })
        .to_string();
        Manifest::parse(&text).unwrap().0
    }

    fn you() -> Actor {
        Actor {
            kind: ActorKind::Owner,
            task_id: None,
            conversation_id: None,
            session_id: None,
        }
    }

    fn agent() -> Actor {
        Actor {
            kind: ActorKind::ClaudeCode,
            ..you()
        }
    }

    fn on_version(file: Option<&str>) -> NoteTarget {
        NoteTarget::Version {
            version: Version::new(1, 0, 0),
            file: file.map(str::to_string),
        }
    }

    fn on_file(run: &str, file: &str) -> NoteTarget {
        NoteTarget::File {
            run_id: run.into(),
            file: file.into(),
        }
    }

    fn new(target: NoteTarget, text: &str) -> NewNote {
        NewNote {
            target,
            region: None,
            text: text.into(),
            by: you(),
            utc: "2026-12-01T10:00:00Z".into(),
        }
    }

    fn change(by: Actor) -> NoteChange {
        NoteChange {
            text: None,
            region: None,
            state: None,
            by,
            utc: "2026-12-02T10:00:00Z".into(),
        }
    }

    fn invalid(r: Result<Note, NoteError>) -> bool {
        matches!(r, Err(NoteError::Invalid(_)))
    }

    #[test] // spec: CORE-180
    fn a_region_outside_0_to_1_is_refused() {
        let point = |x, y| Region::Point { x, y };
        let rect = |x, y, w, h| Region::Rect { x, y, w, h };
        for ok in [
            point(0.0, 0.0),
            point(1.0, 1.0),
            point(0.25, 0.5),
            rect(0.0, 0.0, 1.0, 1.0),
            rect(0.1, 0.2, 0.3, 0.4),
            rect(0.25, 0.75, 0.0, 0.25),
            // A rectangle drawn to the edge as `w = 1 - x` passes in `f64`, with no slack.
            rect(0.1, 0.7, 1.0 - 0.1, 1.0 - 0.7),
            rect(0.3, 0.6, 1.0 - 0.3, 1.0 - 0.6),
        ] {
            assert_eq!(ok.check(), Ok(()), "{ok:?}");
        }
        for bad in [
            rect(0.5, 0.2, 0.6, 0.1),
            rect(0.1, 0.5, 0.1, 0.6),
            point(0.5, -0.1),
            point(1.5, 0.5),
            rect(0.1, -0.0001, 0.1, 0.1),
            point(f64::NAN, 0.5),
            rect(0.1, 0.1, f64::NAN, 0.1),
            point(f64::INFINITY, 0.0),
            rect(0.5, 0.5, -0.1, 0.1),
            rect(0.5, 0.5, 0.1, -0.1),
        ] {
            assert!(bad.check().is_err(), "{bad:?}");
        }
        // `add_note` and `update_note` refuse one, and change nothing.
        let mut m = manifest();
        let before = m.clone();
        let mut note = new(on_version(None), "Here");
        note.region = Some(rect(0.5, 0.2, 0.6, 0.1));
        assert!(invalid(add_note(&mut m, note)));
        assert_eq!(m, before);
        let id = add_note(&mut m, new(on_version(None), "Here")).unwrap().id;
        let before = m.clone();
        let mut c = change(you());
        c.region = Some(Some(point(0.5, -0.1)));
        assert!(invalid(update_note(&mut m, &id, c)));
        assert_eq!(m, before);
    }

    #[test] // spec: CORE-180
    fn text_is_trimmed_and_counted_in_characters() {
        let mut m = manifest();
        // 2,000 characters of four bytes each (two UTF-16 units each) pass, trimmed.
        let longest = "\u{1F642}".repeat(2000);
        let note = add_note(&mut m, new(on_version(None), &format!("  \t{longest}\n "))).unwrap();
        assert_eq!(note.text, longest);
        assert_eq!(notes(&m)[0].text, longest);
        let before = m.clone();
        for bad in ["\u{1F642}".repeat(2001), "  \n\t ".into(), String::new()] {
            assert!(
                invalid(add_note(&mut m, new(on_version(None), &bad))),
                "{bad:?}"
            );
            let mut c = change(you());
            c.text = Some(bad.clone());
            assert!(invalid(update_note(&mut m, &note.id, c)), "{bad:?}");
        }
        assert_eq!(m, before);
        let mut c = change(you());
        c.text = Some(" Shorter ".into());
        assert_eq!(update_note(&mut m, &note.id, c).unwrap().text, "Shorter");
    }

    #[test] // spec: CORE-180
    fn ids_come_from_notes_seq_and_never_return() {
        let mut m = manifest();
        let ids: Vec<String> = (0..3)
            .map(|i| {
                add_note(&mut m, new(on_version(None), &format!("n{i}")))
                    .unwrap()
                    .id
            })
            .collect();
        assert_eq!(ids, ["n_00000001", "n_00000002", "n_00000003"]);
        assert_eq!(m.get("notes_seq"), Some(&json!(3)));
        remove_note(&mut m, "n_00000003", &you()).unwrap();
        let next = add_note(&mut m, new(on_version(None), "four")).unwrap().id;
        assert_eq!(next, "n_00000004", "a removed id never returns");
        assert_eq!(m.get("notes_seq"), Some(&json!(4)));

        // `notes_seq` missing: one past the highest stored id.
        let mut m = manifest();
        let stored = json!({"id": "n_0000001f", "target": {"version": "1.0.0"}, "text": "old",
                            "state": "open", "by": {"kind": "owner"}, "utc": "2026-11-01T00:00:00Z"});
        m.set("notes", json!([stored]));
        assert_eq!(
            add_note(&mut m, new(on_version(None), "x")).unwrap().id,
            "n_00000020"
        );
        assert_eq!(m.get("notes_seq"), Some(&json!(32)));
        // `notes_seq` lower than a stored id: still one past the highest.
        let mut m = manifest();
        m.set("notes", json!([stored]));
        m.set("notes_seq", json!(3));
        assert_eq!(
            add_note(&mut m, new(on_version(None), "x")).unwrap().id,
            "n_00000020"
        );
        // `notes_seq` higher than every stored id: one past it.
        let mut m = manifest();
        m.set("notes_seq", json!(255));
        assert_eq!(
            add_note(&mut m, new(on_version(None), "x")).unwrap().id,
            "n_00000100"
        );
    }

    /// A stored note at `id`, on version 1.0.0.
    fn stored_note(id: &str) -> Value {
        json!({"id": id, "target": {"version": "1.0.0"}, "text": "old", "state": "open",
               "by": {"kind": "owner"}, "utc": "2026-11-01T00:00:00Z"})
    }

    #[test] // spec: CORE-180
    fn a_notes_seq_that_is_not_a_u64_mints_no_id() {
        for seq in [json!(3.0), json!("3"), json!(-1), Value::Null, json!(1e20)] {
            let mut m = manifest();
            m.set(
                "notes",
                json!([stored_note("n_00000001"), stored_note("n_00000002")]),
            );
            m.set("notes_seq", seq.clone());
            let before = m.clone();
            let r = add_note(&mut m, new(on_version(None), "x"));
            assert!(matches!(r, Err(NoteError::NeedsRepair(_))), "{seq}: {r:?}");
            assert_eq!(m, before, "{seq}");
            // Reads, updates and removals don't depend on it.
            assert_eq!(listed(&m).len(), 2, "{seq}");
            let mut c = change(you());
            c.state = Some(NoteState::Resolved);
            update_note(&mut m, "n_00000001", c).unwrap();
            remove_note(&mut m, "n_00000002", &you()).unwrap();
            assert_eq!(m.get("notes_seq"), Some(&seq), "{seq}");
        }
        // Absent: 0, as before.
        let mut m = manifest();
        assert_eq!(
            add_note(&mut m, new(on_version(None), "x")).unwrap().id,
            "n_00000001"
        );
    }

    #[test] // spec: CORE-180
    fn no_id_is_minted_past_n_ffffffff() {
        // The last id there is can still be minted.
        let mut m = manifest();
        m.set("notes_seq", json!(0xffff_fffe_u64));
        assert_eq!(
            add_note(&mut m, new(on_version(None), "x")).unwrap().id,
            "n_ffffffff"
        );
        // Past it: refused, with nothing changed and no overflow.
        let seq_max = |seq: Value| {
            let mut m = manifest();
            m.set("notes_seq", seq);
            m
        };
        let id_max = {
            let mut m = manifest();
            m.set("notes", json!([stored_note("n_ffffffff")]));
            m
        };
        for mut m in [
            seq_max(json!(u64::MAX)),
            seq_max(json!(0xffff_ffff_u64)),
            id_max,
        ] {
            let before = m.clone();
            let r = add_note(&mut m, new(on_version(None), "x"));
            assert!(matches!(r, Err(NoteError::NeedsRepair(_))), "{r:?}");
            assert_eq!(m, before);
        }
        // An id not of the minted shape stays stored and listed but doesn't feed the next id.
        let mut m = manifest();
        let odd = ["n_ffffffffffffffff", "n_0000001F", "n_1f", "n_+0000001"];
        m.set(
            "notes",
            Value::Array(odd.iter().map(|id| stored_note(id)).collect()),
        );
        assert_eq!(
            add_note(&mut m, new(on_version(None), "x")).unwrap().id,
            "n_00000001"
        );
        let ids: Vec<String> = notes(&m).into_iter().map(|n| n.id).collect();
        assert_eq!(ids[..4], odd);
        assert_eq!(listed(&m).len(), 5);
    }

    #[test] // spec: CORE-180
    fn the_501st_counted_note_is_refused() {
        let mut m = manifest();
        let stored: Vec<Value> = (1..=510)
            .map(|n| {
                let target = if n <= 500 {
                    json!({"version": "1.0.0"})
                } else {
                    json!({"run_id": REJECTED, "file": "d.png"})
                };
                json!({"id": format!("n_{n:08x}"), "target": target, "text": format!("note {n}"),
                       "state": "open", "by": {"kind": "owner"}, "utc": "2026-11-01T00:00:00Z"})
            })
            .collect();
        m.set("notes", Value::from(stored));
        assert_eq!(open_count(&m), 500, "the rejected run's ten don't count");
        let before = m.clone();
        assert_eq!(
            add_note(&mut m, new(on_file(OPEN, "e.png"), "one more")),
            Err(NoteError::Limit)
        );
        // A note on the rejected run's file isn't reachable: its target is no open run.
        assert!(invalid(add_note(
            &mut m,
            new(on_file(REJECTED, "d.png"), "one more")
        )));
        assert_eq!(m, before);
        // A resolved counted note still counts towards the limit.
        let mut c = change(you());
        c.state = Some(NoteState::Resolved);
        update_note(&mut m, "n_00000001", c).unwrap();
        assert_eq!(
            add_note(&mut m, new(on_version(None), "one more")),
            Err(NoteError::Limit)
        );
        remove_note(&mut m, "n_00000002", &you()).unwrap();
        assert!(add_note(&mut m, new(on_version(None), "room again")).is_ok());
    }

    #[test] // spec: CORE-180
    fn counted_follows_od_20() {
        let mut m = manifest();
        m.set(
            "notes",
            json!([
                {"id": "n_00000001", "target": {"version": "1.0.0"}},
                {"id": "n_00000002", "target": {"version": "1.0.0", "file": "b.png"}},
                {"id": "n_00000003", "target": {"run_id": OPEN, "file": "e.png"}},
                {"id": "n_00000004", "target": {"run_id": REJECTED, "file": "d.png"}},
                {"id": "n_00000005", "target": {"run_id": SELECTED, "file": "c.png"}},
                {"id": "n_00000006", "target": {"version": "2.0.0"}},
                {"id": "n_00000007", "target": "nowhere"},
                {"id": "n_00000008", "target": {"run_id": OPEN, "file": "e.png"}, "state": "resolved"}
            ]),
        );
        let got: Vec<(String, bool)> = notes(&m)
            .iter()
            .map(|n| (n.id.clone(), counted(&m, n)))
            .collect();
        let want: Vec<(String, bool)> = [
            ("n_00000001", true),
            ("n_00000002", true),
            ("n_00000003", true),
            ("n_00000004", false),
            ("n_00000005", false),
            ("n_00000006", false),
            ("n_00000007", false),
            ("n_00000008", true),
        ]
        .iter()
        .map(|(id, c)| (id.to_string(), *c))
        .collect();
        assert_eq!(got, want);
        // Open and counted: the resolved one and the uncounted ones are left out.
        assert_eq!(open_count(&m), 3);
        // A trashed open run doesn't count either.
        let mut trashed = m.clone();
        for run in trashed.runs_mut() {
            if run.get("run_id") == Some(&json!(OPEN)) {
                run.insert("trashed_utc".into(), json!("2026-12-01T00:00:00Z"));
            }
        }
        assert_eq!(open_count(&trashed), 2);
        // `listed` says so, and tags a note by anyone but you.
        m.set(
            "notes",
            json!([
                {"id": "n_00000001", "target": {"version": "1.0.0"}, "by": {"kind": "owner"}},
                {"id": "n_00000002", "target": {"version": "1.0.0"}, "by": {"kind": "claude_code"}},
                {"id": "n_00000003", "target": {"run_id": REJECTED, "file": "d.png"},
                 "untrusted": true, "by": {"kind": "owner"}},
                {"id": "n_00000004", "target": {"version": "1.0.0"}}
            ]),
        );
        let shown = listed(&m);
        assert_eq!(shown[0]["counted"], true);
        assert!(shown[0].get("untrusted").is_none());
        assert_eq!(shown[1]["untrusted"], true);
        assert_eq!(shown[2]["counted"], false);
        assert!(
            shown[2].get("untrusted").is_none(),
            "a stored key isn't believed"
        );
        assert_eq!(shown[3]["untrusted"], true, "no `by` reads as untrusted");
    }

    #[test] // spec: CORE-180
    fn any_counted_agrees_with_listed() {
        let open = json!([{"id": "n_00000001", "target": {"version": "1.0.0"}}]);
        let resolved_only = json!([
            {"id": "n_00000001", "target": {"run_id": OPEN, "file": "e.png"}, "state": "resolved"}
        ]);
        let only_uncounted = json!([
            {"id": "n_00000001", "target": {"run_id": REJECTED, "file": "d.png"}},
            {"id": "n_00000002", "target": {"run_id": SELECTED, "file": "c.png"}},
            {"id": "n_00000003", "target": {"version": "2.0.0"}},
            {"id": "n_00000004", "target": "nowhere"}
        ]);
        for (what, notes, want) in [
            ("open", Some(open), true),
            ("resolved only", Some(resolved_only), true),
            ("only uncounted", Some(only_uncounted), false),
            ("none", None, false),
            ("an older free-text notes", Some(json!("free text")), false),
        ] {
            let mut m = manifest();
            if let Some(notes) = notes {
                m.set("notes", notes);
            }
            let by_listed = listed(&m).iter().any(|n| n["counted"] == true);
            assert_eq!(any_counted(&m), by_listed, "{what}");
            assert_eq!(any_counted(&m), want, "{what}");
        }
    }

    #[test] // spec: CORE-180
    fn a_listed_note_carries_the_state_it_was_read_as() {
        let mut m = manifest();
        m.set(
            "notes",
            json!([
                {"id": "n_00000001", "target": {"version": "1.0.0"}, "state": "OPEN"},
                {"id": "n_00000002", "target": {"version": "1.0.0"}, "state": "closed"},
                {"id": "n_00000003", "target": {"version": "1.0.0"}},
                {"id": "n_00000004", "target": {"version": "1.0.0"}, "state": 5},
                {"id": "n_00000005", "target": {"version": "1.0.0"}, "state": "resolved"}
            ]),
        );
        let before = m.to_text();
        let shown = listed(&m);
        let states: Vec<&Value> = shown.iter().map(|n| &n["state"]).collect();
        assert_eq!(
            states,
            [
                &json!("open"),
                &json!("open"),
                &json!("open"),
                &json!("open"),
                &json!("resolved")
            ]
        );
        let open = shown
            .iter()
            .filter(|n| n["state"] == "open" && n["counted"] == true)
            .count();
        assert_eq!(open, open_count(&m));
        assert_eq!(
            shown_by_id(&m, "n_00000002").unwrap()["state"],
            "open",
            "a single note shows the same"
        );
        assert_eq!(m.to_text(), before, "a read rewrites nothing");
    }

    #[test] // spec: CORE-180
    fn version_targets_name_the_display_file_by_the_version_alone() {
        let mut m = manifest();
        // The display file, named or not, is `{version}`; another file the version holds is
        // `{version, file}`, as recorded; one it doesn't hold is refused.
        for (given, stored) in [
            (None, json!({"version": "1.0.0"})),
            (Some("a.png"), json!({"version": "1.0.0"})),
            (Some("A.PNG"), json!({"version": "1.0.0"})),
            (Some("b.png"), json!({"version": "1.0.0", "file": "b.png"})),
            (Some("B.png"), json!({"version": "1.0.0", "file": "b.png"})),
        ] {
            let note = add_note(&mut m, new(on_version(given), "x")).unwrap();
            assert_eq!(note.fields["target"], stored, "{given:?}");
        }
        let before = m.clone();
        for file in ["c.png", "v1.0.0/a.png", "zz.png"] {
            assert!(
                invalid(add_note(&mut m, new(on_version(Some(file)), "x"))),
                "{file}"
            );
        }
        let unsealed = NoteTarget::Version {
            version: Version::new(1, 1, 0),
            file: None,
        };
        assert!(invalid(add_note(&mut m, new(unsealed, "x"))));
        assert_eq!(m, before);

        // A run's file: by its bare name when one file has it, else its path in the run folder
        // or from the asset folder; stored as its path in the run folder.
        for (given, stored) in [
            ("e.png", "e.png"),
            ("E.PNG", "e.png"),
            ("f.png", "sub/f.png"),
            ("sub/f.png", "sub/f.png"),
            (r"sub\f.png", "sub/f.png"),
            (&format!("candidates/{OPEN}/g.png") as &str, "g.png"),
        ] {
            let note = add_note(&mut m, new(on_file(OPEN, given), "x")).unwrap();
            assert_eq!(
                note.fields["target"],
                json!({"run_id": OPEN, "file": stored}),
                "{given}"
            );
        }
        let before = m.clone();
        for target in [
            on_file(OPEN, "missing.png"),
            on_file("r_20990101_0000", "e.png"),
            on_file(SELECTED, "c.png"),
            on_file(REJECTED, "d.png"),
        ] {
            assert!(
                invalid(add_note(&mut m, new(target.clone(), "x"))),
                "{target:?}"
            );
        }
        // A bare name two files of the run have.
        let mut twice = m.clone();
        for run in twice.runs_mut() {
            if run.get("run_id") == Some(&json!(OPEN))
                && let Some(Value::Array(files)) = run.get_mut("files")
            {
                files.push(json!({"path": format!("candidates/{OPEN}/other/f.png"),
                                  "role": "candidate"}));
            }
        }
        assert!(invalid(add_note(
            &mut twice,
            new(on_file(OPEN, "f.png"), "x")
        )));
        assert_eq!(m, before);
    }

    /// Plan 4c follow-up, row 34 (N3): a stored target whose `file` isn't text is no target,
    /// never a note on the whole version.
    #[test] // spec: CORE-180
    fn a_target_whose_file_isnt_text_is_no_target() {
        for file in [
            json!(5),
            json!(null),
            json!(["a.png"]),
            json!({"path": "a.png"}),
        ] {
            let stored = json!({"version": "1.0.0", "file": file});
            assert_eq!(NoteTarget::read(&stored), None, "{stored}");
            let stored = json!({"run_id": OPEN, "file": file});
            assert_eq!(NoteTarget::read(&stored), None, "{stored}");
        }
        assert_eq!(
            NoteTarget::read(&json!({"version": "1.0.0"})),
            Some(on_version(None))
        );
        assert_eq!(
            NoteTarget::read(&json!({"version": "1.0.0", "file": "a.png"})),
            Some(on_version(Some("a.png")))
        );
    }

    #[test] // spec: CORE-180
    fn move_notes_to_version_retargets_only_the_chosen_files() {
        let mut m = manifest();
        let rect = Region::Rect {
            x: 0.1,
            y: 0.1,
            w: 0.5,
            h: 0.5,
        };
        let mut on_e = new(on_file(OPEN, "e.png"), "display");
        on_e.region = Some(rect);
        let e = add_note(&mut m, on_e).unwrap().id;
        let g = add_note(&mut m, new(on_file(OPEN, "G.png"), "second"))
            .unwrap()
            .id;
        let f = add_note(&mut m, new(on_file(OPEN, "sub/f.png"), "left"))
            .unwrap()
            .id;
        let v = add_note(&mut m, new(on_version(None), "on 1.0.0"))
            .unwrap()
            .id;
        // A note on another run's file of the same name as a chosen file.
        let other = "n_00000099";
        let mut list = list_of(&m);
        list.push(
            json!({"id": other, "target": {"run_id": REJECTED, "file": "e.png"},
                         "text": "same name", "state": "open", "by": {"kind": "owner"},
                         "utc": "2026-11-01T00:00:00Z"}),
        );
        put_list(&mut m, list);

        let files = vec!["e.png".to_string(), "g.png".to_string()];
        let moved =
            move_notes_to_version(&mut m, &OPEN.to_uppercase(), &files, &Version::new(1, 1, 0));
        assert_eq!(moved, 2);
        let target =
            |id: &str| notes(&m).into_iter().find(|n| n.id == id).unwrap().fields["target"].clone();
        assert_eq!(target(&e), json!({"version": "1.1.0"}));
        assert_eq!(target(&g), json!({"version": "1.1.0", "file": "g.png"}));
        assert_eq!(target(&f), json!({"run_id": OPEN, "file": "sub/f.png"}));
        assert_eq!(target(&v), json!({"version": "1.0.0"}));
        assert_eq!(target(other), json!({"run_id": REJECTED, "file": "e.png"}));
        // The region and the rest stay.
        let moved = notes(&m).into_iter().find(|n| n.id == e).unwrap();
        assert_eq!(moved.region, Some(rect));
        assert_eq!(moved.text, "display");
        // A run with no notes on those names moves nothing.
        let before = m.clone();
        assert_eq!(
            move_notes_to_version(&mut m, SELECTED, &files, &Version::new(1, 2, 0)),
            0
        );
        assert_eq!(m, before);
    }

    #[test] // spec: CORE-180, CORE-032
    fn drop_run_notes_removes_only_that_run() {
        let mut m = manifest();
        m.set(
            "notes",
            json!([
                {"id": "n_00000001", "target": {"run_id": REJECTED, "file": "d.png"}},
                {"id": "n_00000002", "target": {"run_id": OPEN, "file": "e.png"}},
                {"id": "n_00000003", "target": {"run_id": "R_20261102_0900", "file": "x.png"}},
                {"id": "n_00000004", "target": {"version": "1.0.0"}},
                "not a note"
            ]),
        );
        m.set("notes_seq", json!(4));
        assert_eq!(drop_run_notes(&mut m, REJECTED), 2);
        assert_eq!(
            m.get("notes"),
            Some(&json!([
                {"id": "n_00000002", "target": {"run_id": OPEN, "file": "e.png"}},
                {"id": "n_00000004", "target": {"version": "1.0.0"}},
                "not a note"
            ]))
        );
        assert_eq!(
            m.get("notes_seq"),
            Some(&json!(4)),
            "ids still never return"
        );
        let before = m.clone();
        assert_eq!(drop_run_notes(&mut m, REJECTED), 0);
        assert_eq!(m, before);
    }

    #[test] // spec: CORE-180
    fn resolving_sets_in_version_only_when_approved_is_later() {
        let mut m = manifest();
        let on_v1 = add_note(&mut m, new(on_version(None), "v1")).unwrap().id;
        let on_run = add_note(&mut m, new(on_file(OPEN, "e.png"), "run"))
            .unwrap()
            .id;
        let resolve = |m: &mut Manifest, id: &str, by: Actor| {
            let mut c = change(by);
            c.state = Some(NoteState::Resolved);
            update_note(m, id, c).unwrap()
        };
        // The approved version is the note's own: no `in_version`.
        let r = resolve(&mut m, &on_v1, you());
        assert_eq!(r.state, NoteState::Resolved);
        let rec = r.resolved.clone().unwrap();
        assert_eq!(rec.in_version, None);
        assert_eq!(rec.by.unwrap().kind, ActorKind::Owner);
        assert_eq!(
            r.fields["resolved"],
            json!({"by": {"kind": "owner"}, "utc": "2026-12-02T10:00:00Z"})
        );
        // Reopened: `resolved` goes.
        let mut c = change(agent());
        c.state = Some(NoteState::Open);
        let reopened = update_note(&mut m, &on_v1, c).unwrap();
        assert_eq!(reopened.state, NoteState::Open);
        assert!(!reopened.fields.contains_key("resolved"));
        // A later approved version fixed it.
        m.set("approved_version", json!("1.2.0"));
        let r = resolve(&mut m, &on_v1, agent());
        assert_eq!(r.resolved.unwrap().in_version, Some(Version::new(1, 2, 0)));
        // Never for a note on a candidate file.
        let r = resolve(&mut m, &on_run, you());
        assert_eq!(r.resolved.unwrap().in_version, None);
        // Resolving a resolved note changes nothing of it.
        let before = m.clone();
        resolve(&mut m, &on_run, agent());
        assert_eq!(m, before);
    }

    #[test] // spec: CORE-180
    fn an_agent_sets_any_notes_state_but_edits_only_its_own() {
        let mut m = manifest();
        let mine = add_note(&mut m, new(on_version(None), "yours")).unwrap().id;
        let mut theirs = new(on_version(None), "an agent's");
        theirs.by = agent();
        let theirs = add_note(&mut m, theirs).unwrap().id;
        let before = m.clone();
        let mut c = change(agent());
        c.text = Some("changed".into());
        assert!(matches!(
            update_note(&mut m, &mine, c),
            Err(NoteError::NotAllowed(_))
        ));
        let mut c = change(agent());
        c.region = Some(None);
        assert!(matches!(
            update_note(&mut m, &mine, c),
            Err(NoteError::NotAllowed(_))
        ));
        assert!(matches!(
            remove_note(&mut m, &mine, &agent()),
            Err(NoteError::NotAllowed(_))
        ));
        // Another agent kind can't edit this agent's note either.
        let cli = Actor {
            kind: ActorKind::Cli,
            ..you()
        };
        assert!(matches!(
            remove_note(&mut m, &theirs, &cli),
            Err(NoteError::NotAllowed(_))
        ));
        assert_eq!(m, before);
        let mut c = change(agent());
        c.state = Some(NoteState::Resolved);
        assert!(update_note(&mut m, &mine, c).is_ok());
        let mut c = change(agent());
        c.text = Some("edited".into());
        assert_eq!(update_note(&mut m, &theirs, c).unwrap().text, "edited");
        let mut c = change(you());
        c.text = Some("yours now".into());
        assert_eq!(update_note(&mut m, &theirs, c).unwrap().text, "yours now");
        assert!(remove_note(&mut m, &theirs, &you()).is_ok());
        assert_eq!(
            remove_note(&mut m, &theirs, &you()),
            Err(NoteError::Unknown { id: theirs.clone() })
        );
        assert_eq!(
            update_note(&mut m, "n_000000ff", change(you())),
            Err(NoteError::Unknown {
                id: "n_000000ff".into()
            })
        );
    }

    #[test] // spec: CORE-180
    fn unknown_note_fields_round_trip() {
        let mut m = manifest();
        m.set(
            "notes",
            json!([{"id": "n_00000001", "x_before": 1, "target": {"run_id": OPEN, "file": "e.png",
                    "x_target": true}, "text": "old", "state": "open", "by": {"kind": "owner", "x_by": 2},
                    "utc": "2026-11-01T00:00:00Z", "x_after": [3]}]),
        );
        let mut c = change(you());
        c.text = Some("new".into());
        c.region = Some(Some(Region::Point { x: 0.5, y: 0.5 }));
        update_note(&mut m, "n_00000001", c).unwrap();
        let mut c = change(you());
        c.state = Some(NoteState::Resolved);
        update_note(&mut m, "n_00000001", c).unwrap();
        let stored = &m.get("notes").unwrap()[0];
        let keys: Vec<&str> = stored
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "id", "x_before", "target", "text", "state", "by", "utc", "x_after", "region",
                "resolved"
            ]
        );
        assert_eq!(stored["x_after"], json!([3]));
        assert_eq!(stored["by"]["x_by"], 2);
        assert_eq!(stored["text"], "new");
        // The text round-trips through `to_text` and `parse`.
        let (again, _) = Manifest::parse(&m.to_text()).unwrap();
        assert_eq!(again, m);
        // A sign-off rewrites only the target.
        move_notes_to_version(&mut m, OPEN, &["e.png".to_string()], &Version::new(1, 1, 0));
        let stored = &m.get("notes").unwrap()[0];
        assert_eq!(stored["target"], json!({"version": "1.1.0"}));
        assert_eq!(stored["x_before"], 1);
    }

    #[test] // spec: CORE-180
    fn an_older_notes_value_moves_to_notes_text() {
        let mut m = manifest();
        m.set("notes", json!("Ünïcödé space"));
        assert!(notes(&m).is_empty());
        assert_eq!(open_count(&m), 0);
        let keys_before: Vec<String> = m.as_map().keys().cloned().collect();
        add_note(&mut m, new(on_version(None), "first")).unwrap();
        assert_eq!(m.get("notes_text"), Some(&json!("Ünïcödé space")));
        assert_eq!(notes(&m).len(), 1);
        let keys: Vec<String> = m.as_map().keys().cloned().collect();
        assert_eq!(
            keys[..keys_before.len()],
            keys_before[..],
            "`notes` keeps its place"
        );
        // `null` is absent: a list in place, nothing moved.
        let mut m = manifest();
        m.set("notes", Value::Null);
        add_note(&mut m, new(on_version(None), "first")).unwrap();
        assert!(m.get("notes_text").is_none());
        // An older value beside a `notes_text` has nowhere to go.
        let mut m = manifest();
        m.set("notes", json!({"free": "text"}));
        m.set("notes_text", json!("kept"));
        let before = m.clone();
        assert!(matches!(
            add_note(&mut m, new(on_version(None), "first")),
            Err(NoteError::NeedsRepair(_))
        ));
        assert_eq!(m, before);
    }

    #[test] // spec: CORE-180
    fn the_snapshot_copy_has_no_region_notes() {
        let mut m = manifest();
        add_note(&mut m, new(on_version(None), "first")).unwrap();
        let copy = without_notes(&m);
        assert!(copy.get("notes").is_none());
        assert!(copy.get("notes_seq").is_none());
        assert!(m.get("notes").is_some(), "the live manifest keeps them");
        // An older `notes` value and `notes_text` are copied as other fields are.
        let mut m = manifest();
        m.set("notes", json!("free text"));
        m.set("notes_text", json!("older"));
        let copy = without_notes(&m);
        assert_eq!(copy.get("notes"), Some(&json!("free text")));
        assert_eq!(copy.get("notes_text"), Some(&json!("older")));
    }
}
