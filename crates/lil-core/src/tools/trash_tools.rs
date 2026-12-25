//! The trash tools (ARCH-058, CORE-037), module `workspace`: they work in the session's
//! workspace trash or in the personal resource trash (APP-078).
//!
//! | Tool | Effect | Arguments | `structured` result |
//! |---|---|---|---|
//! | `trash.list` | read | `{scope?, cursor?}` | `{entries: [restore record + scope + reason_truncated?], next_cursor?}` |
//! | `trash.restore` | write | `{entry_id, scope?, to?}` | `{path, warnings?}` |
//!
//! A restore record is the entry's `restore.json` (`entry_id`, `original_path`, `moved_utc`,
//! `purge_after`, `reason`, `sha256`?); `original_path` and the restored `path` are relative
//! to the scope's root with `/` separators: the workspace, or `%APPDATA%\LILITH\resources\`
//! for `personal`. Without a `scope`, `trash.list` lists every trash the session can see (the
//! workspace's, then the personal one), each row naming its `scope`, and `trash.restore` tries the
//! workspace trash (when the session has one) and then the personal trash, where
//! `resource.delete` puts a personal resource (`workspace.required` for an explicit `workspace`
//! without one). `trash.list` pages by offset ([`super::paging`]: a page ends before its
//! entries' JSON passes `LIST_ROWS_BYTES`, ARCH-025); so that no one entry breaks a page's
//! budget, a listed `reason` longer than `JSON_LISTED_BYTES` is its first bytes, stopped on a
//! character boundary, with `reason_truncated: true`. The core writes only short fixed reasons
//! (`asset.trash`, `collection.save`, …), so only a restore.json edited by hand holds a longer
//! one, and no tool reads it whole: `trash.restore` reads the entry's own restore.json, never the
//! listed row. An entry whose JSON still passes `ROW_LISTED_BYTES` (a hand-edited
//! `original_path`, say) is listed as a stub of its `entry_id`, `original_path` and `scope` with
//! `row_cut: true`; there is no read of one entry, and the stub names it for `trash.restore`.
//! Restoring a resource file publishes it on the `resources` topic as `saved`
//! with `restored_entry_id`. A restore never replaces what is at the
//! original path now: that is `trash.restore_conflict`, and an unknown `entry_id` is
//! `trash.unknown`.
//!
//! **Restore as…** (`to`; CORE-037, P4b-R39; Appendix H "Trash an asset"): the entry is
//! restored under the name `to` in the folder it came from, never over anything
//! (`trash.restore_conflict` for a taken name). What `to` is depends on the entry:
//! - a whole asset folder (`projects/<p>/assets/<a>`, as `asset.trash` leaves it): `to` is a
//!   free asset id (`params.invalid` otherwise). `registry/redirects.yaml` must be readable
//!   first (its error, `manifest.needs_repair` for one that doesn't parse, and nothing moves;
//!   review M-4). Holding the version lock of `<p>/<to>`, the
//!   folder moves to `projects/<p>/assets/<to>/`, read-only re-applied where hashes match, and
//!   `projects::repair::restored_as` appends the redirect `<p>/<a>` → `<p>/<to>` (unless old
//!   refs to `<p>/<a>` already reach a live asset with another creation UUID: then none, and
//!   `warnings` says so; FR1) (`by` the
//!   caller, and `actor` the caller's, as `asset.accept_move` writes one), renames the
//!   manifest to `<to>.manifest.json` and sets its `asset_id` to `to`. A crash after the move
//!   leaves an asset the index lists as `moved`, which `asset.accept_move` finishes without a
//!   second redirect. `{kind: "moved", from, to}` is published on the asset's topic at its old
//!   name (not announced on `workspace`; not at all while a live asset answers to the old
//!   name), then at its new name, and on `project:<p>`. When `<p>/<to>` is some redirect's
//!   `from`, the result's
//!   `warnings` say old refs to that name will now reach this asset (ARCH-125, as for an import;
//!   it never blocks);
//! - a resource file (`<kind>/<id>.json`, under `library/resources/` in a workspace): `to` is
//!   the new resource id; the file comes back as `<kind>/<to>.json` with `to` as its `id`
//!   inside, a targeted edit by the `ResourceIds` service `server` wires (`state.unavailable`
//!   while it isn't);
//! - a path inside an asset folder (a run, a version folder, a file): `to` is `params.invalid`,
//!   as the manifest names it by its own name;
//! - anything else: `to` is the new file or folder name.
//!
//! A `to` that is the entry's own name (its asset id, resource id or file name) is a plain
//! restore. A plain restore of a whole asset publishes `{kind: "untrashed", entry_id}` on the
//! asset's topic and `{kind: "untrashed", asset_id, entry_id}` on `project:<p>`, where
//! `asset.trash` published `trashed`.
//!
//! **A deleted saved search or collection** (`reason: "collection.delete"`, CORE-155) isn't
//! moved back: its entry merges into `registry/collections.yaml` by id, `trash.restore_conflict`
//! when its id or name is in use there (nothing is replaced), and `to` doesn't apply
//! (`params.invalid`).
//!
//! **A list a save replaced** (`reason: "collection.save"`; plan 4c, CORE-155, Appendix J) is
//! the one case where a restore replaces something: it swaps with the entry under its id, which
//! goes to the trash the same way (reason `collection.save`), and the `workspace` event
//! `{kind: "collection", id, previous?, replaced_entry_id?}` names that trash entry, so the swap
//! can itself be undone. A name another entry uses is still `trash.restore_conflict`, `to` is
//! `params.invalid`, and with no entry under its id any more it is appended as a deleted entry
//! is.

use std::sync::Arc;

use lil_protocol::app::str_cut;
use lil_protocol::codes::{PARAMS_INVALID, STATE_UNAVAILABLE};
use lil_protocol::{EffectClass, ErrorBody, Listed};
use lil_schema::is_asset_id;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::asset_tools::takeover_warnings_for;
use super::paging::{offset_of, offset_page};
use super::registry::{CallCtx, Registry, typed_tool};
use super::services::{AssetServices, ResourceIds};
use super::workspace_tools::WORKSPACE_MODULE;
use crate::pipeline::{actor_of, asset_topic, collections, status_by};
use crate::projects::Resolver;
use crate::projects::repair::restored_as;
use crate::store::{Personal, RestoreRewrite, Store, StoreError, TrashRecord, Writer, WsPath};
use crate::workspace::OpenWorkspace;

const LIST_DESCRIPTION: &str = "List the entries in the trash, oldest first: each with its \
    entry_id, the path it came from, when it was moved, when it is purged (30 days later) and \
    why it was moved, and which trash it is in (scope: workspace, or personal for personal \
    resources). Pass scope to list one trash; without it every trash is listed. A reason over \
    4 KiB is cut, with reason_truncated, and an entry still over 64 KiB of JSON is listed as \
    its entry_id, original_path (cut to 4 KiB) and scope with row_cut: true. A page may end \
    before the list does (under 3 MiB): pass its next_cursor as cursor for the rest.";

const RESTORE_DESCRIPTION: &str = "Move a trash entry back to the path it came from. Nothing \
    is ever replaced: when that path is taken now, the call fails with trash.restore_conflict \
    and the entry stays in the trash. The one exception is a list a collection.save replaced \
    (reason collection.save): it swaps back with the entry under its id, which goes to the \
    trash in turn. to restores it under another name in the same folder \
    instead: for a whole asset a free asset id (its manifest takes that id and a redirect from \
    the old id keeps old refs working), for a resource a free resource id (written inside the \
    file too), otherwise a free file name. Restored files of a sealed version are made \
    read-only again. scope is workspace or personal; without it the workspace's trash is \
    searched first (when the session has one), then the personal trash.";

/// Whose trash a call works in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum TrashScope {
    Workspace,
    Personal,
}

impl TrashScope {
    fn as_str(self) -> &'static str {
        match self {
            TrashScope::Workspace => "workspace",
            TrashScope::Personal => "personal",
        }
    }
}

/// The topic `resources` publishes its changes on (APP-078); named here, not imported, so that
/// `tools` names no `resources` item.
const RESOURCES_TOPIC: &str = "resources";

/// What a trash entry too large to list keeps (`lil_protocol::RowStub`, ARCH-025).
const LISTED_IDS: &[&str] = &["entry_id", "original_path", "scope"];

/// A trash entry and the trash it is in.
#[derive(Debug, Serialize, JsonSchema)]
struct TrashRow {
    #[serde(flatten)]
    record: TrashRecord,
    scope: TrashScope,
    /// `true` when `reason` is cut: it then holds its first `JSON_LISTED_BYTES`, stopped on a
    /// character boundary (ARCH-025).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    reason_truncated: bool,
}

impl TrashRow {
    /// The entry as `trash.list` shows it: its `reason` cut by [`str_cut`], with
    /// `reason_truncated` (ARCH-025).
    fn listed(mut record: TrashRecord, scope: TrashScope) -> TrashRow {
        let cut = str_cut(&record.reason);
        let reason_truncated = cut.is_some();
        if let Some(cut) = cut {
            record.reason = cut;
        }
        TrashRow {
            record,
            scope,
            reason_truncated,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListArgs {
    scope: Option<TrashScope>,
    /// The previous page's `next_cursor`.
    cursor: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct ListResult {
    entries: Vec<Listed<TrashRow>>,
    /// A trash that couldn't be listed (a link in its path, say) when no scope was given and
    /// another could be.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<String>,
    /// Pass it as `cursor` for the next page; absent on the last.
    #[serde(skip_serializing_if = "Option::is_none")]
    next_cursor: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RestoreArgs {
    /// The entry's id, `te_<16 hex>`, as `trash.list` gives it.
    entry_id: String,
    scope: Option<TrashScope>,
    /// Restore under this name in the folder the entry came from (module docs): a free asset
    /// id for a whole asset, a free resource id for a resource, else a free file name.
    to: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct RestoreResult {
    /// The restored path, relative to the scope's root, with `/` separators.
    path: String,
    /// ARCH-125's warning for a whole asset restored under a new id that is a redirect's
    /// `from`, as `asset.import` and `asset.accept_move` give it (audit L-2); absent when none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<String>,
}

/// The scope a call without one works in.
fn scope_of(ctx: &CallCtx, scope: Option<TrashScope>) -> TrashScope {
    scope.unwrap_or(if ctx.workspace.is_some() {
        TrashScope::Workspace
    } else {
        TrashScope::Personal
    })
}

async fn list(
    ctx: &CallCtx,
    personal: &Personal,
    args: ListArgs,
) -> Result<(ListResult, String), ErrorBody> {
    let skip = offset_of(args.cursor.as_deref(), "trash.list", &ctx.trace_id)?;
    // Without a scope, every trash the session can see: a `model_profile` delete lands in the
    // personal one even in a workspace session.
    let scopes = match args.scope {
        Some(scope) => vec![scope],
        None if ctx.workspace.is_some() => vec![TrashScope::Workspace, TrashScope::Personal],
        None => vec![TrashScope::Personal],
    };
    let several = scopes.len() > 1;
    let mut entries = Vec::new();
    let mut warnings = Vec::new();
    let mut failed = None;
    for scope in scopes {
        let records = match scope {
            TrashScope::Workspace => ctx.workspace()?.store.trash_list().await,
            TrashScope::Personal => personal.trash_list().await,
        };
        match records {
            Ok(records) => {
                entries.extend(
                    records
                        .into_iter()
                        .map(|record| TrashRow::listed(record, scope)),
                );
            }
            // With no scope given, the trash that works is listed and the other is named.
            Err(e @ StoreError::Io { .. }) if several => {
                warnings.push(format!(
                    "the {} trash couldn't be listed: {e}",
                    scope.as_str()
                ));
                failed.get_or_insert(e);
            }
            Err(e) => return Err(e.to_error(&ctx.trace_id)),
        }
    }
    if let Some(e) = failed
        && entries.is_empty()
        && warnings.len() > 1
    {
        return Err(e.to_error(&ctx.trace_id));
    }
    entries.sort_by(|a, b| {
        (&a.record.moved_utc, &a.record.entry_id).cmp(&(&b.record.moved_utc, &b.record.entry_id))
    });
    let (entries, next_cursor) = offset_page(entries, skip, LISTED_IDS);
    let summary = format!(
        "{} trash entr{}",
        entries.len(),
        if entries.len() == 1 { "y" } else { "ies" }
    );
    Ok((
        ListResult {
            entries,
            warnings,
            next_cursor,
        },
        summary,
    ))
}

async fn restore(
    ctx: &CallCtx,
    personal: &Personal,
    services: &AssetServices,
    args: RestoreArgs,
) -> Result<(RestoreResult, String), ErrorBody> {
    let mut warnings = Vec::new();
    let (restored, scope) = match scope_of(ctx, args.scope) {
        TrashScope::Workspace => {
            let found = restore_workspace(ctx, services, &args, &mut warnings).await;
            match found {
                // Without a scope, a personal resource's entry is found too.
                Err(Refused::Store(StoreError::TrashUnknown(_))) if args.scope.is_none() => (
                    restore_personal(ctx, personal, services, &args).await,
                    TrashScope::Personal,
                ),
                found => (found, TrashScope::Workspace),
            }
        }
        TrashScope::Personal => (
            restore_personal(ctx, personal, services, &args).await,
            TrashScope::Personal,
        ),
    };
    let path = restored.map_err(|e| match e {
        Refused::Store(e) => e.to_error(&ctx.trace_id),
        Refused::Body(mut e) => {
            e.trace_id.clone_from(&ctx.trace_id);
            *e
        }
    })?;
    if let Some((kind, id)) = resource_of(scope, path.as_str()) {
        // The Libraries panel hears a restored resource as a save (APP-078).
        ctx.events.publish(
            RESOURCES_TOPIC,
            serde_json::json!({
                "kind": "saved",
                "resource_kind": kind,
                "id": id,
                "scope": scope.as_str(),
                "restored_entry_id": args.entry_id,
            }),
        );
    }
    let summary = format!("restored {path}");
    Ok((
        RestoreResult {
            path: path.as_str().to_string(),
            warnings,
        },
        summary,
    ))
}

/// Why a restore was refused: the store's error, or one the tool made.
enum Refused {
    Store(StoreError),
    Body(Box<ErrorBody>),
}

impl From<StoreError> for Refused {
    fn from(e: StoreError) -> Refused {
        Refused::Store(e)
    }
}

/// What a trash entry's original path is, for a restore with `to` (module docs).
enum EntryKind {
    /// `projects/<p>/assets/<a>`: `(project, asset_id)`.
    Asset(String, String),
    /// A path inside an asset folder (a run, a version, a file): its manifest names it, so it
    /// is never restored under another name.
    InsideAsset,
    /// A resource file.
    Resource,
    Other,
}

fn entry_kind(scope: TrashScope, original: &str) -> EntryKind {
    let parts: Vec<&str> = original.split('/').collect();
    let in_assets = scope == TrashScope::Workspace
        && parts.len() >= 4
        && parts[0].eq_ignore_ascii_case("projects")
        && parts[2].eq_ignore_ascii_case("assets");
    if in_assets && parts.len() == 4 {
        return EntryKind::Asset(parts[1].to_string(), parts[3].to_string());
    }
    if in_assets {
        return EntryKind::InsideAsset;
    }
    if resource_of(scope, original).is_some() {
        return EntryKind::Resource;
    }
    EntryKind::Other
}

/// A plain restore of a whole asset publishes `untrashed` where `asset.trash` published
/// `trashed`: `{kind: "untrashed", entry_id}` on the asset's topic and `{kind: "untrashed",
/// asset_id, entry_id}` on `project:<p>`.
fn publish_untrashed(ctx: &CallCtx, ws_id: &str, kind: &EntryKind, entry_id: &str) {
    if let EntryKind::Asset(project, asset_id) = kind {
        let event = json!({"kind": "untrashed", "entry_id": entry_id});
        ctx.events
            .publish(&asset_topic(ws_id, project, asset_id), event);
        let event = json!({"kind": "untrashed", "asset_id": asset_id, "entry_id": entry_id});
        ctx.events.publish(&format!("project:{project}"), event);
    }
}

/// The name `original` has now, the one a `to` replaces (a resource's: its id).
fn current_name(kind: &EntryKind, original: &str) -> String {
    let name = original.rsplit('/').next().unwrap_or(original);
    match kind {
        EntryKind::Resource => name.strip_suffix(".json").unwrap_or(name).to_string(),
        _ => name.to_string(),
    }
}

fn inside_asset(original: &str) -> Refused {
    params_invalid(format!(
        "{original} is inside an asset folder, whose manifest names it, so it is restored only \
         under its own name: leave out to"
    ))
}

fn params_invalid(why: String) -> Refused {
    Refused::Body(Box::new(ErrorBody::new(&PARAMS_INVALID, why, "")))
}

/// The rewrite of a restored resource file to the id `to`, through the wired service.
fn resource_rewrite(services: &AssetServices, to: &str) -> Result<RestoreRewrite, Refused> {
    let Some(ids) = services.resource_ids.get().cloned() else {
        return Err(Refused::Body(Box::new(ErrorBody::new(
            &STATE_UNAVAILABLE,
            "A resource can't be restored under a new id yet (the core is still starting); \
             retry in a moment.",
            "",
        ))));
    };
    let to = to.to_string();
    Ok(Arc::new(move |bytes: &[u8]| {
        let ids: &dyn ResourceIds = ids.as_ref();
        ids.with_id(bytes, &to)
    }))
}

/// A workspace restore; a whole asset restored under a new id adds ARCH-125's takeover warning
/// to `warnings` (audit L-2).
async fn restore_workspace(
    ctx: &CallCtx,
    services: &AssetServices,
    args: &RestoreArgs,
    warnings: &mut Vec<String>,
) -> Result<WsPath, Refused> {
    let open = ctx
        .workspace()
        .map_err(|e| Refused::Body(Box::new(e)))?
        .clone();
    let store: &Store = &open.store;
    let who = Writer::of(&ctx.session.caller);
    // A deleted saved search or collection merges back into its file by id, and a replaced
    // list swaps back (CORE-155).
    if let Ok(record) = store.trash_entry(&args.entry_id).await
        && (record.reason == collections::DELETE_REASON
            || record.reason == collections::SAVE_REASON)
    {
        return restore_collection(ctx, &open, args, &record.reason, warnings).await;
    }
    let Some(to) = args.to.as_deref() else {
        let kind = (store.trash_entry(&args.entry_id).await)
            .map(|record| entry_kind(TrashScope::Workspace, &record.original_path));
        let path = store
            .trash_restore_to(&args.entry_id, None, None, who)
            .await?;
        if let Ok(kind) = &kind {
            publish_untrashed(ctx, &open.ws.id, kind, &args.entry_id);
        }
        return Ok(path);
    };
    let record = store.trash_entry(&args.entry_id).await?;
    let kind = entry_kind(TrashScope::Workspace, &record.original_path);
    // `to` naming the entry's own name is a plain restore (no redirect to itself).
    if to == current_name(&kind, &record.original_path) {
        let path = store
            .trash_restore_to(&args.entry_id, None, None, who)
            .await?;
        publish_untrashed(ctx, &open.ws.id, &kind, &args.entry_id);
        return Ok(path);
    }
    match kind {
        EntryKind::InsideAsset => Err(inside_asset(&record.original_path)),
        EntryKind::Asset(project, old_id) => {
            if !is_asset_id(to) {
                return Err(params_invalid(format!(
                    "to is {to:?}: the entry is a whole asset, so to is a free asset id (a \
                     lowercase letter, then lowercase letters, digits and '_', at most 63 \
                     characters)"
                )));
            }
            // The redirects file must be readable before anything moves (review M-4): the
            // restore appends to it. A crash after the move is still finished by
            // `asset.accept_move` (module docs).
            {
                let resolver = Resolver::load(&open.index, store)
                    .await
                    .map_err(|e| Refused::Body(Box::new(e)))?;
                if let Some(e) = resolver.file_error() {
                    return Err(Refused::Body(Box::new(e.clone())));
                }
            }
            // The new name's version lock, as a sign-off or a repair of it would hold it.
            let guard = store.version_lock(&project, to).lock_owned().await;
            let path = store
                .trash_restore_to(&args.entry_id, Some(to), None, who)
                .await?;
            let by = status_by(&ctx.session.caller);
            let who = Some(actor_of(&ctx.session.caller));
            let done = restored_as(&open.index, store, &project, &old_id, to, by.as_str(), who)
                .await
                .map_err(|e| Refused::Body(Box::new(half_restored(e, &project, to, &path))))?;
            drop(guard);
            let (from, to_name) = (format!("{project}/{old_id}"), format!("{project}/{to}"));
            let event = json!({"kind": "moved", "from": from, "to": to_name});
            // The old name's topic first, unannounced (Appendix J), as `asset.accept_move`;
            // not while an asset answers to the old name: old refs reach another one
            // (`kept_by`), or the index holds a live row there (a copy of this very asset put
            // back, audit M-2), or the index can't say: that asset didn't move.
            let old_is_free = done.kept_by.is_none()
                && matches!(open.index.asset(&project, &old_id).await, Ok(None));
            if old_is_free {
                ctx.events.publish_unannounced(
                    &asset_topic(&open.ws.id, &project, &old_id),
                    event.clone(),
                );
            }
            ctx.events
                .publish(&asset_topic(&open.ws.id, &project, to), event.clone());
            ctx.events.publish(&format!("project:{project}"), event);
            // Old refs to the new name (a redirect's `from`) now reach this asset: warn, as an
            // import onto it does (ARCH-125). The redirect just written leaves from the old id.
            warnings.extend(takeover_warnings_for(store, &project, to).await);
            // FR1: old refs to the old id already reach another live asset, or a live folder of
            // this asset, so no redirect was added (`projects::repair::restored_as`). One at the
            // old name itself isn't named as where they keep reaching.
            if let Some((p, a)) = &done.kept_by {
                let at_old_name =
                    p.eq_ignore_ascii_case(&project) && a.eq_ignore_ascii_case(&old_id);
                warnings.push(if at_old_name {
                    format!("No redirect from {project}/{old_id} was added for the restored asset.")
                } else {
                    format!(
                        "Old refs to {project}/{old_id} keep reaching {p}/{a}; no redirect was \
                         added for the restored asset."
                    )
                });
            }
            Ok(path)
        }
        EntryKind::Resource => {
            let rewrite = resource_rewrite(services, to)?;
            Ok(store
                .trash_restore_to(
                    &args.entry_id,
                    Some(&format!("{to}.json")),
                    Some(rewrite),
                    who,
                )
                .await?)
        }
        EntryKind::Other => Ok(store
            .trash_restore_to(&args.entry_id, Some(to), None, who)
            .await?),
    }
}

/// The restore of a deleted saved search or collection (`reason: "collection.delete"`) or of a
/// list a save replaced (`reason: "collection.save"`; CORE-155): a deleted entry merges back
/// into `registry/collections.yaml` by id, a replaced list swaps with the entry under its id
/// (`pipeline::collections::restore`; `trash.restore_conflict` when its name is in use, or a
/// deleted entry's id). `to` doesn't apply (`params.invalid`). Published on `workspace` as
/// `{kind: "collection", id, previous?, replaced_entry_id?}` (`previous` and
/// `replaced_entry_id`: the entry a swap pushed out and its trash entry). A trash entry that
/// can't be removed after the edit is a warning, not an error (the edit is the commit).
async fn restore_collection(
    ctx: &CallCtx,
    open: &OpenWorkspace,
    args: &RestoreArgs,
    reason: &str,
    warnings: &mut Vec<String>,
) -> Result<WsPath, Refused> {
    if args.to.is_some() {
        let what = if reason == collections::SAVE_REASON {
            "a list a save replaced: it swaps back"
        } else {
            "a deleted saved search or collection: it merges back"
        };
        return Err(params_invalid(format!(
            "{} is {what} into {} by its id, so to doesn't apply; leave it out (rename the entry \
             that holds its name first)",
            args.entry_id,
            collections::COLLECTIONS_YAML
        )));
    }
    let restored = collections::restore(&open.store, &args.entry_id)
        .await
        .map_err(|e| Refused::Body(Box::new(e)))?;
    warnings.extend(restored.warnings);
    let mut event = json!({"kind": "collection", "id": restored.collection.id});
    if let Some(previous) = &restored.previous {
        event["previous"] = previous.to_json();
    }
    if let Some(entry_id) = &restored.replaced_entry_id {
        event["replaced_entry_id"] = json!(entry_id);
    }
    ctx.events.publish("workspace", event);
    Ok(collections::collections_path())
}

async fn restore_personal(
    _ctx: &CallCtx,
    personal: &Personal,
    services: &AssetServices,
    args: &RestoreArgs,
) -> Result<WsPath, Refused> {
    let Some(to) = args.to.as_deref() else {
        return Ok(personal.trash_restore(&args.entry_id).await?);
    };
    let record = personal.trash_entry(&args.entry_id).await?;
    let kind = entry_kind(TrashScope::Personal, &record.original_path);
    if to == current_name(&kind, &record.original_path) {
        return Ok(personal.trash_restore(&args.entry_id).await?);
    }
    match kind {
        EntryKind::Resource => {
            let rewrite = resource_rewrite(services, to)?;
            Ok(personal
                .trash_restore_to(&args.entry_id, Some(&format!("{to}.json")), Some(rewrite))
                .await?)
        }
        EntryKind::Asset(..) | EntryKind::InsideAsset | EntryKind::Other => Ok(personal
            .trash_restore_to(&args.entry_id, Some(to), None)
            .await?),
    }
}

/// The kind and id of the resource file at `path` in `scope`'s root (`<kind>/<id>.json`, under
/// `library/resources/` in a workspace), if it is one.
fn resource_of(scope: TrashScope, path: &str) -> Option<(&str, &str)> {
    let tail = match scope {
        TrashScope::Workspace => path.strip_prefix("library/resources/")?,
        TrashScope::Personal => path,
    };
    let (kind, file) = tail.split_once('/')?;
    let id = file.strip_suffix(".json")?;
    (!kind.is_empty() && !id.is_empty() && !id.contains('/')).then_some((kind, id))
}

/// The error `e` of the redirect or manifest of an asset whose folder is back already, at
/// `path`, as `asset_id` of `project`: it says so, and how the rest gets done, and names the
/// asset in its data (`ErrorBody::about`).
fn half_restored(mut e: ErrorBody, project: &str, asset_id: &str, path: &WsPath) -> ErrorBody {
    e.message = format!(
        "The asset was restored, but its redirect and manifest weren't updated; once that is \
         fixed, asset.accept_move of its new name finishes it. It was restored as: {path}\n{}",
        e.message
    );
    e.about(json!({"project": project, "asset_id": asset_id}))
}

/// Registers `trash.list` and `trash.restore` (module `workspace`); `personal` is the personal
/// resource trash, `services` the late-bound services (the resource id rewrite).
pub fn register_trash_tools(
    reg: &mut Registry,
    personal: &Arc<Personal>,
    services: &AssetServices,
) {
    let p = personal.clone();
    reg.register(typed_tool(
        "trash.list",
        LIST_DESCRIPTION,
        EffectClass::Read,
        WORKSPACE_MODULE,
        move |ctx, args: ListArgs| {
            let p = p.clone();
            Box::pin(async move { list(ctx, &p, args).await })
        },
    ));
    let (p, services) = (personal.clone(), services.clone());
    reg.register(typed_tool(
        "trash.restore",
        RESTORE_DESCRIPTION,
        EffectClass::Write,
        WORKSPACE_MODULE,
        move |ctx, args: RestoreArgs| {
            let (p, services) = (p.clone(), services.clone());
            Box::pin(async move { restore(ctx, &p, &services, args).await })
        },
    ));
}

#[cfg(test)]
mod tests {
    use lil_protocol::codes::STORE_IO;

    use super::*;

    /// The new name is in the data, with what the error said already, and in the message only
    /// in the path, which the store and the bundles cut.
    #[test] // spec: QA-084, CORE-037
    fn a_half_done_restore_names_the_asset_in_its_data() {
        let e = ErrorBody::new(&STORE_IO, "It can't be written.", "").about(json!({"path": "p"}));
        let path = WsPath::parse("projects/sample-slug/assets/sample_new").unwrap();
        let e = half_restored(e, "sample-slug", "sample_new", &path);
        assert_eq!(
            e.data,
            Some(json!({"path": "p", "project": "sample-slug", "asset_id": "sample_new"}))
        );
        let kept = crate::diagnostics::paths_cut(&e.message);
        assert!(!kept.contains("sample_new"), "{kept}");
        assert!(kept.ends_with("It can't be written."), "{kept}");
    }
}
