//! The files a call copies in, for `asset.import`, `asset.collect` and `inbox.keep`: which paths
//! and names are taken, and the candidate run they are staged as.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use lil_protocol::codes::REF_HASH_MISMATCH;
use lil_protocol::{CallerKind, ErrorBody};
use lil_schema::{AssetRef, Manifest, TrustRecord, TrustSource, TrustSourceKind, TrustState};
use serde_json::{Value, json};

use super::args::NamedFile;
use super::import::InboxOrigin;
use super::shared::{Asset, invalid, read_manifest};
use crate::pipeline::{RecordBranch, RecordPlan, actor_of, start_candidate_run, status_by};
use crate::store::{CommitOp, ManifestEdit, OutputMove, StoreError, Writer, WsPath, path_key};
use crate::tools::registry::CallCtx;
use crate::tools::services::AssetServices;

/// The name a file at `path` gets in the workspace: its last component, which must be one the
/// workspace accepts and hold no `#` (candidate refs can't name it otherwise).
fn workspace_name(ctx: &CallCtx, path: &Path) -> Result<String, ErrorBody> {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::to_string)
        .ok_or_else(|| invalid(ctx, "a file to import has no usable file name".to_string()))?;
    if name.contains('#') || WsPath::parse(&name).is_err() {
        return Err(invalid(
            ctx,
            "a file name to import holds a character or form the workspace refuses ('#', \
             a reserved name, a trailing dot or space, …); rename the file first"
                .to_string(),
        ));
    }
    Ok(name)
}

/// The sources named by `paths` (absolute), with their workspace names, which must differ
/// (without regard to case). From an agent (a caller that isn't `ui:*` or `cli`), each path is
/// judged on its text first, before anything looks it up ([`agent_may_import`], CORE-029).
pub(super) fn sources(
    ctx: &CallCtx,
    services: &AssetServices,
    a: &Asset,
    paths: &[String],
) -> Result<Vec<(PathBuf, String)>, ErrorBody> {
    if paths.is_empty() {
        return Err(invalid(ctx, "files lists at least one file".to_string()));
    }
    let agent = !matches!(ctx.session.caller, CallerKind::Ui(_) | CallerKind::Cli);
    let mut seen = BTreeSet::new();
    let mut found = Vec::with_capacity(paths.len());
    for p in paths {
        if agent && !agent_may_import(p, services, a) {
            return Err(StoreError::PathInvalid {
                path: p.clone(),
                why: "an agent imports only from the workspace, its inbox or the owned \
                      engine's output folder, judged by the path's text; import it from the app"
                    .to_string(),
            }
            .to_error(&ctx.trace_id));
        }
        let path = PathBuf::from(p);
        if !path.is_absolute() {
            return Err(invalid(
                ctx,
                "every file is named by its absolute path".to_string(),
            ));
        }
        let name = workspace_name(ctx, &path)?;
        if !seen.insert(path_key(&name)) {
            return Err(invalid(
                ctx,
                "two files to import have the same name; a run holds each name once".to_string(),
            ));
        }
        found.push((path, name));
    }
    Ok(found)
}

/// Whether an agent may import from `path`, on its text alone (CORE-029, owner decisions
/// 2026-12-12): it must lie inside the workspace (its `inbox/` with it) or the owned engine's
/// output folder. `lil_platform::paths::may_hand_on` judges the spelling and admits a network
/// path only inside those folders; a local path must also be inside one of them by its text
/// (ASCII case ignored, `/` read as `\`, no `.` or `..` part). Only a drive path's drive is
/// asked about; nothing is opened.
fn agent_may_import(path: &str, services: &AssetServices, a: &Asset) -> bool {
    let mut folders = vec![a.open.ws.path.clone()];
    folders.extend(
        services
            .engine_output
            .get()
            .and_then(|output| output.owned_output()),
    );
    let norm = |s: &str| {
        s.replace('/', "\\")
            .to_ascii_lowercase()
            .trim_end_matches('\\')
            .to_string()
    };
    let target = norm(path);
    let inside = !target.split('\\').any(|c| c == "." || c == "..")
        && folders.iter().any(|folder| {
            let folder = norm(&folder.to_string_lossy());
            target
                .strip_prefix(&folder)
                .is_some_and(|rest| rest.starts_with('\\'))
        });
    inside
        && lil_platform::paths::may_hand_on(path, lil_platform::fs::drive_kind, || folders.clone())
}

pub(super) fn untrusted(names: &[String]) -> Vec<NamedFile> {
    names
        .iter()
        .map(|n| NamedFile {
            name: n.clone(),
            untrusted: true,
        })
        .collect()
}

/// What [`stage_candidate_run`] staged: the run id, and per file its candidate ref, its name
/// and its SHA-256.
pub(super) struct StagedRun {
    pub(super) run_id: String,
    pub(super) refs: Vec<String>,
    pub(super) names: Vec<String>,
    pub(super) hashes: Vec<String>,
}

/// Copies `files` into a staging handle and leaves a candidate-run plan for the Record stage.
/// With `remove_external` (`asset.collect`) the manifest edit also removes `external`. Each
/// file gets an `untrusted` trust record (ARCH-060), its source `import` or, with
/// `remove_external`, `collect`, and `ref` the path it came from; with `inbox` (`inbox.keep`,
/// CORE-179) its source is `inbox` with the inbox's `ref`, and the run gets its `recipe`.
/// Staged, committed and recorded for `who` (CORE-040).
#[allow(clippy::too_many_arguments)] // the inbox's origin joined the import's and collect's
pub(super) async fn stage_candidate_run(
    ctx: &CallCtx,
    a: &Asset,
    asset_type: &str,
    files: &[(PathBuf, String)],
    expected: Option<&HashMap<String, String>>,
    remove_external: bool,
    who: Writer,
    inbox: Option<&InboxOrigin>,
) -> Result<StagedRun, ErrorBody> {
    let store = a.store().clone();
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    // The asset's version lock from the run id to the end of the Record stage: two runs of
    // one asset started in the same minute never take the same id.
    let guard = store
        .version_lock(&a.project, &a.asset_id)
        .lock_owned()
        .await;
    let current = read_manifest(&store, &a.manifest).await.map_err(error)?;
    if current.as_ref().is_some_and(damaged) {
        return Err(error(StoreError::NeedsRepair(a.manifest.clone())));
    }
    let now = store.now_utc();
    let run_id = store
        .next_run_id(&a.dir, current.as_ref(), now)
        .await
        .map_err(error)?;
    let uuid = store.ids().uuid();
    let handle = store.staging_handle().await.map_err(error)?;
    let mut outputs = Vec::with_capacity(files.len());
    let mut records = Vec::with_capacity(files.len());
    let mut refs = Vec::with_capacity(files.len());
    let mut names = Vec::with_capacity(files.len());
    let mut hashes = Vec::with_capacity(files.len());
    let mut trust = Vec::with_capacity(files.len());
    let kind = if inbox.is_some() {
        TrustSourceKind::Inbox
    } else if remove_external {
        TrustSourceKind::Collect
    } else {
        TrustSourceKind::Import
    };
    for (source, name) in files {
        let staged = store.stage_copy(&handle, source, name, who).await;
        let (staged, sha256) = match staged {
            Ok(staged) => staged,
            Err(e) => {
                // What was staged stays in the handle as an orphan; nothing is deleted.
                let _ = store.release_handle(handle).await;
                return Err(error(e));
            }
        };
        if let Some(expected) = expected
            && expected.get(name) != Some(&sha256)
        {
            let _ = store.release_handle(handle).await;
            let mut e = ErrorBody::new(
                &REF_HASH_MISMATCH,
                "A link-external file changed while it was being collected; check it and \
                 link it again.",
                ctx.trace_id.clone(),
            );
            e.data = Some(json!({ "path": source.display().to_string() }));
            return Err(e);
        }
        let to = a
            .dir
            .join(&format!("candidates/{run_id}/{name}"))
            .map_err(error)?;
        outputs.push(OutputMove { from: staged, to });
        records.push(json!({
            "path": format!("candidates/{run_id}/{name}"),
            "role": "candidate",
            "sha256": sha256,
        }));
        // An import or collect names its source by file name and hash, never by the folder
        // it came from (ARCH-060); an inbox keep names the inbox ref.
        let (r#ref, source_sha256) = match inbox {
            Some(origin) => (origin.r#ref.clone(), None),
            None => (
                source
                    .file_name()
                    .map_or_else(|| name.clone(), |n| n.to_string_lossy().into_owned()),
                Some(sha256.clone()),
            ),
        };
        hashes.push(sha256);
        trust.push((
            format!("candidates/{run_id}/{name}"),
            TrustRecord {
                state: TrustState::Untrusted,
                sources: vec![TrustSource { kind, r#ref }],
                sha256: source_sha256,
                marked_trusted: None,
            },
        ));
        refs.push(
            AssetRef::Candidate {
                ws: a.open.ws.id.clone(),
                project: a.project.clone(),
                asset: a.asset_id.clone(),
                run: run_id.clone(),
                file: name.clone(),
            }
            .to_string(),
        );
        names.push(name.clone());
    }
    let mut run = json!({
        "run_id": run_id,
        "path": format!("candidates/{run_id}/"),
        "status": "open",
        "created": lil_schema::time::rfc3339(now),
        "target_version": null,
        "files": records,
        "selected": null,
        "signed_off": null,
        "pinned": false,
    });
    if let Some(origin) = inbox {
        run["recipe"] = origin.recipe.clone();
    }
    let (project, asset_id, asset_type) = (
        a.project.clone(),
        a.asset_id.clone(),
        asset_type.to_string(),
    );
    let by = status_by(&ctx.session.caller);
    let actor = actor_of(&ctx.session.caller);
    let rel = a.manifest.clone();
    let edit: ManifestEdit = Arc::new(move |m: &mut Manifest| {
        if damaged(m) {
            return Err(StoreError::NeedsRepair(rel.clone()));
        }
        if m.get("asset_id").is_none() {
            *m = Manifest::new(&project, &asset_id, &asset_type, &uuid);
        }
        let Value::Object(run) = run.clone() else {
            unreachable!("the run is an object");
        };
        start_candidate_run(m, run, &by, &actor, now)?;
        for (path, record) in &trust {
            m.set_trust(path, Some(record));
        }
        if remove_external {
            m.remove("external");
        }
        Ok(())
    });
    let entry = if remove_external {
        format!(
            "collected {} link-external file(s) into {} as candidate run {run_id}",
            files.len(),
            a.asset_id
        )
    } else {
        format!(
            "imported {} file(s) into {} as candidate run {run_id}",
            files.len(),
            a.asset_id
        )
    };
    ctx.record.set(RecordPlan {
        branch: RecordBranch::CandidateRun {
            run_id: run_id.clone(),
        },
        project: a.project.clone(),
        asset_id: a.asset_id.clone(),
        commit: CommitOp {
            outputs,
            moved: Vec::new(),
            removed: Vec::new(),
            manifest: Some((a.manifest.clone(), edit)),
            job_line: None,
            progress: None,
            who,
        },
        progress_entry: entry,
        refs: refs.clone(),
        version_guard: Some(guard),
        writer: who,
    });
    Ok(StagedRun {
        run_id,
        refs,
        names,
        hashes,
    })
}

/// Whether `m`, a manifest an import or a link would write, is damaged: it has keys but no
/// `asset_id` (a hand edit, a bad merge or a partial write dropped it). Writing a new manifest
/// over it would lose everything it holds, its trust records included, so the import is
/// refused with `manifest.needs_repair` instead. A missing file or an empty map is a new
/// asset's.
pub(super) fn damaged(m: &Manifest) -> bool {
    m.get("asset_id").is_none() && !m.as_map().is_empty()
}
