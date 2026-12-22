//! Saved searches and collections (CORE-155; P4b-R27; Appendix H "`registry/collections.yaml`"
//! and "Organising tools"): the tracked workspace file `registry/collections.yaml`,
//! `collections: [{id, name, builtin?, rule? | refs?}]`, changed with targeted YAML edits
//! (ARCH-076). This module reads and edits the file; `tools/collection_tools.rs` validates the
//! arguments (a saved search's `rule` is validated there, as an `assets.query` filter set, so
//! this module never names `tools`).
//!
//! **The file** is read strictly ([`parse_collections`]): an entry whose `id` isn't a UUID
//! (lowercase, hyphenated), whose `name` isn't a non-empty string, that has both or neither
//! of `rule` (a mapping) and `refs` (a list of `<project>/<asset_id>` names), or an `id` used
//! twice, makes the whole file refused (`yaml.unsupported_edit`: fix it by hand first), never
//! read as fewer entries. An entry's other keys are kept as they are, after its own.
//!
//! **The quick collection** (P4b-R27) is the entry with the nil UUID [`QUICK_COLLECTION_ID`],
//! named "Quick collection", `builtin: quick`: listed first whether or not the file holds it
//! (synthesised, with no refs, until its first save), never deleted, never a saved search.
//!
//! **Writes** take the store's collections lock ([`Store::collections_lock`]) around their read,
//! trash and edit, and edit through the store's hash-checked text edit, which re-applies the
//! change to the file as it is now after an outside change; so two saves never lose one.
//! A new entry is appended; a changed entry is rewritten in place (its own lines only); a
//! deleted entry's lines go, and the last one leaves `collections: []`.
//!
//! **Delete** ([`delete`]) writes the trash payload first, then the YAML edit (Appendix E):
//! the entry as a one-entry file `payload/collection-<id>.yaml`, `original_path`
//! `registry/collections.yaml`, `reason` `collection.delete`, then the fail point
//! `collections.after_payload`, then the edit. A retry after a failure between them finds the
//! earlier payload of that entry and reuses it, so one trash entry is left: same reason,
//! original path and SHA-256, moved within the last day by the store's clock (so its purge is
//! still about 30 days off), and its payload read back as exactly these bytes (a record whose
//! payload a crash left missing is never reused). When the entry changed in the file since it
//! was read (an outside edit), the delete is refused (`store.hash_conflict`), the file is left
//! as it is, and the payload this call made leaves the trash again. On any other error of the
//! edit the file is read again first: a payload is dropped only while the entry is still there
//! unchanged; when the entry is gone (the store failed after its replace), the delete has
//! committed, and it answers with the trash record and a warning.
//!
//! **A replacing save** ([`save`]; plan 4c, CORE-155, Appendix J "`collection.save`"): a save
//! that sets `refs` or `rule` to something other than the stored entry's puts the stored entry
//! in the trash first, as `delete` does (a one-entry payload, `original_path`
//! `registry/collections.yaml`), with the reason `collection.save`, then the fail point
//! `collections.after_replace_payload`, then the YAML edit; the trash entry's id is returned with
//! the saved entry. `add`, `remove`, a change of name alone, a save that changes nothing and the
//! quick collection before its first save (it isn't stored) make no trash entry. A retry after a
//! failure past the payload reuses it, by the rule `delete` uses (same reason), so one trash
//! entry is left. When the entry changed in the file since it was read, the save is refused
//! (`store.hash_conflict`); a save whose edit fails drops the payload it made, as `delete` does,
//! only while the entry is still in the file (unchanged, or changed by an outside edit the edit
//! refused): an edit found made answers with a warning, and an entry gone from the file keeps
//! its payload in the trash.
//!
//! **Restore** ([`restore`]) merges the payload's entry back by `id`, appended after the
//! entries there: refused with `trash.restore_conflict` when its `id` or its name (compared
//! case-insensitively) is in use, and nothing is replaced. The merge edit is the commit point;
//! the entry leaves the trash after it, best effort (a failure there is a warning). An entry
//! already back exactly as it was (a restore cut short after its edit) just leaves the trash.
//! A replaced list (reason `collection.save`) swaps instead, the one case where a restore
//! replaces something: the live entry with its `id` goes to the trash the same way (reason
//! `collection.save`, the fail point `collections.after_replace_payload`, a retry reusing the
//! copy), then the payload takes its place in the file under that `id`; a name another entry
//! uses is still `trash.restore_conflict`. With no entry under its `id` any more, it is appended
//! as a deleted entry is.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use lil_protocol::ErrorBody;
use lil_protocol::codes::{
    self, ASSET_TRASHED, ASSET_UNKNOWN, COLLECTION_NAME_TAKEN, COLLECTION_UNKNOWN, PARAMS_INVALID,
    REF_REDIRECT_BROKEN, TRASH_RESTORE_CONFLICT,
};
use lil_schema::workspace_yaml::read_yaml_mapping;
use lil_schema::{YamlEdit, YamlValue, yaml_edit};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::events::Op;
use crate::projects::Resolver;
use crate::projects::redirects::parse_name;
use crate::store::trash::parse_rfc3339;
use crate::store::{Store, StoreError, TrashRecord, Writer, WsPath};

/// The collections file, workspace-relative.
pub const COLLECTIONS_YAML: &str = "registry/collections.yaml";
/// The quick collection's id: the nil UUID (P4b-R27).
pub const QUICK_COLLECTION_ID: &str = "00000000-0000-0000-0000-000000000000";
/// The quick collection's name until it is renamed.
pub const QUICK_COLLECTION_NAME: &str = "Quick collection";
/// The quick collection's `builtin`.
pub const QUICK_BUILTIN: &str = "quick";
/// The trash `reason` of a deleted entry.
pub const DELETE_REASON: &str = "collection.delete";
/// The fail point between a delete's trash payload and its YAML edit.
pub const AFTER_PAYLOAD: &str = "collections.after_payload";
/// The trash `reason` of an entry whose `refs` or `rule` a save replaced (CORE-155).
pub const SAVE_REASON: &str = "collection.save";
/// The fail point between a replacing save's trash payload and its YAML edit (and a swap's).
pub const AFTER_REPLACE_PAYLOAD: &str = "collections.after_replace_payload";

/// What an entry holds.
#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    /// A saved search: an `assets.query` filter set, as written.
    Rule(Map<String, Value>),
    /// A hand-picked collection: `<project>/<asset_id>` names, in order.
    Refs(Vec<String>),
}

/// One entry of `registry/collections.yaml`.
#[derive(Debug, Clone, PartialEq)]
pub struct Collection {
    pub id: String,
    pub name: String,
    pub builtin: Option<String>,
    pub body: Body,
    /// Keys the suite doesn't know, as written, in order.
    pub extra: Vec<(String, Value)>,
}

impl Collection {
    /// `search` or `collection`.
    pub fn kind(&self) -> &'static str {
        match self.body {
            Body::Rule(_) => "search",
            Body::Refs(_) => "collection",
        }
    }

    pub fn is_quick(&self) -> bool {
        self.id == QUICK_COLLECTION_ID
    }

    /// The entry as an event's `previous`: `{id, name, kind, builtin?, rule? | refs?}`.
    pub fn to_json(&self) -> Value {
        let mut out = Map::new();
        out.insert("id".into(), Value::from(self.id.as_str()));
        out.insert("name".into(), Value::from(self.name.as_str()));
        out.insert("kind".into(), Value::from(self.kind()));
        if let Some(b) = &self.builtin {
            out.insert("builtin".into(), Value::from(b.as_str()));
        }
        match &self.body {
            Body::Rule(rule) => out.insert("rule".into(), Value::Object(rule.clone())),
            Body::Refs(refs) => out.insert("refs".into(), Value::from(refs.clone())),
        };
        Value::Object(out)
    }
}

/// The quick collection as it is before its first save.
pub fn quick_collection() -> Collection {
    Collection {
        id: QUICK_COLLECTION_ID.to_string(),
        name: QUICK_COLLECTION_NAME.to_string(),
        builtin: Some(QUICK_BUILTIN.to_string()),
        body: Body::Refs(Vec::new()),
        extra: Vec::new(),
    }
}

/// Whether `s` is a UUID, lowercase and hyphenated (`8-4-4-4-12` hex digits).
pub fn is_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_digit() || (b'a'..=b'f').contains(c),
        })
}

/// How a name is compared: case-insensitively.
pub fn name_key(name: &str) -> String {
    name.to_lowercase()
}

/// The collections file's path.
pub fn collections_path() -> WsPath {
    WsPath::parse(COLLECTIONS_YAML).expect("registry/collections.yaml is a workspace path")
}

/// Parses the text of `registry/collections.yaml` (module docs), entries in file order.
///
/// # Errors
/// Why the file can't be read as collections, naming the entry (1-based) at fault.
pub fn parse_collections(text: &str) -> Result<Vec<Collection>, String> {
    let root = read_yaml_mapping(text, COLLECTIONS_YAML)?;
    let list = match root.get("collections") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(list)) => list,
        Some(_) => return Err("`collections` is not a list".to_string()),
    };
    let mut out: Vec<Collection> = Vec::with_capacity(list.len());
    for (i, entry) in list.iter().enumerate() {
        let c = parse_entry(entry).map_err(|why| format!("entry {}: {why}", i + 1))?;
        if out.iter().any(|o| o.id == c.id) {
            return Err(format!("entry {}: the id {} is used twice", i + 1, c.id));
        }
        out.push(c);
    }
    Ok(out)
}

fn parse_entry(entry: &Value) -> Result<Collection, String> {
    let Value::Object(map) = entry else {
        return Err("not a mapping".to_string());
    };
    let id = match map.get("id") {
        Some(Value::String(s)) if is_uuid(s) => s.clone(),
        Some(v) => return Err(format!("`id` is {v}, not a lowercase UUID")),
        None => return Err("`id` is missing".to_string()),
    };
    let name = match map.get("name") {
        Some(Value::String(s)) if !s.trim().is_empty() => s.clone(),
        _ => return Err("`name` is not a non-empty string".to_string()),
    };
    let builtin = match map.get("builtin") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(_) => return Err("`builtin` is not a string".to_string()),
    };
    let body = match (map.get("rule"), map.get("refs")) {
        (Some(Value::Object(rule)), None) => Body::Rule(rule.clone()),
        (None, Some(Value::Array(refs))) => Body::Refs(
            refs.iter()
                .map(|r| match r.as_str() {
                    Some(s) if parse_name(s).is_some() => Ok(s.to_string()),
                    _ => Err(format!(
                        "`refs` holds a name that is not a project and asset id: {r}"
                    )),
                })
                .collect::<Result<_, _>>()?,
        ),
        (Some(_), Some(_)) => return Err("it has both `rule` and `refs`".to_string()),
        (None, None) => return Err("it has neither `rule` nor `refs`".to_string()),
        (Some(_), None) => return Err("`rule` is not a mapping".to_string()),
        (None, Some(_)) => return Err("`refs` is not a list".to_string()),
    };
    let extra = map
        .iter()
        .filter(|(k, _)| !matches!(k.as_str(), "id" | "name" | "builtin" | "rule" | "refs"))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    Ok(Collection {
        id,
        name,
        builtin,
        body,
        extra,
    })
}

/// The error of a collections file that doesn't parse.
pub(crate) fn unreadable(why: &str) -> StoreError {
    StoreError::YamlUnsupported(format!(
        "The collections file doesn't parse; fix it by hand first: {COLLECTIONS_YAML}\n{why}"
    ))
}

/// The text's entries, or the file's error.
fn entries_in(text: &str) -> Result<Vec<Collection>, StoreError> {
    parse_collections(text).map_err(|why| unreadable(&why))
}

/// Reads `registry/collections.yaml`: its entries in file order, none when there is no file.
///
/// # Errors
/// `yaml.unsupported_edit` when it isn't collections (module docs); the store's read error.
pub async fn read_collections(store: &Store) -> Result<Vec<Collection>, StoreError> {
    let Some(bytes) = store.read(&collections_path()).await? else {
        return Ok(Vec::new());
    };
    let text = std::str::from_utf8(&bytes).map_err(|_| unreadable("it is not UTF-8"))?;
    entries_in(text)
}

/// Every entry as listed: the quick collection first (synthesised when the file doesn't hold
/// it), then the file's others in file order.
pub fn listed(file: Vec<Collection>) -> Vec<Collection> {
    let quick = file
        .iter()
        .find(|c| c.is_quick())
        .cloned()
        .unwrap_or_else(quick_collection);
    std::iter::once(quick)
        .chain(file.into_iter().filter(|c| !c.is_quick()))
        .collect()
}

/// Entry `id` as listed (the quick collection before its first save included).
///
/// # Errors
/// `collection.unknown`; the file's errors (as [`read_collections`]).
pub async fn find(store: &Store, id: &str) -> Result<Collection, ErrorBody> {
    let all = listed(read_collections(store).await.map_err(|e| e.to_error(""))?);
    all.into_iter()
        .find(|c| c.id == id)
        .ok_or_else(|| unknown(id))
}

/// `collection.unknown` for `id`.
pub fn unknown(id: &str) -> ErrorBody {
    let mut e = ErrorBody::new(
        &COLLECTION_UNKNOWN,
        format!(
            "There is no saved search or collection with the id {id}; collections.list lists them."
        ),
        "",
    );
    e.data = Some(serde_json::json!({ "id": id }));
    e
}

/// `collection.name_taken` for `name`.
fn name_taken(name: &str) -> ErrorBody {
    let mut e = ErrorBody::new(
        &COLLECTION_NAME_TAKEN,
        format!("A saved search or collection is already called {name}."),
        "",
    );
    e.data = Some(serde_json::json!({ "name": name }));
    e
}

fn invalid(why: String) -> ErrorBody {
    ErrorBody::new(&PARAMS_INVALID, why, "")
}

/// A JSON value as a value the YAML editor writes.
fn yaml_value(key: &str, v: &Value) -> Result<YamlValue, StoreError> {
    Ok(match v {
        Value::String(s) => YamlValue::Str(s.clone()),
        Value::Bool(b) => YamlValue::Bool(*b),
        Value::Number(n) if n.is_i64() => YamlValue::Int(n.as_i64().expect("an i64")),
        Value::Array(items) => YamlValue::List(
            items
                .iter()
                .map(|i| yaml_value(key, i))
                .collect::<Result<_, _>>()?,
        ),
        Value::Object(map) => YamlValue::Map(
            map.iter()
                .map(|(k, v)| Ok((k.clone(), yaml_value(key, v)?)))
                .collect::<Result<_, StoreError>>()?,
        ),
        Value::Null => YamlValue::Null,
        Value::Number(n) if n.is_f64() => YamlValue::Float(n.to_string()),
        Value::Number(_) => {
            return Err(StoreError::YamlUnsupported(format!(
                "`{key}` holds {v}, which the entry's rewrite can't keep; edit the collections \
                 file by hand: {COLLECTIONS_YAML}"
            )));
        }
    })
}

/// `c` as the YAML editor's entries: `id`, `name`, `builtin`?, `rule` or `refs`, then its
/// other keys.
fn yaml_entries(c: &Collection) -> Result<Vec<(String, YamlValue)>, StoreError> {
    let mut out = vec![
        ("id".to_string(), YamlValue::Str(c.id.clone())),
        ("name".to_string(), YamlValue::Str(c.name.clone())),
    ];
    if let Some(b) = &c.builtin {
        out.push(("builtin".to_string(), YamlValue::Str(b.clone())));
    }
    match &c.body {
        Body::Rule(rule) => out.push((
            "rule".to_string(),
            yaml_value("rule", &Value::Object(rule.clone()))?,
        )),
        Body::Refs(refs) => out.push((
            "refs".to_string(),
            YamlValue::List(refs.iter().map(|r| YamlValue::Str(r.clone())).collect()),
        )),
    }
    for (k, v) in &c.extra {
        out.push((k.clone(), yaml_value(k, v)?));
    }
    Ok(out)
}

fn path() -> Vec<String> {
    vec!["collections".to_string()]
}

/// `text` with `edit` applied, checked to read back as collections.
fn edited(text: &str, edit: YamlEdit) -> Result<String, StoreError> {
    let after =
        yaml_edit::apply(text, &[edit]).map_err(|e| StoreError::YamlUnsupported(e.to_string()))?;
    entries_in(&after)?;
    Ok(after)
}

/// The one-entry file a deleted entry goes to the trash as.
fn one_entry_file(c: &Collection) -> Result<Vec<u8>, StoreError> {
    let text = edited(
        "",
        YamlEdit::AppendMappingToList {
            path: path(),
            entries: yaml_entries(c)?,
        },
    )?;
    Ok(text.into_bytes())
}

/// Runs a store edit whose closure may refuse with an [`ErrorBody`] of its own: the closure
/// puts it in `refused` and returns a placeholder error, which this replaces.
fn refusal(refused: &Mutex<Option<ErrorBody>>, e: StoreError) -> ErrorBody {
    match refused
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take()
    {
        Some(body) => body,
        None => e.to_error(""),
    }
}

/// What a save made of an entry.
pub type Change<'a> =
    dyn Fn(Option<&Collection>) -> Result<Collection, ErrorBody> + Send + Sync + 'a;

/// What a save did.
#[derive(Debug)]
pub struct Saved {
    /// The entry as saved.
    pub collection: Collection,
    /// The entry before the save; `None` for a new entry.
    pub previous: Option<Collection>,
    /// The trash entry that holds the list the save replaced (module docs); `None` when it
    /// replaced none.
    pub replaced_entry_id: Option<String>,
    /// An error the store reported after the edit had already been made (the save was made).
    pub warnings: Vec<String>,
}

/// The `store.hash_conflict` of an entry changed in the file since it was read.
fn changed_meanwhile() -> StoreError {
    StoreError::HashConflict {
        path: collections_path(),
        backup: None,
        cloud_only: false,
        kept: Vec::new(),
    }
}

/// The fail point `name`, as the store's I/O error.
fn fail_point(store: &Store, name: &str) -> Result<(), StoreError> {
    store.failpoints().hit(name).map_err(|e| StoreError::Io {
        path: COLLECTIONS_YAML.to_string(),
        why: e.to_string(),
    })
}

/// A trash copy of a replaced list: its record, whether this call made it (else an earlier
/// attempt's is reused), and its payload's SHA-256.
struct TrashCopy {
    record: TrashRecord,
    made_now: bool,
    sha256: String,
}

/// Puts `c` in the trash as a replaced list (reason [`SAVE_REASON`], a one-entry payload as for
/// a deleted entry), or reuses the copy an earlier attempt left, by the rule [`delete`] uses;
/// `skip` is a trash entry never reused (the one a restore is restoring).
async fn trash_replaced(
    store: &Store,
    c: &Collection,
    skip: Option<&str>,
) -> Result<TrashCopy, StoreError> {
    let bytes = one_entry_file(c)?;
    let sha256 = lil_schema::sha256_hex(&bytes);
    if let Some(record) = earlier_payload(store, SAVE_REASON, &sha256, &bytes, skip).await? {
        return Ok(TrashCopy {
            record,
            made_now: false,
            sha256,
        });
    }
    let record = store
        .trash_bytes(
            &format!("collection-{}.yaml", c.id),
            &bytes,
            &collections_path(),
            SAVE_REASON,
        )
        .await?;
    Ok(TrashCopy {
        record,
        made_now: true,
        sha256,
    })
}

/// Drops `copy` when this call made it; a failure there is logged (the copy stays in the trash).
async fn drop_copy(store: &Store, copy: &TrashCopy) {
    if copy.made_now
        && let Err(e) = store
            .trash_drop_merged(&copy.record.entry_id, &copy.sha256)
            .await
    {
        tracing::warn!(entry = %copy.record.entry_id, error = %e, "a refused replace's trash entry stays");
        let diagnostics = store.diagnostics();
        diagnostics.report(
            &codes::CORE_UPKEEP_FAILED, Op::of("collections.drop_trash_copy"),
            &format!("The trash copy a refused collection change made could not be dropped; it stays in the trash until the trash is emptied: {e}"),
            json!({"entry": copy.record.entry_id}),
        );
    } else if copy.made_now {
        store.diagnostics().passed(
            &codes::CORE_UPKEEP_FAILED,
            Op::of("collections.drop_trash_copy"),
        );
    }
}

/// Saves entry `id` (module docs): `change` makes the new entry from the current one (`None`
/// for a new entry: `create` must be set, and `id` must be in no entry; else the entry, the
/// quick collection before its first save included, must exist: `collection.unknown`). The
/// name is checked to be free (case-insensitively) against every other listed entry
/// (`collection.name_taken`). `sets_body`: the call sets `refs` or `rule` (not `add` or
/// `remove`), so a stored entry whose body it changes goes to the trash first (module docs).
///
/// # Errors
/// `collection.unknown`; `collection.name_taken`; `change`'s own errors; `store.hash_conflict`
/// for a replaced entry changed in the file since it was read; the file's and the store's errors
/// (`store.io` for the fail point).
pub async fn save(
    store: &Store,
    id: &str,
    create: bool,
    sets_body: bool,
    change: &Change<'_>,
) -> Result<Saved, ErrorBody> {
    let error = |e: StoreError| e.to_error("");
    let lock = store.collections_lock();
    let _held = lock.lock().await;
    // A change that changes nothing never reaches the store's edit, which would create the file
    // for the quick collection before its first save (review M-1).
    let read = if create {
        None
    } else {
        read_collections(store).await.ok()
    };
    if let Some(file) = &read {
        let current = listed(file.clone()).into_iter().find(|c| c.id == id);
        if let Some(current) = current
            && change(Some(&current)).is_ok_and(|new| new == current)
        {
            return Ok(Saved {
                collection: current.clone(),
                previous: Some(current),
                replaced_entry_id: None,
                warnings: Vec::new(),
            });
        }
    }
    // A replace: the stored entry, when the call sets its body to another one under a free name
    // (a save refused anyway puts nothing in the trash).
    let replaced = read.as_ref().and_then(|file| {
        let stored = file.iter().find(|c| c.id == id)?;
        let new = change(Some(stored)).ok()?;
        let key = name_key(&new.name);
        let free = !listed(file.clone())
            .iter()
            .any(|c| c.id != id && name_key(&c.name) == key);
        (sets_body && new.body != stored.body && free).then(|| stored.clone())
    });
    let copy = match &replaced {
        Some(old) => {
            let copy = trash_replaced(store, old, None).await.map_err(error)?;
            // A failure here leaves the old list live and its copy in the trash, as a crash
            // would; a retry reuses the copy.
            fail_point(store, AFTER_REPLACE_PAYLOAD).map_err(error)?;
            Some(copy)
        }
        None => None,
    };
    let refused = Mutex::new(None);
    let conflict = AtomicBool::new(false);
    let saved = Mutex::new(None);
    let edit = |text: &str| -> Result<String, StoreError> {
        let refuse = |body: ErrorBody| {
            *refused
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(body);
            StoreError::Invalid(String::new())
        };
        let file = entries_in(text)?;
        let at = file.iter().position(|c| c.id == id);
        let all = listed(file.clone());
        let current = all.iter().find(|c| c.id == id);
        if create && current.is_some() {
            return Err(refuse(invalid(format!("the id {id} is in use"))));
        }
        if !create && current.is_none() {
            return Err(refuse(unknown(id)));
        }
        let new = change(current).map_err(refuse)?;
        let key = name_key(&new.name);
        if all.iter().any(|c| c.id != id && name_key(&c.name) == key) {
            return Err(refuse(name_taken(&new.name)));
        }
        // A replace changes the entry put in the trash, and only that one: an entry changed in
        // the file since it was read (an outside edit) is never replaced without its copy.
        let stored = at.map(|i| &file[i]);
        let replacing = sets_body && stored.is_some_and(|c| c.body != new.body);
        if (replacing || replaced.is_some()) && stored != replaced.as_ref() {
            conflict.store(true, Ordering::SeqCst);
            return Err(changed_meanwhile());
        }
        *saved
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Some((new.clone(), current.cloned()));
        // Nothing changes (the quick collection before its first save included): no write.
        if current == Some(&new) {
            return Ok(text.to_string());
        }
        let entries = yaml_entries(&new)?;
        match at {
            Some(index) => edited(
                text,
                YamlEdit::SetListItem {
                    path: path(),
                    index,
                    entries,
                },
            ),
            None => edited(
                text,
                YamlEdit::AppendMappingToList {
                    path: path(),
                    entries,
                },
            ),
        }
    };
    let mut warnings = Vec::new();
    if let Err(e) = store
        .edit_text(&collections_path(), &edit, Writer::Other)
        .await
    {
        let Some(copy) = &copy else {
            return Err(refusal(&refused, e));
        };
        // As `delete` (audit H-1): the file is read again before the copy is dropped, and it
        // goes only while the entry is still in the file: unchanged, or changed by an outside
        // edit the edit refused. An entry gone from the file keeps its copy (task audit L-1).
        let was_refused = conflict.load(Ordering::SeqCst)
            || refused
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_some();
        let new = saved
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .as_ref()
            .map(|(new, _)| new.clone());
        match read_collections(store).await {
            Ok(now) => {
                let live = now.into_iter().find(|c| c.id == id);
                if was_refused || live.is_none() || live != new {
                    if live.is_some() && (was_refused || live == replaced) {
                        drop_copy(store, copy).await;
                    }
                    return Err(refusal(&refused, e));
                }
                tracing::warn!(entry = %copy.record.entry_id, error = %e, "a replacing save committed though the store reported an error after its edit");
                warnings.push(format!(
                    "{COLLECTIONS_YAML} was saved and the list it replaced went to the trash \
                     (entry {}), but the store reported an error after the edit: {e}",
                    copy.record.entry_id
                ));
            }
            // The file can't be read now: nothing is dropped, so nothing can be lost.
            Err(_) => return Err(refusal(&refused, e)),
        }
    }
    let (collection, previous) = saved
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .expect("the edit ran");
    Ok(Saved {
        collection,
        previous,
        replaced_entry_id: copy.map(|c| c.record.entry_id),
        warnings,
    })
}

/// How long an earlier delete's trash entry may be reused by a retry (audit L-1): a day by the
/// store's clock, so a reused entry never purges much sooner than 30 days after the delete.
const REUSE_WITHIN_SECS: i64 = 86_400;

/// The trash entry an earlier attempt of this delete (or replace) left (module docs): same
/// reason, original path and SHA-256, moved within the last day by the store's clock, and its
/// payload exactly `bytes` (audit M-1: a record whose payload is missing or different is never
/// reused); never `skip`.
async fn earlier_payload(
    store: &Store,
    reason: &str,
    sha256: &str,
    bytes: &[u8],
    skip: Option<&str>,
) -> Result<Option<TrashRecord>, StoreError> {
    let now = store.now_utc();
    let mut candidates: Vec<TrashRecord> = store
        .trash_list()
        .await?
        .into_iter()
        .filter(|r| {
            r.reason == reason
                && Some(r.entry_id.as_str()) != skip
                && r.original_path == COLLECTIONS_YAML
                && r.sha256.as_deref() == Some(sha256)
                && parse_rfc3339(&r.moved_utc)
                    .is_some_and(|moved| moved <= now && now - moved <= REUSE_WITHIN_SECS)
        })
        .collect();
    // The newest first.
    candidates.reverse();
    for record in candidates {
        if let Ok((_, held)) = store.trash_payload(&record.entry_id).await
            && held == bytes
        {
            return Ok(Some(record));
        }
    }
    Ok(None)
}

/// Deletes entry `id` (module docs): the trash payload first, then the YAML edit. Returns the
/// trash record, the deleted entry and the warnings: an error the store reported after the
/// edit had already taken the entry out of the file (the delete committed; audit H-1).
///
/// # Errors
/// `params.invalid` for the quick collection; `collection.unknown`; `store.hash_conflict` for
/// an entry changed in the file since it was read; the file's and the store's errors
/// (`store.io` for the fail point).
pub async fn delete(
    store: &Store,
    id: &str,
) -> Result<(TrashRecord, Collection, Vec<String>), ErrorBody> {
    if id == QUICK_COLLECTION_ID {
        return Err(invalid(
            "The quick collection is never deleted; remove its refs with collection.save \
             {id, remove} instead."
                .to_string(),
        ));
    }
    let lock = store.collections_lock();
    let _held = lock.lock().await;
    let error = |e: StoreError| e.to_error("");
    let file = read_collections(store).await.map_err(error)?;
    let entry = file
        .into_iter()
        .find(|c| c.id == id)
        .ok_or_else(|| unknown(id))?;
    let bytes = one_entry_file(&entry).map_err(error)?;
    let sha256 = lil_schema::sha256_hex(&bytes);
    // A retry after a failure past the payload reuses it (module docs).
    let earlier = earlier_payload(store, DELETE_REASON, &sha256, &bytes, None)
        .await
        .map_err(error)?;
    let made_now = earlier.is_none();
    let record = match earlier {
        Some(record) => record,
        None => store
            .trash_bytes(
                &format!("collection-{id}.yaml"),
                &bytes,
                &collections_path(),
                DELETE_REASON,
            )
            .await
            .map_err(error)?,
    };
    store
        .failpoints()
        .hit(AFTER_PAYLOAD)
        .map_err(|e| StoreError::Io {
            path: COLLECTIONS_YAML.to_string(),
            why: e.to_string(),
        })
        .map_err(error)?;
    let refused = AtomicBool::new(false);
    let edit = |text: &str| -> Result<String, StoreError> {
        let file = entries_in(text)?;
        match file.iter().position(|c| c.id == id) {
            // Gone meanwhile (an outside edit): nothing left to take out.
            None => Ok(text.to_string()),
            // Changed meanwhile by an outside edit: the trash holds the entry as it was read,
            // so the newer one is never taken out (review M-3).
            Some(index) if file[index] != entry => {
                refused.store(true, Ordering::SeqCst);
                Err(StoreError::HashConflict {
                    path: collections_path(),
                    backup: None,
                    cloud_only: false,
                    kept: Vec::new(),
                })
            }
            Some(index) => edited(
                text,
                YamlEdit::RemoveListItem {
                    path: path(),
                    index,
                },
            ),
        }
    };
    let Err(e) = store
        .edit_text(&collections_path(), &edit, Writer::Other)
        .await
    else {
        return Ok((record, entry, Vec::new()));
    };
    // The store may fail after its replace (audit H-1): the file is read again before anything
    // is dropped, and the payload goes only while the entry is still in the file, unchanged
    // (or the edit itself refused it).
    match read_collections(store).await {
        Ok(now) if now.iter().any(|c| c.id == id) => {
            let dropped = if made_now && (refused.load(Ordering::SeqCst) || now.contains(&entry)) {
                Some(store.trash_drop_merged(&record.entry_id, &sha256).await)
            } else {
                None
            };
            if let Some(Ok(_)) = dropped {
                store.diagnostics().passed(
                    &codes::CORE_UPKEEP_FAILED,
                    Op::of("collections.drop_trash_copy"),
                );
            }
            if let Some(Err(dropped)) = dropped {
                tracing::warn!(entry = %record.entry_id, error = %dropped, "a refused delete's trash entry stays");
                let diagnostics = store.diagnostics();
                diagnostics.report(
                    &codes::CORE_UPKEEP_FAILED, Op::of("collections.drop_trash_copy"),
                    &format!("The trash copy a refused collection delete made could not be dropped; it stays in the trash until the trash is emptied: {dropped}"),
                    json!({"entry": record.entry_id}),
                );
            }
            Err(error(e))
        }
        Ok(_) => {
            tracing::warn!(entry = %record.entry_id, error = %e, "a delete committed though the store reported an error after its edit");
            let warning = format!(
                "{} went to the trash (entry {}) and is out of {COLLECTIONS_YAML}, but the \
                 store reported an error after the edit: {e}",
                entry.name, record.entry_id
            );
            Ok((record, entry, vec![warning]))
        }
        // The file can't be read now: nothing is dropped, so nothing can be lost.
        Err(_) => Err(error(e)),
    }
}

/// What a restore did.
#[derive(Debug)]
pub struct Restored {
    /// The entry back in the file.
    pub collection: Collection,
    /// The entry a swap pushed out; `None` when nothing was replaced.
    pub previous: Option<Collection>,
    /// The trash entry that holds the entry a swap pushed out; `None` when nothing was replaced.
    pub replaced_entry_id: Option<String>,
    /// The warnings of the steps after the commit (an entry that couldn't leave the trash, an
    /// error the store reported after the edit was made).
    pub warnings: Vec<String>,
}

/// `trash.restore_conflict` for the entry `id`, saying `why`.
fn restore_conflict(id: &str, why: String) -> ErrorBody {
    let mut e = ErrorBody::new(&TRASH_RESTORE_CONFLICT, why, "");
    e.data = Some(serde_json::json!({ "path": COLLECTIONS_YAML, "id": id }));
    e
}

/// The `trash.restore_conflict` of `back` when another entry of `file` (another `id`) is called
/// as it is.
fn name_in_use(file: &[Collection], back: &Collection) -> Option<ErrorBody> {
    let key = name_key(&back.name);
    let all = listed(file.to_vec());
    let c = all
        .iter()
        .find(|c| c.id != back.id && name_key(&c.name) == key)?;
    Some(restore_conflict(
        &back.id,
        format!(
            "A saved search or collection is already called {}, so {} wasn't restored; \
             rename that one first (collection.save {{id: {}, name}}), then restore again.",
            c.name, back.name, c.id
        ),
    ))
}

/// Restores trash entry `entry_id` (module docs): a deleted entry merges back by id, a replaced
/// list (reason [`SAVE_REASON`]) swaps with the entry under its id. Returns what it did; the
/// warnings are those of the steps after the commit (the edit): an entry that couldn't leave the
/// trash is logged and named there, never an error.
///
/// # Errors
/// `trash.unknown`; `trash.restore_conflict` when its name is in use, or its id for a deleted
/// entry; `store.hash_conflict` when the entry a swap replaces changed in the file since it was
/// read; `params.invalid` when the payload isn't one entry; the file's and the store's errors
/// (`store.io` for the fail point).
pub async fn restore(store: &Store, entry_id: &str) -> Result<Restored, ErrorBody> {
    let error = |e: StoreError| e.to_error("");
    let lock = store.collections_lock();
    let _held = lock.lock().await;
    let (record, bytes) = store.trash_payload(entry_id).await.map_err(error)?;
    let back = std::str::from_utf8(&bytes)
        .map_err(|_| "it is not UTF-8".to_string())
        .and_then(parse_collections)
        .map_err(|why| {
            invalid(format!(
                "The trash entry {entry_id} isn't a saved search or collection ({why})."
            ))
        })?;
    let [back] = <[Collection; 1]>::try_from(back).map_err(|_| {
        invalid(format!(
            "The trash entry {entry_id} doesn't hold exactly one saved search or collection."
        ))
    })?;
    // A replaced list swaps with the entry now under its id (none: it is appended, as a deleted
    // entry is; the same entry: it is back already, a swap cut short after its edit).
    let live = if record.reason == SAVE_REASON {
        let file = read_collections(store).await.map_err(error)?;
        match file.iter().find(|c| c.id == back.id) {
            Some(live) if *live != back => {
                // A name in use refuses before anything goes to the trash.
                if let Some(e) = name_in_use(&file, &back) {
                    return Err(e);
                }
                Some(live.clone())
            }
            _ => None,
        }
    } else {
        None
    };
    let copy = match &live {
        Some(live) => {
            let copy = trash_replaced(store, live, Some(entry_id))
                .await
                .map_err(error)?;
            // As for a save: a failure here leaves the live entry in the file and its copy in the
            // trash, beside the entry being restored; a retry reuses the copy.
            fail_point(store, AFTER_REPLACE_PAYLOAD).map_err(error)?;
            Some(copy)
        }
        None => None,
    };
    let refused = Mutex::new(None);
    let conflict = AtomicBool::new(false);
    let edit = |text: &str| -> Result<String, StoreError> {
        let refuse = |e: ErrorBody| {
            *refused
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(e);
            StoreError::RestoreConflict(collections_path())
        };
        let file = entries_in(text)?;
        let at = file.iter().position(|c| c.id == back.id);
        if let Some(live) = &live {
            // The swap replaces the entry put in the trash, and only that one: an entry changed
            // in the file since it was read (an outside edit) is never replaced without its copy.
            let Some(index) = at.filter(|&i| file[i] == *live) else {
                conflict.store(true, Ordering::SeqCst);
                return Err(changed_meanwhile());
            };
            if let Some(e) = name_in_use(&file, &back) {
                return Err(refuse(e));
            }
            return edited(
                text,
                YamlEdit::SetListItem {
                    path: path(),
                    index,
                    entries: yaml_entries(&back)?,
                },
            );
        }
        // Back exactly as it was: a restore cut short after its edit.
        if file.contains(&back) {
            return Ok(text.to_string());
        }
        if at.is_some() {
            return Err(refuse(restore_conflict(
                &back.id,
                format!(
                    "A saved search or collection with the id {} is in the collections file \
                     already, so the entry wasn't restored; nothing was replaced. The file: \
                     {COLLECTIONS_YAML}",
                    back.id
                ),
            )));
        }
        if let Some(e) = name_in_use(&file, &back) {
            return Err(refuse(e));
        }
        edited(
            text,
            YamlEdit::AppendMappingToList {
                path: path(),
                entries: yaml_entries(&back)?,
            },
        )
    };
    let mut warnings = Vec::new();
    if let Err(e) = store
        .edit_text(&collections_path(), &edit, Writer::Other)
        .await
    {
        let Some(copy) = &copy else {
            return Err(refusal(&refused, e));
        };
        // As a save's: the file is read again before the copy is dropped, and it goes only while
        // an entry is still under the id: the pushed-out one unchanged, or one changed by an
        // outside edit the edit refused. An entry gone from the file keeps its copy.
        let was_refused = conflict.load(Ordering::SeqCst)
            || refused
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_some();
        match read_collections(store).await {
            Ok(now) => {
                let now = now.into_iter().find(|c| c.id == back.id);
                if was_refused || now.as_ref() != Some(&back) {
                    if now.is_some() && (was_refused || now == live) {
                        drop_copy(store, copy).await;
                    }
                    return Err(refusal(&refused, e));
                }
                tracing::warn!(entry = %entry_id, error = %e, "a swap committed though the store reported an error after its edit");
                warnings.push(format!(
                    "{} is back in {COLLECTIONS_YAML} and the list it replaced went to the trash \
                     (entry {}), but the store reported an error after the edit: {e}",
                    back.name, copy.record.entry_id
                ));
            }
            // The file can't be read now: nothing is dropped, so nothing can be lost.
            Err(_) => return Err(refusal(&refused, e)),
        }
    }
    // The edit was the commit point (Appendix E): the entry leaves the trash after it, best
    // effort.
    if let Err(e) = store
        .trash_drop_merged(entry_id, &lil_schema::sha256_hex(&bytes))
        .await
    {
        tracing::warn!(entry = %entry_id, error = %e, "a restored collection's trash entry stays");
        warnings.push(format!(
            "{} is back in {COLLECTIONS_YAML}, but its trash entry {entry_id} couldn't be \
             removed ({e}); it is purged with the trash.",
            back.name
        ));
    }
    Ok(Restored {
        collection: back,
        previous: live,
        replaced_entry_id: copy.map(|c| c.record.entry_id),
        warnings,
    })
}

/// A ref's state in `collections.list` (Appendix H).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct RefState {
    /// `<project>/<asset_id>`, as saved.
    #[serde(rename = "ref")]
    pub r#ref: String,
    /// `ok`, `redirected`, `missing` or `trashed`.
    pub state: &'static str,
    /// Where a redirected ref leads now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

/// Where `r` leads: `Some((state, live name))`, the live name for `ok` and `redirected`.
async fn resolve_one(
    resolver: &Resolver<'_>,
    r: &str,
    warnings: &mut Vec<String>,
) -> Result<(&'static str, Option<(String, String)>), ErrorBody> {
    let Some((project, asset_id)) = parse_name(r) else {
        return Ok(("missing", None));
    };
    match resolver.resolve_name(&project, &asset_id).await {
        Ok(res) => {
            let state = if res.redirected_from.is_empty() {
                "ok"
            } else {
                "redirected"
            };
            Ok((state, Some((res.project, res.asset_id))))
        }
        Err(e) if e.code == ASSET_TRASHED.code => Ok(("trashed", None)),
        Err(e) if e.code == ASSET_UNKNOWN.code || e.code == REF_REDIRECT_BROKEN.code => {
            Ok(("missing", None))
        }
        // A redirects file that doesn't read answers for every name with no live folder: such a
        // ref is `missing` here, with a warning, and the file is reported where it needs repair
        // (`project.status`), so one damaged file never takes the collections down (audit M-2).
        Err(e) if resolver.is_file_error(&e) => {
            let warning = format!(
                "Refs with no asset folder of their own are shown as missing: {}",
                e.message
            );
            if !warnings.contains(&warning) {
                warnings.push(warning);
            }
            Ok(("missing", None))
        }
        Err(e) => Err(e),
    }
}

/// Checks the liveness of every ref's name in one batch (review M-5).
async fn preload(resolver: &Resolver<'_>, refs: &[String]) {
    let names: Vec<(String, String)> = refs.iter().filter_map(|r| parse_name(r)).collect();
    resolver.preload_live(&names).await;
}

/// The state of each of `refs`, in order (Appendix H), and the warnings (a redirects file that
/// doesn't read: the refs it would answer for are `missing`).
///
/// # Errors
/// What the resolver can't answer for a ref (`store.io` when the trash can't be listed).
pub async fn ref_states(
    resolver: &Resolver<'_>,
    refs: &[String],
) -> Result<(Vec<RefState>, Vec<String>), ErrorBody> {
    preload(resolver, refs).await;
    let mut warnings = Vec::new();
    let mut out = Vec::with_capacity(refs.len());
    for r in refs {
        let (state, live) = resolve_one(resolver, r, &mut warnings).await?;
        let to = (state == "redirected")
            .then(|| live.map(|(p, a)| format!("{p}/{a}")))
            .flatten();
        out.push(RefState {
            r#ref: r.clone(),
            state,
            to,
        });
    }
    Ok((out, warnings))
}

/// The live assets `refs` lead to, through the redirects, each once, in order, and the warnings
/// (as [`ref_states`]); a ref that leads nowhere (missing or trashed) is left out.
///
/// # Errors
/// As [`ref_states`].
pub async fn live_refs(
    resolver: &Resolver<'_>,
    refs: &[String],
) -> Result<(Vec<(String, String)>, Vec<String>), ErrorBody> {
    preload(resolver, refs).await;
    let mut warnings = Vec::new();
    let mut out: Vec<(String, String)> = Vec::new();
    for r in refs {
        if let (_, Some(live)) = resolve_one(resolver, r, &mut warnings).await?
            && !out.contains(&live)
        {
            out.push(live);
        }
    }
    Ok((out, warnings))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: CORE-155
    fn the_file_is_read_strictly() {
        let ok = "# c\ncollections:\n  - id: 11111111-2222-4333-8444-555555555555\n    name: A\n    refs: [s/a]\n    note: x\n  - id: 00000000-0000-0000-0000-000000000000\n    name: Quick collection\n    builtin: quick\n    refs: []\n  - {id: 11111111-2222-4333-8444-666666666666, name: B, rule: {type: image}}\n";
        let read = parse_collections(ok).unwrap();
        assert_eq!(read.len(), 3);
        assert_eq!(read[0].body, Body::Refs(vec!["s/a".into()]));
        assert_eq!(read[0].extra, [("note".to_string(), Value::from("x"))]);
        assert!(read[1].is_quick());
        assert_eq!(read[2].kind(), "search");
        let ids: Vec<String> = listed(read).into_iter().map(|c| c.id).collect();
        assert_eq!(
            ids,
            [
                QUICK_COLLECTION_ID,
                "11111111-2222-4333-8444-555555555555",
                "11111111-2222-4333-8444-666666666666"
            ]
        );
        for empty in ["", "# only\n", "collections:\n", "collections: []\n"] {
            assert_eq!(parse_collections(empty).unwrap(), Vec::new(), "{empty:?}");
        }
        let id = "abcdef11-2222-4333-8444-555555555555";
        for bad in [
            "collections: x\n".to_string(),
            "collections:\n  - x\n".to_string(),
            "collections:\n  - {id: nope, name: A, refs: []}\n".to_string(),
            format!(
                "collections:\n  - {{id: {}, name: A, refs: []}}\n",
                id.to_uppercase()
            ),
            format!("collections:\n  - {{id: {id}, name: '', refs: []}}\n"),
            format!("collections:\n  - {{id: {id}, name: A}}\n"),
            format!("collections:\n  - {{id: {id}, name: A, refs: [], rule: {{}}}}\n"),
            format!("collections:\n  - {{id: {id}, name: A, refs: [Bad/ref]}}\n"),
            format!("collections:\n  - {{id: {id}, name: A, rule: [x]}}\n"),
            format!(
                "collections:\n  - {{id: {id}, name: A, refs: []}}\n  - {{id: {id}, name: B, refs: []}}\n"
            ),
        ] {
            assert!(parse_collections(&bad).is_err(), "{bad:?}");
        }
    }

    #[test] // spec: CORE-155
    fn a_deleted_entry_is_one_entry_file_that_reads_back() {
        let c = Collection {
            id: "11111111-2222-4333-8444-555555555555".into(),
            name: "Props, all".into(),
            builtin: None,
            body: Body::Rule(
                serde_json::json!({"type": ["prop_2d"], "rating_min": 3, "duplicates": true})
                    .as_object()
                    .unwrap()
                    .clone(),
            ),
            extra: vec![("note".into(), Value::from("kept"))],
        };
        let bytes = one_entry_file(&c).unwrap();
        let text = String::from_utf8(bytes.clone()).unwrap();
        assert!(text.starts_with("collections:\n  - id: 11111111"), "{text}");
        assert_eq!(parse_collections(&text).unwrap(), std::slice::from_ref(&c));
        assert_eq!(
            one_entry_file(&c).unwrap(),
            bytes,
            "the same bytes every time"
        );
        // A hand-written null and float are kept (audit L-2).
        let mut odd = c;
        odd.extra = vec![
            ("weight".into(), serde_json::json!(1.5)),
            ("note".into(), Value::Null),
        ];
        let text = String::from_utf8(one_entry_file(&odd).unwrap()).unwrap();
        assert!(text.contains("weight: 1.5\n    note: ~\n"), "{text}");
        assert_eq!(parse_collections(&text).unwrap(), [odd]);
    }
}
