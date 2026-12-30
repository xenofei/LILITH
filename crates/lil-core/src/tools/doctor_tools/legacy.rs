//! Legacy names (owner question 1): the names from before the rename that a workspace still uses,
//! found, told (`legacy.*`) and renamed ([`rename_legacy`]).

use std::path::Path;

use lil_platform::names::{
    LEGACY_WORKSPACE_DIR, LEGACY_WORKSPACE_FILE, WORKSPACE_DIR, WORKSPACE_FILE,
};
use lil_protocol::ErrorBody;
use lil_protocol::words::counted;
use lil_schema::{AssetRef, LEGACY_SCHEME, SCHEME, Version};
use serde_json::Value;

use super::{DoctorCheck, FIXED, INFO, OK, PROBLEM, SKIPPED, projects};
use crate::projects::active::STATE_JSON;
use crate::store::versions::SNAPSHOT;
use crate::store::write::Expect;
use crate::store::{StoreError, Writer, WsPath};
use crate::workspace::OpenWorkspace;

/// The names from before the rename that a workspace still uses.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LegacyNames {
    /// Its workspace file is the legacy one (`LEGACY_WORKSPACE_FILE`): there is no
    /// [`WORKSPACE_FILE`].
    pub workspace_file: bool,
    /// Its active-project hint is the legacy folder's `state.json` (`LEGACY_WORKSPACE_DIR`):
    /// [`STATE_JSON`] is missing.
    pub state_json: bool,
    /// The unsealed asset manifests that hold a legacy ref (`LEGACY_SCHEME`) in a ref field
    /// (`inputs[].ref`, `pinned_inputs[].ref`), workspace-relative, sorted.
    pub legacy_refs: Vec<String>,
    /// Manifests that can't be read now (cloud-only, or a read error), and folders that can't be
    /// listed: not checked, never edited, and listed as skipped; the rest of the rename goes on
    /// without them.
    pub unreadable: Vec<String>,
    /// Manifests that aren't JSON: not checked either. `workspace.needs_repair` reports them.
    pub broken: Vec<String>,
    /// Both workspace files are there: [`WORKSPACE_FILE`] is the one read, and the legacy one
    /// (`LEGACY_WORKSPACE_FILE`) is left as it is.
    pub stray_file: bool,
}

impl LegacyNames {
    fn is_empty(&self) -> bool {
        !self.workspace_file && !self.state_json && self.legacy_refs.is_empty()
    }

    /// The names, in plain words.
    fn describe(&self) -> String {
        let mut parts = Vec::new();
        if self.workspace_file {
            parts.push(format!(
                "the workspace file {LEGACY_WORKSPACE_FILE} (becomes {WORKSPACE_FILE})"
            ));
        }
        // Each on its own line, its path last: the store's path cut runs to the end of a line
        // (Appendix M "App reports").
        if self.state_json {
            parts.push(format!(
                "the active-project hint, copied to {WORKSPACE_DIR} (the old folder stays): \
                 {LEGACY_WORKSPACE_DIR}\\state.json"
            ));
        }
        if !self.legacy_refs.is_empty() {
            parts.push(format!(
                "refs in the old scheme, rewritten to the new one, in {} manifest(s): {}",
                self.legacy_refs.len(),
                self.legacy_refs.join(", ")
            ));
        }
        parts.join("\n")
    }
}

/// The legacy hint, in the legacy workspace data folder.
fn legacy_state_json() -> WsPath {
    WsPath::from_disk(format!("{LEGACY_WORKSPACE_DIR}/state.json"))
}

/// Whether there is something at `rel` (attributes only; a cloud-only file counts).
///
/// # Errors
/// Why that can't be told.
pub(super) fn present(root: &Path, rel: &WsPath) -> std::io::Result<bool> {
    match std::fs::symlink_metadata(lil_platform::fs::long_path(&rel.abs(root))) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// What [`manifests_and_snapshots`] finds, workspace-relative.
#[derive(Default)]
struct AssetFiles {
    manifests: Vec<WsPath>,
    snapshots: Vec<WsPath>,
    /// The folders and files that couldn't be looked at: either kind may be there.
    unread: Vec<String>,
}

/// The asset manifests and the sealed snapshots of the workspace:
/// `projects/<p>/assets/<a>/<a>.manifest.json` and `.../v<semver>/manifest.snapshot.json`.
/// Folders are listed without following links.
///
/// # Errors
/// Why the projects can't be listed.
fn manifests_and_snapshots(root: &Path) -> std::io::Result<AssetFiles> {
    /// The folders in `dir`, by name; none when it isn't there, and `unread` names it when it
    /// can't be listed whole.
    fn folders(root: &Path, dir: &str, unread: &mut Vec<String>) -> Vec<String> {
        let path = WsPath::from_disk(dir.to_string()).abs(root);
        let entries = std::fs::read_dir(lil_platform::fs::long_path(&path))
            .and_then(Iterator::collect::<std::io::Result<Vec<_>>>);
        let entries = match entries {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => {
                tracing::info!(folder = dir, error = %e, "a folder can't be listed for legacy refs");
                unread.push(dir.to_string());
                Vec::new()
            }
        };
        let mut names: Vec<String> = entries
            .into_iter()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink()))
            .filter_map(|e| e.file_name().to_str().map(str::to_string))
            .collect();
        names.sort();
        names
    }
    /// Adds the file at `path` to `found`, or to `unread` when it can't be told whether it is
    /// there.
    fn add(root: &Path, path: String, found: &mut Vec<WsPath>, unread: &mut Vec<String>) {
        let rel = WsPath::from_disk(path);
        match present(root, &rel) {
            Ok(true) => found.push(rel),
            Ok(false) => {}
            Err(_) => unread.push(rel.as_str().to_string()),
        }
    }
    let mut files = AssetFiles::default();
    for project in projects(root)? {
        let assets = format!("projects/{project}/assets");
        for asset in folders(root, &assets, &mut files.unread) {
            let dir = format!("{assets}/{asset}");
            let manifest = format!("{dir}/{asset}.manifest.json");
            add(root, manifest, &mut files.manifests, &mut files.unread);
            for version in folders(root, &dir, &mut files.unread) {
                let sealed = version
                    .strip_prefix('v')
                    .is_some_and(|v| v.parse::<Version>().is_ok());
                if sealed {
                    let snapshot = format!("{dir}/{version}/{SNAPSHOT}");
                    add(root, snapshot, &mut files.snapshots, &mut files.unread);
                }
            }
        }
    }
    Ok(files)
}

/// The manifest fields that hold refs (I6): `inputs[].ref` and `pinned_inputs[].ref`. Only
/// these are rewritten; any other string, a note equal to a ref among them, stays as written.
const REF_LISTS: [&str; 2] = ["inputs", "pinned_inputs"];

/// Whether `s` is a legacy ref (`LEGACY_SCHEME`) that reads as an [`AssetRef`].
fn is_legacy_ref(s: &str) -> bool {
    s.starts_with(LEGACY_SCHEME) && s.parse::<AssetRef>().is_ok()
}

/// The legacy refs in the ref fields of the manifest `value` ([`REF_LISTS`]).
fn find_legacy_refs(value: &Value, out: &mut Vec<String>) {
    for list in REF_LISTS {
        for item in value
            .get(list)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(r) = item.get("ref").and_then(Value::as_str)
                && is_legacy_ref(r)
            {
                out.push(r.to_string());
            }
        }
    }
}

/// The legacy refs in the ref fields of the manifest `bytes`; `None` when it isn't JSON, so
/// nothing can be said of its refs.
fn legacy_refs_in(bytes: &[u8]) -> Option<Vec<String>> {
    let mut refs = Vec::new();
    find_legacy_refs(&json_of(std::str::from_utf8(bytes).ok()?)?, &mut refs);
    Some(refs)
}

/// The JSON of `text` (a leading byte-order mark is skipped), or `None`.
fn json_of(text: &str) -> Option<Value> {
    serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(text)).ok()
}

/// The manifest `value` with the legacy refs of its ref fields ([`REF_LISTS`]) written with
/// [`SCHEME`] instead, and nothing else changed.
fn with_new_scheme(value: &Value) -> Value {
    let mut out = value.clone();
    for list in REF_LISTS {
        let items = out.get_mut(list).and_then(Value::as_array_mut);
        for item in items.into_iter().flatten() {
            if let Some(slot) = item.get_mut("ref")
                && let Some(r) = slot.as_str()
                && is_legacy_ref(r)
            {
                *slot = Value::String(format!("{SCHEME}{}", &r[LEGACY_SCHEME.len()..]));
            }
        }
    }
    out
}

/// `text` with each `"ref": <old>` (any whitespace around the colon) written as
/// `"ref": <new>`; `old` and `new` are JSON-encoded strings. The same string after any other
/// key is left alone.
fn replace_ref_values(text: &str, old: &str, new: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(old) {
        let (before, after) = rest.split_at(at);
        let lead = before.trim_end_matches([' ', '\t', '\r', '\n']);
        let is_ref = lead.strip_suffix(':').is_some_and(|key| {
            key.trim_end_matches([' ', '\t', '\r', '\n'])
                .ends_with("\"ref\"")
        });
        out.push_str(before);
        out.push_str(if is_ref { new } else { old });
        rest = &after[old.len()..];
    }
    out.push_str(rest);
    out
}

/// `text` (a manifest) with the legacy refs of its ref fields rewritten by targeted edits:
/// each `"ref": "<legacy ref>"` value is replaced where it stands, so every other byte
/// (spacing, line endings, key order, free text that mentions or equals a legacy ref) stays as
/// it is. The result must read as the same JSON with only those ref fields changed; otherwise
/// nothing is written.
fn rewrite_legacy_refs(rel: &WsPath, text: &str) -> Result<String, StoreError> {
    let refuse = |why: &str| StoreError::Io {
        path: rel.as_str().to_string(),
        why: why.to_string(),
    };
    let Some(before) = json_of(text) else {
        return Err(refuse(
            "it isn't valid JSON, so its refs can't be rewritten",
        ));
    };
    let mut refs = Vec::new();
    find_legacy_refs(&before, &mut refs);
    refs.sort();
    refs.dedup();
    let mut out = text.to_string();
    for old in &refs {
        let new = format!("{SCHEME}{}", &old[LEGACY_SCHEME.len()..]);
        let (old, new) = (Value::String(old.clone()), Value::String(new));
        out = replace_ref_values(&out, &old.to_string(), &new.to_string());
    }
    if json_of(&out).as_ref() != Some(&with_new_scheme(&before)) {
        return Err(refuse(
            "a legacy ref in it is written another way (escaped, or under a `ref` key outside \
             inputs and pinned_inputs), so it can't be rewritten with targeted edits; rewrite \
             it by hand",
        ));
    }
    Ok(out)
}

/// The names from before the rename that `open`'s workspace still uses (owner question 1).
///
/// A manifest that can't be read (cloud-only, or a read error), or a folder that can't be
/// listed, is listed in [`LegacyNames::unreadable`], and one that isn't JSON in
/// [`LegacyNames::broken`], never an error, so it doesn't hold up the rest.
///
/// # Errors
/// `store.io` when the projects can't be listed, or it can't be told which workspace files are
/// there.
pub async fn legacy_names(open: &OpenWorkspace) -> Result<LegacyNames, ErrorBody> {
    let store = &open.store;
    let root = store.root();
    let file = |name: &str| WsPath::from_disk(name.to_string());
    let unlooked = |path: &str, e: &std::io::Error| {
        let (path, why) = (path.to_string(), e.to_string());
        StoreError::Io { path, why }.to_error("")
    };
    let there = |rel: &WsPath| present(root, rel).map_err(|e| unlooked(rel.as_str(), &e));
    let (legacy_file, new_file) = (
        there(&file(LEGACY_WORKSPACE_FILE))?,
        there(&file(WORKSPACE_FILE))?,
    );
    let new_hint = WsPath::parse(STATE_JSON).expect("the state.json path is valid");
    let state_json = there(&legacy_state_json())? && !there(&new_hint)?;
    let (mut legacy_refs, mut broken) = (Vec::new(), Vec::new());
    let AssetFiles {
        manifests,
        unread: mut unreadable,
        ..
    } = manifests_and_snapshots(root).map_err(|e| unlooked("projects", &e))?;
    for manifest in manifests {
        let bytes = match store.read(&manifest).await {
            Ok(Some(bytes)) => bytes,
            Ok(None) => continue,
            Err(e) => {
                tracing::info!(manifest = %manifest, error = %e, "a manifest can't be checked for legacy refs");
                unreadable.push(manifest.as_str().to_string());
                continue;
            }
        };
        match legacy_refs_in(&bytes) {
            Some(refs) if refs.is_empty() => {}
            Some(_) => legacy_refs.push(manifest.as_str().to_string()),
            None => broken.push(manifest.as_str().to_string()),
        }
    }
    Ok(LegacyNames {
        workspace_file: legacy_file && !new_file,
        state_json,
        legacy_refs,
        unreadable,
        broken,
        stray_file: legacy_file && new_file,
    })
}

/// The sealed snapshots that hold a legacy ref, workspace-relative: never rewritten. Then those
/// that can't be read now, with the folders that can't be listed.
async fn sealed_legacy_refs(open: &OpenWorkspace) -> (Vec<String>, Vec<String>) {
    let mut found = Vec::new();
    let AssetFiles {
        snapshots,
        mut unread,
        ..
    } = match manifests_and_snapshots(open.store.root()) {
        Ok(files) => files,
        Err(e) => return (found, vec![format!("projects ({e})")]),
    };
    for snapshot in snapshots {
        let bytes = match open.store.read(&snapshot).await {
            Ok(Some(bytes)) => bytes,
            Ok(None) => continue,
            Err(_) => {
                unread.push(snapshot.as_str().to_string());
                continue;
            }
        };
        match legacy_refs_in(&bytes) {
            Some(refs) if refs.is_empty() => {}
            Some(_) => found.push(snapshot.as_str().to_string()),
            None => unread.push(snapshot.as_str().to_string()),
        }
    }
    (found, unread)
}

/// Renames what [`legacy_names`] finds, through the store, in this order: the hint (the legacy
/// `state.json`'s bytes are written to [`STATE_JSON`], a new file; the legacy folder is left as
/// it is), the refs (each unsealed manifest by targeted, hash-checked edits), and last the
/// workspace file (moved to [`WORKSPACE_FILE`], never over a file). Nothing is deleted. A
/// sealed snapshot is never touched: it is returned as skipped. A manifest that can't be read
/// (cloud-only) is skipped too, in [`LegacyNames::unreadable`], and the rest goes on.
///
/// Each step is one store write, and until the last one the workspace still reads as it did
/// (its file is the legacy one, a missing new hint falls back to the legacy one, and legacy refs
/// still parse), so an interruption leaves a workspace the core serves; the next call finds
/// what is left and finishes it.
///
/// # Errors
/// The first store error; the steps before it stay done.
pub async fn rename_legacy(
    open: &OpenWorkspace,
    who: Writer,
) -> Result<(LegacyNames, Vec<String>), ErrorBody> {
    let found = legacy_names(open).await?;
    let store = &open.store;
    let mut renamed = LegacyNames::default();
    if found.state_json {
        let legacy = legacy_state_json();
        if let Some(bytes) = store.read(&legacy).await.map_err(|e| e.to_error(""))? {
            let new_hint = WsPath::parse(STATE_JSON).expect("the state.json path is valid");
            store
                .write(&new_hint, bytes, Expect::New, who)
                .await
                .map_err(|e| e.to_error(""))?;
            renamed.state_json = true;
        }
    }
    renamed.unreadable.clone_from(&found.unreadable);
    for manifest in &found.legacy_refs {
        let rel = WsPath::parse(manifest).map_err(|e| e.to_error(""))?;
        let edit_rel = rel.clone();
        let edit = move |current: &str| rewrite_legacy_refs(&edit_rel, current);
        match store.edit_text(&rel, &edit, who).await {
            Ok(_) => renamed.legacy_refs.push(manifest.clone()),
            // It went cloud-only since it was read: skipped like the others.
            Err(StoreError::HashConflict {
                cloud_only: true, ..
            }) => renamed.unreadable.push(manifest.clone()),
            Err(e) => return Err(e.to_error("")),
        }
    }
    if found.workspace_file {
        let (from, to) = (
            WsPath::from_disk(LEGACY_WORKSPACE_FILE.to_string()),
            WsPath::from_disk(WORKSPACE_FILE.to_string()),
        );
        store
            .rename_new(&from, &to, who)
            .await
            .map_err(|e| e.to_error(""))?;
        renamed.workspace_file = true;
    }
    tracing::info!(workspace = %open.ws.path.display(), ?renamed, "legacy names renamed");
    Ok((renamed, sealed_legacy_refs(open).await.0))
}

/// `legacy.names` and, when sealed snapshots hold legacy refs, `legacy.sealed_refs`.
pub(super) async fn legacy_checks(
    open: &OpenWorkspace,
    rename: bool,
    who: Writer,
) -> Vec<DoctorCheck> {
    legacy_group(open, rename, who)
        .await
        .unwrap_or_else(|names| vec![names])
}

/// [`legacy_checks`]; `Err` with `legacy.names` `skipped` when the names can't be checked.
pub(super) async fn legacy_group(
    open: &OpenWorkspace,
    rename: bool,
    who: Writer,
) -> Result<Vec<DoctorCheck>, DoctorCheck> {
    const ID: &str = "legacy.names";
    let found = match legacy_names(open).await {
        Ok(found) => found,
        Err(e) => {
            return Err(DoctorCheck::new(
                ID,
                SKIPPED,
                format!(
                    "the names from before the rename can't be checked; skipped: {}",
                    e.message
                ),
            ));
        }
    };
    let mut unreadable = found.unreadable.clone();
    let unchecked = [unreadable.as_slice(), &found.broken].concat();
    // A manifest that isn't JSON is named beside what was found: no other legacy check does.
    let broken = if found.broken.is_empty() {
        String::new()
    } else {
        format!(
            "\n{} JSON, so not checked for refs in the old scheme: {}",
            counted(found.broken.len(), "manifest isn't", "manifests aren't"),
            found.broken.join(", ")
        )
    };
    let names = if found.is_empty() && !unchecked.is_empty() {
        DoctorCheck::new(
            ID,
            SKIPPED,
            format!(
                "the workspace uses LILITH's names, as far as it can be read, but {} can't be \
                 read now; skipped: {}",
                counted(
                    unchecked.len(),
                    "manifest or folder",
                    "manifests or folders"
                ),
                unchecked.join(", ")
            ),
        )
    } else if found.is_empty() {
        DoctorCheck::new(ID, OK, "the workspace uses LILITH's names")
    } else if !rename {
        DoctorCheck::new(
            ID,
            PROBLEM,
            format!(
                "legacy names from before the rename (run lil doctor in a terminal; it asks \
                 before it renames them):\n{}{broken}",
                found.describe()
            ),
        )
    } else {
        match rename_legacy(open, who).await {
            Ok((renamed, _)) => {
                unreadable.clone_from(&renamed.unreadable);
                DoctorCheck::new(
                    ID,
                    FIXED,
                    format!("legacy names renamed:\n{}{broken}", renamed.describe()),
                )
            }
            Err(e) => DoctorCheck::new(
                ID,
                PROBLEM,
                format!(
                    "legacy names from before the rename (the rename stopped; run lil doctor \
                     again, it finishes what is left): {}\n{}{broken}",
                    e.message,
                    found.describe()
                ),
            ),
        }
    };
    let mut checks = vec![names];
    if !unreadable.is_empty() {
        checks.push(DoctorCheck::new(
            "legacy.unreadable",
            INFO,
            format!(
                "{} manifest(s) or folder(s) can't be read now (cloud-only, or a read error), so \
                 they weren't checked for refs in the old scheme and are left as they are — make \
                 them available offline, then run lil doctor again: {}",
                unreadable.len(),
                unreadable.join(", ")
            ),
        ));
    }
    if found.stray_file {
        checks.push(DoctorCheck::new(
            "legacy.stray_file",
            INFO,
            format!(
                "both {WORKSPACE_FILE} and {LEGACY_WORKSPACE_FILE} are in the workspace: LILITH \
                 reads {WORKSPACE_FILE} and leaves {LEGACY_WORKSPACE_FILE} as it is; remove it \
                 yourself once you don't need it"
            ),
        ));
    }
    let (sealed, unread) = sealed_legacy_refs(open).await;
    let unread = (!unread.is_empty()).then(|| {
        format!(
            "{} can't be read now, so refs in the old scheme may be there: {}",
            counted(
                unread.len(),
                "sealed snapshot or folder",
                "sealed snapshots or folders"
            ),
            unread.join(", ")
        )
    });
    if sealed.is_empty()
        && let Some(unread) = &unread
    {
        checks.push(DoctorCheck::new("legacy.sealed_refs", SKIPPED, unread));
    }
    if !sealed.is_empty() {
        let state = if rename && !found.is_empty() {
            SKIPPED
        } else {
            INFO
        };
        let mut detail = format!(
            "{} sealed snapshot(s) keep their refs in the old scheme and are left as they are \
             (a sealed version is never rewritten, and those refs still read): {}",
            sealed.len(),
            sealed.join(", ")
        );
        if let Some(unread) = unread {
            detail.push('\n');
            detail.push_str(&unread);
        }
        checks.push(DoctorCheck::new("legacy.sealed_refs", state, detail));
    }
    Ok(checks)
}
