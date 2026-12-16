//! Who made a run, a take or an edit, and whether an outside file is trusted (Appendix H
//! "Attribution" and "Trust"; CORE-023, CORE-034, CORE-051, ARCH-060; P4b-R16, P4b-R28).
//!
//! [`Actor`] is the `actor` of `candidate_runs[]`, `candidate_runs[].files[]`, `human_edits[]`
//! and redirects. [`TrustRecord`] is a value of the manifest's top-level `trust` map, keyed by
//! asset-relative path; a file with no entry was made by the suite and counts as trusted.

use serde_json::{Map, Value};

use crate::manifest::{Manifest, Obj, Reader, esc, set_opt, set_utc_object};

/// `actor.kind`. The set is open on read: a kind this suite doesn't know is kept, unchanged,
/// as [`ActorKind::Other`] and written back as it was.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ActorKind {
    Owner,
    Tether,
    Director,
    ClaudeCode,
    Cli,
    Core,
    Other(String),
}

impl ActorKind {
    /// The wire value: `owner`, `tether`, `director`, `claude_code`, `cli`, `core`, or the
    /// unknown value as read.
    pub fn as_str(&self) -> &str {
        match self {
            ActorKind::Owner => "owner",
            ActorKind::Tether => "tether",
            ActorKind::Director => "director",
            ActorKind::ClaudeCode => "claude_code",
            ActorKind::Cli => "cli",
            ActorKind::Core => "core",
            ActorKind::Other(s) => s,
        }
    }

    /// Reads a wire value; never fails.
    pub fn from_wire(s: &str) -> ActorKind {
        match s {
            "owner" => ActorKind::Owner,
            "tether" => ActorKind::Tether,
            "director" => ActorKind::Director,
            "claude_code" => ActorKind::ClaudeCode,
            "cli" => ActorKind::Cli,
            "core" => ActorKind::Core,
            other => ActorKind::Other(other.to_string()),
        }
    }
}

/// `{kind, task_id?, conversation_id?, session_id?}` (P4b-R16).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Actor {
    pub kind: ActorKind,
    pub task_id: Option<String>,
    pub conversation_id: Option<String>,
    pub session_id: Option<String>,
}

impl Actor {
    /// The JSON form: `kind`, then the ids that are set.
    pub fn to_value(&self) -> Value {
        let mut map = Map::new();
        self.write_into(&mut map);
        Value::Object(map)
    }

    /// Writes the actor into an existing object in place: each key keeps its position, an id
    /// that isn't set is removed by shifting, and keys this suite doesn't know stay.
    pub(crate) fn write_into(&self, map: &mut Map<String, Value>) {
        map.insert("kind".into(), Value::from(self.kind.as_str()));
        for (key, value) in [
            ("task_id", &self.task_id),
            ("conversation_id", &self.conversation_id),
            ("session_id", &self.session_id),
        ] {
            set_opt(map, key, value.as_deref().map(Value::from));
        }
    }

    /// The actor at `key` of `o`, leniently: absent or `null` is none, and an actor without a
    /// string `kind` is none with a warning.
    pub(crate) fn read(r: &mut Reader, o: Obj<'_>, key: &str) -> Option<Actor> {
        let at = Reader::ptr(o, key);
        match Reader::field(o, key)? {
            Value::Object(map) => {
                let a = Obj { map, at: &at };
                let Some(kind) = Reader::req_str(a, "kind") else {
                    r.warn(at.clone(), "ignored: `kind` is required");
                    return None;
                };
                Some(Actor {
                    kind: ActorKind::from_wire(&kind),
                    task_id: r.opt_str(a, "task_id"),
                    conversation_id: r.opt_str(a, "conversation_id"),
                    session_id: r.opt_str(a, "session_id"),
                })
            }
            _ => {
                r.warn(at, "expected an object");
                None
            }
        }
    }
}

/// `TrustRecord.state`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrustState {
    Trusted,
    Untrusted,
}

impl TrustState {
    /// The wire value.
    pub fn as_str(self) -> &'static str {
        match self {
            TrustState::Trusted => "trusted",
            TrustState::Untrusted => "untrusted",
        }
    }
}

/// Where an untrusted file came from: `import`, `collect`, `inbox` or `derived`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrustSourceKind {
    Import,
    Collect,
    Inbox,
    Derived,
}

impl TrustSourceKind {
    pub const ALL: [TrustSourceKind; 4] = [
        TrustSourceKind::Import,
        TrustSourceKind::Collect,
        TrustSourceKind::Inbox,
        TrustSourceKind::Derived,
    ];

    /// The wire value.
    pub fn as_str(self) -> &'static str {
        match self {
            TrustSourceKind::Import => "import",
            TrustSourceKind::Collect => "collect",
            TrustSourceKind::Inbox => "inbox",
            TrustSourceKind::Derived => "derived",
        }
    }
}

/// A `TrustRecord.sources` entry: `{kind, ref}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustSource {
    pub kind: TrustSourceKind,
    pub r#ref: String,
}

impl TrustSource {
    /// The JSON form.
    pub fn to_value(&self) -> Value {
        let mut m = Map::new();
        m.insert("kind".into(), Value::from(self.kind.as_str()));
        m.insert("ref".into(), Value::from(self.r#ref.as_str()));
        Value::Object(m)
    }

    /// A source element: `None` unless it is an object with a known `kind` and a string `ref`.
    fn from_value(value: &Value) -> Option<TrustSource> {
        let kind = value.get("kind")?.as_str()?;
        let kind = TrustSourceKind::ALL
            .into_iter()
            .find(|t| t.as_str() == kind)?;
        let r#ref = value.get("ref")?.as_str()?.to_string();
        Some(TrustSource { kind, r#ref })
    }
}

/// `{state, sources: [{kind, ref}], sha256?, marked_trusted?: {utc}}` (ARCH-060; P4b-R28).
/// An `import` or `collect` source's `ref` is the file name it came in under, never its full
/// path, and `sha256` is the hash of the file brought in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustRecord {
    pub state: TrustState,
    pub sources: Vec<TrustSource>,
    /// The hash of the file brought in (bare hex), on an `import` or `collect` record; `None`
    /// on an `inbox` or `derived` one, and on a record written before it was kept.
    pub sha256: Option<String>,
    /// `marked_trusted.utc`: when you marked the file as trusted.
    pub marked_trusted: Option<String>,
}

impl TrustRecord {
    /// The JSON form.
    pub fn to_value(&self) -> Value {
        let mut map = Map::new();
        self.write_into(&mut map);
        Value::Object(map)
    }

    /// Writes the record into an existing object in place (as [`Actor`]'s `write_into`):
    /// - `state` keeps its position;
    /// - in `sources`, an element whose `{kind, ref}` is still in the record stays as it is (its
    ///   unknown keys too), one the read skipped (an unknown kind) stays, one no longer in the
    ///   record is removed, and new sources are appended;
    /// - `sha256` is set when the record has one; without one, the map's key is left as it is;
    /// - `utc` is set inside an existing `marked_trusted`, which keeps its unknown keys.
    pub(crate) fn write_into(&self, map: &mut Map<String, Value>) {
        map.insert("state".into(), Value::from(self.state.as_str()));
        let mut wanted: Vec<Option<&TrustSource>> = self.sources.iter().map(Some).collect();
        let mut sources: Vec<Value> = match map.get_mut("sources") {
            Some(Value::Array(old)) => std::mem::take(old),
            _ => Vec::new(),
        };
        sources.retain(|item| match TrustSource::from_value(item) {
            None => true,
            Some(src) => match wanted.iter_mut().find(|w| **w == Some(&src)) {
                Some(slot) => {
                    *slot = None;
                    true
                }
                None => false,
            },
        });
        sources.extend(wanted.into_iter().flatten().map(TrustSource::to_value));
        map.insert("sources".into(), Value::Array(sources));
        if let Some(sha256) = &self.sha256 {
            map.insert("sha256".into(), Value::from(sha256.as_str()));
        }
        set_utc_object(map, "marked_trusted", self.marked_trusted.as_deref());
    }

    /// The record `value` at pointer `at`, leniently and on the safe side: a record that isn't
    /// an object, or whose `state` isn't `trusted` or `untrusted`, reads as untrusted with a
    /// warning. A source without a known `kind` and a string `ref` is skipped with a warning.
    pub(crate) fn read(r: &mut Reader, at: &str, value: &Value) -> TrustRecord {
        let mut rec = TrustRecord {
            state: TrustState::Untrusted,
            sources: Vec::new(),
            sha256: None,
            marked_trusted: None,
        };
        let Value::Object(map) = value else {
            r.warn(at.to_string(), "expected an object: read as untrusted");
            return rec;
        };
        let o = Obj { map, at };
        match Reader::field(o, "state").and_then(Value::as_str) {
            Some("trusted") => rec.state = TrustState::Trusted,
            Some("untrusted") => {}
            _ => r.warn(
                Reader::ptr(o, "state"),
                "expected `trusted` or `untrusted`: read as untrusted",
            ),
        }
        let base = Reader::ptr(o, "sources");
        for (i, item) in r.list(o, "sources").iter().enumerate() {
            match TrustSource::from_value(item) {
                Some(src) => rec.sources.push(src),
                None => r.skipped(
                    &format!("{base}/{i}"),
                    "a source needs a known `kind` and a string `ref`",
                ),
            }
        }
        rec.sha256 = r.opt_sha(o, "sha256");
        rec.marked_trusted = r.opt_utc_object(o, "marked_trusted");
        rec
    }
}

/// The pointer of `path`'s record in the `trust` map.
pub(crate) fn trust_ptr(path: &str) -> String {
    format!("/trust/{}", esc(path))
}

/// Carries the trust record of the asset-relative `from_path` to `to_path` (P4b-R28, P4b-R41):
/// `to_path` gets a copy of `from_path`'s record. When `from_path` has none (the suite made
/// that file), nothing changes: `to_path` keeps any record it has, since only your own Mark as
/// trusted clears one. `from_path`'s record stays: sign-off, restore and copy all leave the
/// run file records that name it. Both are keys of the `trust` map as spelled there; a caller
/// that matches file names without regard to case finds the keys first.
///
/// The copy is the record as written, its unknown keys and sources of unknown kinds included;
/// a record that isn't an object is copied as it reads (untrusted).
pub fn carry_trust(m: &mut Manifest, from_path: &str, to_path: &str) {
    if from_path == to_path {
        return;
    }
    let copy = match m.trust_raw(from_path) {
        Some(raw) => raw.clone(),
        None => match m.trust(from_path) {
            Some(rec) => {
                let mut map = Map::new();
                rec.write_into(&mut map);
                map
            }
            None => return,
        },
    };
    m.set_trust_raw(to_path, copy);
}

/// Gives `to_path` the record of a file derived from `from` ([`derived_trust`]), built on
/// `from`'s record as written: its unknown keys and sources of unknown kinds stay, and the
/// `derived` source is appended. Whether `from` had a record to give; when it had none,
/// nothing changes.
pub fn carry_derived_trust(m: &mut Manifest, from: &str, to_path: &str) -> bool {
    let Some(rec) = derived_trust(m, from) else {
        return false;
    };
    let mut map = m.trust_raw(from).cloned().unwrap_or_default();
    rec.write_into(&mut map);
    m.set_trust_raw(to_path, map);
    true
}

/// The record of a file derived from the asset-relative `from` (P4b-R28, P4b-R41): `from`'s
/// record, with the source `{kind: "derived", ref: from}` appended (once). `None` when `from`
/// has no record: a file the suite derives from a suite-made file is the suite's too.
pub fn derived_trust(m: &Manifest, from: &str) -> Option<TrustRecord> {
    let mut rec = m.trust(from)?;
    let source = TrustSource {
        kind: TrustSourceKind::Derived,
        r#ref: from.to_string(),
    };
    if !rec.sources.contains(&source) {
        rec.sources.push(source);
    }
    Some(rec)
}

/// Reads every record of the manifest's `trust` map, for their warnings.
pub(crate) fn read_trust(r: &mut Reader, root: Obj<'_>) {
    match Reader::field(root, "trust") {
        None => {}
        Some(Value::Object(map)) => {
            for (path, value) in map.iter().filter(|(_, v)| !v.is_null()) {
                TrustRecord::read(r, &trust_ptr(path), value);
            }
        }
        Some(_) => r.warn("/trust".into(), "expected an object"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const HEX: &str = "aaae4dbdb0e697350dac691b26928d34a69061cf320b175c257c103fcaa32766";

    #[test] // spec: CORE-023, CORE-034
    fn actor_kind_reads_an_unknown_value_unchanged() {
        use ActorKind::*;
        for (wire, kind) in [
            ("owner", Owner),
            ("tether", Tether),
            ("director", Director),
            ("claude_code", ClaudeCode),
            ("cli", Cli),
            ("core", Core),
        ] {
            assert_eq!(ActorKind::from_wire(wire), kind);
            assert_eq!(kind.as_str(), wire);
        }
        // An open set on read: kept unchanged, and written back as it was.
        assert_eq!(
            ActorKind::from_wire("night_shift"),
            Other("night_shift".into())
        );
        assert_eq!(Other("night_shift".into()).as_str(), "night_shift");
        // The status log's `claude-code` is not an actor kind.
        assert_eq!(
            ActorKind::from_wire("claude-code"),
            Other("claude-code".into())
        );

        let text = json!({
            "schema_version": 1, "asset_id": "img_dock", "project": "sketchbook",
            "candidate_runs": [{"run_id": "r_20261101_0900",
                "actor": {"kind": "night_shift", "session_id": "s-1", "x_extra": 1},
                "files": [{"path": "candidates/r_20261101_0900/a.png", "role": "candidate",
                           "actor": {"kind": "claude_code", "task_id": "t-7"}}]}],
            "human_edits": [{"path": "work/a.psd", "sha256": HEX, "date": "2026-11-01"}]
        })
        .to_string();
        let (mut m, warnings) = Manifest::parse(&text).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        let run = &m.view().candidate_runs[0];
        assert_eq!(
            run.actor,
            Some(Actor {
                kind: Other("night_shift".into()),
                task_id: None,
                conversation_id: None,
                session_id: Some("s-1".into()),
            })
        );
        assert_eq!(
            run.files[0]
                .actor
                .as_ref()
                .map(|a| (&a.kind, a.task_id.as_deref())),
            Some((&ClaudeCode, Some("t-7")))
        );

        let odd = Actor {
            kind: Other("night_shift".into()),
            task_id: None,
            conversation_id: Some("c-2".into()),
            session_id: None,
        };
        assert!(m.set_human_edit_actor("work/a.psd", HEX, &odd, "2026-11-02T08:00:00Z"));
        let (again, warnings) = Manifest::parse(&m.to_text()).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        let edit = &again.view().human_edits[0];
        assert_eq!(edit.actor.as_ref(), Some(&odd));
        assert_eq!(edit.relabelled.as_deref(), Some("2026-11-02T08:00:00Z"));
        // No entry with that path and hash: nothing changes.
        let before = again.clone();
        let mut again = again;
        assert!(!again.set_human_edit_actor("work/b.psd", HEX, &odd, "2026-11-02T08:00:00Z"));
        assert!(!again.set_human_edit_actor("work/a.psd", &HEX[..63], &odd, "x"));
        assert_eq!(again, before);
        // An actor without a kind is a warning and no actor.
        let text = json!({"schema_version": 1, "asset_id": "a", "project": "p",
                          "candidate_runs": [{"run_id": "r_20261101_0900",
                                              "actor": {"session_id": "s"}}]})
        .to_string();
        let (m, warnings) = Manifest::parse(&text).unwrap();
        assert_eq!(m.view().candidate_runs[0].actor, None);
        assert!(
            warnings
                .iter()
                .any(|w| w.pointer == "/candidate_runs/0/actor"),
            "{warnings:?}"
        );
    }

    #[test] // spec: ARCH-060
    fn trust_records_read_and_write_and_a_bad_record_reads_untrusted() {
        let mut m = Manifest::new(
            "sketchbook",
            "img_dock",
            "image",
            "0b8e5c1a-2f3d-4e6a-8b9c-0d1e2f3a4b5c",
        );
        // No entry: made by the suite, so trusted (P4b-R28).
        assert_eq!(m.trust("candidates/r_20261101_0900/a.png"), None);
        let rec = TrustRecord {
            state: TrustState::Untrusted,
            sources: vec![TrustSource {
                kind: TrustSourceKind::Import,
                r#ref: "a.png".into(),
            }],
            sha256: None,
            marked_trusted: None,
        };
        m.set_trust("candidates/r_20261101_0900/a.png", Some(&rec));
        assert_eq!(
            m.as_map().keys().next_back().map(String::as_str),
            Some("trust")
        );
        let (again, warnings) = Manifest::parse(&m.to_text()).unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            again.trust("candidates/r_20261101_0900/a.png"),
            Some(rec.clone())
        );
        assert_eq!(
            again.get("trust"),
            Some(&json!({"candidates/r_20261101_0900/a.png":
                {"state": "untrusted", "sources": [{"kind": "import", "ref": "a.png"}]}}))
        );
        // Removing the only record removes the map.
        m.set_trust("candidates/r_20261101_0900/a.png", None);
        assert_eq!(m.get("trust"), None);

        // A state this suite doesn't know, or a record that isn't an object, reads as untrusted.
        let text = json!({"schema_version": 1, "asset_id": "a", "project": "p", "trust": {
            "a.png": {"state": "maybe", "sources": [{"kind": "smuggled", "ref": "x"},
                                                   {"kind": "derived", "ref": "b.png"}]},
            "b.png": "trusted",
            "c.png": {"state": "trusted", "sources": [], "marked_trusted": {"utc": "2026-11-01T00:00:00Z"}}
        }})
        .to_string();
        let (m, warnings) = Manifest::parse(&text).unwrap();
        let a = m.trust("a.png").unwrap();
        assert_eq!(a.state, TrustState::Untrusted);
        assert_eq!(
            a.sources,
            [TrustSource {
                kind: TrustSourceKind::Derived,
                r#ref: "b.png".into()
            }]
        );
        assert_eq!(m.trust("b.png").unwrap().state, TrustState::Untrusted);
        let c = m.trust("c.png").unwrap();
        assert_eq!(c.state, TrustState::Trusted);
        assert_eq!(c.marked_trusted.as_deref(), Some("2026-11-01T00:00:00Z"));
        let pointers: Vec<&str> = warnings.iter().map(|w| w.pointer.as_str()).collect();
        for p in [
            "/trust/a.png/state",
            "/trust/a.png/sources/0",
            "/trust/b.png",
        ] {
            assert!(pointers.contains(&p), "{p} missing from {pointers:?}");
        }
    }

    fn untrusted(kind: TrustSourceKind, r: &str) -> TrustRecord {
        TrustRecord {
            state: TrustState::Untrusted,
            sources: vec![TrustSource {
                kind,
                r#ref: r.into(),
            }],
            sha256: None,
            marked_trusted: None,
        }
    }

    #[test] // spec: ARCH-060
    fn carry_trust_copies_the_record() {
        let mut m = Manifest::new("sketchbook", "img_dock", "image", "u");
        let rec = untrusted(TrustSourceKind::Import, "a.png");
        m.set_trust("candidates/r_1/a.png", Some(&rec));
        carry_trust(&mut m, "candidates/r_1/a.png", "v1.0.0/a.png");
        assert_eq!(m.trust("v1.0.0/a.png"), Some(rec.clone()));
        // The source keeps its record: the run's file record still names it.
        assert_eq!(m.trust("candidates/r_1/a.png"), Some(rec.clone()));
        // A record you marked as trusted is carried as it is.
        let mut marked = rec.clone();
        marked.state = TrustState::Trusted;
        marked.marked_trusted = Some("2026-11-02T00:00:00Z".into());
        m.set_trust("candidates/r_1/b.png", Some(&marked));
        carry_trust(&mut m, "candidates/r_1/b.png", "v1.0.0/b.png");
        assert_eq!(m.trust("v1.0.0/b.png"), Some(marked));
        // Onto itself: nothing changes.
        let before = m.clone();
        carry_trust(&mut m, "v1.0.0/a.png", "v1.0.0/a.png");
        assert_eq!(m, before);
        // Nothing to carry and nothing at the target: no `trust` map appears.
        let mut empty = Manifest::new("sketchbook", "img_dock", "image", "u");
        carry_trust(&mut empty, "candidates/r_1/a.png", "v1.0.0/a.png");
        assert_eq!(empty.get("trust"), None);
    }

    #[test] // spec: ARCH-060
    fn carry_trust_without_a_source_record_leaves_the_target() {
        // Only your own Mark as trusted clears a record: a source the suite made (no record)
        // carries nothing, and the target's record stays as it is.
        let mut m = Manifest::new("sketchbook", "img_dock", "image", "u");
        let rec = untrusted(TrustSourceKind::Import, "c.png");
        m.set_trust("v1.0.0/c.png", Some(&rec));
        let before = m.clone();
        carry_trust(&mut m, "candidates/r_1/c.png", "v1.0.0/c.png");
        assert_eq!(m, before);
        assert_eq!(m.trust("v1.0.0/c.png"), Some(rec));
    }

    #[test] // spec: ARCH-060
    fn derived_trust_takes_the_from_record_and_names_it() {
        let mut m = Manifest::new("sketchbook", "img_dock", "image", "u");
        assert_eq!(derived_trust(&m, "candidates/r_1/a.png"), None);
        let rec = untrusted(TrustSourceKind::Collect, "a.png");
        m.set_trust("candidates/r_1/a.png", Some(&rec));
        let derived = derived_trust(&m, "candidates/r_1/a.png").unwrap();
        assert_eq!(derived.state, TrustState::Untrusted);
        assert_eq!(
            derived.sources,
            [
                rec.sources[0].clone(),
                TrustSource {
                    kind: TrustSourceKind::Derived,
                    r#ref: "candidates/r_1/a.png".into(),
                }
            ]
        );
        // Derived from the derived file: each `from` is named once.
        m.set_trust("candidates/r_1/a_cut.png", Some(&derived));
        let again = derived_trust(&m, "candidates/r_1/a_cut.png").unwrap();
        assert_eq!(again.sources.len(), 3, "{again:?}");
        m.set_trust("candidates/r_1/a.png", Some(&derived));
        let same = derived_trust(&m, "candidates/r_1/a.png").unwrap();
        assert_eq!(same.sources, derived.sources);
        // A file you marked as trusted passes that on.
        let mut marked = rec;
        marked.state = TrustState::Trusted;
        marked.marked_trusted = Some("2026-11-02T00:00:00Z".into());
        m.set_trust("candidates/r_1/b.png", Some(&marked));
        let from_marked = derived_trust(&m, "candidates/r_1/b.png").unwrap();
        assert_eq!(from_marked.state, TrustState::Trusted);
        assert_eq!(
            from_marked.marked_trusted.as_deref(),
            Some("2026-11-02T00:00:00Z")
        );
    }

    #[test] // spec: ARCH-060
    fn carried_and_derived_records_keep_unknown_keys_and_sources() {
        let mut m = Manifest::new("sketchbook", "img_dock", "image", "u");
        let raw = json!({"state": "untrusted",
                         "sources": [{"kind": "import", "ref": "x"}, {"kind": "web"}],
                         "origin": {"caller_kind": "mcp", "model": "m"}});
        let mut trust = Map::new();
        trust.insert("candidates/r_1/a.png".into(), raw.clone());
        m.set("trust", Value::Object(trust));
        carry_trust(&mut m, "candidates/r_1/a.png", "v1.0.0/a.png");
        assert_eq!(m.get("trust").unwrap()["v1.0.0/a.png"], raw);
        assert!(carry_derived_trust(
            &mut m,
            "candidates/r_1/a.png",
            "candidates/r_1/a_cut.png"
        ));
        assert_eq!(
            m.get("trust").unwrap()["candidates/r_1/a_cut.png"],
            json!({"state": "untrusted",
                   "sources": [{"kind": "import", "ref": "x"}, {"kind": "web"},
                               {"kind": "derived", "ref": "candidates/r_1/a.png"}],
                   "origin": {"caller_kind": "mcp", "model": "m"}})
        );
        // Nothing to derive from: nothing changes.
        let before = m.clone();
        assert!(!carry_derived_trust(
            &mut m,
            "candidates/r_1/b.png",
            "v1.0.0/b.png"
        ));
        assert_eq!(m, before);
    }
}
