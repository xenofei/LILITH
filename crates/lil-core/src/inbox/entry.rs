//! The inbox entries on disk: `inbox/<import_id>/inbox.json` (Appendix H "ComfyUI inbox"),
//! read and written through the store.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

use lil_protocol::codes;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{FAILED_REASON, KEEP_DAYS, RETENTION_REASON};
use crate::events::Op;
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
    pub seed: Option<u64>,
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
    /// The `prompt` text chunk over 1 MiB, more chunks than a read walks, or a graph over the
    /// depth or node limits.
    TooLarge,
    /// The `prompt` chunk damaged (or chunks that can't be walked to it), or a `prompt` that
    /// isn't an API graph.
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
    /// A name the workspace path rules refuse, `inbox.json` (the entry's own record), or a
    /// name that isn't valid Unicode.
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
        let diagnostics = store.diagnostics().file(rel.as_str());
        diagnostics.report(
            &codes::STORE_FILE_UNUSABLE,
            Op::of("inbox.read_entry"),
            &format!("The Inbox entry {rel} doesn't parse, so the Inbox leaves it out."),
            json!({"path": rel.as_str()}),
        );
        return Ok(None);
    };
    store
        .diagnostics()
        .file(rel.as_str())
        .passed(&codes::STORE_FILE_UNUSABLE, Op::of("inbox.read_entry"));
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
            Err(e) => {
                tracing::warn!(import_id = %id, error = %e, "an inbox entry can't be read");
                let diagnostics = store
                    .diagnostics()
                    .file(&format!("{INBOX_DIR}/{id}/{ENTRY_FILE}"));
                diagnostics.report(
                    &codes::STORE_FILE_UNUSABLE,
                    Op::of("inbox.read_entry"),
                    &format!("The Inbox entry {id} can't be read, so the Inbox leaves it out: {e}"),
                    json!({"import_id": id}),
                );
            }
        }
    }
    found
}

/// What `take` matches a file against: an entry already written for the same `original`, by
/// its `import_id`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Known {
    pub import_id: String,
    pub size: u64,
    pub sha256: Option<String>,
    pub refused: Option<Refusal>,
}

impl Known {
    pub(super) fn of(entry: &InboxEntry) -> Known {
        Known {
            import_id: entry.import_id.clone(),
            size: entry.size,
            sha256: entry.sha256.clone(),
            refused: entry.refused,
        }
    }

    /// Whether the entry holds these bytes (or this refusal) of a file of `size`.
    pub(super) fn holds(&self, size: u64, sha256: Option<&str>, refused: Option<Refusal>) -> bool {
        self.size == size && self.sha256.as_deref() == sha256 && self.refused == refused
    }
}

/// The entries already written, by the path key of their `original`, and the ids of the entry
/// folders without an `inbox.json`: what a failed or interrupted copy left (fail point
/// `inbox.after_copy`). A folder whose `inbox.json` is there but doesn't parse isn't one.
pub(super) async fn existing(store: &Store) -> (HashMap<String, Vec<Known>>, Vec<String>) {
    let mut known: HashMap<String, Vec<Known>> = HashMap::new();
    let mut unfinished = Vec::new();
    for id in entry_ids(store.root()).await {
        match read_entry(store, &id).await {
            Ok(Some((entry, _))) => {
                known
                    .entry(path_key(&entry.original))
                    .or_default()
                    .push(Known::of(&entry));
            }
            Ok(None) => {
                let record = store.root().join(INBOX_DIR).join(&id).join(ENTRY_FILE);
                let absent = tokio::task::spawn_blocking(move || {
                    matches!(
                        std::fs::symlink_metadata(lil_platform::fs::long_path(&record)),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound
                    )
                })
                .await
                .unwrap_or(false);
                if absent {
                    unfinished.push(id);
                }
            }
            Err(e) => {
                tracing::warn!(import_id = %id, error = %e, "an inbox entry can't be read");
                let diagnostics = store
                    .diagnostics()
                    .file(&format!("{INBOX_DIR}/{id}/{ENTRY_FILE}"));
                diagnostics.report(
                    &codes::STORE_FILE_UNUSABLE, Op::of("inbox.read_entry"),
                    &format!("The Inbox entry {id} can't be read, so the Inbox doesn't know its file and may copy it again: {e}"),
                    json!({"import_id": id}),
                );
            }
        }
    }
    (known, unfinished)
}

/// Moves the entry folder `import_id`, which has no `inbox.json` (a failed or interrupted
/// copy), to the trash through `Store::trash` (reason [`FAILED_REASON`]); a folder that can't
/// be moved is logged and tried again at the next watch start.
pub(super) async fn discard_folder(store: &Store, import_id: &str) {
    let moved = match entry_dir(import_id) {
        Ok(dir) => store.trash(&dir, FAILED_REASON).await.map(drop),
        Err(e) => Err(e),
    };
    if moved.is_ok() {
        store
            .diagnostics()
            .passed(&codes::CORE_UPKEEP_FAILED, Op::of("inbox.discard_folder"));
    } else if let Err(e) = moved {
        tracing::warn!(import_id, error = %e, "an unfinished inbox folder can't be moved to the trash yet");
        let diagnostics = store.diagnostics();
        diagnostics.report(
            &codes::CORE_UPKEEP_FAILED, Op::of("inbox.discard_folder"),
            &format!("An unfinished Inbox folder can't be moved to the trash yet; the next watch start tries again: {e}"),
            json!({"import_id": import_id}),
        );
    }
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

/// Whether `entry` is kept or dismissed and its `state_utc` [`KEEP_DAYS`] days or more before
/// `now_utc`.
fn expired(entry: &InboxEntry, now_utc: i64) -> bool {
    entry.state != EntryState::New
        && parse_rfc3339(&entry.state_utc)
            .is_some_and(|changed| now_utc >= changed.saturating_add(KEEP_DAYS * 86_400))
}

/// Moves the folder of every kept or dismissed entry whose `state_utc` is [`KEEP_DAYS`] days or
/// more before `now_utc` (Unix seconds) to the trash (P4b-R35), and returns their ids. Each
/// entry is read again under `entries` (the lock `inbox.keep` and `inbox.dismiss` hold) before
/// its folder moves, so a keep or a dismiss in between is seen. A folder that can't be moved
/// is logged and tried again at the next pass.
pub async fn retention_pass(
    store: &Store,
    now_utc: i64,
    entries: &tokio::sync::Mutex<()>,
) -> Vec<String> {
    let mut trashed = Vec::new();
    for candidate in all_entries(store).await {
        if !expired(&candidate, now_utc) {
            continue;
        }
        let _held = entries.lock().await;
        let entry = match read_entry(store, &candidate.import_id).await {
            Ok(Some((entry, _))) if expired(&entry, now_utc) => entry,
            _ => continue,
        };
        let moved = match entry_dir(&entry.import_id) {
            Ok(dir) => store.trash(&dir, RETENTION_REASON).await.map(drop),
            Err(e) => Err(e),
        };
        match moved {
            Ok(()) => {
                store
                    .diagnostics()
                    .passed(&codes::CORE_UPKEEP_FAILED, Op::of("inbox.retention"));
                trashed.push(entry.import_id);
            }
            Err(e) => {
                tracing::warn!(import_id = %entry.import_id, error = %e, "an inbox entry can't be moved to the trash yet");
                let diagnostics = store.diagnostics();
                diagnostics.report(
                    &codes::CORE_UPKEEP_FAILED, Op::of("inbox.retention"),
                    &format!("An expired Inbox entry can't be moved to the trash yet; the next pass tries again: {e}"),
                    json!({"import_id": entry.import_id}),
                );
            }
        }
    }
    trashed
}
