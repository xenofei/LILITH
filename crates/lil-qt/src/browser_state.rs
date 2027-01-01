//! The Asset browser's own state (APP-157, APP-038; P4c-R27, Appendix J "App state"):
//! `<local dir>\shell\browser.json`, one for every app that shows the panel
//! ([`crate::shared_state`]),
//! `{"version": 1, "sources": {"<source key>": {"filters", "sort", "tile_px"}}, "last_source",
//! "loupe", "review_tile_px", "picture_window"}`.
//!
//! Each browser source keeps its own filters, sort and thumbnail size; `last_source` is the one
//! shown last; `loupe` is the Loupe's Speed / Quality setting, owned by the Settings entry, which
//! writes it alone through [`save_loupe`] (the browser's own write keeps it); `review_tile_px` is
//! the size of the pictures in Review's grid, which Review writes alone the same way
//! ([`save_review_tile_px`]); `picture_window` is where the picture window was last
//! ([`crate::picture_window`]), written alone too ([`save_picture_window`]). A source key is
//! `project:<slug>`, `collection:<id>`, `all` or `inbox` ([`is_source_key`]).
//!
//! The file is read key by key: a `sources` entry under a key that isn't a source key, or that isn't
//! the shape (`tile_px` not a size, `filters` not a map), is left out with one logged line, and so
//! are a `last_source` that isn't a source key, a `loupe` that isn't text, a `review_tile_px` that
//! isn't a whole number between the smallest and the largest tier and a `picture_window` that isn't
//! a place; the rest is read.
//! Keys this build doesn't know, at the top and inside a source's entry, are kept as they are when
//! the file is written.
//!
//! A file that doesn't parse, isn't an object, or has another version (or none), is set aside as
//! `browser.json.bad-<YYYYMMDDTHHMMSSZ>` and the browser starts with nothing kept; one that can't be
//! read (another program holds it, say) is left alone and never written over, as the app's
//! `state.json` is ([`crate::app_state`]). Writes go through `replace_file`.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::asset_list::Source;
use crate::picture_window::PictureWindow;
use crate::state_file::StateFile;
use crate::thumbs::TIERS;

/// The `version` this build reads and writes.
pub const BROWSER_VERSION: u64 = 1;

/// The file's name in the shared panels' state folder.
pub const BROWSER_FILE: &str = "browser.json";

const FILE: StateFile = StateFile {
    name: BROWSER_FILE,
    load_op: "browser_state.load",
    kept: "browser state",
    title: "The Asset browser's state",
};

/// The thumbnail size of a source never seen (APP-038's second tier).
pub const DEFAULT_TILE_PX: u32 = 160;

/// The size of the pictures in Review's grid when none is kept (APP-038's third tier).
pub const DEFAULT_REVIEW_TILE_PX: u32 = 256;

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
    /// Keys this build doesn't know, kept as they are.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

impl Default for SourceState {
    fn default() -> Self {
        SourceState {
            filters: Map::new(),
            sort: Value::Null,
            tile_px: DEFAULT_TILE_PX,
            other: Map::new(),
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
    /// The size of the pictures in Review's grid; `None` when the file has none
    /// ([`BrowserState::review_tile_px`]).
    pub review_tile_px: Option<u32>,
    /// Where the picture window was last; `None` when the file has none.
    pub picture_window: Option<PictureWindow>,
    /// Top-level keys this build doesn't know, kept as they are.
    pub other: Map<String, Value>,
}

/// The file as written.
#[derive(Debug, Serialize)]
struct BrowserFile {
    version: u64,
    sources: BTreeMap<String, SourceState>,
    last_source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    loupe: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    review_tile_px: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    picture_window: Option<PictureWindow>,
    #[serde(flatten)]
    other: Map<String, Value>,
}

/// Whether `px` is a size Review's grid can have: from the smallest tier to the largest.
fn is_review_tile_px(px: u32) -> bool {
    (u32::from(TIERS[0])..=u32::from(TIERS[TIERS.len() - 1])).contains(&px)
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

    /// The size of the pictures in Review's grid: the one kept, else [`DEFAULT_REVIEW_TILE_PX`].
    pub fn review_tile_px(&self) -> u32 {
        self.review_tile_px.unwrap_or(DEFAULT_REVIEW_TILE_PX)
    }
}

/// What the file in `dir` holds; `None` when it is there and couldn't be read, so that a write
/// doesn't drop what it holds.
fn read(dir: &Path) -> Option<BrowserState> {
    Some(read_object(dir)?.map(from_file).unwrap_or_default())
}

/// The file in `dir` as its JSON object, when it is one of this version; `Some(None)` when there
/// is none, or it doesn't parse, isn't an object or has another version (it is set aside first);
/// `None` when it is there and couldn't be read ([`StateFile::read`]).
fn read_object(dir: &Path) -> Option<Option<Map<String, Value>>> {
    FILE.read(dir, |text| match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(map))
            if map.get("version").and_then(Value::as_u64) == Some(BROWSER_VERSION) =>
        {
            Some(map)
        }
        Ok(_) | Err(_) => None,
    })
}

/// The state in a file of this version, key by key: what isn't the shape is left out (logged).
fn from_file(mut file: Map<String, Value>) -> BrowserState {
    file.remove("version");
    let sources = match file.remove("sources") {
        None | Some(Value::Null) => BTreeMap::new(),
        Some(Value::Object(entries)) => entries
            .into_iter()
            .filter_map(|(key, entry)| {
                if !is_source_key(&key) {
                    tracing::info!(key = %key, "a browser state entry isn't a source key, so it is left out");
                    return None;
                }
                match serde_json::from_value::<SourceState>(entry) {
                    Ok(state) => Some((key, state)),
                    Err(e) => {
                        tracing::info!(key = %key, error = %e, "a browser source's state isn't the shape, so it is left out");
                        None
                    }
                }
            })
            .collect(),
        Some(_) => {
            tracing::info!("the browser state's sources aren't a map, so they are left out");
            BTreeMap::new()
        }
    };
    let last_source = match file.remove("last_source") {
        Some(Value::String(key)) if is_source_key(&key) => Some(key),
        None | Some(Value::Null) => None,
        Some(other) => {
            tracing::info!(last_source = %other, "the browser's last source isn't a source key, so it is left out");
            None
        }
    };
    let loupe = match file.remove("loupe") {
        Some(Value::String(loupe)) => Some(loupe),
        None | Some(Value::Null) => None,
        Some(other) => {
            tracing::info!(loupe = %other, "the browser's loupe setting isn't text, so it is left out");
            None
        }
    };
    let review_tile_px = match file.remove("review_tile_px") {
        None | Some(Value::Null) => None,
        Some(kept) => {
            let px = kept
                .as_u64()
                .and_then(|px| u32::try_from(px).ok())
                .filter(|px| is_review_tile_px(*px));
            if px.is_none() {
                tracing::info!(review_tile_px = %kept, "the size of Review's pictures isn't one, so it is left out");
            }
            px
        }
    };
    let picture_window = match file.remove("picture_window") {
        None | Some(Value::Null) => None,
        Some(kept) => {
            let window = PictureWindow::read(&kept);
            if window.is_none() {
                tracing::info!(picture_window = %kept, "where the picture window was isn't a place, so it is left out");
            }
            window
        }
    };
    BrowserState {
        sources,
        last_source,
        loupe,
        review_tile_px,
        picture_window,
        other: file,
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
        review_tile_px: s.review_tile_px,
        picture_window: s.picture_window.clone(),
        other: s.other.clone(),
    };
    FILE.write(dir, &file)
}

/// Writes the browser's `sources` and `last_source` (the panel's whole set: an entry it leaves out
/// is dropped) to `browser.json` in `dir`, keeping `loupe`, `review_tile_px`, `picture_window`
/// and every key this build doesn't know.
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
        return Err(FILE.unread());
    };
    state.sources = sources;
    state.last_source = last_source;
    save(dir, &state)
}

/// Writes the Loupe's Speed / Quality setting (P4c-R27), `quality` or `speed`, alone
/// ([`save_key`]).
///
/// # Errors
/// Why it wasn't written: `value` isn't `quality` or `speed`, the file is there and couldn't be
/// read (the write would replace what it holds with nothing), or the write failed.
pub fn save_loupe(dir: &Path, value: &str) -> io::Result<()> {
    if value != "quality" && value != "speed" {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{value:?} isn't a loupe setting (quality or speed)"),
        ));
    }
    save_key(dir, "loupe", Value::from(value))
}

/// Writes the size of the pictures in Review's grid, in pixels, alone ([`save_key`]).
///
/// # Errors
/// Why it wasn't written: `px` is smaller than the smallest tier or larger than the largest, the
/// file is there and couldn't be read, or the write failed.
pub fn save_review_tile_px(dir: &Path, px: u32) -> io::Result<()> {
    if !is_review_tile_px(px) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "{px} isn't a size of Review's pictures ({} to {})",
                TIERS[0],
                TIERS[TIERS.len() - 1]
            ),
        ));
    }
    save_key(dir, "review_tile_px", Value::from(px))
}

/// Writes where the picture window is, alone ([`save_key`]).
///
/// # Errors
/// Why it wasn't written: `window` isn't a place, the file is there and couldn't be read, or the
/// write failed.
pub fn save_picture_window(dir: &Path, window: &Value) -> io::Result<()> {
    if PictureWindow::read(window).is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "where the picture window is isn't a place",
        ));
    }
    save_key(dir, "picture_window", window.clone())
}

/// Writes one setting to `browser.json` in `dir`, changing that key alone in the file's JSON: the
/// browser's sources, its last source, every key this build doesn't know and every entry it can't
/// read stay as they are. With no file of this version, a new one holds the setting.
fn save_key(dir: &Path, key: &str, value: Value) -> io::Result<()> {
    let Some(file) = read_object(dir) else {
        return Err(FILE.unread());
    };
    let mut file = file.unwrap_or_else(|| {
        Map::from_iter([
            ("version".to_string(), Value::from(BROWSER_VERSION)),
            ("sources".to_string(), Value::Object(Map::new())),
            ("last_source".to_string(), Value::Null),
        ])
    });
    file.insert(key.into(), value);
    FILE.write(dir, &file)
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
                other: Map::new(),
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
            (4, br#"[{"version": 1}]"#.to_vec()),
            (5, br#"{"sources": {"all": {"tile_px": 96}}}"#.to_vec()),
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
    fn a_bad_entry_is_left_out_and_the_rest_kept() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        std::fs::write(
            dir.join(BROWSER_FILE),
            json!({"version": 1, "loupe": "speed", "zoom_hint": 3, "last_source": "project:q",
                   "sources": {
                       "all": {"tile_px": "big"},
                       "inbox": {"filters": [1, 2]},
                       "project:p": {"tile_px": -5},
                       "project:q": {"filters": {"tags": ["sea"]}, "tile_px": 96, "later": {"x": 1}}}})
            .to_string(),
        )
        .unwrap();
        let state = load(dir);
        assert_eq!(names(dir), vec![BROWSER_FILE], "nothing set aside");
        assert_eq!(state.sources.keys().collect::<Vec<_>>(), vec!["project:q"]);
        let q = &state.sources["project:q"];
        assert_eq!(q.tile_px, 96);
        assert_eq!(
            q.other,
            json!({"later": {"x": 1}}).as_object().unwrap().clone()
        );
        assert_eq!(state.last_source.as_deref(), Some("project:q"));
        assert_eq!(state.loupe.as_deref(), Some("speed"));
        assert_eq!(
            state.other,
            json!({"zoom_hint": 3}).as_object().unwrap().clone()
        );

        // An entry's unknown keys go out to QML and come back in a write.
        let out = state.to_json();
        assert_eq!(out["sources"]["project:q"]["later"], json!({"x": 1}));
        save_sources(
            dir,
            &json!({"sources": out["sources"], "last_source": "project:q"}),
        )
        .unwrap();
        assert_eq!(
            file(dir)["sources"]["project:q"]["later"],
            json!({"x": 1}),
            "kept on write"
        );
        assert_eq!(file(dir)["zoom_hint"], json!(3));

        // A `loupe` or a `sources` that isn't the shape is left out; the rest is read.
        std::fs::write(
            dir.join(BROWSER_FILE),
            json!({"version": 1, "loupe": 5, "sources": [1], "last_source": "all", "zoom_hint": 3})
                .to_string(),
        )
        .unwrap();
        let state = load(dir);
        assert!(
            !names(dir)
                .iter()
                .any(|n| n.starts_with("browser.json.bad-")),
            "nothing set aside"
        );
        assert_eq!(state.loupe, None);
        assert!(state.sources.is_empty());
        assert_eq!(state.last_source.as_deref(), Some("all"));
        assert_eq!(state.other["zoom_hint"], json!(3));
    }

    #[test] // spec: APP-038
    fn the_loupe_setting_is_written_alone() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("apps").join("image");
        // No file yet: one is made holding the setting.
        save_loupe(&dir, "speed").unwrap();
        assert_eq!(
            file(&dir),
            json!({"version": 1, "sources": {}, "last_source": null, "loupe": "speed"})
        );

        // The browser's sources, its last source and a key this build doesn't know stay.
        std::fs::write(
            dir.join(BROWSER_FILE),
            json!({"version": 1, "loupe": "speed", "zoom_hint": 3, "last_source": "project:q",
                   "sources": {"project:q": {"filters": {"tags": ["sea"]}, "sort": null, "tile_px": 96,
                                             "later": {"x": 1}}}})
            .to_string(),
        )
        .unwrap();
        save_loupe(&dir, "quality").unwrap();
        assert_eq!(
            file(&dir),
            json!({"version": 1, "loupe": "quality", "zoom_hint": 3, "last_source": "project:q",
                   "sources": {"project:q": {"filters": {"tags": ["sea"]}, "sort": null, "tile_px": 96,
                                             "later": {"x": 1}}}})
        );
        save_loupe(&dir, "speed").unwrap();
        assert_eq!(load(&dir).loupe.as_deref(), Some("speed"));
        assert_eq!(load(&dir).sources["project:q"].tile_px, 96);
    }

    /// The Loupe setting's write changes `loupe` alone, so entries this build can't read (a
    /// source key it doesn't know, a source state that isn't its shape, a last source that isn't
    /// a source key) stay in the file as they were.
    #[test] // spec: APP-038
    fn the_loupe_setting_keeps_what_this_build_cant_read() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let kept = json!({"version": 1, "loupe": 5, "last_source": "folder:x",
                          "sources": {"folder:x": {"tile_px": 96},
                                      "all": {"tile_px": "big"},
                                      "project:q": {"filters": {}, "sort": null, "tile_px": 96}}});
        std::fs::write(dir.join(BROWSER_FILE), kept.to_string()).unwrap();
        save_loupe(dir, "quality").unwrap();
        let mut want = kept;
        want["loupe"] = json!("quality");
        assert_eq!(file(dir), want);
        assert!(
            !names(dir)
                .iter()
                .any(|n| n.starts_with("browser.json.bad-")),
            "nothing set aside"
        );
    }

    #[test] // spec: APP-038
    fn a_loupe_setting_that_isnt_quality_or_speed_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        save_loupe(dir, "quality").unwrap();
        let before = std::fs::read(dir.join(BROWSER_FILE)).unwrap();
        for value in ["fast", "", "Speed", "QUALITY", " speed"] {
            let e = save_loupe(dir, value).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidInput, "{value:?}");
            assert_eq!(
                e.to_string(),
                format!("{value:?} isn't a loupe setting (quality or speed)")
            );
        }
        assert_eq!(
            std::fs::read(dir.join(BROWSER_FILE)).unwrap(),
            before,
            "nothing written"
        );
    }

    #[test] // spec: APP-038
    fn the_loupe_setting_never_writes_over_a_file_it_cant_read() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        std::fs::create_dir_all(dir.join(BROWSER_FILE)).unwrap();
        let e = save_loupe(dir, "speed").unwrap_err();
        assert_eq!(
            e.to_string(),
            "the browser state couldn't be read, so it isn't written over"
        );
        assert!(dir.join(BROWSER_FILE).is_dir(), "left as it was");
    }

    #[test] // spec: APP-038
    fn the_review_size_is_kept_and_written_alone() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("shell");
        assert_eq!(load(&dir).review_tile_px(), 256, "none kept yet");
        save_review_tile_px(&dir, 512).unwrap();
        assert_eq!(
            file(&dir),
            json!({"version": 1, "sources": {}, "last_source": null, "review_tile_px": 512})
        );

        // The setting's write changes that key alone, also where this build can't read the rest.
        let kept = json!({"version": 1, "loupe": "speed", "review_tile_px": 512, "zoom_hint": 3,
                          "last_source": "folder:x",
                          "sources": {"folder:x": {"tile_px": 96}, "all": {"tile_px": "big"}}});
        std::fs::write(dir.join(BROWSER_FILE), kept.to_string()).unwrap();
        save_review_tile_px(&dir, 96).unwrap();
        let mut want = kept;
        want["review_tile_px"] = json!(96);
        assert_eq!(file(&dir), want);

        // The browser's own write and the Loupe setting's keep it.
        save_sources(&dir, &json!({"sources": {}, "last_source": "all"})).unwrap();
        save_loupe(&dir, "quality").unwrap();
        assert_eq!(load(&dir).review_tile_px(), 96);
    }

    #[test] // spec: APP-038
    fn a_review_size_outside_the_tiers_is_left_out_and_never_written() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        for bad in [
            json!(95),
            json!(513),
            json!(-256),
            json!(160.5),
            json!("256"),
            json!([256]),
            json!(5_000_000_000_u64),
        ] {
            std::fs::write(
                dir.join(BROWSER_FILE),
                json!({"version": 1, "last_source": "all", "review_tile_px": bad}).to_string(),
            )
            .unwrap();
            let state = load(dir);
            assert_eq!(state.review_tile_px(), 256, "{bad}");
            assert_eq!(
                state.last_source.as_deref(),
                Some("all"),
                "the rest is read"
            );
            assert_eq!(names(dir), vec![BROWSER_FILE], "nothing set aside");
        }
        let before = std::fs::read(dir.join(BROWSER_FILE)).unwrap();
        for px in [0, 95, 513] {
            let e = save_review_tile_px(dir, px).unwrap_err();
            assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
            assert_eq!(
                e.to_string(),
                format!("{px} isn't a size of Review's pictures (96 to 512)")
            );
        }
        assert_eq!(std::fs::read(dir.join(BROWSER_FILE)).unwrap(), before);
    }

    #[test] // spec: APP-112, APP-157
    fn where_the_picture_window_was_is_kept_and_written_alone() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let was = json!({"x": 40, "y": 60, "width": 900, "height": 700, "screen": "desk", "maximized": true});
        let kept = json!({"version": 1, "last_source": "folder:x", "zoom_hint": 3, "sources": {}});
        std::fs::write(dir.join(BROWSER_FILE), kept.to_string()).unwrap();
        save_picture_window(dir, &was).unwrap();
        let mut want = kept;
        want["picture_window"] = was.clone();
        assert_eq!(file(dir), want);

        // The browser's own write and the other settings' keep it.
        save_sources(dir, &json!({"sources": {}, "last_source": "all"})).unwrap();
        save_review_tile_px(dir, 96).unwrap();
        assert_eq!(load(dir).picture_window, PictureWindow::read(&was));

        // One that isn't a place is never written, and counts as none when it is there.
        let e = save_picture_window(dir, &json!({"x": 1})).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
        assert_eq!(file(dir)["picture_window"], was);
        std::fs::write(
            dir.join(BROWSER_FILE),
            json!({"version": 1, "last_source": "all", "picture_window": "here"}).to_string(),
        )
        .unwrap();
        let state = load(dir);
        assert_eq!(
            (state.picture_window, state.last_source.as_deref()),
            (None, Some("all")),
            "the rest is read"
        );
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
