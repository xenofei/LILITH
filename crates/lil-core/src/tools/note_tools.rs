//! The region-note tools (CORE-180; spec Appendix J "Note tools", "Notes in results" and
//! "Events"; P4c-R3, P4c-R4, P4c-R7, P4c-R40), module `workspace`, effect `write`. They work in
//! the session's workspace, in the call's project when `project` is omitted.
//!
//! | Tool | Arguments | `structured` result |
//! |---|---|---|
//! | `note.add` | `{project?, asset_id, target, region?, text}` | `{id, open_notes}` |
//! | `note.update` | `{project?, asset_id, id, text?, region?: Region \| null, state?}` | `{note, open_notes}` |
//! | `note.remove` | `{project?, asset_id, id}` | `{open_notes}` |
//!
//! - `target` is `{version, file?}` (a sealed version: its display file, or another file it
//!   holds) or `{run_id, file}` (a file of an open candidate run); `region` is
//!   `{kind: "point", x, y}` or `{kind: "rect", x, y, w, h}`; `state` is `open` or `resolved`.
//!   `lil_schema::notes` holds the rules: how a target is resolved and stored, the region bounds,
//!   the text's trimming and its 2,000 characters, the 500 counted notes, the ids from
//!   `notes_seq`, whose note a caller may change (P4c-R3: by actor kind, `actor_of` of the
//!   caller) and `resolved.in_version` (P4c-R4).
//! - `open_notes` is the asset's count of counted open notes after the change; `note` is the
//!   note as `asset.get` lists it, with `counted` and, on a note by anyone but you,
//!   `untrusted: true` (ARCH-060).
//! - Each call holds the asset's version lock (as `asset.mark` does), reads the manifest
//!   (`asset.unknown` without one), checks the change on a copy so a refusal has its own code,
//!   and makes it with one `Store::edit_manifest` (the index hears through the store's change
//!   sink). It writes no jobs-log line, no `progress.md` entry and no pick-log line, and changes
//!   no status. A `note.update` whose every given field equals the stored one (the text after
//!   trimming, the region field by field, `region: null` on a note with none, the same state)
//!   writes nothing and publishes nothing, and still answers `{note, open_notes}`.
//! - Then, before the lock goes, `{kind: "notes_changed", id, change: "added" | "updated" |
//!   "removed", open_notes}` is published on the asset's topic and, with `asset_id`, on
//!   `project:<slug>` (P4c-R7); the bus announces it on `workspace` as `asset_changed`. No event
//!   carries a note's text. An event's `open_notes` is the count as that change left it; events
//!   of different calls on one asset can arrive out of the order of their writes, so a reader
//!   that shows the count re-reads it rather than keeping the last event's number.
//! - Errors: `params.invalid` (a target that is neither a sealed version nor a file of an open
//!   run, or names a file it doesn't hold; a region out of bounds; text empty or over 2,000
//!   characters after trimming; an update naming none of text, region and state),
//!   `note.unknown` (`data {id}`), `note.limit` (`data {limit: 500}`), `caller.not_allowed`,
//!   `asset.unknown`, and `manifest.needs_repair` for a manifest whose older `notes` value can't
//!   move to `notes_text`, whose `notes_seq` or a stored id leaves no id past `n_ffffffff`, or
//!   whose `notes_seq` is there and not a whole number from 0 (`note.add` only).

use std::sync::{Arc, Mutex, PoisonError};

use lil_protocol::codes::{
    CALLER_NOT_ALLOWED, MANIFEST_NEEDS_REPAIR, NOTE_LIMIT, NOTE_UNKNOWN, PARAMS_INVALID,
};
use lil_protocol::{EffectClass, ErrorBody};
use lil_schema::notes::{
    self, MAX_NOTES, NewNote, NoteChange, NoteError, NoteState, NoteTarget, Region,
};
use lil_schema::{Manifest, Version};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::asset_tools::{Asset, asset_of, invalid, present, read_manifest, unknown_asset};
use super::registry::{CallCtx, Registry, typed_tool};
use super::services::AssetServices;
use super::workspace_tools::WORKSPACE_MODULE;
use crate::pipeline::actor_of;
use crate::store::{StoreError, Writer};

const ADD_DESCRIPTION: &str = "Add a region note to an asset: on a sealed version (target \
{version}, or {version, file} for a file other than its display file) or on a file of an open \
candidate run (target {run_id, file}), with an optional region (a point or a rectangle, \
fractions of the picture from 0 to 1) and 1 to 2,000 characters of text. Returns the note's id \
and the asset's count of open notes.";
const UPDATE_DESCRIPTION: &str = "Change a region note: its text, its region (null makes it a \
whole-file note) or its state (open or resolved). Anyone may resolve or reopen a note; only its \
writer's kind, or you, may change its text or region. Returns the note and the asset's count of \
open notes.";
const REMOVE_DESCRIPTION: &str = "Remove a region note. Only its writer's kind, or you, may \
remove it. Returns the asset's count of open notes.";

/// A note's target as a call gives it: `{version, file?}` or `{run_id, file}`.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct TargetArg {
    /// A sealed version, `major.minor.patch`.
    version: Option<String>,
    /// An open candidate run (with file).
    run_id: Option<String>,
    /// A file of the version or run; omitted with version: its display file.
    file: Option<String>,
}

/// A region: fractions of the picture's width and height, from its top left.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum RegionArg {
    Point { x: f64, y: f64 },
    Rect { x: f64, y: f64, w: f64, h: f64 },
}

impl From<RegionArg> for Region {
    fn from(r: RegionArg) -> Region {
        match r {
            RegionArg::Point { x, y } => Region::Point { x, y },
            RegionArg::Rect { x, y, w, h } => Region::Rect { x, y, w, h },
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
enum StateArg {
    Open,
    Resolved,
}

impl From<StateArg> for NoteState {
    fn from(s: StateArg) -> NoteState {
        match s {
            StateArg::Open => NoteState::Open,
            StateArg::Resolved => NoteState::Resolved,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct AddArgs {
    /// A project slug; omitted: the call's project.
    project: Option<String>,
    asset_id: String,
    target: TargetArg,
    /// Omitted: a whole-file note.
    region: Option<RegionArg>,
    /// 1 to 2,000 characters after trimming.
    text: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct UpdateArgs {
    /// A project slug; omitted: the call's project.
    project: Option<String>,
    asset_id: String,
    id: String,
    /// 1 to 2,000 characters after trimming.
    text: Option<String>,
    /// null makes it a whole-file note.
    #[serde(default, deserialize_with = "present")]
    region: Option<Option<RegionArg>>,
    state: Option<StateArg>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct RemoveArgs {
    /// A project slug; omitted: the call's project.
    project: Option<String>,
    asset_id: String,
    id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct AddResult {
    id: String,
    open_notes: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
struct UpdateResult {
    /// The note as `asset.get` lists it, with `counted` and `untrusted?`.
    note: Value,
    open_notes: usize,
}

#[derive(Debug, Serialize, JsonSchema)]
struct RemoveResult {
    open_notes: usize,
}

/// The target `t` names, as `lil_schema::notes` takes it.
fn target_of(ctx: &CallCtx, t: TargetArg) -> Result<NoteTarget, ErrorBody> {
    match t {
        TargetArg {
            run_id: Some(run_id),
            file: Some(file),
            version: None,
        } => Ok(NoteTarget::File { run_id, file }),
        TargetArg {
            version: Some(version),
            run_id: None,
            file,
        } => {
            let version: Version = version.parse().map_err(|_| {
                invalid(
                    ctx,
                    format!(
                        "{version:?} is not a version: a note's target names major.minor.patch"
                    ),
                )
            })?;
            Ok(NoteTarget::Version { version, file })
        }
        _ => Err(invalid(
            ctx,
            "A note's target is {version, file?} or {run_id, file}.".to_string(),
        )),
    }
}

/// The error a refused note change is.
fn note_error(ctx: &CallCtx, e: NoteError) -> ErrorBody {
    let trace = ctx.trace_id.clone();
    match e {
        NoteError::Invalid(why) => ErrorBody::new(&PARAMS_INVALID, why, trace),
        NoteError::Unknown { ref id } => ErrorBody {
            data: Some(json!({ "id": id })),
            ..ErrorBody::new(&NOTE_UNKNOWN, e.to_string(), trace)
        },
        NoteError::Limit => ErrorBody {
            data: Some(json!({ "limit": MAX_NOTES })),
            ..ErrorBody::new(&NOTE_LIMIT, e.to_string(), trace)
        },
        NoteError::NotAllowed(why) => ErrorBody::new(&CALLER_NOT_ALLOWED, why, trace),
        NoteError::NeedsRepair(why) => ErrorBody::new(&MANIFEST_NEEDS_REPAIR, why, trace),
    }
}

/// A note change as [`edit_notes`] made it.
struct Edited<T> {
    /// What the change returned.
    value: T,
    /// The manifest after it.
    after: Manifest,
    /// Whether the manifest was written: false when the change left it as it was.
    written: bool,
    /// The asset's version lock, held until this goes.
    guard: tokio::sync::OwnedMutexGuard<()>,
}

/// One note change of `a` under its version lock (module docs): `change` checked on a copy,
/// then made with one manifest edit, or none when the copy came out equal to the manifest.
async fn edit_notes<T, F>(ctx: &CallCtx, a: &Asset, change: F) -> Result<Edited<T>, ErrorBody>
where
    T: Send + 'static,
    F: Fn(&mut Manifest) -> Result<T, NoteError> + Send + Sync + 'static,
{
    let store = a.store().clone();
    let error = |e: StoreError| e.to_error(&ctx.trace_id);
    let guard = store
        .version_lock(&a.project, &a.asset_id)
        .lock_owned()
        .await;
    let Some(m) = read_manifest(&store, &a.manifest).await.map_err(error)? else {
        return Err(unknown_asset(ctx, a));
    };
    // The refusals, with their own codes, on a copy; the edit makes the same change again.
    let mut copy = m.clone();
    let value = change(&mut copy).map_err(|e| note_error(ctx, e))?;
    if copy == m {
        return Ok(Edited {
            value,
            after: m,
            written: false,
            guard,
        });
    }
    let done: Arc<Mutex<Option<Result<T, NoteError>>>> = Arc::default();
    let seen = done.clone();
    let rel = a.manifest.clone();
    let edit = move |m: &mut Manifest| {
        if m.get("asset_id").is_none() {
            return Err(StoreError::NeedsRepair(rel.clone()));
        }
        let out = change(m);
        let refused = out.is_err();
        *seen.lock().unwrap_or_else(PoisonError::into_inner) = Some(out);
        if refused {
            // Refused now though the copy passed: the manifest changed meanwhile. The call
            // answers with the refusal, below.
            return Err(StoreError::NeedsRepair(rel.clone()));
        }
        Ok(())
    };
    let edited = store
        .edit_manifest(&a.manifest, &edit, Writer::of(&ctx.session.caller))
        .await;
    let out = done.lock().unwrap_or_else(PoisonError::into_inner).take();
    match (edited, out) {
        (Ok((after, _)), Some(Ok(value))) => Ok(Edited {
            value,
            after,
            written: true,
            guard,
        }),
        (_, Some(Err(refused))) => Err(note_error(ctx, refused)),
        (Err(e), _) => Err(error(e)),
        (Ok(_), None) => unreachable!("the manifest edit ran"),
    }
}

/// `notes_changed` on the asset's topic and, with `asset_id`, on the project's (P4c-R7).
fn publish_changed(ctx: &CallCtx, a: &Asset, id: &str, change: &str, open_notes: usize) {
    let event = json!({"kind": "notes_changed", "id": id, "change": change,
                       "open_notes": open_notes});
    ctx.events.publish(&a.topic(), event.clone());
    let mut on_project = event;
    on_project["asset_id"] = json!(a.asset_id);
    ctx.events
        .publish(&format!("project:{}", a.project), on_project);
}

async fn add(ctx: &CallCtx, args: AddArgs) -> Result<(AddResult, String), ErrorBody> {
    let target = target_of(ctx, args.target)?;
    let a = asset_of(ctx, args.project, &args.asset_id).await?;
    let new = NewNote {
        target,
        region: args.region.map(Region::from),
        text: args.text,
        by: actor_of(&ctx.session.caller),
        utc: lil_schema::time::rfc3339(a.store().now_utc()),
    };
    let Edited {
        value: note,
        after,
        guard,
        ..
    } = edit_notes(ctx, &a, move |m| notes::add_note(m, new.clone())).await?;
    let open_notes = notes::open_count(&after);
    publish_changed(ctx, &a, &note.id, "added", open_notes);
    drop(guard);
    let summary = format!("added note {} to {}", note.id, a.asset_id);
    Ok((
        AddResult {
            id: note.id,
            open_notes,
        },
        summary,
    ))
}

async fn update(ctx: &CallCtx, args: UpdateArgs) -> Result<(UpdateResult, String), ErrorBody> {
    let a = asset_of(ctx, args.project, &args.asset_id).await?;
    let change = NoteChange {
        text: args.text,
        region: args.region.map(|r| r.map(Region::from)),
        state: args.state.map(NoteState::from),
        by: actor_of(&ctx.session.caller),
        utc: lil_schema::time::rfc3339(a.store().now_utc()),
    };
    let id = args.id;
    let editing = id.clone();
    let Edited {
        after,
        written,
        guard,
        ..
    } = edit_notes(ctx, &a, move |m| {
        notes::update_note(m, &editing, change.clone())
    })
    .await?;
    let open_notes = notes::open_count(&after);
    // An update that changes nothing writes nothing and publishes nothing.
    if written {
        publish_changed(ctx, &a, &id, "updated", open_notes);
    }
    drop(guard);
    let note = notes::shown_by_id(&after, &id)
        .ok_or_else(|| note_error(ctx, NoteError::Unknown { id: id.clone() }))?;
    let summary = format!("updated note {id} of {}", a.asset_id);
    Ok((UpdateResult { note, open_notes }, summary))
}

async fn remove(ctx: &CallCtx, args: RemoveArgs) -> Result<(RemoveResult, String), ErrorBody> {
    let a = asset_of(ctx, args.project, &args.asset_id).await?;
    let by = actor_of(&ctx.session.caller);
    let id = args.id;
    let removing = id.clone();
    let Edited { after, guard, .. } =
        edit_notes(ctx, &a, move |m| notes::remove_note(m, &removing, &by)).await?;
    let open_notes = notes::open_count(&after);
    publish_changed(ctx, &a, &id, "removed", open_notes);
    drop(guard);
    let summary = format!("removed note {id} of {}", a.asset_id);
    Ok((RemoveResult { open_notes }, summary))
}

/// Registers `note.add`, `note.update` and `note.remove` (module docs). `services` is the asset
/// services' slots, which these tools don't use yet.
pub fn register_note_tools(reg: &mut Registry, services: &AssetServices) {
    let _ = services;
    reg.register(typed_tool(
        "note.add",
        ADD_DESCRIPTION,
        EffectClass::Write,
        WORKSPACE_MODULE,
        |ctx, args: AddArgs| Box::pin(add(ctx, args)),
    ));
    reg.register(typed_tool(
        "note.update",
        UPDATE_DESCRIPTION,
        EffectClass::Write,
        WORKSPACE_MODULE,
        |ctx, args: UpdateArgs| Box::pin(update(ctx, args)),
    ));
    reg.register(typed_tool(
        "note.remove",
        REMOVE_DESCRIPTION,
        EffectClass::Write,
        WORKSPACE_MODULE,
        |ctx, args: RemoveArgs| Box::pin(remove(ctx, args)),
    ));
}
