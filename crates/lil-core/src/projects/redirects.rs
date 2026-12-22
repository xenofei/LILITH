//! `registry/redirects.yaml` (ARCH-125; Appendix H "`registry/redirects.yaml`"): one entry per
//! rename or move of an asset, `redirects: [{from, to, moved_utc, by, actor?}]`, names
//! `<project>/<asset_id>`.
//!
//! [`read_redirects`] reads the file strictly: a file that isn't YAML, whose `redirects` isn't
//! a list, or with an entry whose `from` or `to` isn't a `<project>/<asset_id>` name, whose
//! `moved_utc` is missing or not a scalar (any scalar is kept as its text), whose `by` isn't a
//! string, or whose `actor` isn't `{kind, …}`, is refused as a
//! whole, never read as "no redirects". No file is an empty list. [`append_redirect`] adds one
//! entry with the targeted YAML edit (ARCH-076), so comments, key order and the other entries
//! stay byte for byte; it creates the file when there is none. Who writes a redirect (Task 8's
//! accept-move, Task 11's restore to a new name) computes `by` and `actor` in `tools` and
//! passes them in: this module never names `pipeline`. The parsing itself, and the walk a
//! resolution makes, are `graph::redirects`' (pure, so the index can use them too).

use lil_schema::{YamlEdit, YamlValue};

pub use crate::graph::redirects::{REDIRECTS_YAML, Redirect, name_of, parse_name, parse_redirects};
use crate::store::{Store, StoreError, Writer, Written, WsPath};

/// The redirects file's path.
pub fn redirects_path() -> WsPath {
    WsPath::parse(REDIRECTS_YAML).expect("registry/redirects.yaml is a workspace path")
}

/// Reads `registry/redirects.yaml`: its entries in file order, none when there is no file.
///
/// # Errors
/// `yaml.unsupported_edit` naming the file and why when it isn't redirects (module docs), as
/// any registry file that doesn't parse is; the store's read error.
pub async fn read_redirects(store: &Store) -> Result<Vec<Redirect>, StoreError> {
    let Some(bytes) = store.read(&redirects_path()).await? else {
        return Ok(Vec::new());
    };
    std::str::from_utf8(&bytes)
        .map_err(|_| "it is not UTF-8".to_string())
        .and_then(parse_redirects)
        .map_err(unreadable)
}

/// The error of a redirects file that doesn't parse.
pub(crate) fn unreadable(why: String) -> StoreError {
    StoreError::YamlUnsupported(format!(
        "The redirects file doesn't parse; fix it by hand first: {REDIRECTS_YAML}\n{why}"
    ))
}

/// Appends `r` to `registry/redirects.yaml` with the targeted YAML edit (module docs), creating
/// the file when there is none. Inside the store's hash-checked edit, the file as it is must
/// read as redirects, and the edited text must read back with the reader's own rules
/// ([`parse_redirects`]), so the call never writes an entry that would make every redirect
/// unreadable. Nothing is checked against the other entries: a redirect never blocks anything
/// (ARCH-125).
///
/// # Errors
/// `params.invalid` naming the entry and field when `r` wouldn't read back (a name that isn't
/// `<project>/<asset_id>`, an empty `by`, …), with nothing written; `yaml.unsupported_edit`
/// when the file isn't UTF-8, doesn't parse as redirects, or the edit can't be made safely;
/// the store's read and write errors.
pub async fn append_redirect(store: &Store, r: &Redirect) -> Result<Written, StoreError> {
    let mut entries = vec![
        ("from".to_string(), YamlValue::Str(name_of(&r.from))),
        ("to".to_string(), YamlValue::Str(name_of(&r.to))),
        ("moved_utc".to_string(), YamlValue::Str(r.moved_utc.clone())),
        ("by".to_string(), YamlValue::Str(r.by.clone())),
    ];
    if let Some(actor) = &r.actor {
        let mut fields = vec![(
            "kind".to_string(),
            YamlValue::Str(actor.kind.as_str().to_string()),
        )];
        for (key, value) in [
            ("task_id", &actor.task_id),
            ("conversation_id", &actor.conversation_id),
            ("session_id", &actor.session_id),
        ] {
            if let Some(v) = value {
                fields.push((key.to_string(), YamlValue::Str(v.clone())));
            }
        }
        entries.push(("actor".to_string(), YamlValue::Map(fields)));
    }
    // A file that isn't UTF-8 or doesn't parse is `yaml.unsupported_edit` (as `edit_yaml` gave
    // it), never the store's transient `store.io` for text it can't decode. Checked again on the
    // text the edit reads, below.
    read_redirects(store).await?;
    let edits = [YamlEdit::AppendMappingToList {
        path: vec!["redirects".to_string()],
        entries,
    }];
    store
        .edit_text(
            &redirects_path(),
            &|text: &str| {
                // A file that doesn't parse is never edited (the edit would keep what's wrong).
                let before = parse_redirects(text).map_err(unreadable)?.len();
                let after = lil_schema::yaml_edit::apply(text, &edits)
                    .map_err(|e| StoreError::YamlUnsupported(e.to_string()))?;
                match parse_redirects(&after) {
                    Ok(read) if read.len() == before + 1 => Ok(after),
                    Ok(_) => Err(StoreError::YamlUnsupported(format!(
                        "The appended entry doesn't read back as one redirect: {REDIRECTS_YAML}"
                    ))),
                    Err(why) => Err(StoreError::Invalid(format!(
                        "This redirect can't be written: the redirects file would no longer \
                         read: {REDIRECTS_YAML}\n{why}"
                    ))),
                }
            },
            Writer::Other,
        )
        .await
}
