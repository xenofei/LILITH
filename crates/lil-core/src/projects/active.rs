//! The active project (ARCH-088, ARCH-098): per client session, with `.lilith\state.json`
//! `{"active_project":"<slug>"}` as the untracked last-used hint of the workspace.
//!
//! A call's project is, in this order: its `project` argument; the session's active project;
//! the hint; the workspace's default project ([`default_project`]). A call that names a project
//! and ends `ok` makes it the session's active project and, on a read-write workspace, the hint
//! (the dispatcher does both). A session's active project is forgotten when its connection
//! closes.
//!
//! The default project (CORE-182) is `gallery`, which a new workspace is made with. An older
//! workspace was made with `sketchbook` instead: when it has no `gallery` project and has a
//! `sketchbook` one, that is its default. Nothing is renamed or rewritten.
//!
//! The hint is read from `.lilith\state.json`, or, when that file is missing, from the legacy
//! workspace data folder's `state.json` (`names::LEGACY_WORKSPACE_DIR`, R4). It is written only
//! to `.lilith\state.json`; the legacy file is never written, moved or deleted.

use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use lil_platform::names::LEGACY_WORKSPACE_DIR;
use lil_schema::is_slug;
use serde_json::{Map, Value};

use crate::store::{Store, StoreError, Writer, WsPath};
use crate::workspace::{Access, OpenWorkspace};

/// The project of a call that names none, with no active project and no hint (ARCH-098,
/// CORE-182): a new workspace's default project, and [`default_project`]'s answer unless the
/// workspace is an older one.
pub const DEFAULT_PROJECT: &str = "gallery";
/// The default project of a workspace made before `gallery` was (CORE-182).
pub const OLDER_DEFAULT_PROJECT: &str = "sketchbook";
/// The hint file, workspace-relative.
pub const STATE_JSON: &str = ".lilith/state.json";

/// The active project of each session, by session id.
#[derive(Debug, Default)]
pub struct ActiveProjects {
    by_session: Mutex<HashMap<String, String>>,
}

impl ActiveProjects {
    pub fn new() -> ActiveProjects {
        ActiveProjects::default()
    }

    fn map(&self) -> MutexGuard<'_, HashMap<String, String>> {
        self.by_session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The session's active project.
    pub fn get(&self, session_id: &str) -> Option<String> {
        self.map().get(session_id).cloned()
    }

    /// Makes `slug` the session's active project.
    pub fn set(&self, session_id: &str, slug: &str) {
        self.map().insert(session_id.to_string(), slug.to_string());
    }

    /// Forgets the session's active project (its connection closed).
    pub fn forget(&self, session_id: &str) {
        self.map().remove(session_id);
    }
}

/// The workspace's default project (module docs): [`DEFAULT_PROJECT`], unless it has no
/// `projects/gallery/project.yaml` and has `projects/sketchbook/project.yaml`
/// ([`OLDER_DEFAULT_PROJECT`]). A file that can't be read counts as missing.
pub async fn default_project(store: &Store) -> String {
    let exists = |slug: &'static str| async move {
        let rel = WsPath::parse(&format!("projects/{slug}/project.yaml"))
            .expect("the default projects' paths are valid");
        matches!(store.read(&rel).await, Ok(Some(_)))
    };
    if !exists(DEFAULT_PROJECT).await && exists(OLDER_DEFAULT_PROJECT).await {
        return OLDER_DEFAULT_PROJECT.to_string();
    }
    DEFAULT_PROJECT.to_string()
}

fn state_json() -> WsPath {
    WsPath::parse(STATE_JSON).expect("the state.json path is valid")
}

/// The legacy hint file (R4): read when [`STATE_JSON`] is missing, never written.
fn legacy_state_json() -> WsPath {
    WsPath::parse(&format!("{LEGACY_WORKSPACE_DIR}/state.json"))
        .expect("the legacy state.json path is valid")
}

/// The bytes of the hint file: `.lilith\state.json`, else the legacy one when the new one is
/// missing. `None` when neither can be read.
async fn read_state_json(store: &Store) -> Option<Vec<u8>> {
    for rel in [state_json(), legacy_state_json()] {
        match store.read(&rel).await {
            Ok(Some(bytes)) => return Some(bytes),
            Ok(None) => {}
            Err(e) => {
                tracing::debug!(path = %rel, error = %e, "state.json can't be read; no active-project hint");
                return None;
            }
        }
    }
    None
}

/// The project `state.json` names, when it is a slug. A missing, unreadable or malformed file
/// is no hint.
pub async fn read_hint(store: &Store) -> Option<String> {
    let bytes = read_state_json(store).await?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    value
        .get("active_project")
        .and_then(Value::as_str)
        .filter(|s| is_slug(s))
        .map(str::to_string)
}

/// Makes `slug` the hint in `.lilith\state.json`, through the store's hash-checked edit. Other
/// keys of the file are kept; a file that isn't a JSON object is replaced. While the new file
/// is missing, the legacy file's keys are the starting point (it is only read). Nothing is
/// written when the hint already names `slug`.
///
/// # Errors
/// The store's error (`workspace.read_only` on a read-only workspace).
pub async fn write_hint(store: &Store, slug: &str) -> Result<(), StoreError> {
    if read_hint(store).await.as_deref() == Some(slug) {
        return Ok(());
    }
    let legacy = match store.read(&state_json()).await {
        Ok(None) => store.read(&legacy_state_json()).await.ok().flatten(),
        _ => None,
    };
    let legacy: Map<String, Value> = match legacy.map(|b| serde_json::from_slice::<Value>(&b)) {
        Some(Ok(Value::Object(map))) => map,
        _ => Map::new(),
    };
    let slug = slug.to_string();
    store
        .edit_text(
            &state_json(),
            &move |current: &str| {
                let mut map = match serde_json::from_str::<Value>(current) {
                    Ok(Value::Object(map)) => map,
                    _ if current.is_empty() => legacy.clone(),
                    _ => Map::new(),
                };
                map.insert("active_project".to_string(), Value::from(slug.as_str()));
                Ok(Value::Object(map).to_string())
            },
            Writer::Other,
        )
        .await
        .map(drop)
}

/// What [`remember_project`] did with the hint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HintWrite {
    /// `state.json` names the project (written, or already so).
    Written,
    /// The workspace is served read-only (another core holds `core.lock`, ARCH-028), so the
    /// hint was left alone and no write was tried.
    ReadOnly,
}

/// After a call that named `slug` ended `ok` (ARCH-088): `slug` becomes the session's active
/// project and, on a read-write workspace, the workspace's hint. A read-only workspace's
/// `state.json` is never written to (a write would only be refused).
///
/// # Errors
/// The store's error when the hint can't be written; the active project is set anyway.
pub async fn remember_project(
    active: &ActiveProjects,
    session_id: &str,
    open: &OpenWorkspace,
    slug: &str,
) -> Result<HintWrite, StoreError> {
    active.set(session_id, slug);
    if open.access != Access::ReadWrite {
        return Ok(HintWrite::ReadOnly);
    }
    write_hint(&open.store, slug).await?;
    Ok(HintWrite::Written)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: ARCH-088
    fn a_sessions_active_project_is_kept_until_forgotten() {
        let active = ActiveProjects::new();
        active.set("s_1", "harbor");
        active.set("s_2", "sketchbook");
        assert_eq!(active.get("s_1").as_deref(), Some("harbor"));
        active.forget("s_1");
        assert_eq!(active.get("s_1"), None);
        assert_eq!(active.get("s_2").as_deref(), Some("sketchbook"));
    }
}
