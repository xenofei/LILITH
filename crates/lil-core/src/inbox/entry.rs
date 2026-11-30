//! The inbox entries on disk: `inbox/<import_id>/inbox.json` (Appendix H "ComfyUI inbox"),
//! read and written through the store.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{KEEP_DAYS, RETENTION_REASON};
use crate::store::{Expect, Store, StoreError, Writer, WsPath, parse_rfc3339, path_key};
use crate::workspace::OpenWorkspace;

/// The workspace folder that holds the entries.
pub(super) const INBOX_DIR: &str = "inbox";
/// Each entry's record.
pub(super) const ENTRY_FILE: &str = "inbox.json";
/// `inbox.json`'s `source`.
pub(super) const SOURCE: &str = "comfyui_output";

/// One inbox entry, as `inbox.json` holds it and `inbox.list` lists it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InboxEntry {
    /// `in_<16 hex>`, also the entry's folder name.
    pub import_id: String,
    /// `comfyui_output`.
    pub source: String,
    /// The file's name, untrusted data (ARCH-060).
    pub name: String,
    /// The absolute path the file was found at.
    pub original: String,
    /// Always `true`: the name, the file and its metadata are untrusted.
    pub untrusted: bool,
    /// The copy's SHA-256; `null` for a refused file, which was never copied.
    pub sha256: Option<String>,
    pub size: u64,
    /// RFC 3339 UTC.
    pub detected_utc: String,
    /// The media kind of its extension (`image`, `text`, …).
    pub media_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<InboxMetadata>,
    pub metadata_state: MetadataState,
    pub state: EntryState,
    /// RFC 3339 UTC of the last `state` change.
    pub state_utc: String,
    /// The ref `inbox.keep` imported it as.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_as: Option<String>,
    /// Why the file was not copied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<Refusal>,
}

/// What a ComfyUI `prompt` text chunk says, untrusted.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InboxMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub negative: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<i64>,
    pub untrusted: bool,
}

impl From<lil_parse::ComfyMeta> for InboxMetadata {
    fn from(m: lil_parse::ComfyMeta) -> InboxMetadata {
        InboxMetadata {
            prompt: m.prompt,
            negative: m.negative,
            model: m.model,
            seed: m.seed,
            untrusted: true,
        }
    }
}

/// Whether the metadata was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MetadataState {
    Read,
    /// Not a PNG, or no `prompt` text chunk.
    None,
    /// A text chunk over 1 MiB, too many of them, or a graph over the depth or node limits.
    TooLarge,
    /// Damaged chunks, or a `prompt` that isn't an API graph.
    Unreadable,
}

/// An entry's state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EntryState {
    New,
    Kept,
    Dismissed,
}

/// Why a file was listed and not copied (P4b-R35).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Refusal {
    /// Over 1 GiB.
    TooLarge,
    /// A reparse point, never followed.
    Link,
    /// A name the workspace path rules refuse.
    PathInvalid,
    /// A name Claude Code loads (CORE-040).
    InstructionSurface,
}

/// `inbox/<import_id>`.
pub(super) fn entry_dir(import_id: &str) -> Result<WsPath, StoreError> {
    WsPath::parse(&format!("{INBOX_DIR}/{import_id}"))
}

/// `inbox/<import_id>/inbox.json`.
pub(super) fn entry_path(import_id: &str) -> Result<WsPath, StoreError> {
    WsPath::parse(&format!("{INBOX_DIR}/{import_id}/{ENTRY_FILE}"))
}

/// Whether `id` is an `import_id`: `in_<16 hex>`.
pub(super) fn is_import_id(id: &str) -> bool {
    id.strip_prefix("in_")
        .is_some_and(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The bytes `entry` is written as.
fn bytes_of(entry: &InboxEntry) -> Vec<u8> {
    let mut bytes = serde_json::to_vec_pretty(entry).expect("an inbox entry serialises");
    bytes.push(b'\n');
    bytes
}

/// Writes a new entry's `inbox.json`.
pub(super) async fn write_new(store: &Store, entry: &InboxEntry) -> Result<(), StoreError> {
    store
        .write(
            &entry_path(&entry.import_id)?,
            bytes_of(entry),
            Expect::New,
            Writer::Other,
        )
        .await
        .map(drop)
}

/// The entry `import_id` and the hash its `inbox.json` has now; `None` when there is none (or
/// it isn't an entry).
pub(super) async fn read_entry(
    store: &Store,
    import_id: &str,
) -> Result<Option<(InboxEntry, String)>, StoreError> {
    if !is_import_id(import_id) {
        return Ok(None);
    }
    let rel = entry_path(import_id)?;
    let Some(bytes) = store.read(&rel).await? else {
        return Ok(None);
    };
    let Ok(entry) = serde_json::from_slice::<InboxEntry>(&bytes) else {
        tracing::warn!(
            path = rel.as_str(),
            "an inbox.json that doesn't parse is left alone"
        );
        return Ok(None);
    };
    if entry.import_id != import_id {
        return Ok(None);
    }
    Ok(Some((entry, lil_schema::sha256_hex(&bytes))))
}

/// Writes `entry` over the `inbox.json` whose hash was `was`, for `who`.
pub(super) async fn write_over(
    store: &Store,
    entry: &InboxEntry,
    was: String,
    who: Writer,
) -> Result<(), StoreError> {
    store
        .write(
            &entry_path(&entry.import_id)?,
            bytes_of(entry),
            Expect::Hash(was),
            who,
        )
        .await
        .map(drop)
}

/// The names of the folders in `inbox/` that look like entries. A missing `inbox/`, or one that
/// is a link, has none.
async fn entry_ids(root: &Path) -> Vec<String> {
    let dir = root.join(INBOX_DIR);
    tokio::task::spawn_blocking(move || {
        let Ok(id) = lil_platform::fs::identity(&dir) else {
            return Vec::new();
        };
        if id.attributes & lil_platform::output_watch::REPARSE_POINT != 0 {
            return Vec::new();
        }
        let Ok(entries) = std::fs::read_dir(lil_platform::fs::long_path(&dir)) else {
            return Vec::new();
        };
        let mut ids: Vec<String> = entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| is_import_id(n))
            .collect();
        ids.sort();
        ids
    })
    .await
    .unwrap_or_default()
}

/// Every entry of the workspace, in folder order. An `inbox.json` that can't be read or
/// doesn't parse is left out (and logged).
pub(super) async fn all_entries(store: &Store) -> Vec<InboxEntry> {
    let mut found = Vec::new();
    for id in entry_ids(store.root()).await {
        match read_entry(store, &id).await {
            Ok(Some((entry, _))) => found.push(entry),
            Ok(None) => {}
            Err(e) => tracing::warn!(import_id = %id, error = %e, "an inbox entry can't be read"),
        }
    }
    found
}

/// A folder in `inbox/` with one file and no `inbox.json`: what a crash after the copy
/// leaves (fail point `inbox.after_copy`).
#[derive(Debug, Clone)]
pub(super) struct Orphan {
    pub import_id: String,
    pub name: String,
}

/// The entries already written, by the path key of their `original`, and the orphan folders.
pub(super) async fn existing(store: &Store) -> (HashMap<String, String>, Vec<Orphan>) {
    let mut known = HashMap::new();
    let mut orphans = Vec::new();
    for id in entry_ids(store.root()).await {
        match read_entry(store, &id).await {
            Ok(Some((entry, _))) => {
                known.insert(path_key(&entry.original), entry.import_id);
            }
            Ok(None) => {
                let dir = store.root().join(INBOX_DIR).join(&id);
                let names = tokio::task::spawn_blocking(move || {
                    std::fs::read_dir(lil_platform::fs::long_path(&dir))
                        .map(|d| {
                            d.flatten()
                                .map(|e| e.file_name().to_string_lossy().into_owned())
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default()
                })
                .await
                .unwrap_or_default();
                if let [name] = names.as_slice()
                    && !name.eq_ignore_ascii_case(ENTRY_FILE)
                {
                    orphans.push(Orphan {
                        import_id: id,
                        name: name.clone(),
                    });
                }
            }
            Err(e) => tracing::warn!(import_id = %id, error = %e, "an inbox entry can't be read"),
        }
    }
    (known, orphans)
}

/// The SHA-256 of every entry's copy: the thumbnail clean-up keeps their cache entries
/// (`interchange::thumbs::LiveSource`, wired by `server`; APP-038).
pub async fn live_hashes(open: Arc<OpenWorkspace>) -> HashSet<String> {
    all_entries(&open.store)
        .await
        .into_iter()
        .filter_map(|e| e.sha256)
        .collect()
}

/// Moves the folder of every kept or dismissed entry whose `state_utc` is [`KEEP_DAYS`] days or
/// more before `now_utc` (Unix seconds) to the trash (P4b-R35), and returns their ids. A folder
/// that can't be moved is logged and tried again at the next pass.
pub async fn retention_pass(store: &Store, now_utc: i64) -> Vec<String> {
    let mut trashed = Vec::new();
    for entry in all_entries(store).await {
        if entry.state == EntryState::New {
            continue;
        }
        let Some(changed) = parse_rfc3339(&entry.state_utc) else {
            continue;
        };
        if now_utc < changed.saturating_add(KEEP_DAYS * 86_400) {
            continue;
        }
        let moved = match entry_dir(&entry.import_id) {
            Ok(dir) => store.trash(&dir, RETENTION_REASON).await.map(drop),
            Err(e) => Err(e),
        };
        match moved {
            Ok(()) => trashed.push(entry.import_id),
            Err(e) => {
                tracing::warn!(import_id = %entry.import_id, error = %e, "an inbox entry can't be moved to the trash yet");
            }
        }
    }
    trashed
}
