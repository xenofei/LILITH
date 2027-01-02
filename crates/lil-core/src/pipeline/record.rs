//! The Record stage's plan and its steps (CORE-015 stage 9, CORE-020, CORE-025; ARCH-075),
//! and the start of a candidate run (CORE-023, CORE-027; I5 "Version fields").
//!
//! A tool that records an operation puts a [`RecordPlan`] in its call's [`RecordSlot`] during
//! Execute; the Record stage (`tools::record_stage::WorkspaceRecord`) takes it once the
//! outcome is `ok` and calls [`apply_record`]:
//! 1. `Store::commit` of the plan's operation, with `progress` = `projects/<project>/progress.md`
//!    and a text edit that adds the plan's `progress_entry` under `## Done` (the only source of
//!    the line: tools leave `commit.progress` as `None`). That is output → manifest → jobs log
//!    → progress → index, including `commit.moved`. The plan's version-lock guard is dropped
//!    when the commit returns, whether it succeeded or not, and the staging handles the
//!    outputs came from are given back (one that still holds files stays as an orphan).
//! 2. For a sealed version: the dependents of the asset (`projects::dependents_of`, which skips
//!    archived projects) that are `approved`, `exported` or `released`, take the new version
//!    through an input that isn't pinned, and whose input names an older version, go
//!    `MarkStale` (a hash-checked manifest edit), into `made_stale` as refs that carry the
//!    content hash. Dependents in `planned` or `blocked` whose every asset input now names a
//!    sealed version go into `unlocks`. Inputs and pins are resolved through
//!    `projects::Resolver` (ARCH-125): a dependent that names the asset's old place is one of
//!    its dependents, and a pin of either name pins it. A dependent that can't be read or
//!    edited is logged and skipped: the commit has happened. A redirects file that can't be
//!    read or parsed leaves the asset's own name only, with a warning.
//! 3. Events: `asset:<ref>` `{kind: "created"}` first when the commit's manifest edit was the
//!    asset's first manifest write (it found no `asset_id` and left one: a copy-mode
//!    `asset.import`, and so `inbox.keep`, of a new asset). It comes once per asset: two
//!    writers can both find the manifest missing, but only one write lands, and the other gets
//!    a hash conflict and applies its edit again on the winner's manifest, which clears its
//!    flag. Then `{kind: "candidate_run", run_id}` or `{kind: "version_sealed", version}`,
//!    `project:<slug>` `{kind: "progress"}`, and
//!    `{kind: "status", status: "stale"}` on the topic of each asset marked stale. Each event
//!    on an asset's topic is announced on `workspace` by the bus (`events` module docs).
//!
//! Only an error before the commit's manifest edit is the call's error. Once the manifest
//! records the operation, everything after it (the jobs line, `progress.md`, the index, the
//! events and the dependents) is best-effort (ruling P2b-R31): a failure is logged and returned
//! in [`RecordOutcome::warnings`], which the Record stage puts in the result as `warnings`, and
//! steps 2 and 3 always run.
//!
//! **Recording a candidate run** (CORE-025, ARCH-060; Appendix H "Style input" and "Trust"),
//! whatever made it (an import, a collect, a generation's Record step): before the commit,
//! step 1 reads the project's `project.yaml`, and the plan's manifest edit is followed by
//! [`finish_run`] on the run: the style input when the project has a `style_bible`, and the
//! trust record of each file made from another (role `derived`, `repair` or `preview`,
//! [`inherit_from`]). A `project.yaml` that can't be read, whose `style_bible` isn't a path or
//! whose `style_version` isn't a whole number leaves the run without a style input and is a
//! warning; it never fails the call.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use lil_protocol::codes;
use lil_schema::{
    Actor, Bump, CandidateFile, LinkRef, Manifest, ManifestView, Reason, SCHEME, Status, StatusBy,
    StatusEvent, Version, carry_derived_trust, change_status,
};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::events::{EventBus, Op};
use crate::graph::is_stale;
use crate::index::Index;
use crate::projects::{
    ProjectFile, Resolver, add_done_entry, dependents_of, read_project, stale_ref,
};
use crate::store::{
    CommitOp, StagingHandle, Store, StoreError, Writer, WsPath, from_file, path_key,
};

/// Which Record branch a plan takes (CORE-020).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordBranch {
    /// A candidate run of the asset.
    CandidateRun { run_id: String },
    /// A sign-off: the version is sealed already, and the commit records it.
    SealedVersion { version: Version },
}

/// The hand-off block every recorded result carries (CORE-020): what the operation unlocks,
/// what it made stale, and the refs it made.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, JsonSchema)]
pub struct HandOff {
    pub unlocks: Vec<String>,
    pub made_stale: Vec<String>,
    pub refs: Vec<String>,
}

/// What [`apply_record`] did: the hand-off block, and what failed after the manifest edit.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecordOutcome {
    pub handoff: HandOff,
    /// One line per step that failed after the manifest recorded the operation.
    pub warnings: Vec<String>,
}

/// What the Record stage writes for one call (module docs).
pub struct RecordPlan {
    pub branch: RecordBranch,
    pub project: String,
    pub asset_id: String,
    /// The operation; `progress` is `None` (the stage fills it from `progress_entry`).
    pub commit: CommitOp,
    /// The `progress.md` line's text, after `- YYYY-MM-DD: `.
    pub progress_entry: String,
    /// The refs the operation made, for the hand-off block.
    pub refs: Vec<String>,
    /// The guard of the asset's version lock, taken in Execute (before the seal of a sealed
    /// version, before the run id of a candidate run) and dropped once the commit returns, so
    /// no second sign-off runs between the seal and the manifest edit, and no second run takes
    /// the same run id.
    pub version_guard: Option<tokio::sync::OwnedMutexGuard<()>>,
    /// Who the operation writes for: the caller that submitted it ([`Writer::of`]), kept by a
    /// job for its completion. The one source of the `commit.who` [`apply_record`] applies,
    /// and of the dependents' stale edits (CORE-040; P4b-R29).
    pub writer: Writer,
}

impl std::fmt::Debug for RecordPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecordPlan")
            .field("branch", &self.branch)
            .field("project", &self.project)
            .field("asset_id", &self.asset_id)
            .field("commit", &self.commit)
            .field("progress_entry", &self.progress_entry)
            .field("refs", &self.refs)
            .field("version_guard", &self.version_guard.is_some())
            .field("writer", &self.writer)
            .finish()
    }
}

/// Where a call's tool leaves its [`RecordPlan`] for the Record stage. At most one plan: a
/// second `set` replaces the first. A tool may also leave work for after a successful Record
/// stage ([`RecordSlot::after`]): the tool path's Record stage (`tools::record_stage`'s
/// `WorkspaceRecord`) starts it once [`apply_record`] returned `Ok`, in its own task, and drops
/// it otherwise. And work for a Record stage that fails ([`RecordSlot::on_failed`]), which the
/// same stage runs with the error's code when [`apply_record`] fails, and drops otherwise. A
/// job's Record step (`jobs::runner`) never takes either.
#[derive(Default)]
pub struct RecordSlot(
    Mutex<Option<RecordPlan>>,
    Mutex<Option<AfterRecord>>,
    Mutex<Option<OnRecordFailed>>,
);

/// Work a tool leaves for after its Record stage (the pick log's sign-off lines, CORE-176).
pub type AfterRecord = futures_util::future::BoxFuture<'static, ()>;

/// Work a tool leaves for a Record stage that fails, given the error's code (a restore's
/// `restore_failed` event, CORE-177).
pub type OnRecordFailed = Box<dyn FnOnce(&str) + Send>;

impl std::fmt::Debug for RecordSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let held = self
            .0
            .try_lock()
            .map(|p| p.as_ref().map(|p| p.branch.clone()));
        f.debug_tuple("RecordSlot").field(&held.ok()).finish()
    }
}

impl RecordSlot {
    pub fn new() -> RecordSlot {
        RecordSlot::default()
    }

    pub fn set(&self, plan: RecordPlan) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(plan);
    }

    pub fn take(&self) -> Option<RecordPlan> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    /// Leaves `work` for after a successful Record stage (a second call replaces the first):
    /// only the tool path's `WorkspaceRecord` (`tools::record_stage`) starts it, never a job's
    /// Record step (`jobs::runner`). It must not hold this slot: a slot that is never taken
    /// would keep it alive.
    pub fn after(&self, work: AfterRecord) {
        *self.1.lock().unwrap_or_else(PoisonError::into_inner) = Some(work);
    }

    /// The work left for after the Record stage, if any.
    pub fn take_after(&self) -> Option<AfterRecord> {
        self.1.lock().unwrap_or_else(PoisonError::into_inner).take()
    }

    /// Leaves `work` for a Record stage that fails (a second call replaces the first): only
    /// the tool path's `WorkspaceRecord` (`tools::record_stage`) runs it, with the error's code.
    pub fn on_failed(&self, work: OnRecordFailed) {
        *self.2.lock().unwrap_or_else(PoisonError::into_inner) = Some(work);
    }

    /// The work left for a Record stage that fails, if any.
    pub fn take_on_failed(&self) -> Option<OnRecordFailed> {
        self.2.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

/// Puts the Record stage's `warnings` in a recorded result's `structured` object, after the
/// warnings the tool's own result already lists (such as `asset.import`'s creation warning,
/// ARCH-125): the inline Record stage and a job's Record step both use it.
pub fn merge_warnings(structured: &mut Map<String, Value>, recorded: Vec<String>) {
    let recorded = recorded.into_iter().map(Value::from);
    match structured.get_mut("warnings") {
        Some(Value::Array(own)) => own.extend(recorded),
        _ => {
            structured.insert("warnings".into(), recorded.collect());
        }
    }
}

/// The live topic of an asset (ARCH-044).
pub fn asset_topic(ws_id: &str, project: &str, asset_id: &str) -> String {
    format!("asset:{SCHEME}{ws_id}/{project}/{asset_id}")
}

/// The Record stage's steps 1–3 for `plan` in workspace `ws_id` on the UTC day `today`
/// (module docs).
///
/// # Errors
/// The commit's error before its manifest edit (`store.path_invalid` for a project that isn't
/// a valid path segment); nothing after the manifest edit fails the call (module docs).
pub async fn apply_record(
    store: &Store,
    index: &Index,
    events: &EventBus,
    ws_id: &str,
    today: &str,
    plan: RecordPlan,
) -> Result<RecordOutcome, StoreError> {
    let RecordPlan {
        branch,
        project,
        asset_id,
        mut commit,
        progress_entry,
        refs,
        version_guard,
        writer,
    } = plan;
    commit.who = writer;
    debug_assert!(
        commit.progress.is_none(),
        "a tool leaves commit.progress to the Record stage"
    );
    let handles: BTreeSet<PathBuf> = commit
        .outputs
        .iter()
        .filter_map(|o| o.from.parent().map(PathBuf::from))
        .collect();
    // A candidate run: its style input and derived files' records, in the same manifest edit.
    let mut early = Vec::new();
    if let RecordBranch::CandidateRun { run_id } = &branch
        && let Some((_, edit)) = commit.manifest.as_mut()
    {
        let style = style_of(store, &project, &mut early).await;
        let (inner, run_id) = (edit.clone(), run_id.clone());
        *edit = Arc::new(move |m: &mut Manifest| {
            inner(m)?;
            finish_run(m, &run_id, style);
            Ok(())
        });
    }
    // Whether this commit's manifest edit is the asset's first manifest write (a copy-mode
    // `asset.import` makes the manifest in its edit): set by the edit on the manifest it is
    // applied to, so a retry of the edit on a manifest another writer made in between clears
    // it, and read only once the commit has returned `Ok` (step 3).
    let created = Arc::new(AtomicBool::new(false));
    if let Some((_, edit)) = commit.manifest.as_mut() {
        let (inner, flag) = (edit.clone(), created.clone());
        *edit = Arc::new(move |m: &mut Manifest| {
            flag.store(false, Ordering::SeqCst);
            let new = m.get("asset_id").is_none();
            inner(m)?;
            flag.store(new && m.get("asset_id").is_some(), Ordering::SeqCst);
            Ok(())
        });
    }
    let committed = match WsPath::parse(&format!("projects/{project}/progress.md")) {
        Ok(progress) => {
            let (date, entry, shown) = (
                today.to_string(),
                progress_entry.clone(),
                progress.as_str().to_string(),
            );
            commit.progress = Some((
                progress,
                Arc::new(move |text: &str| {
                    add_done_entry(text, &date, &entry).map_err(|why| StoreError::Io {
                        path: shown.clone(),
                        why,
                    })
                }),
            ));
            store.commit(commit).await
        }
        Err(e) => Err(e),
    };
    drop(version_guard);
    release_handles(store, handles).await;
    let report = committed?;

    let mut handoff = HandOff {
        refs,
        ..HandOff::default()
    };
    let mut warnings = early;
    warnings.extend(report.warnings);
    let topic = asset_topic(ws_id, &project, &asset_id);
    if created.load(Ordering::SeqCst) {
        events.publish(&topic, json!({"kind": "created"}));
    }
    match &branch {
        RecordBranch::CandidateRun { run_id } => {
            events.publish(&topic, json!({"kind": "candidate_run", "run_id": run_id}));
        }
        RecordBranch::SealedVersion { version } => {
            hand_off_dependents(
                store,
                index,
                events,
                ws_id,
                (&project, &asset_id),
                *version,
                writer,
                &mut handoff,
                &mut warnings,
            )
            .await;
            events.publish(
                &topic,
                json!({"kind": "version_sealed", "version": version.to_string()}),
            );
        }
    }
    events.publish(&format!("project:{project}"), json!({"kind": "progress"}));
    Ok(RecordOutcome { handoff, warnings })
}

/// The style version a run of `project` records as its input (CORE-025): `None` without a
/// `style_bible` (or a `project.yaml`). A `project.yaml` that can't be read or parsed, a
/// `style_bible` that isn't a path or a `style_version` that isn't a whole number is `None`
/// too, logged and added to `warnings`.
async fn style_of(store: &Store, project: &str, warnings: &mut Vec<String>) -> Option<u32> {
    let why = match read_project(store, project).await {
        Ok(ProjectFile::Parsed(p)) => match p.style_version() {
            Ok(style) => return style,
            Err(why) => why,
        },
        Ok(ProjectFile::Missing) => return None,
        Ok(ProjectFile::Unreadable(why)) => why,
        Err(e) => e.to_string(),
    };
    tracing::warn!(project, why, "the run gets no style input");
    warnings.push(format!(
        "the run has no style input: the project's style version can't be read ({why})"
    ));
    None
}

/// What recording run `run_id` adds to it in `m` (CORE-025, ARCH-060; module docs):
/// - with `style` (the project's style version, when it has a `style_bible`), the input
///   `{ref: "style@<style>", role: "style"}` appended to the run's `inputs` (made when
///   missing), unless one of them is already a style ref (`style@<n>`, [`LinkRef::Style`]: a
///   brief's, kept even when it is older); `inputs` that isn't a list is left as it is;
/// - each of its files made from another (role `derived`, `repair` or `preview`) without a
///   trust record takes its `from` file's record ([`inherit_from`]); files made from such
///   files of the run follow, in any order.
///
/// Recording the same run again changes nothing.
pub(crate) fn finish_run(m: &mut Manifest, run_id: &str, style: Option<u32>) {
    let same = |r: &Map<String, Value>| {
        r.get("run_id")
            .and_then(Value::as_str)
            .is_some_and(|id| id.eq_ignore_ascii_case(run_id))
    };
    for run in m.runs_mut().into_iter().filter(|r| same(r)) {
        if let Some(n) = style {
            let inputs = run
                .entry("inputs")
                .or_insert_with(|| Value::Array(Vec::new()));
            if inputs.is_null() {
                *inputs = Value::Array(Vec::new());
            }
            if let Value::Array(list) = inputs {
                let has_style = list.iter().any(|i| {
                    i.get("ref")
                        .and_then(Value::as_str)
                        .and_then(|r| r.parse::<LinkRef>().ok())
                        .is_some_and(|r| matches!(r, LinkRef::Style(_)))
                });
                if !has_style {
                    list.push(json!({"ref": format!("style@{n}"), "role": "style"}));
                }
            }
        }
    }
    let files: Vec<CandidateFile> = m
        .view()
        .candidate_runs
        .into_iter()
        .filter(|r| r.run_id.eq_ignore_ascii_case(run_id))
        .flat_map(|r| r.files)
        .collect();
    // Until nothing changes: a file made from such a file follows its `from`.
    loop {
        let mut changed = false;
        for file in &files {
            changed |= inherit_from(m, &files, file);
        }
        if !changed {
            break;
        }
    }
}

/// The key of the asset-relative `path`'s record in `m`'s `trust` map, matched as the seal
/// matches file names ([`path_key`], without regard to case): `path` itself when it is a key,
/// else the first key that names the same file. `None` when the file has no record.
pub(crate) fn trust_key(m: &Manifest, path: &str) -> Option<String> {
    let Some(Value::Object(trust)) = m.get("trust") else {
        return None;
    };
    if trust.get(path).is_some_and(|v| !v.is_null()) {
        return Some(path.to_string());
    }
    let key = path_key(path);
    trust
        .iter()
        .find(|(k, v)| !v.is_null() && path_key(k) == key)
        .map(|(k, _)| k.clone())
}

/// Gives the run file `file` (one of its run's `files`), when it is made from another (role
/// `derived`, `repair` or `preview`, with a `from`) and has no record, its `from` file's record
/// ([`carry_derived_trust`]): a repaired or derived copy of an outside file, or a preview that
/// renders one, is outside content too (ARCH-060, P4b-R28). Whether it gave one. The Record
/// step ([`finish_run`]) and the seal (`pipeline::signoff`) both use it.
///
/// The `from` file is found as the store's seal finds it: the run file with the same bare name
/// ([`from_file`], without regard to case). When that file has no record, or the run has no
/// such file, the `from` read as a path ([`from_path`]: another run's file) is tried too, so
/// a record is never missed. Records are found by [`trust_key`].
pub(crate) fn inherit_from(
    m: &mut Manifest,
    files: &[CandidateFile],
    file: &CandidateFile,
) -> bool {
    if !matches!(file.role.as_str(), "derived" | "repair" | "preview") {
        return false;
    }
    let Some(from) = &file.from else {
        return false;
    };
    if trust_key(m, &file.path).is_some() {
        return false;
    }
    let Some(key) = from_file(files, from)
        .map(|source| source.path.clone())
        .into_iter()
        .chain([from_path(&file.path, from)])
        .find_map(|path| trust_key(m, &path))
    else {
        return false;
    };
    carry_derived_trust(m, &key, &file.path)
}

/// The asset-relative path of the file a run file at `path` names in `from`: a `from` without
/// a `/` is a file of the same run folder, one with a `/` is asset-relative already.
pub(crate) fn from_path(path: &str, from: &str) -> String {
    match (from.contains('/'), path.rsplit_once('/')) {
        (false, Some((dir, _))) => format!("{dir}/{from}"),
        _ => from.to_string(),
    }
}

/// Gives back the staging handles in `dirs` (the folders the outputs came from); a handle that
/// still holds files stays as an orphan (logged by the store).
async fn release_handles(store: &Store, dirs: BTreeSet<PathBuf>) {
    for dir in dirs {
        let Some(id) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        let released = store.release_handle(StagingHandle { id, dir }).await;
        if released.is_ok() {
            store.diagnostics().passed(
                &codes::CORE_UPKEEP_FAILED,
                Op::of("pipeline.release_staging"),
            );
        }
        if let Err(e) = released {
            tracing::warn!(error = %e, "a staging handle of a recorded call stays");
            let diagnostics = store.diagnostics();
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED, Op::of("pipeline.release_staging"),
                &format!("A staging folder of a recorded call could not be given back; it stays as an orphan for the orphans check: {e}"),
                json!({}),
            );
        }
    }
}

/// The manifest of `projects/<project>/assets/<asset_id>/`, parsed; `None` when it is
/// missing, can't be read or doesn't parse.
async fn read_manifest(store: &Store, project: &str, asset_id: &str) -> Option<Manifest> {
    let rel = manifest_rel(project, asset_id).ok()?;
    let bytes = store.read(&rel).await.ok()??;
    Manifest::parse(std::str::from_utf8(&bytes).ok()?)
        .ok()
        .map(|(m, _)| m)
}

pub(super) fn manifest_rel(project: &str, asset_id: &str) -> Result<WsPath, StoreError> {
    WsPath::parse(&format!(
        "projects/{project}/assets/{asset_id}/{asset_id}.manifest.json"
    ))
}

/// The asset an input names from `project`, and the version it names; `None` for a library
/// or style input.
fn target_of(project: &str, link: &LinkRef) -> Option<((String, String), Version)> {
    match link {
        LinkRef::Local { asset, version } => Some(((project.to_string(), asset.clone()), *version)),
        LinkRef::Project {
            slug,
            asset,
            version,
        } => Some(((slug.clone(), asset.clone()), *version)),
        LinkRef::Library { .. } | LinkRef::Style(_) => None,
    }
}

/// Whether `view` (of an asset in `project`) pins one of `names` (an asset and every name that
/// resolves to it).
fn pins(project: &str, view: &ManifestView, names: &[(String, String)]) -> bool {
    view.pinned_inputs
        .iter()
        .filter_map(|p| p.r#ref.parse::<LinkRef>().ok())
        .filter_map(|l| target_of(project, &l).map(|(t, _)| t))
        .any(|t| names.contains(&t))
}

/// Step 2 (module docs): marks dependents stale and lists what the new version unlocks. What
/// fails is logged and added to `warnings`.
#[allow(clippy::too_many_arguments)]
async fn hand_off_dependents(
    store: &Store,
    index: &Index,
    events: &EventBus,
    ws_id: &str,
    sealed: (&str, &str),
    version: Version,
    who: Writer,
    handoff: &mut HandOff,
    warnings: &mut Vec<String>,
) {
    let target = (sealed.0.to_string(), sealed.1.to_string());
    let resolver = match Resolver::load(index, store).await {
        Ok(resolver) => resolver,
        Err(e) => {
            tracing::warn!(project = sealed.0, asset = sealed.1, error = %e.message, "the redirects can't be read, so no dependent was checked");
            warnings.push(format!(
                "the dependents of the new version couldn't be listed, so none was marked stale: {}",
                e.message
            ));
            return;
        }
    };
    if let Some(e) = resolver.file_error() {
        // Only the asset's own name is checked: refs to its old places can't be followed.
        tracing::warn!(project = sealed.0, asset = sealed.1, error = %e.message, "the redirects file can't be read or parsed; dependents by old names weren't checked");
        warnings.push(format!(
            "dependents that name this asset's old places weren't checked: {}",
            e.message
        ));
    }
    // The asset and every old name that reaches it (ARCH-125).
    let names = resolver.names_resolving_to(sealed.0, sealed.1);
    let found = match dependents_of(store, index, &names).await {
        Ok(found) => found,
        Err(e) => {
            tracing::warn!(project = sealed.0, asset = sealed.1, error = %e, "the dependents of a sealed version can't be listed");
            warnings.push(format!(
                "the dependents of the new version couldn't be listed, so none was marked stale: {e}"
            ));
            return;
        }
    };
    // Approved versions of input targets, read once each.
    let mut approved: HashMap<(String, String), Option<Version>> = HashMap::new();
    approved.insert(target.clone(), Some(version));
    for (project, asset_id) in found {
        let Some(manifest) = read_manifest(store, &project, &asset_id).await else {
            tracing::warn!(
                project,
                asset_id,
                "a dependent's manifest can't be read; it is skipped"
            );
            warnings.push(format!(
                "the dependent {project}/{asset_id} couldn't be read, so it wasn't checked for staleness"
            ));
            continue;
        };
        let view = manifest.view();
        match view.status {
            Some(Status::Approved | Status::Exported | Status::Released) => {
                // The input through which the new version makes the dependent stale.
                let stale_through = view.inputs.iter().find(|input| {
                    input
                        .r#ref
                        .parse::<LinkRef>()
                        .ok()
                        .and_then(|l| target_of(&project, &l))
                        .is_some_and(|(t, named)| {
                            names.contains(&t)
                                && is_stale(&named, Some(&version), pins(&project, &view, &names))
                        })
                });
                let Some(input) = stale_through else {
                    continue;
                };
                let changed = (sealed.1, version, input.r#ref.as_str());
                match mark_stale(store, &project, &asset_id, changed, who).await {
                    Ok(Some(after)) => {
                        let r = stale_ref(
                            store,
                            ws_id,
                            &project,
                            &asset_id,
                            after.view().approved_version,
                        )
                        .await;
                        handoff.made_stale.push(r);
                        events.publish(
                            &asset_topic(ws_id, &project, &asset_id),
                            json!({"kind": "status", "status": Status::Stale.as_str()}),
                        );
                    }
                    Ok(None) => {}
                    Err(e) => {
                        tracing::warn!(project, asset_id, error = %e, "a dependent couldn't be marked stale");
                        warnings.push(format!(
                            "the dependent {project}/{asset_id} couldn't be marked stale: {e}"
                        ));
                    }
                }
            }
            Some(Status::Planned | Status::Blocked) => {
                let mut all_sealed = true;
                for input in &view.inputs {
                    let Some((t, named)) = input
                        .r#ref
                        .parse::<LinkRef>()
                        .ok()
                        .and_then(|l| target_of(&project, &l))
                    else {
                        continue;
                    };
                    // Where the input's asset is now; one that doesn't resolve isn't sealed.
                    let Ok(r) = resolver.resolve_name(&t.0, &t.1).await else {
                        all_sealed = false;
                        break;
                    };
                    let t = (r.project, r.asset_id);
                    let now = match approved.get(&t) {
                        Some(v) => *v,
                        None => {
                            let v = read_manifest(store, &t.0, &t.1)
                                .await
                                .and_then(|m| m.view().approved_version);
                            approved.insert(t.clone(), v);
                            v
                        }
                    };
                    if now.is_none_or(|now| now < named) {
                        all_sealed = false;
                        break;
                    }
                }
                if all_sealed {
                    handoff
                        .unlocks
                        .push(format!("{SCHEME}{ws_id}/{project}/{asset_id}"));
                }
            }
            _ => {}
        }
    }
}

/// `MarkStale` by the core on the dependent `project`/`asset_id`, re-checked on the manifest
/// as it is written; `Some(manifest)` when this call marked it. `changed` is the input asset,
/// its new version and the dependent's input ref that names it: the status-log entry's reason
/// is `{code: "input_changed", ref: <that ref>}`.
async fn mark_stale(
    store: &Store,
    project: &str,
    asset_id: &str,
    changed: (&str, Version, &str),
    who: Writer,
) -> Result<Option<Manifest>, StoreError> {
    let rel = manifest_rel(project, asset_id)?;
    let (input, version, input_ref) = changed;
    let note = format!("input {input} {version} signed off");
    let reason = Reason {
        code: "input_changed".to_string(),
        r#ref: Some(input_ref.to_string()),
        note: None,
    };
    let utc = lil_schema::time::rfc3339(store.now_utc());
    let marked = Arc::new(AtomicBool::new(false));
    let did = marked.clone();
    let (after, _) = store
        .edit_manifest(
            &rel,
            &move |m: &mut Manifest| {
                did.store(false, Ordering::SeqCst);
                let ev = StatusEvent::MarkStale;
                let by = StatusBy::Core;
                if change_status(m, &ev, by, None, Some(reason.clone()), &utc).is_err() {
                    return Ok(());
                }
                m.set("status_reason", Value::from(note.as_str()));
                did.store(true, Ordering::SeqCst);
                Ok(())
            },
            who,
        )
        .await?;
    Ok(marked.load(Ordering::SeqCst).then_some(after))
}

/// The manifest path a view names (for errors).
fn manifest_rel_of(view: &ManifestView) -> WsPath {
    manifest_rel(&view.project, &view.asset_id)
        .unwrap_or_else(|_| WsPath::parse("manifest.json").expect("a plain name parses"))
}

/// Starts a candidate run on `m` (CORE-023, CORE-027; I5 "Version fields"): appends `run`
/// (its `created` filled from `now_utc` when it has none) and moves the status by
/// `change_status(…, CandidateRun)`, logged as changed `by`. `actor` (who made the run,
/// P4b-R16) is set on the run and on each of its files (its takes' files) that names none.
///
/// The run's `target_version` (set in place when `run` has the key, else appended): when the
/// manifest has an `approved_version` and no open run targets a newer one, new work starts,
/// so `version` becomes `approved_version` bumped by `minor` ("set it by the bump rules") and
/// the run targets it; otherwise the run targets the manifest's `version` (`1.0.0` when it
/// has none).
///
/// # Errors
/// `status.invalid_transition` for a `blocked` or `deprecated` asset; `store.hash_conflict`
/// when the manifest has a run with the same `run_id` already (never two runs of one id);
/// `manifest.needs_repair` (logged) when `candidate_runs` isn't a list.
pub fn start_candidate_run(
    m: &mut Manifest,
    mut run: Map<String, Value>,
    by: &StatusBy,
    actor: &Actor,
    now_utc: i64,
) -> Result<(), StoreError> {
    let view = m.view();
    // New work after an approval sets `version` (written below, once nothing is refused).
    let (target, bumped) = match view.approved_version {
        Some(approved)
            if !view
                .candidate_runs
                .iter()
                .any(|r| r.is_open() && r.target_version.is_some_and(|t| t > approved)) =>
        {
            let next = approved.bump(Bump::Minor);
            (next, true)
        }
        _ => (view.version.unwrap_or(Version::new(1, 0, 0)), false),
    };
    let id = run
        .get("run_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if view
        .candidate_runs
        .iter()
        .any(|r| r.run_id.eq_ignore_ascii_case(id))
    {
        return Err(StoreError::HashConflict {
            path: manifest_rel_of(&view),
            backup: None,
            cloud_only: false,
            kept: Vec::new(),
        });
    }
    let utc = lil_schema::time::rfc3339(now_utc);
    change_status(m, &StatusEvent::CandidateRun, by.clone(), None, None, &utc)
        .map_err(StoreError::InvalidTransition)?;
    if bumped {
        m.set("version", Value::from(target.to_string()));
    }
    run.insert("target_version".into(), Value::from(target.to_string()));
    run.insert("actor".into(), actor.to_value());
    if let Some(Value::Array(files)) = run.get_mut("files") {
        for file in files.iter_mut().filter_map(Value::as_object_mut) {
            file.entry("actor").or_insert_with(|| actor.to_value());
        }
    }
    if !run.contains_key("created") {
        run.insert(
            "created".into(),
            Value::from(lil_schema::time::rfc3339(now_utc)),
        );
    }
    m.push("candidate_runs", Value::Object(run))
        .map_err(|e| StoreError::manifest_edit(&manifest_rel_of(&view), &e))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cli() -> Actor {
        Actor {
            kind: lil_schema::ActorKind::Cli,
            task_id: None,
            conversation_id: None,
            session_id: None,
        }
    }

    fn run(id: &str) -> Map<String, Value> {
        let Value::Object(map) = json!({
            "run_id": id, "path": format!("candidates/{id}/"), "status": "open",
            "target_version": null, "files": [], "pinned": false,
        }) else {
            unreachable!()
        };
        map
    }

    #[test] // spec: CORE-020
    fn merge_warnings_keeps_the_tool_s_own_first() {
        let mut with = json!({"warnings": ["own"], "ref": "r"});
        let Value::Object(map) = &mut with else {
            unreachable!()
        };
        merge_warnings(map, vec!["recorded".to_string()]);
        assert_eq!(with, json!({"warnings": ["own", "recorded"], "ref": "r"}));
        let mut without = json!({"ref": "r"});
        let Value::Object(map) = &mut without else {
            unreachable!()
        };
        merge_warnings(map, vec!["recorded".to_string()]);
        assert_eq!(without, json!({"ref": "r", "warnings": ["recorded"]}));
        let Value::Object(map) = &mut without else {
            unreachable!()
        };
        merge_warnings(map, Vec::new());
        assert_eq!(without["warnings"], json!(["recorded"]));
    }

    #[test] // spec: CORE-023, CORE-027
    fn a_new_asset_targets_its_version_and_becomes_candidate() {
        let mut m = Manifest::new("sketchbook", "prop_kite", "image", "u");
        start_candidate_run(&mut m, run("r_20261016_1200"), &StatusBy::Cli, &cli(), 0).unwrap();
        let v = m.view();
        assert_eq!(v.status, Some(Status::Candidate));
        assert_eq!(v.version, Some(Version::new(1, 0, 0)));
        assert_eq!(
            v.candidate_runs[0].target_version,
            Some(Version::new(1, 0, 0))
        );
        // `target_version` kept its place in the run; `created` was added.
        let keys: Vec<&String> = m.as_map()["candidate_runs"][0]
            .as_object()
            .unwrap()
            .keys()
            .collect();
        assert_eq!(keys[3], "target_version");
        assert_eq!(keys.last().unwrap().as_str(), "created");
    }

    #[test] // spec: CORE-027, CORE-023
    fn new_work_after_approval_bumps_minor_once() {
        let mut m = Manifest::new("sketchbook", "prop_kite", "image", "u");
        m.set("approved_version", json!("1.0.0"));
        m.set("status", json!("approved"));
        start_candidate_run(&mut m, run("r_1"), &StatusBy::Cli, &cli(), 0).unwrap();
        assert_eq!(m.view().version, Some(Version::new(1, 1, 0)));
        // The status describes the approved line (CORE-023): it stays `approved`, unlogged.
        assert_eq!(m.view().status, Some(Status::Approved));
        assert!(m.status_log().is_empty());
        // A second run while the first still targets 1.1.0 doesn't bump again.
        start_candidate_run(&mut m, run("r_2"), &StatusBy::Cli, &cli(), 0).unwrap();
        let v = m.view();
        assert_eq!(v.version, Some(Version::new(1, 1, 0)));
        assert_eq!(
            v.candidate_runs[1].target_version,
            Some(Version::new(1, 1, 0))
        );
    }

    #[test] // spec: CORE-047
    fn a_duplicate_run_id_is_refused() {
        let mut m = Manifest::new("sketchbook", "prop_kite", "image", "u");
        start_candidate_run(&mut m, run("r_20261016_1200"), &StatusBy::Cli, &cli(), 0).unwrap();
        let before = m.clone();
        assert!(matches!(
            start_candidate_run(&mut m, run("R_20261016_1200"), &StatusBy::Cli, &cli(), 0),
            Err(StoreError::HashConflict { .. })
        ));
        assert_eq!(m.view().candidate_runs.len(), 1);
        // Refused before anything changed: no status change, no log entry.
        assert_eq!(m.status_log().len(), 1);
        assert_eq!(m, before);
    }

    #[test] // spec: CORE-048
    fn a_blocked_asset_takes_no_run() {
        let mut m = Manifest::new("sketchbook", "prop_kite", "image", "u");
        m.set("status", json!("blocked"));
        m.set("approved_version", json!("1.0.0"));
        let before = m.clone();
        assert!(matches!(
            start_candidate_run(&mut m, run("r_1"), &StatusBy::Cli, &cli(), 0),
            Err(StoreError::InvalidTransition(_))
        ));
        assert!(m.view().candidate_runs.is_empty());
        assert_eq!(m, before, "no version bump, no status change, no log entry");
    }
}
