//! `registry/redirects.yaml` read as data, and the walk along it (ARCH-125; Appendix H
//! "`registry/redirects.yaml`"): pure functions, no I/O, shared by `projects::Resolver`, which
//! judges a name live on disk, and the index's derived `stale` flag (CORE-048), which judges it
//! live by its asset row.
//!
//! - [`parse_redirects`] reads the file's text strictly (`projects::redirects` has the rules);
//! - [`newest_by_from`] picks, for each `from`, the entry a resolution follows: the greatest
//!   `moved_utc` ([`instant`]), on a tie the later entry in the file, a time that doesn't parse
//!   sorting before any that does;
//! - [`walk`] follows those entries from a name until a live name, a dead end, a name seen
//!   twice, or a 65th redirect ([`MAX_HOPS`]).

use std::collections::HashMap;

use lil_schema::workspace_yaml::read_yaml_mapping;
use lil_schema::{Actor, ActorKind, is_asset_id, is_slug};
use serde_json::{Map, Value};

use crate::store::trash::parse_rfc3339;

/// The most redirects one resolution follows (Appendix H).
pub const MAX_HOPS: usize = 64;

/// `(project, asset_id)`.
pub type Name = (String, String);

/// The redirects file, workspace-relative.
pub const REDIRECTS_YAML: &str = "registry/redirects.yaml";

/// One entry of `registry/redirects.yaml`. `from` and `to` are `(project, asset_id)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redirect {
    pub from: (String, String),
    pub to: (String, String),
    /// RFC 3339 UTC, as written.
    pub moved_utc: String,
    /// As a sign-off's `signed_off.by` (Appendix E): `user`, `assistant`, `claude-code`, `cli`,
    /// …
    pub by: String,
    pub actor: Option<Actor>,
}

/// `<project>/<asset_id>`.
pub fn name_of(name: &(String, String)) -> String {
    format!("{}/{}", name.0, name.1)
}

/// `text` as `(project, asset_id)` when it is `<project>/<asset_id>` with a valid slug and id.
pub fn parse_name(text: &str) -> Option<(String, String)> {
    let (project, asset_id) = text.split_once('/')?;
    (is_slug(project) && is_asset_id(asset_id)).then(|| (project.to_string(), asset_id.to_string()))
}

/// Parses the text of `registry/redirects.yaml` (the rules are `projects::redirects`' module
/// docs), entries in file order.
///
/// # Errors
/// Why the file can't be read as redirects, naming the entry (1-based) at fault.
pub fn parse_redirects(text: &str) -> Result<Vec<Redirect>, String> {
    let root = read_yaml_mapping(text, REDIRECTS_YAML)?;
    let list = match root.get("redirects") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(list)) => list,
        Some(_) => return Err("`redirects` is not a list".to_string()),
    };
    list.iter()
        .enumerate()
        .map(|(i, entry)| parse_entry(entry).map_err(|why| format!("entry {}: {why}", i + 1)))
        .collect()
}

fn parse_entry(entry: &Value) -> Result<Redirect, String> {
    let Value::Object(map) = entry else {
        return Err("not a mapping".to_string());
    };
    let text = |key: &str| -> Result<String, String> {
        match map.get(key) {
            Some(Value::String(s)) if !s.is_empty() => Ok(s.clone()),
            Some(_) => Err(format!("`{key}` is not a non-empty string")),
            None => Err(format!("`{key}` is missing")),
        }
    };
    let name = |key: &str| -> Result<(String, String), String> {
        let value = text(key)?;
        parse_name(&value).ok_or_else(|| {
            format!("`{key}` is {value:?}, not `<project>/<asset_id>` (lowercase, as on disk)")
        })
    };
    let actor = match map.get("actor") {
        None | Some(Value::Null) => None,
        Some(Value::Object(a)) => Some(parse_actor(a)?),
        Some(_) => return Err("`actor` is not a mapping".to_string()),
    };
    Ok(Redirect {
        from: name("from")?,
        to: name("to")?,
        moved_utc: moved_utc(map)?,
        by: text("by")?,
        actor,
    })
}

/// `moved_utc` as written: any scalar is kept as its text (a value that isn't an RFC 3339 UTC
/// time sorts before any that is, so it never refuses the file); a missing key or a list or
/// mapping is refused.
fn moved_utc(map: &Map<String, Value>) -> Result<String, String> {
    match map.get("moved_utc") {
        None => Err("`moved_utc` is missing".to_string()),
        Some(Value::String(s)) => Ok(s.clone()),
        Some(Value::Null) => Ok(String::new()),
        Some(v @ (Value::Number(_) | Value::Bool(_))) => Ok(v.to_string()),
        Some(_) => Err("`moved_utc` is a list or a mapping, not a time".to_string()),
    }
}

fn parse_actor(a: &Map<String, Value>) -> Result<Actor, String> {
    let Some(Value::String(kind)) = a.get("kind") else {
        return Err("`actor.kind` is not a string".to_string());
    };
    let id = |key: &str| -> Result<Option<String>, String> {
        match a.get(key) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.clone())),
            Some(_) => Err(format!("`actor.{key}` is not a string")),
        }
    };
    Ok(Actor {
        kind: ActorKind::from_wire(kind),
        task_id: id("task_id")?,
        conversation_id: id("conversation_id")?,
        session_id: id("session_id")?,
    })
}

/// An RFC 3339 UTC time (`YYYY-MM-DDTHH:MM:SS[.fraction]Z`) as `(seconds, nanoseconds)`, so a
/// fraction orders too; `None` when it doesn't parse, which sorts before any time.
pub fn instant(utc: &str) -> Option<(i64, u32)> {
    let secs = parse_rfc3339(utc)?;
    let nanos = match utc.split_once('.') {
        None => 0,
        Some((_, fraction)) => {
            let digits: String = fraction
                .trim_end_matches('Z')
                .chars()
                .chain(std::iter::repeat('0'))
                .take(9)
                .collect();
            digits.parse().ok()?
        }
    };
    Some((secs, nanos))
}

/// For each `from` of `entries` (`(from, moved_utc)` in file order), the position of the entry
/// a resolution follows: the greatest `moved_utc`; on a tie, the later entry; one whose time
/// doesn't parse never beats one that does.
pub fn newest_by_from<'a>(
    entries: impl IntoIterator<Item = (&'a Name, &'a str)>,
) -> HashMap<Name, usize> {
    let mut newest: HashMap<Name, (usize, Option<(i64, u32)>)> = HashMap::new();
    for (i, (from, utc)) in entries.into_iter().enumerate() {
        let key = instant(utc);
        let take = newest.get(from).is_none_or(|(_, best)| key >= *best);
        if take {
            newest.insert(from.clone(), (i, key));
        }
    }
    newest.into_iter().map(|(from, (i, _))| (from, i)).collect()
}

/// How a walk along the redirects ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Walk {
    /// At a live name; `chain` is every name visited, `end` last.
    Live(Vec<Name>),
    /// At a name that isn't live and has no redirect (the last of `chain`).
    DeadEnd(Vec<Name>),
    /// A name came again (the last of `chain` is the repeat).
    Cycle(Vec<Name>),
    /// A 65th redirect was needed.
    TooLong(Vec<Name>),
}

/// Follows the redirects from `start`: `live` says whether a name is live (the walk stops
/// there), `next` where the entry followed from a name leads ([`newest_by_from`]).
///
/// # Errors
/// The first error of `live` or `next`.
pub fn walk<E>(
    start: &Name,
    mut live: impl FnMut(&Name) -> Result<bool, E>,
    mut next: impl FnMut(&Name) -> Result<Option<Name>, E>,
) -> Result<Walk, E> {
    let mut chain = vec![start.clone()];
    loop {
        let at = chain.last().expect("a chain is never empty");
        if live(at)? {
            return Ok(Walk::Live(chain));
        }
        let Some(to) = next(at)? else {
            return Ok(Walk::DeadEnd(chain));
        };
        if chain.contains(&to) {
            chain.push(to);
            return Ok(Walk::Cycle(chain));
        }
        if chain.len() > MAX_HOPS {
            return Ok(Walk::TooLong(chain));
        }
        chain.push(to);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: ARCH-125
    fn entries_are_read_strictly() {
        let ok = "# c\nredirects:\n  - from: sketchbook/a\n    to: harbor/b\n    moved_utc: 2026-11-01T10:00:00Z\n    by: cli\n    actor: {kind: claude_code, session_id: s1}\n";
        let read = parse_redirects(ok).unwrap();
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].from, ("sketchbook".into(), "a".into()));
        assert_eq!(read[0].to, ("harbor".into(), "b".into()));
        assert_eq!(read[0].moved_utc, "2026-11-01T10:00:00Z");
        assert_eq!(read[0].actor.as_ref().unwrap().kind, ActorKind::ClaudeCode);
        // Any scalar `moved_utc` is kept as its text.
        let odd = "redirects:\n  - {from: s/a, to: s/b, moved_utc: 20261101, by: cli}\n  - {from: s/a, to: s/c, moved_utc: ~, by: cli}\n";
        let read = parse_redirects(odd).unwrap();
        assert_eq!(read[0].moved_utc, "20261101");
        assert_eq!(read[1].moved_utc, "");
        for empty in ["", "# only a comment\n", "redirects:\n", "redirects: []\n"] {
            assert_eq!(parse_redirects(empty).unwrap(), Vec::new(), "{empty:?}");
        }
        for bad in [
            "redirects: [\n",
            "- a\n",
            "redirects: x\n",
            "redirects:\n  - x\n",
            "redirects:\n  - {from: Sketchbook/a, to: s/b, moved_utc: t, by: cli}\n",
            "redirects:\n  - {from: s/a, to: s, moved_utc: t, by: cli}\n",
            "redirects:\n  - {from: s/a, to: s/b/c, moved_utc: t, by: cli}\n",
            "redirects:\n  - {from: s/a, to: s/b, by: cli}\n",
            "redirects:\n  - {from: s/a, to: s/b, moved_utc: [1], by: cli}\n",
            "redirects:\n  - {from: s/a, to: s/b, moved_utc: t, by: 1}\n",
            "redirects:\n  - {from: s/a, to: s/b, moved_utc: t, by: cli, actor: x}\n",
            "redirects:\n  - {from: s/a, to: s/b, moved_utc: t, by: cli, actor: {task_id: x}}\n",
        ] {
            assert!(parse_redirects(bad).is_err(), "{bad:?}");
        }
    }
}
