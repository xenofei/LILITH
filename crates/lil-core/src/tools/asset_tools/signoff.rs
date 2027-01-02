//! `asset.signoff`, and the sign-off from the version lock on, which a restore ends with too
//! ("module docs" below are the parent's).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use lil_protocol::ErrorBody;
use lil_protocol::codes::VERSION_EXISTS;
use lil_schema::{AssetRef, Bump, CandidateRun, Manifest, Version, bare_sha256, hash_value};
use serde_json::{Map, Value, json};

use super::args::{BumpArg, ReviewView, SignoffArgs, SignoffResult};
use super::external::link_external_refusal;
use super::shared::{
    Asset, asset_of, conflict, invalid, named, read_manifest, traced, unknown_asset,
};
use crate::pipeline::signoff::top_level_file;
use crate::pipeline::{
    Chosen, HandOff, RecordBranch, RecordPlan, RecordSlot, SignedOffBy, SignoffRecord,
    chosen_files, plan_signoff_with,
};
use crate::store::versions::with_recorded;
use crate::store::{
    CommitOp, ManifestEdit, SNAPSHOT, SealRequest, Sealed, StoreError, Writer, Written, WsPath,
    path_key,
};
use crate::tools::pick_log;
use crate::tools::registry::CallCtx;
use crate::tools::services::AssetServices;

/// What [`signoff_locked`] takes of a sign-off's arguments.
pub(super) struct SignoffCall {
    pub(super) run_id: String,
    pub(super) bump: Option<BumpArg>,
    pub(super) keep_runs: Vec<String>,
    pub(super) review_view: Option<ReviewView>,
}

/// The hashes of the chosen files of run `run_id` whose records have none (a pre-2b run),
/// keyed by the bare name's `path_key`.
async fn hash_unrecorded(
    a: &Asset,
    m: &Manifest,
    run_id: &str,
    files: &[String],
) -> Result<BTreeMap<String, String>, StoreError> {
    let mut filled = BTreeMap::new();
    let view = m.view();
    let Some(run) = view
        .candidate_runs
        .iter()
        .find(|r| r.run_id.eq_ignore_ascii_case(run_id))
    else {
        return Ok(filled);
    };
    for record in run.files.iter().filter(|f| f.sha256.is_none()) {
        let name = record.path.rsplit('/').next().unwrap_or(&record.path);
        if !files.iter().any(|f| f.eq_ignore_ascii_case(name)) {
            continue;
        }
        let Ok(rel) = a.dir.join(&format!("candidates/{}/{name}", run.run_id)) else {
            continue;
        };
        if let Some(hex) = a.store().hash(&rel).await? {
            filled.insert(path_key(name), hex);
        }
    }
    Ok(filled)
}

/// The store error a sign-off's re-applied manifest edit fails with.
fn replanned_error(rel: &WsPath, e: &ErrorBody) -> StoreError {
    match e.code.as_str() {
        "status.invalid_transition" => StoreError::InvalidTransition(e.message.clone()),
        "version.exists" => StoreError::VersionExists(
            e.data
                .as_ref()
                .and_then(|d| d["version"].as_str())
                .unwrap_or_default()
                .to_string(),
        ),
        _ => {
            tracing::warn!(path = %rel, code = %e.code, why = %e.message, "the manifest changed during a sign-off");
            conflict(rel)
        }
    }
}

pub(super) async fn signoff(
    ctx: &CallCtx,
    services: &AssetServices,
    args: SignoffArgs,
) -> Result<(SignoffResult, String), ErrorBody> {
    // Appendix H "Takes": exactly one of `files` and `takes`.
    let chosen = match (args.files, args.takes) {
        (Some(files), None) => Chosen::Files(files),
        (None, Some(takes)) => Chosen::Takes(takes),
        _ => {
            return Err(invalid(
                ctx,
                "a sign-off names exactly one of files and takes".to_string(),
            ));
        }
    };
    let overrides = match args.overrides.as_deref().map(str::parse::<Version>) {
        None => None,
        Some(Ok(v)) => Some(v),
        Some(Err(_)) => {
            return Err(invalid(
                ctx,
                "overrides names a version, as major.minor.patch".to_string(),
            ));
        }
    };
    let a = asset_of(ctx, args.project, &args.asset_id).await?;
    let store = a.store().clone();
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    let Some(m) = read_manifest(&store, &a.manifest).await.map_err(error)? else {
        return Err(unknown_asset(ctx, &a));
    };
    if !m.view().external.is_empty() {
        return Err(link_external_refusal(ctx, &a));
    }
    // From here to the end of the Record stage (CORE-026).
    let guard = store
        .version_lock(&a.project, &a.asset_id)
        .lock_owned()
        .await;
    let call = SignoffCall {
        run_id: args.run_id,
        bump: args.bump,
        keep_runs: args.keep_runs,
        review_view: args.review_view,
    };
    let record = SignoffRecord {
        overrides,
        restored_from: None,
        at: None,
        ..Default::default()
    };
    signoff_locked(ctx, services, a, guard, chosen, call, record).await
}

/// `m` with the sealed files' `v<version>/` keys (`sealed_files`: path and bare hex) added to
/// its `hashes`, keeping a key it has: the Record stage's plan moves a derived file's notes only
/// when the version holds the file (CORE-180). A `hashes` that isn't an object is left for the
/// plan to refuse.
fn with_sealed_keys(mut m: Manifest, sealed_files: &[(String, String)]) -> Manifest {
    let mut hashes = match m.get("hashes") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(h)) => h.clone(),
        Some(_) => return m,
    };
    for (path, hex) in sealed_files {
        hashes
            .entry(path.clone())
            .or_insert_with(|| Value::from(hash_value(hex)));
    }
    m.set("hashes", Value::Object(hashes));
    m
}

/// A chosen file of `run` is missing from its run folder: when a seal already took the run's
/// files into `v<target_version>/`, a folder the manifest records nowhere (a sign-off whose
/// Record stage failed), and this sign-off plans another `version`, it can never seal them, so
/// it is refused before anything is sealed (`version.exists`, naming the run and the folder;
/// plan 4c follow-up). A sign-off as that very version goes on: the seal adopts the folder
/// (ruling P2b-R31). Anything else missing is the seal's to report.
async fn refuse_unrecorded_seal(
    ctx: &CallCtx,
    a: &Asset,
    run: &CandidateRun,
    version: Version,
) -> Result<(), ErrorBody> {
    let Some(target) = run.target_version.filter(|t| *t != version) else {
        return Ok(());
    };
    let versions = a
        .store()
        .versions(&a.project, &a.asset_id)
        .await
        .map_err(|e| e.to_error(&ctx.trace_id))?;
    let Some(sealed) = versions
        .iter()
        .find(|v| v.version == target && v.unrecorded)
    else {
        return Ok(());
    };
    Err(ErrorBody::new(
        &VERSION_EXISTS,
        format!(
            "The run `{}` can't be signed off as {version}: a sign-off that was never recorded \
             sealed its files into a version's folder, so they are no longer in the run folder. \
             That folder is no version of the asset; to bring an older version back, restore it with \
             asset.restore_version. The folder: `{}/`",
            run.run_id, sealed.dir
        ),
        ctx.trace_id.clone(),
    )
    .about(named(&a.project, &a.asset_id)))
}

/// The files `run` selected, each with the SHA-256 it must have, before anything moves: each
/// must still be what the run recorded. A file edited outside the suite is refused here (the
/// fast path), and the seal checks again in its sealing folder, so a save that lands in between
/// is never sealed either.
async fn checked_files(
    ctx: &CallCtx,
    a: &Asset,
    run: &CandidateRun,
    version: Version,
) -> Result<BTreeMap<String, String>, ErrorBody> {
    let store = a.store();
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    let mut expected = BTreeMap::new();
    let mut missing = false;
    for name in &run.selected {
        // `plan_signoff` checked each name; a name without a record at the top of the run
        // folder is refused before anything moves, never skipped.
        let Some(file) = top_level_file(run, name) else {
            return Err(invalid(
                ctx,
                format!(
                    "Only files at the top of the run folder can be signed off, and this file of \
                     the run `{}` is not one.",
                    run.run_id
                ),
            )
            .about(json!({ "file": name })));
        };
        let Some(hex) = file.sha256.clone() else {
            continue;
        };
        let rel = a
            .dir
            .join(&format!("candidates/{}/{name}", run.run_id))
            .map_err(error)?;
        // A missing file is the seal's to report, after the check below.
        match store.hash(&rel).await.map_err(error)? {
            Some(found) if found != hex => {
                return Err(error(StoreError::Changed {
                    path: rel,
                    expected: hex,
                    found,
                }));
            }
            Some(_) => {}
            None => missing = true,
        }
        expected.insert(name.clone(), hex);
    }
    if missing {
        refuse_unrecorded_seal(ctx, a, run, version).await?;
    }
    Ok(expected)
}

/// The files of the sealed `version` (and its snapshot) as the index hears of them.
fn sealed_paths(a: &Asset, version: Version, sealed: &Sealed) -> Vec<Written> {
    let identities: HashMap<&str, _> = sealed
        .identities
        .iter()
        .map(|(p, id)| (p.as_str(), *id))
        .collect();
    let mut moved = Vec::with_capacity(sealed.files.len() + 1);
    // The snapshot as it is in the version (an adopted seal's is its first attempt's).
    let snapshot_sha = sealed.snapshot_sha256.clone();
    let snapshot_key = format!("v{version}/{SNAPSHOT}");
    for (key, sha256) in sealed
        .files
        .iter()
        .map(|(k, h)| (k.as_str(), h.as_str()))
        .chain([(snapshot_key.as_str(), snapshot_sha.as_str())])
    {
        let path = WsPath::from_disk(format!("{}/{key}", a.dir));
        if let Some(identity) = identities.get(path.as_str()) {
            moved.push(Written {
                path,
                sha256: sha256.to_string(),
                identity: *identity,
            });
        }
    }
    moved
}

/// Writes the `hashes` of the sealed `version` into `out`, the manifest at `rel` as the sign-off
/// of `run_id` leaves it. The chosen files are a subset of the sealed ones, with the same
/// hashes; then every sealed file goes into `hashes`, and the `v<version>/` keys must be exactly
/// the sealed files (a stray key there is a conflict).
fn record_sealed_hashes(
    out: &mut Manifest,
    rel: &WsPath,
    run_id: &str,
    version: Version,
    sealed_files: &[(String, String)],
) -> Result<(), StoreError> {
    let prefix = format!("v{version}/");
    let mut hashes: Map<String, Value> = match out.get("hashes") {
        Some(Value::Object(h)) => h.clone(),
        _ => Map::new(),
    };
    let chosen: Vec<String> = out
        .view()
        .candidate_runs
        .into_iter()
        .find(|r| r.run_id.eq_ignore_ascii_case(run_id))
        .map(|r| r.selected)
        .unwrap_or_default();
    for name in &chosen {
        let key = format!("{prefix}{name}");
        let recorded = hashes
            .get(&key)
            .and_then(Value::as_str)
            .and_then(bare_sha256);
        let agrees = sealed_files
            .iter()
            .any(|(path, hex)| *path == key && recorded == Some(hex.as_str()));
        if !agrees {
            tracing::warn!(answered = true, path = %rel, file = %key, "a chosen file's hash differs from the sealed file");
            return Err(conflict(rel));
        }
    }
    for (path, hex) in sealed_files {
        hashes.insert(path.clone(), Value::from(hash_value(hex)));
    }
    let recorded: BTreeSet<&str> = hashes
        .keys()
        .filter(|k| k.starts_with(&prefix))
        .map(String::as_str)
        .collect();
    let expected: BTreeSet<&str> = sealed_files.iter().map(|(p, _)| p.as_str()).collect();
    if recorded != expected {
        tracing::warn!(answered = true, path = %rel, "the sealed version's keys in `hashes` aren't exactly its files");
        return Err(conflict(rel));
    }
    out.set("hashes", Value::Object(hashes));
    Ok(())
}

/// Once the sign-off is recorded: `notes_changed` without an `id` on both topics when it moved a
/// note or changed the count, `notes_changed` holding the count then (P4c-R7; Appendix J
/// "Sign-off and maintenance").
fn tell_notes_changed(
    ctx: &CallCtx,
    a: &Asset,
    notes_changed: Arc<std::sync::Mutex<Option<usize>>>,
) {
    let (events, topic) = (ctx.events.clone(), a.topic());
    let (project, asset_id) = (a.project.clone(), a.asset_id.clone());
    ctx.record.after(Box::pin(async move {
        let open = *notes_changed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(open_notes) = open {
            let event = json!({"kind": "notes_changed", "change": "updated",
                               "open_notes": open_notes});
            events.publish(&topic, event.clone());
            let mut on_project = event;
            on_project["asset_id"] = json!(asset_id);
            events.publish(&format!("project:{project}"), on_project);
        }
    }));
}

/// Leaves the logging of `pick_lines` for after the Record stage, behind any work already left
/// there. The sealed files are in `v<version>/` by then. The work holds a copy of the call
/// without its record slot, which holds the work.
fn log_picks_later(
    ctx: &CallCtx,
    services: &AssetServices,
    a: &Asset,
    version: Version,
    pick_lines: Vec<pick_log::PickLine>,
) {
    let lines: Vec<_> = pick_lines
        .into_iter()
        .map(|line| {
            let name = line.file.rsplit('/').next().unwrap_or(&line.file);
            let thumb = a.dir.join(&format!("v{version}/{name}")).ok();
            (line, thumb)
        })
        .collect();
    let mut later = ctx.clone();
    later.record = Arc::new(RecordSlot::new());
    let thumbs = services.thumbs.get().cloned();
    let earlier = ctx.record.take_after();
    ctx.record.after(Box::pin(async move {
        if let Some(earlier) = earlier {
            earlier.await;
        }
        for (line, thumb) in lines {
            let sha = line.sha256.clone();
            let at = thumb.as_ref().zip(sha.as_deref());
            pick_log::log_pick(
                &later,
                thumbs.clone(),
                line,
                at,
                pick_log::SIGNOFF_APPEND_BUDGET,
            )
            .await;
        }
    }));
}

/// `asset.signoff` from the version lock on (module docs), `guard` holding it: the Record
/// stage drops it.
pub(super) async fn signoff_locked(
    ctx: &CallCtx,
    services: &AssetServices,
    a: Asset,
    guard: tokio::sync::OwnedMutexGuard<()>,
    chosen: Chosen,
    args: SignoffCall,
    record: SignoffRecord,
) -> Result<(SignoffResult, String), ErrorBody> {
    let store = a.store().clone();
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    // Read again under the lock: a sign-off that held it before has recorded its version.
    let Some(m) = read_manifest(&store, &a.manifest).await.map_err(error)? else {
        return Err(unknown_asset(ctx, &a));
    };
    if !m.view().external.is_empty() {
        return Err(link_external_refusal(ctx, &a));
    }
    // The seal moves files out of the run folder: no folder on the way may be a link.
    if let Ok(run_dir) = a.dir.join(&format!("candidates/{}", args.run_id)) {
        store.refuse_links(&run_dir).await.map_err(error)?;
    }
    // The names to hash when a pre-2b run recorded none: a bad take is `plan_signoff`'s to
    // report.
    let names = m
        .view()
        .candidate_runs
        .iter()
        .find(|r| r.run_id.eq_ignore_ascii_case(&args.run_id))
        .and_then(|run| chosen_files(run, &chosen).ok())
        .map(|c| c.names)
        .unwrap_or_default();
    let filled = hash_unrecorded(&a, &m, &args.run_id, &names)
        .await
        .map_err(error)?;
    let by = SignedOffBy::caller(&ctx.session.caller);
    let now = store.now_utc();
    let bump = args.bump.map(Bump::from);
    let (mut planned, version) = plan_signoff_with(
        &with_recorded(&m, &args.run_id, &filled),
        &args.run_id,
        &chosen,
        bump,
        &args.keep_runs,
        &by,
        &record,
        now,
    )
    .map_err(|e| traced(ctx, e))?;
    // A new version never carries a full path (ARCH-060): an old trust record the open's pass
    // and the reconcile's naming missed is named in the snapshot before it is sealed, and in
    // the live manifest by the edit below.
    planned.name_trust_refs();
    // The pick log's lines of a sign-off from Review (CORE-176), one per signed take, written
    // after the Record stage records the sign-off.
    let pick_lines = match args.review_view {
        Some(view) if pick_log::logs_caller(ctx) => {
            let decided = pick_log::Decided {
                utc: lil_schema::time::rfc3339(now),
                project: a.project.clone(),
                asset_id: a.asset_id.clone(),
                decision: pick_log::Decision::SignedOff,
                view: view.as_str(),
            };
            pick_log::signoff_lines(&decided, &planned, &args.run_id, &chosen)
        }
        _ => Vec::new(),
    };
    let run = planned
        .view()
        .candidate_runs
        .into_iter()
        .find(|r| r.run_id.eq_ignore_ascii_case(&args.run_id))
        .expect("plan_signoff found the run");
    let expected = checked_files(ctx, &a, &run, version).await?;
    let sealed = store
        .seal(
            &guard,
            SealRequest {
                project: a.project.clone(),
                asset_id: a.asset_id.clone(),
                version,
                run_id: run.run_id.clone(),
                files: run.selected.clone(),
                // P4c-R10: the version's snapshot holds no region notes and no `notes_seq`.
                snapshot: lil_schema::notes::without_notes(&planned),
                expected,
            },
            Writer::of(&ctx.session.caller),
        )
        .await
        .map_err(error)?;

    // The sealed files (and the snapshot) reach the index after the manifest edit (ARCH-075).
    let moved = sealed_paths(&a, version, &sealed);

    let sealed_files: Vec<(String, String)> = sealed.files.clone();
    // An adopted seal was signed off when it was sealed: the manifest takes the snapshot's
    // date (ruling P2b-R34).
    let sealed_on = sealed.signed_off_date.clone().filter(|_| sealed.adopted);
    let (rel, run_id, keep) = (
        a.manifest.clone(),
        run.run_id.clone(),
        args.keep_runs.clone(),
    );
    // P4c-R7: the asset's count of open notes after the edit, when the sign-off moved a note or
    // changed the count (the last run of the edit is the one recorded).
    let notes_changed: Arc<std::sync::Mutex<Option<usize>>> = Arc::default();
    let notes_seen = notes_changed.clone();
    let edit: ManifestEdit = Arc::new(move |m: &mut Manifest| {
        let (mut out, again) = plan_signoff_with(
            &with_sealed_keys(with_recorded(m, &run_id, &filled), &sealed_files),
            &run_id,
            &chosen,
            bump,
            &keep,
            &by,
            &record,
            now,
        )
        .map_err(|e| replanned_error(&rel, &e))?;
        if again != version {
            return Err(conflict(&rel));
        }
        out.name_trust_refs();
        record_sealed_hashes(&mut out, &rel, &run_id, version, &sealed_files)?;
        if let Some(date) = &sealed_on {
            for run in out.runs_mut() {
                let ours = run
                    .get("run_id")
                    .and_then(Value::as_str)
                    .is_some_and(|id| id.eq_ignore_ascii_case(&run_id));
                if let (true, Some(Value::Object(signed))) = (ours, run.get_mut("signed_off")) {
                    signed.insert("date".into(), Value::from(date.as_str()));
                }
            }
        }
        let open_after = lil_schema::notes::open_count(&out);
        let changed =
            m.get("notes") != out.get("notes") || lil_schema::notes::open_count(m) != open_after;
        *notes_seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = changed.then_some(open_after);
        *m = out;
        Ok(())
    });
    let r#ref = AssetRef::Sealed {
        ws: a.open.ws.id.clone(),
        project: a.project.clone(),
        asset: a.asset_id.clone(),
        version,
        sha256: Some(sealed.content_hash.clone()),
    }
    .to_string();
    tell_notes_changed(ctx, &a, notes_changed);
    if !pick_lines.is_empty() {
        log_picks_later(ctx, services, &a, version, pick_lines);
    }
    ctx.record.set(RecordPlan {
        branch: RecordBranch::SealedVersion { version },
        project: a.project.clone(),
        asset_id: a.asset_id.clone(),
        commit: CommitOp {
            outputs: Vec::new(),
            moved,
            removed: sealed.left_run.clone(),
            manifest: Some((a.manifest.clone(), edit)),
            job_line: None,
            progress: None,
            who: Writer::of(&ctx.session.caller),
        },
        progress_entry: format!("signed off {} {version}", a.asset_id),
        refs: vec![r#ref.clone()],
        version_guard: Some(guard),
        writer: Writer::of(&ctx.session.caller),
    });
    let summary = format!("signed off {} {version}", a.asset_id);
    Ok((
        SignoffResult {
            handoff: HandOff {
                refs: vec![r#ref.clone()],
                ..HandOff::default()
            },
            r#ref,
            version: version.to_string(),
            warnings: Vec::new(),
        },
        summary,
    ))
}
