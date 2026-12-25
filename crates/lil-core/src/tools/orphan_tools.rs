//! Orphans put back or moved to the trash (CORE-038; PDF-R19; Appendix M "Orphans"), module
//! `workspace`.
//!
//! | Tool | Effect | Arguments | `structured` result |
//! |---|---|---|---|
//! | `orphan.put_back` | write | `{orphan}` | the fix run `{id, finding, fix, at, result, undo?}` |
//! | `orphan.trash` | destructive | `{orphan}` | the trash entry (its restore record); asks every caller |
//!
//! `orphan` names one orphan as `workspace.doctor`'s `workspace.orphans` lists it (a path
//! relative to the workspace, with `/`); one the workspace doesn't list is `params.invalid`.
//!
//! - **The work** is [`OrphanWork`]'s, plain functions over the default workspace's store that
//!   return a record of what moved: [`OrphanWork::put_back`] ([`Store::put_back_orphan`] for
//!   each orphan; one that doesn't match stays listed and is named), [`OrphanWork::trash`]
//!   (`Store::trash` with the reason [`ORPHAN_TRASH_REASON`], or
//!   [`Store::trash_staging_orphan`] for a staging leftover) and [`OrphanWork::undo`] (the
//!   put-backs' undo, or the trash's restore, all or nothing). Diagnostics' buttons
//!   `orphan_put_back` and `orphan_trash` run the same functions, on every orphan the
//!   workspace lists.
//! - **What the trash refuses:** a sealed `v<semver>/` folder (sealed folders are never
//!   changed), and a leftover in the legacy workspace data folder, where nothing is moved. Both
//!   stay listed. A staging leftover (`.lilith/staging/<name>`, a stray handle or `seal-*`
//!   folder no live handle holds) goes to the trash, and its restore puts it back at exactly
//!   that path, never over anything.
//! - **A tool call is a fix run** of the workspace's `store.orphan` finding (opened when none
//!   is), with the in-flight guard, the claim and the undo of every fix run: the tools reach
//!   Diagnostics only through the [`OrphanFixRuns`] seam the server sets
//!   ([`AssetServices::orphan_fixes`]), since `tools` never names `diagnostics`. Unwired, both
//!   tools are `state.unavailable`. A run that fails is `diagnostics.fix_failed`.
//! - `orphan.trash` asks every caller (`ConfirmPolicy::EveryCaller`), your own app too, as
//!   every fix that deletes does (QA-112), and its touch is the orphan (`delete`).

use std::sync::Arc;

use futures_util::future::BoxFuture;
use lil_protocol::{CallerKind, EffectClass, ErrorBody, codes};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::registry::{CallCtx, ConfirmPolicy, Registry, ToolMeta, TouchDecl, typed_tool};
use super::services::AssetServices;
use super::workspace_tools::WORKSPACE_MODULE;
use crate::store::{
    PutBack, Store, StoreError, TrashRecord, WsPath, in_version_folder, path_key, staging_entry,
};
use crate::workspace::{OpenWorkspace, WorkspaceHub};
use lil_protocol::app::TouchAccess;

pub use crate::store::ORPHAN_TRASH_REASON;

/// Which of the two orphan fixes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrphanFix {
    PutBack,
    Trash,
}

/// A fix run as the orphan tools return it: Diagnostics' fix run (Appendix M "Fixes").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OrphanRun {
    /// `fr_<16 hex>`.
    pub id: String,
    /// Its finding's id.
    pub finding: String,
    /// The fix's id.
    pub fix: String,
    /// RFC 3339 UTC.
    pub at: String,
    /// `done`, `failed` or `undone`.
    pub result: String,
    /// What its undo needs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo: Option<Value>,
}

/// How a tool call runs as a fix run (module docs): Diagnostics, which the server sets.
pub trait OrphanFixRuns: Send + Sync {
    /// Runs `fix` on the one orphan `orphan` of the workspace `ws_id` as a fix run of its
    /// `store.orphan` finding, as `caller`'s, without asking (the tool's own confirmation has).
    /// `listed` is the orphans the tool listed in this call, which the work uses rather than
    /// listing again.
    ///
    /// # Errors
    /// `diagnostics.fix_failed` for a run that failed (it is kept, `failed`);
    /// `params.invalid` while the same fix runs for the finding.
    fn run<'a>(
        &'a self,
        ws_id: &'a str,
        fix: OrphanFix,
        orphan: &'a str,
        listed: &'a [String],
        caller: &'a CallerKind,
        trace_id: &'a str,
    ) -> BoxFuture<'a, Result<OrphanRun, ErrorBody>>;
}

/// The orphans' work over the default workspace (module docs).
#[derive(Clone)]
pub struct OrphanWork {
    hub: Arc<WorkspaceHub>,
}

impl std::fmt::Debug for OrphanWork {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OrphanWork").finish_non_exhaustive()
    }
}

/// An orphan that wasn't put back or trashed, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Left {
    pub orphan: String,
    pub why: String,
}

/// An orphan moved to the trash, and its entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trashed {
    pub orphan: String,
    pub entry: TrashRecord,
}

impl OrphanWork {
    pub fn new(hub: Arc<WorkspaceHub>) -> OrphanWork {
        OrphanWork { hub }
    }

    /// The workspace `ws_id`, open; only the default workspace is served.
    async fn open(&self, ws_id: &str) -> Result<Arc<OpenWorkspace>, String> {
        let ws = self
            .hub
            .default_ref()
            .filter(|w| w.id == ws_id)
            .ok_or_else(|| {
                format!("workspace {ws_id} isn't the default workspace, the only one served")
            })?;
        self.hub
            .open(&ws)
            .await
            .map_err(|e| format!("the workspace can't be opened: {}", e.message))
    }

    /// The orphans workspace `ws_id` lists now, as `workspace.orphans` lists them.
    ///
    /// # Errors
    /// The workspace can't be opened or listed.
    pub async fn listed(&self, ws_id: &str) -> Result<Vec<String>, String> {
        let open = self.open(ws_id).await?;
        Ok(listed(&open.store)
            .await?
            .iter()
            .map(|p| p.as_str().to_string())
            .collect())
    }

    /// Puts back each of `orphans` that `listed` (the workspace's listing, taken once in this
    /// call) holds and that matches one open run ([`Store::put_back_orphan`]): the undo record
    /// `{workspace, put_back, left?}`, `left` naming the orphans that stay listed and why.
    ///
    /// # Errors
    /// None was put back: why, for each.
    pub async fn put_back(
        &self,
        ws_id: &str,
        orphans: &[String],
        listed: &[String],
    ) -> Result<Value, String> {
        let open = self.open(ws_id).await?;
        let now = paths(listed);
        let mut done: Vec<PutBack> = Vec::new();
        let mut left = Vec::new();
        for orphan in orphans {
            let outcome = match WsPath::parse(orphan) {
                Ok(rel) => open.store.put_back_orphan(&rel, &now).await,
                Err(e) => Err(e.to_string()),
            };
            match outcome {
                Ok(p) => done.push(p),
                Err(why) => left.push(Left {
                    orphan: orphan.clone(),
                    why,
                }),
            }
        }
        if done.is_empty() {
            return Err(format!("nothing was put back:\n{}", whys(&left)));
        }
        Ok(undo_record(ws_id, "put_back", json!(done), &left))
    }

    /// Why the trash refuses `orphan` (module docs): a sealed version folder, or anything in
    /// a workspace data folder but a staging leftover; `None` when it takes it.
    pub fn refuses_trash(orphan: &str) -> Option<String> {
        if WsPath::parse(orphan).is_ok_and(|rel| in_version_folder(&rel)) {
            return Some(format!(
                "a sealed version folder, which is never changed, so it stays listed: {orphan}"
            ));
        }
        (in_data_folder(orphan) && !in_staging(orphan)).then(|| {
            format!(
                "in a workspace data folder where nothing is moved, so it stays listed: {orphan}"
            )
        })
    }

    /// Moves each of `orphans` that `listed` (the workspace's listing, taken once in this call)
    /// holds to the trash (module docs): the undo record `{workspace, trashed, left?}`.
    ///
    /// # Errors
    /// None was moved: why, for each.
    pub async fn trash(
        &self,
        ws_id: &str,
        orphans: &[String],
        listed: &[String],
    ) -> Result<Value, String> {
        let open = self.open(ws_id).await?;
        let now = paths(listed);
        let mut done: Vec<Trashed> = Vec::new();
        let mut left = Vec::new();
        for orphan in orphans {
            match trash_one(&open.store, orphan, &now).await {
                Ok(entry) => done.push(Trashed {
                    orphan: orphan.clone(),
                    entry,
                }),
                Err(why) => left.push(Left {
                    orphan: orphan.clone(),
                    why,
                }),
            }
        }
        if done.is_empty() {
            return Err(format!("nothing was moved to the trash:\n{}", whys(&left)));
        }
        Ok(undo_record(ws_id, "trashed", json!(done), &left))
    }

    /// Undoes what [`OrphanWork::put_back`] or [`OrphanWork::trash`] recorded in `undo` (or a
    /// put-back at recovery, [`recovery_undo`]), all or nothing: every put-back is checked
    /// before any file moves ([`Store::undo_put_backs`]), and every trash entry is checked to
    /// be in the trash with its old place free before any is restored, the latest first, never
    /// over anything. One already undone is skipped, so an undo that stopped part-way (a file
    /// call that failed) can run again.
    ///
    /// # Errors
    /// Why it was refused, and then nothing moved; or the file call that stopped it.
    pub async fn undo(&self, undo: &Value) -> Result<(), String> {
        let ws_id = undo["workspace"]
            .as_str()
            .ok_or("the run records no workspace")?;
        let open = self.open(ws_id).await?;
        if let Some(list) = undo.get("put_back") {
            let list: Vec<PutBack> = serde_json::from_value(list.clone())
                .map_err(|e| format!("the run's record can't be read: {e}"))?;
            return open.store.undo_put_backs(&list).await;
        }
        if let Some(list) = undo.get("trashed") {
            let list: Vec<Trashed> = serde_json::from_value(list.clone())
                .map_err(|e| format!("the run's record can't be read: {e}"))?;
            let mut waiting = Vec::new();
            for t in &list {
                if check_restore(&open.store, &t.entry)
                    .await
                    .map_err(|why| format!("nothing was restored: {why}"))?
                {
                    waiting.push(&t.entry);
                }
            }
            for entry in waiting.into_iter().rev() {
                open.store
                    .trash_restore_to(&entry.entry_id, None, None, crate::store::Writer::Other)
                    .await
                    .map_err(|e| {
                        format!(
                            "the undo stopped part-way, and running it again finishes it; a \
                             trash entry couldn't be restored: {}\n{e}",
                            entry.original_path
                        )
                    })?;
            }
            return Ok(());
        }
        Err("the run records nothing to undo".to_string())
    }
}

/// The undo record of the put-backs recovery made in workspace `ws_id` (PDF-R19), for the fix
/// run the server records with it; `at_recovery` marks it as recovery's
/// ([`recovery_put_backs`]).
pub fn recovery_undo(ws_id: &str, put_back: &[PutBack]) -> Value {
    let mut record = undo_record(ws_id, "put_back", json!(put_back), &[]);
    record["at_recovery"] = json!(true);
    record
}

/// The put-backs of the undo record `undo`, when recovery made them in workspace `ws_id`
/// ([`recovery_undo`]).
pub fn recovery_put_backs(ws_id: &str, undo: &Value) -> Vec<PutBack> {
    if undo["at_recovery"] != true || undo["workspace"] != ws_id {
        return Vec::new();
    }
    serde_json::from_value(undo["put_back"].clone()).unwrap_or_default()
}

fn undo_record(ws_id: &str, key: &str, done: Value, left: &[Left]) -> Value {
    let mut record = json!({ "workspace": ws_id });
    record[key] = done;
    if !left.is_empty() {
        record["left"] = json!(left);
    }
    record
}

/// Each why on its own line: a why gives its orphan's path last, and the store's path cut
/// runs to the end of a line (Appendix M "App reports"), so every why keeps its words.
fn whys(left: &[Left]) -> String {
    left.iter()
        .map(|l| l.why.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The listed orphans `listed` as paths (none that doesn't parse: a listing holds none).
fn paths(listed: &[String]) -> Vec<WsPath> {
    listed
        .iter()
        .filter_map(|l| WsPath::parse(l).ok())
        .collect()
}

/// The store's orphans.
async fn listed(store: &Store) -> Result<Vec<WsPath>, String> {
    store
        .orphans()
        .await
        .map_err(|e| format!("the orphans can't be listed: {e}"))
}

/// Whether `rel` is in a workspace data folder (`.lilith`, or the legacy one).
fn in_data_folder(rel: &str) -> bool {
    rel.split('/')
        .next()
        .is_some_and(lil_platform::names::is_workspace_dir)
}

/// Whether `rel` is an entry of the workspace's staging folder, `.lilith/staging/<name>`.
fn in_staging(rel: &str) -> bool {
    WsPath::parse(rel).is_ok_and(|rel| staging_entry(&rel).is_some())
}

/// Moves the listed orphan `orphan` to the trash, refusing what the module docs say.
async fn trash_one(store: &Store, orphan: &str, listed: &[WsPath]) -> Result<TrashRecord, String> {
    let rel = WsPath::parse(orphan).map_err(|e| e.to_string())?;
    if !listed
        .iter()
        .any(|l| path_key(l.as_str()) == path_key(rel.as_str()))
    {
        return Err(format!("not an orphan the workspace lists: {orphan}"));
    }
    if let Some(why) = OrphanWork::refuses_trash(orphan) {
        return Err(why);
    }
    let trashed = if in_staging(orphan) {
        store.trash_staging_orphan(&rel).await
    } else {
        store.trash(&rel, ORPHAN_TRASH_REASON).await
    };
    trashed.map_err(|e| format!("not moved ({e}): {orphan}"))
}

/// Whether `entry` waits to be restored (`true`), or is back already (`false`: no such entry,
/// and what is at its path is what was trashed, by its recorded hash). It only reads.
///
/// # Errors
/// Why it can't be restored now: its place is taken or reached through a link, or the entry is
/// gone.
async fn check_restore(store: &Store, entry: &TrashRecord) -> Result<bool, String> {
    let rel = WsPath::parse(&entry.original_path).map_err(|e| e.to_string())?;
    // As the restore does, but before the first one of the undo moves.
    store.refuse_links(&rel).await.map_err(|e| e.to_string())?;
    let taken = lil_platform::fs::attributes(&rel.abs(store.root())).is_ok();
    match store.trash_entry(&entry.entry_id).await {
        Ok(_) if taken => Err(format!(
            "something is at its place now, which is never overwritten: {rel}"
        )),
        Ok(_) => Ok(true),
        Err(StoreError::TrashUnknown(_)) if taken => {
            let same = match &entry.sha256 {
                Some(want) => store
                    .sha256_at(&rel)
                    .await
                    .is_ok_and(|now| now.as_deref() == Some(want.as_str())),
                // A folder records no hash: its place taken is all that can be told.
                None => true,
            };
            if same {
                Ok(false)
            } else {
                Err(format!(
                    "the trash entry {} is gone and its place holds something else now: {rel}",
                    entry.entry_id
                ))
            }
        }
        Err(StoreError::TrashUnknown(_)) => Err(format!(
            "the trash entry {} is gone, emptied or restored elsewhere",
            entry.entry_id
        )),
        Err(e) => Err(format!(
            "the trash entry {} can't be read: {e}",
            entry.entry_id
        )),
    }
}

// ---------------------------------------------------------------------------------------------
// The tools.
// ---------------------------------------------------------------------------------------------

const PUT_BACK_DESCRIPTION: &str = "Puts one orphan back where it belongs: every file of it \
must match, by SHA-256, a file the asset's open run recorded, whose place is free. Nothing is \
overwritten; a partial match moves nothing and stays listed. `orphan` is a path as \
workspace.doctor's workspace.orphans lists it. Returns the fix run, which diagnostics.undo can \
undo.";

const TRASH_DESCRIPTION: &str = "Moves one orphan to the workspace trash, from where \
trash.restore brings it back; it asks first, every caller. `orphan` is a path as \
workspace.doctor's workspace.orphans lists it. A sealed version folder, and a leftover in the \
legacy workspace data folder, are refused and stay listed; a staging leftover is restored to \
exactly its old path. Returns the trash entry.";

/// `orphan.put_back` and `orphan.trash`'s arguments.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OrphanArgs {
    /// The orphan, as `workspace.orphans` lists it.
    pub orphan: String,
}

/// Registers `orphan.put_back` and `orphan.trash` (module docs), running through
/// `services.orphan_fixes`.
pub fn register_orphan_tools(reg: &mut Registry, services: &AssetServices) {
    let s = services.clone();
    reg.register(typed_tool(
        "orphan.put_back",
        PUT_BACK_DESCRIPTION,
        EffectClass::Write,
        WORKSPACE_MODULE,
        move |ctx, args: OrphanArgs| {
            let s = s.clone();
            Box::pin(async move {
                let run = run_tool(ctx, &s, OrphanFix::PutBack, &args.orphan).await?;
                let summary = format!("{} was put back (fix run {})", args.orphan, run.id);
                Ok((run, summary))
            })
        },
    ));
    let s = services.clone();
    reg.register_with(
        typed_tool(
            "orphan.trash",
            TRASH_DESCRIPTION,
            EffectClass::Destructive,
            WORKSPACE_MODULE,
            move |ctx, args: OrphanArgs| {
                let s = s.clone();
                Box::pin(async move {
                    let run = run_tool(ctx, &s, OrphanFix::Trash, &args.orphan).await?;
                    let entry = run
                        .undo
                        .as_ref()
                        .and_then(|u| u["trashed"].get(0))
                        .and_then(|t| {
                            serde_json::from_value::<TrashRecord>(t["entry"].clone()).ok()
                        })
                        .ok_or_else(|| {
                            ErrorBody::new(
                                &codes::CORE_BUG,
                                format!("fix run {} records no trash entry", run.id),
                                ctx.trace_id.clone(),
                            )
                        })?;
                    let summary = format!(
                        "{} was moved to the trash (entry {}, fix run {})",
                        args.orphan, entry.entry_id, run.id
                    );
                    Ok((entry, summary))
                })
            },
        ),
        ToolMeta {
            confirm_policy: ConfirmPolicy::EveryCaller,
            touches: vec![TouchDecl {
                template: "{orphan}",
                access: TouchAccess::Delete,
            }],
            facts: None,
        },
    );
}

/// One orphan tool's call: the orphan must be listed, then it runs as a fix run.
async fn run_tool(
    ctx: &CallCtx,
    services: &AssetServices,
    fix: OrphanFix,
    orphan: &str,
) -> Result<OrphanRun, ErrorBody> {
    let open = ctx.workspace()?;
    let error = |code, message: String| ErrorBody::new(code, message, ctx.trace_id.clone());
    let runs = services.orphan_fixes.get().ok_or_else(|| {
        error(
            &codes::STATE_UNAVAILABLE,
            "The fixes aren't running in this core yet; try again in a moment. Nothing was \
             changed."
                .to_string(),
        )
    })?;
    let now = listed(&open.store)
        .await
        .map_err(|why| error(&codes::STORE_IO, why))?;
    if !now.iter().any(|l| path_key(l.as_str()) == path_key(orphan)) {
        return Err(error(
            &codes::PARAMS_INVALID,
            format!(
                "Not an orphan the workspace lists, so nothing was changed; workspace.doctor's \
                 workspace.orphans lists them: {orphan}"
            ),
        ));
    }
    let now: Vec<String> = now.iter().map(|p| p.as_str().to_string()).collect();
    runs.run(
        &open.ws.id,
        fix,
        orphan,
        &now,
        &ctx.session.caller,
        &ctx.trace_id,
    )
    .await
}
