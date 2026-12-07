//! The Asset browser's own state (APP-157, APP-038; P4c-R27, Appendix J "App state"):
//! `<local dir>\apps\<app>\browser.json`,
//! `{"version": 1, "sources": {"<source key>": {"filters", "sort", "tile_px"}}, "last_source", "loupe"}`.
//!
//! Each browser source keeps its own filters, sort and thumbnail size; `last_source` is the one
//! shown last; `loupe` is the Loupe's Speed / Quality setting, owned by the Settings entry (this
//! module only keeps it). A source key is `project:<slug>`, `collection:<id>`, `all` or `inbox`
//! ([`is_source_key`]); an entry under any other key, and a `last_source` that isn't one, are left
//! out when the file is read. Top-level keys this build doesn't know are kept as they are when the
//! file is written.
//!
//! A file that doesn't parse, or has another version, is set aside as
//! `browser.json.bad-<YYYYMMDDTHHMMSSZ>` and the browser starts with nothing kept; one that can't be
//! read (another program holds it, say) is left alone and never written over, as the app's
//! `state.json` is ([`crate::app_state`]). Writes go through `replace_file`.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::app_state::utc_now;
use crate::asset_list::Source;
use crate::layout_file::{retry_shared, set_aside, write_replacing};

/// The `version` this build reads and writes.
pub const BROWSER_VERSION: u64 = 1;

/// The file's name in the app's state folder.
pub const BROWSER_FILE: &str = "browser.json";

/// The thumbnail size of a source never seen (APP-038's second tier).
pub const DEFAULT_TILE_PX: u32 = 160;

fn default_tile_px() -> u32 {
    DEFAULT_TILE_PX
}

/// What one browser source keeps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceState {
    /// `assets.query` filters (the search's `text` among them), as the browser sends them.
    #[serde(default)]
    pub filters: Map<String, Value>,
    /// `assets.query`'s `sort`, `{field, dir}`; `null` for the core's default.
    #[serde(default)]
    pub sort: Value,
    #[serde(default = "default_tile_px")]
    pub tile_px: u32,
}

impl Default for SourceState {
    fn default() -> Self {
        SourceState {
            filters: Map::new(),
            sort: Value::Null,
            tile_px: DEFAULT_TILE_PX,
        }
    }
}

/// What `browser.json` holds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BrowserState {
    pub sources: BTreeMap<String, SourceState>,
    pub last_source: Option<String>,
    /// `quality` or `speed` (P4c-R27); `None` when the file has none.
    pub loupe: Option<String>,
    /// Top-level keys this build doesn't know, kept as they are.
    pub other: Map<String, Value>,
}

#[derive(Debug, Serialize, Deserialize)]
struct BrowserFile {
    version: u64,
    #[serde(default)]
    sources: BTreeMap<String, SourceState>,
    #[serde(default)]
    last_source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    loupe: Option<String>,
    #[serde(flatten)]
    other: Map<String, Value>,
}

/// Whether `key` is a browser source key: `project:<slug>`, `collection:<id>`, `all` or `inbox`.
pub fn is_source_key(key: &str) -> bool {
    Source::parse(key).is_some_and(|s| s.key() == key)
}

impl BrowserState {
    /// The state as JSON, for QML: `{"sources", "last_source", "loupe"}` (no `version`, no other
    /// keys).
    pub fn to_json(&self) -> Value {
        serde_json::json!({
            "sources": self.sources,
            "last_source": self.last_source,
            "loupe": self.loupe,
        })
    }
}

/// What the file in `dir` holds; `None` when it is there and couldn't be read, so that a write
/// doesn't drop what it holds.
fn read(dir: &Path) -> Option<BrowserState> {
    let path = dir.join(BROWSER_FILE);
    // Text that isn't UTF-8 is a file that doesn't parse.
    let text = match retry_shared(|| std::fs::read_to_string(&path)) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::InvalidData => String::new(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Some(BrowserState::default()),
        Err(e) => {
            tracing::warn!(error = %e, "the browser state can't be read");
            return None;
        }
    };
    match serde_json::from_str::<BrowserFile>(&text) {
        Ok(file) if file.version == BROWSER_VERSION => Some(BrowserState {
            sources: file
                .sources
                .into_iter()
                .filter(|(key, _)| is_source_key(key))
                .collect(),
            last_source: file.last_source.filter(|key| is_source_key(key)),
            loupe: file.loupe,
            other: file.other,
        }),
        Ok(_) | Err(_) => {
            if let Err(e) = set_aside(&path, &utc_now()) {
                tracing::warn!(error = %e, "the browser state couldn't be set aside");
            }
            Some(BrowserState::default())
        }
    }
}

/// The browser's state kept in the state folder `dir`; nothing kept when there is no file, when
/// it doesn't parse or has another version (it is set aside first), or when it can't be read.
pub fn load(dir: &Path) -> BrowserState {
    read(dir).unwrap_or_default()
}

/// Writes `s` to `browser.json` in `dir`, as it is.
///
/// # Errors
/// The write's own.
pub fn save(dir: &Path, s: &BrowserState) -> io::Result<()> {
    let file = BrowserFile {
        version: BROWSER_VERSION,
        sources: s.sources.clone(),
        last_source: s.last_source.clone(),
        loupe: s.loupe.clone(),
        other: s.other.clone(),
    };
    let text = serde_json::to_vec_pretty(&file).map_err(io::Error::other)?;
    write_replacing(&dir.join(BROWSER_FILE), &text)
}

/// Writes the browser's `sources` and `last_source` (the panel's whole set: an entry it leaves out
/// is dropped) to `browser.json` in `dir`, keeping `loupe` and every key this build doesn't know.
/// `update` is `{"sources": {<key>: {filters, sort, tile_px}}, "last_source": <key> | null}`.
///
/// # Errors
/// Why it wasn't written: `update` isn't that shape or names a key that isn't a source key, the
/// file is there and couldn't be read (the write would replace what it holds with nothing), or the
/// write failed.
pub fn save_sources(dir: &Path, update: &Value) -> io::Result<()> {
    let bad = |why: String| io::Error::new(io::ErrorKind::InvalidInput, why);
    let sources: BTreeMap<String, SourceState> =
        serde_json::from_value(update.get("sources").cloned().unwrap_or(Value::Null))
            .map_err(|e| bad(format!("sources isn't a map of source states: {e}")))?;
    if let Some(key) = sources.keys().find(|key| !is_source_key(key)) {
        return Err(bad(format!("{key:?} isn't a browser source key")));
    }
    let last_source = match update.get("last_source") {
        None | Some(Value::Null) => None,
        Some(Value::String(key)) if is_source_key(key) => Some(key.clone()),
        Some(other) => {
            return Err(bad(format!(
                "last_source {other} isn't a browser source key"
            )));
        }
    };
    let Some(mut state) = read(dir) else {
        return Err(io::Error::other(
            "the browser state couldn't be read, so it isn't written over",
        ));
    };
    state.sources = sources;
    state.last_source = last_source;
    save(dir, &state)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn names(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }

    fn file(dir: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(dir.join(BROWSER_FILE)).unwrap()).unwrap()
    }

    #[test] // spec: APP-157, APP-038
    fn browser_json_round_trips() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("apps").join("image");
        assert_eq!(load(&dir), BrowserState::default(), "nothing yet");
        assert!(!dir.exists(), "reading writes nothing");

        let mut state = BrowserState::default();
        state.sources.insert(
            "project:sketchbook".into(),
            SourceState {
                filters:
                    json!({"status": ["approved", "in_review"], "tags": ["sea"], "text": "crane"})
                        .as_object()
                        .unwrap()
                        .clone(),
                sort: json!({"field": "updated", "dir": "desc"}),
                tile_px: 256,
            },
        );
        state.sources.insert("inbox".into(), SourceState::default());
        state.last_source = Some("project:sketchbook".into());
        state.loupe = Some("speed".into());
        state
            .other
            .insert("later_key".into(), json!({"kept": [1, 2]}));
        save(&dir, &state).unwrap();
        assert_eq!(load(&dir), state, "read back as written");
        let text = file(&dir);
        assert_eq!(text["version"], json!(1));
        assert_eq!(text["later_key"], json!({"kept": [1, 2]}));
        assert_eq!(text["sources"]["inbox"]["tile_px"], json!(160));

        // The panel's write: its sources and last source; loupe and the unknown key stay, an entry
        // it leaves out goes.
        save_sources(
            &dir,
            &json!({"sources": {"all": {"filters": {"notes": "open"}, "sort": null, "tile_px": 96}},
                     "last_source": "all"}),
        )
        .unwrap();
        let after = load(&dir);
        assert_eq!(after.loupe.as_deref(), Some("speed"));
        assert_eq!(after.other.get("later_key"), Some(&json!({"kept": [1, 2]})));
        assert_eq!(after.last_source.as_deref(), Some("all"));
        assert_eq!(
            after.sources.keys().collect::<Vec<_>>(),
            vec!["all"],
            "the sources left out are dropped"
        );
        assert_eq!(after.sources["all"].tile_px, 96);
        assert_eq!(
            after.to_json(),
            json!({"sources": {"all": {"filters": {"notes": "open"}, "sort": null, "tile_px": 96}},
                   "last_source": "all", "loupe": "speed"})
        );

        // A write that isn't the shape is refused, and what is kept stays.
        assert!(save_sources(&dir, &json!({"sources": {"nope": {}}})).is_err());
        assert!(save_sources(&dir, &json!({"sources": {}, "last_source": 3})).is_err());
        assert!(save_sources(&dir, &json!({"sources": []})).is_err());
        assert_eq!(load(&dir), after);
    }

    #[test] // spec: APP-157
    fn an_unknown_version_is_set_aside_and_defaults_used() {
        for (n, bytes) in [
            (
                1,
                br#"{"version": 2, "sources": {"all": {"filters": {}, "sort": null, "tile_px": 96}}}"#
                    .to_vec(),
            ),
            (2, b"{nope".to_vec()),
            (3, vec![b'{', 0xFF, b'}']),
            (4, br#"{"version": 1, "sources": {"all": {"tile_px": "big"}}}"#.to_vec()),
        ] {
            let root = tempfile::tempdir().unwrap();
            let dir = root.path();
            std::fs::write(dir.join(BROWSER_FILE), bytes).unwrap();
            assert_eq!(load(dir), BrowserState::default(), "case {n}");
            let set: Vec<String> = names(dir);
            assert!(
                set.len() == 1 && set[0].starts_with("browser.json.bad-"),
                "case {n}: {set:?}"
            );
            // Writes go on, from nothing.
            save_sources(dir, &json!({"sources": {"inbox": {}}, "last_source": "inbox"})).unwrap();
            assert_eq!(load(dir).last_source.as_deref(), Some("inbox"), "case {n}");
        }

        // A file that can't be read isn't written over: what it holds would go. (A folder in its
        // place: no portable way makes a file that can't be read but can be replaced.)
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        std::fs::create_dir_all(dir.join(BROWSER_FILE)).unwrap();
        assert_eq!(load(dir), BrowserState::default());
        let e = save_sources(dir, &json!({"sources": {}, "last_source": null})).unwrap_err();
        assert_eq!(
            e.to_string(),
            "the browser state couldn't be read, so it isn't written over"
        );
        assert!(dir.join(BROWSER_FILE).is_dir(), "left as it was");
    }

    #[test] // spec: APP-157
    fn the_source_keys() {
        for key in [
            "project:sketchbook",
            "collection:00000000-0000-0000-0000-000000000000",
            "all",
            "inbox",
        ] {
            assert!(is_source_key(key), "{key}");
        }
        for key in [
            "",
            "project:",
            "collection:",
            "All",
            "INBOX",
            "projects:x",
            "inbox:x",
            "all:",
            "p",
        ] {
            assert!(!is_source_key(key), "{key:?}");
        }
        // Read from a file: an entry under another key, and a last source that isn't one, are left
        // out; the rest is read.
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        std::fs::write(
            dir.join(BROWSER_FILE),
            json!({"version": 1, "last_source": "folder:x",
                   "sources": {"folder:x": {}, "collection:c1": {"tile_px": 384}}})
            .to_string(),
        )
        .unwrap();
        let state = load(dir);
        assert_eq!(state.last_source, None);
        assert_eq!(
            state.sources.keys().collect::<Vec<_>>(),
            vec!["collection:c1"]
        );
        assert_eq!(state.sources["collection:c1"].tile_px, 384);
        assert_eq!(state.sources["collection:c1"].sort, Value::Null);
        assert_eq!(names(dir), vec![BROWSER_FILE], "nothing set aside");
    }
}
