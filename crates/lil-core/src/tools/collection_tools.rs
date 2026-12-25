//! The saved search and collection tools (CORE-155; P4b-R27; Appendix H "Organising tools"),
//! module `workspace`, over `registry/collections.yaml` (`pipeline::collections`).
//!
//! | Tool | Effect | Arguments | `structured` result |
//! |---|---|---|---|
//! | `collections.list` | read | `{cursor?}` | `{collections: [{id, name, kind: "search" \| "collection", builtin?: "quick", rule?: {…filters, text_truncated?}, refs?: [{ref, state: "ok" \| "redirected" \| "missing" \| "trashed", to?}], refs_truncated?}], next_cursor?}` |
//! | `collection.get` | read | `{id}` | `{collection, warnings?}`: one entry, its refs whole |
//! | `collection.save` | write | `{id?, name?, rule? \| refs? \| add?/remove?}` | `{collection, replaced_entry_id?, warnings?}` |
//! | `collection.delete` | destructive | `{id}` | `{entry_id}` |
//!
//! `collection.save` without `id` makes a new entry (a fresh UUID v4) and needs `name` and
//! exactly one of `rule` (a saved search: an `assets.query` filter set without `sort`, `limit`,
//! `cursor` and `facets`, validated as one by [`rule_query`]) or `refs` (a collection of
//! `<project>/<asset_id>` names). With `id` it changes the parts given: `name`, or one of
//! `rule` (the entry becomes a saved search), `refs` (a collection) or `add`/`remove` (a
//! collection's refs; a ref is never listed twice, removing one that isn't there changes
//! nothing). Names are unique case-insensitively (`collection.name_taken`). The quick
//! collection (the nil UUID) takes refs only, can be renamed, and is never deleted
//! (`collection.delete` of it is `params.invalid`, P4b-R27). `collection.delete` is
//! `destructive`, as `resource.delete` is: an agent's call waits for a confirmation, which lists
//! `registry/collections.yaml` (`write`). The deleted entry goes to the trash and comes back with
//! `trash.restore` (`tools/trash_tools.rs`). `collections.list` pages by offset
//! ([`super::paging`]: a page ends before its entries' JSON passes `LIST_ROWS_BYTES`, ARCH-025;
//! a collection holds up to [`MAX_REFS`] refs). So that no one entry breaks a page's budget, a
//! listed collection's `refs` are its first [`ITEMS_LISTED`], with `refs_truncated: true`, and
//! a listed saved search's `rule.text` longer than `JSON_LISTED_BYTES` (only a file edited by
//! hand holds one) is its first bytes, stopped on a character boundary, with
//! `rule.text_truncated: true`; an entry whose JSON still passes `ROW_LISTED_BYTES` is listed as
//! a stub of its `id`, `name`, `kind` and `builtin` with `row_cut: true`; `collection.get {id}`
//! gives the whole entry (ARCH-025).
//!
//! **A replaced list** (plan 4c, CORE-155, Appendix J): a save that sets an entry's `refs` or
//! `rule` to another one puts the stored entry in the trash first (reason `collection.save`),
//! and the result's `replaced_entry_id` names that trash entry; `trash.restore` of it swaps the
//! two lists back. `add`, `remove`, a change of name alone and a save that changes nothing make
//! no trash entry.
//!
//! Every change is published on the topic `workspace` as `{kind: "collection", id, previous?,
//! replaced_entry_id?}` (`previous`: the entry before the change, `{id, name, kind, builtin?,
//! rule? | refs?}`; absent for a new entry; `replaced_entry_id` as in the result).

use lil_protocol::app::{ITEMS_LISTED, str_cut};
use lil_protocol::codes::PARAMS_INVALID;
use lil_protocol::{EffectClass, ErrorBody, Listed};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::asset_read_tools::rule_query;
use super::paging::{offset_of, offset_page};
use super::registry::{CallCtx, Registry, ToolMeta, TouchDecl, typed_tool};
use super::workspace_tools::WORKSPACE_MODULE;
use crate::index::CollectionFilter;
use crate::pipeline::collections::{self, Body, COLLECTIONS_YAML, Collection, RefState, is_uuid};
use crate::projects::Resolver;
use crate::projects::redirects::parse_name;
use crate::workspace::OpenWorkspace;

/// The most refs one collection holds (each is one query parameter pair).
pub const MAX_REFS: usize = 10_000;

const LIST_DESCRIPTION: &str = "List the workspace's saved searches and collections \
    (registry/collections.yaml), the quick collection first: each with its id, name and kind \
    (search or collection); a search with its rule (an assets.query filter set), a collection \
    with its refs and each ref's state (ok, redirected with to, missing, trashed). A collection \
    lists its first 100 refs, with refs_truncated when it holds more, and a rule's text over \
    4 KiB is cut, with rule.text_truncated, and an entry still over 64 KiB of JSON is listed as \
    its id, name (cut to 4 KiB), kind and builtin with row_cut: true: collection.get gives the \
    whole entry. Pass an id \
    to assets.query as collection to list its assets. A page may end before the list does \
    (under 3 MiB): pass its next_cursor as cursor for the rest.";

const GET_DESCRIPTION: &str = "Read one saved search or collection by id, whole: as \
    collections.list gives it, with every ref and its state and the rule's whole text \
    (collections.list cuts a collection's refs to its first 100 and a rule's text to 4 KiB).";

const SAVE_DESCRIPTION: &str = "Save a saved search or a collection. Without id: a new entry, \
    with name and exactly one of rule (assets.query filters without sort, limit, cursor and \
    facets) or refs (<project>/<asset_id> names). With id: change its name, or set its rule or \
    refs, or add/remove refs of a collection. Setting another rule or refs puts the old entry in \
    the trash first (replaced_entry_id; trash.restore of it swaps them back). Names are unique \
    whatever their case. The quick collection's id is 00000000-0000-0000-0000-000000000000.";

const DELETE_DESCRIPTION: &str = "Delete a saved search or collection by id: it goes to the \
    trash as a one-entry file and comes back with trash.restore. The quick collection is never \
    deleted.";

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct ListArgs {
    /// The previous page's `next_cursor`.
    cursor: Option<String>,
}

/// What an entry too large to list keeps (`lil_protocol::RowStub`, ARCH-025); `builtin` (the
/// quick collection's only) so the quick collection is still known as such.
const LISTED_IDS: &[&str] = &["id", "name", "kind", "builtin"];

/// An entry as `collections.list` gives it.
#[derive(Debug, Serialize, JsonSchema)]
struct CollectionView {
    id: String,
    name: String,
    /// `search` or `collection`.
    kind: &'static str,
    /// `quick` for the quick collection.
    #[serde(skip_serializing_if = "Option::is_none")]
    builtin: Option<String>,
    /// A saved search's `assets.query` filters; in `collections.list`, a `text` longer than
    /// `JSON_LISTED_BYTES` is cut, with `text_truncated: true` beside it.
    #[serde(skip_serializing_if = "Option::is_none")]
    rule: Option<Map<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    refs: Option<Vec<RefState>>,
    /// `true` when `refs` is cut (in `collections.list` only): it then holds the first
    /// [`ITEMS_LISTED`]; `collection.get` gives them all.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    refs_truncated: bool,
}

impl CollectionView {
    /// The entry as `collections.list` shows it: its `refs` cut to the first [`ITEMS_LISTED`],
    /// with `refs_truncated`, and its `rule.text` cut by [`str_cut`], with
    /// `rule.text_truncated` (ARCH-025).
    fn listed(mut self) -> CollectionView {
        if let Some(refs) = self.refs.as_mut()
            && refs.len() > ITEMS_LISTED
        {
            refs.truncate(ITEMS_LISTED);
            self.refs_truncated = true;
        }
        if let Some(rule) = self.rule.as_mut()
            && let Some(cut) = rule.get("text").and_then(Value::as_str).and_then(str_cut)
        {
            rule.insert("text".to_string(), Value::String(cut));
            rule.insert("text_truncated".to_string(), Value::Bool(true));
        }
        self
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct GetArgs {
    /// The saved search's or collection's id.
    id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct GetResult {
    collection: CollectionView,
    /// As `collections.list`'s; absent when none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<String>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct ListResult {
    collections: Vec<Listed<CollectionView>>,
    /// Why some refs are shown as `missing` (a redirects file that doesn't read); absent when
    /// none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<String>,
    /// Pass it as `cursor` for the next page; absent on the last.
    #[serde(skip_serializing_if = "Option::is_none")]
    next_cursor: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct SaveArgs {
    /// The entry to change; omitted: a new entry.
    id: Option<String>,
    name: Option<String>,
    /// A saved search's `assets.query` filters (no `sort`, `limit`, `cursor`, `facets`).
    rule: Option<Map<String, Value>>,
    /// A collection's `<project>/<asset_id>` names, replacing its refs.
    #[schemars(length(max = MAX_REFS))]
    refs: Option<Vec<String>>,
    /// Refs to add to a collection.
    #[schemars(length(max = MAX_REFS))]
    add: Option<Vec<String>>,
    /// Refs to take out of a collection.
    #[schemars(length(max = MAX_REFS))]
    remove: Option<Vec<String>>,
}

#[derive(Debug, Serialize, JsonSchema)]
struct SaveResult {
    collection: CollectionView,
    /// The trash entry that holds the list this save replaced (its `refs` or `rule` set to
    /// another); `trash.restore` of it swaps the two back. Absent when it replaced none.
    #[serde(skip_serializing_if = "Option::is_none")]
    replaced_entry_id: Option<String>,
    /// As `collections.list`'s, an error the store reported after the save was made, and why
    /// the saved entry's ref states couldn't be read (the save itself was made); absent when
    /// none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct DeleteArgs {
    /// The saved search's or collection's id.
    id: String,
}

#[derive(Debug, Serialize, JsonSchema)]
struct DeleteResult {
    /// The trash entry it went to.
    entry_id: String,
    /// An error the store reported after the entry was already out of the file (the delete
    /// was made); absent when none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    warnings: Vec<String>,
}

fn invalid(why: String) -> ErrorBody {
    ErrorBody::new(&PARAMS_INVALID, why, "")
}

fn traced(ctx: &CallCtx, mut e: ErrorBody) -> ErrorBody {
    e.trace_id.clone_from(&ctx.trace_id);
    e
}

/// `c` as listed, its refs' states read through `resolver`; their warnings go to `warnings`.
async fn view(
    resolver: &Resolver<'_>,
    c: Collection,
    warnings: &mut Vec<String>,
) -> Result<CollectionView, ErrorBody> {
    let kind = c.kind();
    let (rule, refs) = match c.body {
        Body::Rule(rule) => (Some(rule), None),
        Body::Refs(refs) => {
            let (states, more) = collections::ref_states(resolver, &refs).await?;
            for w in more {
                if !warnings.contains(&w) {
                    warnings.push(w);
                }
            }
            (None, Some(states))
        }
    };
    Ok(CollectionView {
        id: c.id,
        name: c.name,
        kind,
        builtin: c.builtin,
        rule,
        refs,
        refs_truncated: false,
    })
}

/// `c` as listed when its refs' states can't be read: each `missing` (audit M-2).
fn view_unresolved(c: Collection) -> CollectionView {
    let kind = c.kind();
    let (rule, refs) = match c.body {
        Body::Rule(rule) => (Some(rule), None),
        Body::Refs(refs) => (
            None,
            Some(
                refs.into_iter()
                    .map(|r| RefState {
                        r#ref: r,
                        state: "missing",
                        to: None,
                    })
                    .collect(),
            ),
        ),
    };
    CollectionView {
        id: c.id,
        name: c.name,
        kind,
        builtin: c.builtin,
        rule,
        refs,
        refs_truncated: false,
    }
}

async fn list(ctx: &CallCtx, args: ListArgs) -> Result<(ListResult, String), ErrorBody> {
    let skip = offset_of(args.cursor.as_deref(), "collections.list", &ctx.trace_id)?;
    let open = ctx.workspace()?;
    let file = collections::read_collections(&open.store)
        .await
        .map_err(|e| e.to_error(&ctx.trace_id))?;
    let resolver = Resolver::load(&open.index, &open.store)
        .await
        .map_err(|e| traced(ctx, e))?;
    let mut out = Vec::new();
    let mut warnings = Vec::new();
    for c in collections::listed(file) {
        out.push(
            view(&resolver, c, &mut warnings)
                .await
                .map_err(|e| traced(ctx, e))?
                .listed(),
        );
    }
    let (out, next_cursor) = offset_page(out, skip, LISTED_IDS);
    let summary = format!(
        "{} saved search{} and collection{}",
        out.len(),
        if out.len() == 1 { "" } else { "es" },
        if out.len() == 1 { "" } else { "s" }
    );
    Ok((
        ListResult {
            collections: out,
            warnings,
            next_cursor,
        },
        summary,
    ))
}

async fn get(ctx: &CallCtx, args: GetArgs) -> Result<(GetResult, String), ErrorBody> {
    let open = ctx.workspace()?;
    if !is_uuid(&args.id) {
        return Err(traced(ctx, collections::unknown(&args.id)));
    }
    let c = collections::find(&open.store, &args.id)
        .await
        .map_err(|e| traced(ctx, e))?;
    let resolver = Resolver::load(&open.index, &open.store)
        .await
        .map_err(|e| traced(ctx, e))?;
    let mut warnings = Vec::new();
    let collection = view(&resolver, c, &mut warnings)
        .await
        .map_err(|e| traced(ctx, e))?;
    let summary = format!("{} ({})", collection.name, collection.kind);
    Ok((
        GetResult {
            collection,
            warnings,
        },
        summary,
    ))
}

/// `refs` checked as `<project>/<asset_id>` names, each once, in order.
fn checked_refs(what: &str, refs: &[String]) -> Result<Vec<String>, ErrorBody> {
    let mut out: Vec<String> = Vec::with_capacity(refs.len());
    for (i, r) in refs.iter().enumerate() {
        if parse_name(r).is_none() {
            return Err(invalid(format!(
                "name {} of {what} is not a project and asset id, lowercase as on disk",
                i + 1
            ))
            .about(json!({ "name": r })));
        }
        if !out.contains(r) {
            out.push(r.clone());
        }
    }
    Ok(out)
}

/// The arguments of a save, checked: what the entry becomes.
struct Plan {
    name: Option<String>,
    rule: Option<Map<String, Value>>,
    refs: Option<Vec<String>>,
    add: Vec<String>,
    remove: Vec<String>,
}

fn plan(args: &SaveArgs) -> Result<Plan, ErrorBody> {
    let name = match &args.name {
        Some(n) if n.trim().is_empty() => {
            return Err(invalid("name is empty".to_string()));
        }
        Some(n) => Some(n.clone()),
        None => None,
    };
    let changes = usize::from(args.rule.is_some())
        + usize::from(args.refs.is_some())
        + usize::from(args.add.is_some() || args.remove.is_some());
    if changes > 1 {
        return Err(invalid(
            "give at most one of rule, refs, or add/remove".to_string(),
        ));
    }
    if let Some(rule) = &args.rule {
        // A null would read as "not given" here but can't be written to the file (review M-4).
        if let Some((key, _)) = rule.iter().find(|(_, v)| v.is_null()) {
            return Err(invalid(format!(
                "rule: {key} is null; leave the key out instead"
            )));
        }
        rule_query(rule).map_err(|why| invalid(format!("rule: {why}")))?;
    }
    let refs = args
        .refs
        .as_deref()
        .map(|r| checked_refs("refs", r))
        .transpose()?;
    let add = checked_refs("add", args.add.as_deref().unwrap_or_default())?;
    let remove = checked_refs("remove", args.remove.as_deref().unwrap_or_default())?;
    if args.id.is_none() {
        if name.is_none() || (args.rule.is_none() && refs.is_none()) {
            return Err(invalid(
                "a new saved search or collection needs name and one of rule or refs".to_string(),
            ));
        }
    } else if name.is_none() && changes == 0 {
        return Err(invalid(
            "nothing to change: give name, rule, refs, or add/remove".to_string(),
        ));
    }
    Ok(Plan {
        name,
        rule: args.rule.clone(),
        refs,
        add,
        remove,
    })
}

/// The entry `current` (`None`: a new one with `id`) after `plan`.
fn apply(id: &str, plan: &Plan, current: Option<&Collection>) -> Result<Collection, ErrorBody> {
    let mut c = match current {
        Some(c) => c.clone(),
        None => Collection {
            id: id.to_string(),
            name: String::new(),
            builtin: None,
            body: Body::Refs(Vec::new()),
            extra: Vec::new(),
        },
    };
    if let Some(name) = &plan.name {
        c.name.clone_from(name);
    }
    if let Some(rule) = &plan.rule {
        if c.is_quick() {
            return Err(invalid(
                "the quick collection holds refs; it is never a saved search".to_string(),
            ));
        }
        c.body = Body::Rule(rule.clone());
    }
    if let Some(refs) = &plan.refs {
        c.body = Body::Refs(refs.clone());
    }
    if !plan.add.is_empty() || !plan.remove.is_empty() {
        let Body::Refs(refs) = &mut c.body else {
            return Err(invalid(
                "This is a saved search: add and remove change a collection's refs".to_string(),
            )
            .about(json!({ "collection": c.name })));
        };
        for r in &plan.add {
            if !refs.contains(r) {
                refs.push(r.clone());
            }
        }
        refs.retain(|r| !plan.remove.contains(r));
    }
    if let Body::Refs(refs) = &c.body
        && refs.len() > MAX_REFS
    {
        return Err(invalid(format!(
            "a collection holds at most {MAX_REFS} refs; this one would hold {}",
            refs.len()
        )));
    }
    Ok(c)
}

async fn save(ctx: &CallCtx, args: SaveArgs) -> Result<(SaveResult, String), ErrorBody> {
    let open = ctx.workspace()?;
    let plan = plan(&args).map_err(|e| traced(ctx, e))?;
    let (id, create) = match &args.id {
        Some(id) if !is_uuid(id) => {
            return Err(traced(
                ctx,
                invalid(format!("id is {id:?}, not a lowercase UUID")),
            ));
        }
        Some(id) => (id.clone(), false),
        None => (open.store.ids().uuid(), true),
    };
    let change = |current: Option<&Collection>| apply(&id, &plan, current);
    // Setting `refs` or `rule` replaces the stored list (CORE-155); `add`/`remove` don't.
    let sets_body = plan.rule.is_some() || plan.refs.is_some();
    let collections::Saved {
        collection: saved,
        previous,
        replaced_entry_id,
        mut warnings,
    } = collections::save(&open.store, &id, create, sets_body, &change)
        .await
        .map_err(|e| traced(ctx, e))?;
    if previous.as_ref() != Some(&saved) {
        let mut event = json!({"kind": "collection", "id": saved.id});
        if let Some(previous) = &previous {
            event["previous"] = previous.to_json();
        }
        if let Some(entry_id) = &replaced_entry_id {
            event["replaced_entry_id"] = json!(entry_id);
        }
        ctx.events.publish("workspace", event);
    }
    // The save is made: its view never turns it into an error (audit M-2).
    let summary = format!("saved {} ({})", saved.name, saved.id);
    let collection = match Resolver::load(&open.index, &open.store).await {
        Ok(resolver) => match view(&resolver, saved.clone(), &mut warnings).await {
            Ok(view) => view,
            Err(e) => {
                warnings.push(format!(
                    "Saved; its refs' states couldn't be read, so they are shown as missing: {}",
                    e.message
                ));
                view_unresolved(saved)
            }
        },
        Err(e) => {
            warnings.push(format!(
                "Saved; its refs' states couldn't be read, so they are shown as missing: {}",
                e.message
            ));
            view_unresolved(saved)
        }
    };
    Ok((
        SaveResult {
            collection,
            replaced_entry_id,
            warnings,
        },
        summary,
    ))
}

async fn delete(ctx: &CallCtx, args: DeleteArgs) -> Result<(DeleteResult, String), ErrorBody> {
    let open = ctx.workspace()?;
    if !is_uuid(&args.id) {
        return Err(traced(
            ctx,
            invalid(format!("id is {:?}, not a lowercase UUID", args.id)),
        ));
    }
    let (record, deleted, warnings) = collections::delete(&open.store, &args.id)
        .await
        .map_err(|e| traced(ctx, e))?;
    ctx.events.publish(
        "workspace",
        json!({"kind": "collection", "id": deleted.id, "previous": deleted.to_json()}),
    );
    let summary = format!(
        "moved {} to the trash (entry {})",
        deleted.name, record.entry_id
    );
    Ok((
        DeleteResult {
            entry_id: record.entry_id,
            warnings,
        },
        summary,
    ))
}

/// `assets.query`'s `collection` filter for entry `id` (CORE-155): a saved search's rule as its
/// filters, a collection's refs resolved through the redirects to the live assets they reach.
///
/// # Errors
/// `collection.unknown`; `params.invalid` for a saved search whose rule (edited by hand) isn't
/// a filter set; the file's and the resolver's errors.
pub async fn collection_filter(
    open: &OpenWorkspace,
    id: &str,
) -> Result<CollectionFilter, ErrorBody> {
    if !is_uuid(id) {
        return Err(collections::unknown(id));
    }
    let c = collections::find(&open.store, id).await?;
    match c.body {
        Body::Rule(rule) => rule_query(&rule)
            .map(|q| CollectionFilter::Rule(Box::new(q)))
            .map_err(|why| {
                invalid(format!(
                    "The saved search has a rule assets.query doesn't take ({why}). The \
                     collections file: {COLLECTIONS_YAML}"
                ))
                .about(json!({ "collection": c.name }))
            }),
        Body::Refs(refs) => {
            let resolver = Resolver::load(&open.index, &open.store).await?;
            let (live, warnings) = collections::live_refs(&resolver, &refs).await?;
            for w in warnings {
                tracing::info!(collection = %c.id, warning = %w, "assets.query by a collection");
            }
            Ok(CollectionFilter::Refs(live))
        }
    }
}

/// `collection.delete`'s meta: it writes the collections file (P4b-R33).
fn delete_meta() -> ToolMeta {
    ToolMeta {
        touches: vec![TouchDecl {
            template: COLLECTIONS_YAML,
            access: lil_protocol::app::TouchAccess::Write,
        }],
        ..ToolMeta::default()
    }
}

/// Registers `collections.list`, `collection.get`, `collection.save` and `collection.delete`
/// (module `workspace`).
pub fn register_collection_tools(reg: &mut Registry) {
    reg.register(typed_tool(
        "collections.list",
        LIST_DESCRIPTION,
        EffectClass::Read,
        WORKSPACE_MODULE,
        |ctx, args: ListArgs| Box::pin(list(ctx, args)),
    ));
    reg.register(typed_tool(
        "collection.get",
        GET_DESCRIPTION,
        EffectClass::Read,
        WORKSPACE_MODULE,
        |ctx, args: GetArgs| Box::pin(get(ctx, args)),
    ));
    reg.register(typed_tool(
        "collection.save",
        SAVE_DESCRIPTION,
        EffectClass::Write,
        WORKSPACE_MODULE,
        |ctx, args: SaveArgs| Box::pin(save(ctx, args)),
    ));
    reg.register_with(
        typed_tool(
            "collection.delete",
            DELETE_DESCRIPTION,
            EffectClass::Destructive,
            WORKSPACE_MODULE,
            |ctx, args: DeleteArgs| Box::pin(delete(ctx, args)),
        ),
        delete_meta(),
    );
}
