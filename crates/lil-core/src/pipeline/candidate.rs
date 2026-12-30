//! A candidate run made of staged files (CORE-023, CORE-047), whoever made them: an import, a
//! collect, an inbox keep or a generation. [`open_run`] takes the asset's version lock and
//! gives the run its id; [`plan_run`] makes the [`RecordPlan`] that moves the files in and adds
//! the run to the manifest. Nothing here copies, moves or writes a file: the caller stages the
//! files, and the plan is applied by [`apply_record`](super::apply_record).
//!
//! The lock is held from [`open_run`] until the plan is applied (or dropped), so two runs of
//! one asset opened in the same minute never take the same id.
//!
//! [`open_run`] refuses a manifest that doesn't parse or is damaged. That the names are valid,
//! the project exists and no folder on the way is a link (`Store::refuse_links`) is the
//! caller's to check before it; a `blocked` or `deprecated` asset is refused when the plan is
//! applied ([`start_candidate_run`]).

use std::path::PathBuf;
use std::sync::Arc;

use lil_schema::{Actor, AssetRef, Manifest, StatusBy, TrustRecord};
use serde_json::{Map, Value, json};
use tokio::sync::OwnedMutexGuard;

use super::record::{RecordBranch, RecordPlan, manifest_rel, start_candidate_run};
use crate::store::{CommitOp, ManifestEdit, OutputMove, Store, StoreError, Writer, WsPath};

/// A file of a new run, in a staging handle.
#[derive(Debug, Clone)]
pub struct StagedFile {
    /// Where it is staged.
    pub from: PathBuf,
    /// Its name in the run folder.
    pub name: String,
    /// Bare hex.
    pub sha256: String,
    /// Further keys of its `files[]` entry (`seed`, `take`, `primary`, `from`, …). `role` is
    /// `candidate` unless it is given here; `path` and `sha256` are never taken from here.
    pub entry: Map<String, Value>,
    /// Its trust record (ARCH-060); `None` for a file the suite made.
    pub trust: Option<TrustRecord>,
}

/// What a new run records.
pub struct NewRun {
    pub project: String,
    pub asset_id: String,
    /// For an asset that has no manifest yet.
    pub asset_type: String,
    pub files: Vec<StagedFile>,
    pub recipe: Option<Value>,
    /// A further change in the same manifest edit, made after the run and its trust records.
    pub also: Option<ManifestEdit>,
    pub by: StatusBy,
    pub actor: Actor,
    pub who: Writer,
    /// The `progress.md` line's text ([`RecordPlan::progress_entry`]).
    pub progress: String,
}

/// A run that has its id but isn't recorded yet; it holds the asset's version lock.
#[derive(Debug)]
pub struct Opened {
    guard: OwnedMutexGuard<()>,
    run_id: String,
    /// The `creation_uuid` of an asset that has no manifest yet.
    uuid: String,
    now_utc: i64,
}

impl Opened {
    pub fn run_id(&self) -> &str {
        &self.run_id
    }
}

/// Opens a new run of the asset: takes its version lock, checks its manifest and chooses the
/// run's id.
///
/// # Errors
/// `manifest.needs_repair` for a manifest that doesn't parse or is [`damaged`];
/// `store.path_invalid` for names that make no path; the store's read errors.
pub async fn open_run(
    store: &Arc<Store>,
    project: &str,
    asset_id: &str,
) -> Result<Opened, StoreError> {
    let dir = asset_dir(project, asset_id)?;
    let rel = manifest_rel(project, asset_id)?;
    let guard = store.version_lock(project, asset_id).lock_owned().await;
    let current = read_manifest(store, &rel).await?;
    if current.as_ref().is_some_and(damaged) {
        return Err(StoreError::NeedsRepair(rel));
    }
    let now_utc = store.now_utc();
    let run_id = store.next_run_id(&dir, current.as_ref(), now_utc).await?;
    Ok(Opened {
        guard,
        run_id,
        uuid: store.ids().uuid(),
        now_utc,
    })
}

/// The plan that records `run` as the run `opened` in workspace `ws_id`, and the files'
/// candidate refs, in the order of `run.files`. The plan holds the version lock until it is
/// applied.
///
/// # Errors
/// `store.path_invalid` for a name that makes no path in the run folder.
pub fn plan_run(
    ws_id: &str,
    opened: Opened,
    run: NewRun,
) -> Result<(RecordPlan, Vec<String>), StoreError> {
    let Opened {
        guard,
        run_id,
        uuid,
        now_utc,
    } = opened;
    let NewRun {
        project,
        asset_id,
        asset_type,
        files,
        recipe,
        also,
        by,
        actor,
        who,
        progress,
    } = run;
    let dir = asset_dir(&project, &asset_id)?;
    let rel = manifest_rel(&project, &asset_id)?;
    let mut outputs = Vec::with_capacity(files.len());
    let mut records = Vec::with_capacity(files.len());
    let mut refs = Vec::with_capacity(files.len());
    let mut trust = Vec::new();
    for file in files {
        let path = format!("candidates/{run_id}/{}", file.name);
        outputs.push(OutputMove {
            from: file.from,
            to: dir.join(&path)?,
        });
        let mut record = Map::new();
        record.insert("path".into(), Value::from(path.as_str()));
        record.insert("role".into(), Value::from("candidate"));
        record.insert("sha256".into(), Value::from(file.sha256));
        for (key, value) in file.entry {
            if key != "path" && key != "sha256" {
                record.insert(key, value);
            }
        }
        records.push(Value::Object(record));
        if let Some(record) = file.trust {
            trust.push((path, record));
        }
        refs.push(
            AssetRef::Candidate {
                ws: ws_id.to_string(),
                project: project.clone(),
                asset: asset_id.clone(),
                run: run_id.clone(),
                file: file.name,
            }
            .to_string(),
        );
    }
    let mut entry = json!({
        "run_id": run_id,
        "path": format!("candidates/{run_id}/"),
        "status": "open",
        "created": lil_schema::time::rfc3339(now_utc),
        "target_version": null,
        "files": records,
        "selected": null,
        "signed_off": null,
        "pinned": false,
    });
    if let Some(recipe) = recipe {
        entry["recipe"] = recipe;
    }
    let edit: ManifestEdit = {
        let (rel, project, asset_id) = (rel.clone(), project.clone(), asset_id.clone());
        Arc::new(move |m: &mut Manifest| {
            if damaged(m) {
                return Err(StoreError::NeedsRepair(rel.clone()));
            }
            if m.get("asset_id").is_none() {
                *m = Manifest::new(&project, &asset_id, &asset_type, &uuid);
            }
            let Value::Object(entry) = entry.clone() else {
                unreachable!("the run is an object");
            };
            start_candidate_run(m, entry, &by, &actor, now_utc)?;
            for (path, record) in &trust {
                m.set_trust(path, Some(record));
            }
            also.as_ref().map_or(Ok(()), |also| also(m))
        })
    };
    let plan = RecordPlan {
        branch: RecordBranch::CandidateRun { run_id },
        project,
        asset_id,
        commit: CommitOp {
            outputs,
            moved: Vec::new(),
            removed: Vec::new(),
            manifest: Some((rel, edit)),
            job_line: None,
            progress: None,
            who,
        },
        progress_entry: progress,
        refs: refs.clone(),
        version_guard: Some(guard),
        writer: who,
    };
    Ok((plan, refs))
}

fn asset_dir(project: &str, asset_id: &str) -> Result<WsPath, StoreError> {
    WsPath::parse(&format!("projects/{project}/assets/{asset_id}"))
}

/// The manifest at `rel`, parsed; `None` when there is none. One that doesn't parse is
/// `manifest.needs_repair`.
pub(crate) async fn read_manifest(
    store: &Store,
    rel: &WsPath,
) -> Result<Option<Manifest>, StoreError> {
    let Some(bytes) = store.read(rel).await? else {
        return Ok(None);
    };
    std::str::from_utf8(&bytes)
        .ok()
        .and_then(|t| Manifest::parse(t).ok())
        .map(|(m, _)| Some(m))
        .ok_or_else(|| StoreError::NeedsRepair(rel.clone()))
}

/// Whether `m`, a manifest that a new run or a link would write, is damaged: it has keys but no
/// `asset_id` (a hand edit, a bad merge or a partial write dropped it). Writing a new manifest
/// over it would lose everything it holds, its trust records included, so the call is
/// refused with `manifest.needs_repair` instead. A missing file or an empty map is a new
/// asset's.
pub(crate) fn damaged(m: &Manifest) -> bool {
    m.get("asset_id").is_none() && !m.as_map().is_empty()
}
