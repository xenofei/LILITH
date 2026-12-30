//! The manifest edits only the app asks for: `app/asset.ai_edit` and `app/asset.trust`. They
//! are no tools; the dispatcher calls them.

use lil_protocol::ErrorBody;
use lil_protocol::codes::{ASSET_UNKNOWN, PARAMS_INVALID};
use lil_schema::{Manifest, TrustState, bare_sha256, is_asset_id, is_slug};
use serde_json::{Value, json};

use super::shared::{NOT_A_SLUG, NOT_AN_ASSET_ID, named, read_manifest};
use crate::pipeline::record::trust_key;
use crate::projects::{ProjectFile, read_project, unknown_project};
use crate::store::{StoreError, Writer, WsPath, path_key};
use crate::workspace::OpenWorkspace;

/// `app/asset.ai_edit`'s edit (P4b-R17, LT-01; Appendix H "Attribution"; the router and
/// `Dispatcher::ai_edit` check the caller): the latest `human_edits[]` entry of
/// `<project>/<asset_id>` with this asset-relative `path` and SHA-256 (with or without
/// `sha256:`) gets `actor: {kind: "claude_code"}` and `relabelled: {utc}`, through one
/// hash-checked manifest edit. Only that entry changes: nothing relabels in bulk, and no other
/// entry, file or index row is touched. The result is the entry as the manifest now holds it.
///
/// # Errors
/// `params.invalid` for a name that isn't a project slug or an asset id; `project.unknown`;
/// `asset.unknown` when the asset has no manifest, or no entry has that path and SHA-256
/// (nothing is written); the store's errors (`manifest.needs_repair`, …).
pub(crate) async fn ai_edit(
    open: &OpenWorkspace,
    project: &str,
    p: &lil_protocol::app::AiEditParams,
    trace_id: &str,
    who: Writer,
) -> Result<lil_protocol::app::AiEditResult, ErrorBody> {
    let manifest = app_manifest_path(open, project, &p.asset_id, trace_id).await?;
    let error = |e: StoreError| e.to_error(trace_id);
    // What is missing first, then the file it names and the asset, each last on its line.
    let unknown = |what: &str, file: Option<&str>| {
        let file = file.map_or(" ".to_string(), |f| format!(" The file: {f}\n"));
        ErrorBody::new(
            &ASSET_UNKNOWN,
            format!(
                "The asset has {what}; asset.get lists its human_edits.{file}The asset: \
                 {project}/{}",
                p.asset_id
            ),
            trace_id,
        )
    };
    if read_manifest(&open.store, &manifest)
        .await
        .map_err(error)?
        .is_none()
    {
        return Err(unknown("no manifest", None));
    }
    let agent = lil_schema::Actor {
        kind: lil_schema::ActorKind::ClaudeCode,
        task_id: None,
        conversation_id: None,
        session_id: None,
    };
    let utc = lil_schema::time::rfc3339(open.store.now_utc());
    let found = std::sync::atomic::AtomicBool::new(false);
    let edit = |m: &mut Manifest| -> Result<(), StoreError> {
        let set = m.set_human_edit_actor(&p.path, &p.sha256, &agent, &utc);
        found.store(set, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    };
    let (after, _) = open
        .store
        .edit_manifest(&manifest, &edit, who)
        .await
        .map_err(error)?;
    let want = bare_sha256(&p.sha256);
    let entry = found
        .load(std::sync::atomic::Ordering::SeqCst)
        .then(|| {
            after
                .get("human_edits")?
                .as_array()?
                .iter()
                .rev()
                .find(|e| {
                    e["path"].as_str() == Some(p.path.as_str())
                        && e["sha256"].as_str().and_then(bare_sha256) == want
                })
        })
        .flatten();
    let Some(entry) = entry else {
        return Err(unknown(
            "no human edit of this file with that SHA-256",
            Some(&p.path),
        ));
    };
    Ok(lil_protocol::app::AiEditResult {
        human_edit: entry.clone(),
    })
}

/// The manifest path of `project`/`asset_id` for an `app/asset.*` method ([`ai_edit`],
/// [`trust`]), once the names are checked and the project is there.
///
/// # Errors
/// `params.invalid` for a name that isn't a project slug or an asset id; `project.unknown`;
/// the store's read error.
async fn app_manifest_path(
    open: &OpenWorkspace,
    project: &str,
    asset_id: &str,
    trace_id: &str,
) -> Result<WsPath, ErrorBody> {
    let invalid = |why: &str| ErrorBody::new(&PARAMS_INVALID, why, trace_id);
    if !is_slug(project) {
        return Err(invalid(NOT_A_SLUG).about(json!({ "project": project })));
    }
    if !is_asset_id(asset_id) {
        return Err(invalid(NOT_AN_ASSET_ID).about(named(project, asset_id)));
    }
    let error = |e: StoreError| e.to_error(trace_id);
    if read_project(&open.store, project).await.map_err(error)? == ProjectFile::Missing {
        let mut e = unknown_project(project);
        e.trace_id = trace_id.to_string();
        return Err(e);
    }
    WsPath::parse(&format!(
        "projects/{project}/assets/{asset_id}/{asset_id}.manifest.json"
    ))
    .map_err(error)
}

/// `app/asset.trust {project?, asset_id, paths?}` (ARCH-060; Appendix H "Trust"; P4b-R28),
/// the one call that clears a trust record: in `open`'s `project` (resolved by the caller), each
/// untrusted record of `paths` (every untrusted record of the asset when `paths` is left out)
/// becomes `trusted` with `marked_trusted: {utc}`, its sources kept, through one hash-checked
/// manifest edit. The result lists the paths it changed, in the order asked (`trust` map order
/// without `paths`); a path that is trusted already (marked earlier, or a file the suite made,
/// which has no record) is left out without an error. Nothing else is touched.
///
/// # Errors
/// `params.invalid` for a name that isn't a project slug or an asset id; `project.unknown`;
/// `asset.unknown` when the asset has no manifest, or a path is neither in its `trust` map
/// nor a file its manifest names (a run file, a sealed file in `hashes`, a `human_edits[]`
/// entry), and then nothing is written; the store's errors (`manifest.needs_repair`, …).
pub(crate) async fn trust(
    open: &OpenWorkspace,
    project: &str,
    p: &lil_protocol::app::AssetTrustParams,
    trace_id: &str,
    who: Writer,
) -> Result<lil_protocol::app::AssetTrustResult, ErrorBody> {
    let manifest = app_manifest_path(open, project, &p.asset_id, trace_id).await?;
    let error = |e: StoreError| e.to_error(trace_id);
    // What is missing first, then the file it names and the asset, each last on its line.
    let unknown = |what: &str, file: Option<&str>| {
        let file = file.map_or(" ".to_string(), |f| format!(" The file: {f}\n"));
        ErrorBody::new(
            &ASSET_UNKNOWN,
            format!(
                "The asset has {what}; asset.get lists its trust records.{file}The asset: \
                 {project}/{}",
                p.asset_id
            ),
            trace_id,
        )
    };
    let utc = lil_schema::time::rfc3339(open.store.now_utc());
    // What the edit found: the paths it marked, or the file it doesn't have (`None`: no
    // manifest), so it wrote nothing.
    let found: std::sync::Mutex<Result<Vec<String>, Option<String>>> =
        std::sync::Mutex::new(Ok(Vec::new()));
    let edit = |m: &mut Manifest| -> Result<(), StoreError> {
        let marked = if m.get("asset_id").is_none() {
            Err(None)
        } else {
            mark_trusted(m, p.paths.as_deref(), &utc).map_err(Some)
        };
        let refused = marked.is_err();
        *found
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = marked;
        if refused {
            // Nothing is written; the caller answers `asset.unknown`.
            return Err(StoreError::Invalid("unknown path".to_string()));
        }
        Ok(())
    };
    if read_manifest(&open.store, &manifest)
        .await
        .map_err(error)?
        .is_none()
    {
        return Err(unknown("no manifest", None));
    }
    let edited = open.store.edit_manifest(&manifest, &edit, who).await;
    let found = found
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match (edited, found) {
        (_, Err(None)) => Err(unknown("no manifest", None)),
        (_, Err(Some(path))) => Err(unknown("no such file in its manifest", Some(&path))),
        (Err(e), Ok(_)) => Err(error(e)),
        (Ok(_), Ok(trusted)) => Ok(lil_protocol::app::AssetTrustResult { trusted }),
    }
}

/// Marks the untrusted records of `paths` (every record when `None`) of `m` as trusted at
/// `utc` ([`trust`]); the record keys it changed, each once. A path finds its record without
/// regard to case (`record::trust_key`, as the seal matches names). `Err(path)` for the first
/// path that is neither in the `trust` map nor a file the manifest names, and then `m` is
/// unchanged.
fn mark_trusted(
    m: &mut Manifest,
    paths: Option<&[String]>,
    utc: &str,
) -> Result<Vec<String>, String> {
    let wanted: Vec<String> = match paths {
        Some(paths) => {
            let mut keys = Vec::new();
            for path in paths {
                match trust_key(m, path) {
                    Some(key) => keys.push(key),
                    // A file the suite made: trusted already.
                    None if names_file(m, path) => {}
                    None => return Err(path.clone()),
                }
            }
            keys
        }
        None => match m.get("trust") {
            Some(Value::Object(records)) => records.keys().cloned().collect(),
            _ => Vec::new(),
        },
    };
    let mut changed: Vec<String> = Vec::new();
    for path in wanted {
        let Some(mut record) = m.trust(&path) else {
            continue;
        };
        if record.state == TrustState::Trusted || changed.contains(&path) {
            continue;
        }
        record.state = TrustState::Trusted;
        record.marked_trusted = Some(utc.to_string());
        m.set_trust(&path, Some(&record));
        changed.push(path);
    }
    Ok(changed)
}

/// Whether `m` names the asset-relative `path` as one of its files: a run file, a sealed file
/// (a `hashes` key) or a `human_edits[]` entry (without regard to case, as [`path_key`] folds).
fn names_file(m: &Manifest, path: &str) -> bool {
    let view = m.view();
    let key = path_key(path);
    let same = |p: &str| path_key(p) == key;
    view.candidate_runs
        .iter()
        .flat_map(|r| &r.files)
        .any(|f| same(&f.path))
        || view.human_edits.iter().any(|e| same(&e.path))
        || matches!(m.get("hashes"), Some(Value::Object(h)) if h.keys().any(|k| same(k)))
}
