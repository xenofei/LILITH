//! Claude Code permission rules (AI-110, AI-114): `claude.rules`, and the words of its offer's
//! confirmation.

use std::path::Path;

use lil_protocol::lowering::mcp_name;
use lil_protocol::{EffectClass, ToolDescriptor};
use serde_json::Value;

use super::{DoctorCheck, FIXED, INFO, OK, PROBLEM, SKIPPED};
use crate::store::{Store, StoreError, Writer, WsPath};

/// The workspace's Claude Code project settings.
pub(super) const CLAUDE_SETTINGS: &str = crate::store::DOCTOR_EXEMPT_PATH;

/// Claude Code's two names for the plugin's `lil` server's tools: in your sessions, and in
/// Engine A (AI-110).
pub(super) const CLAUDE_TOOL_PREFIXES: [&str; 2] = ["mcp__plugin_worldwright_lil__", "mcp__lil__"];

/// `lil-mcp`'s own tool, which the core doesn't register (Appendix F).
const LIL_STATUS: &str = "lil_status";

/// The `allow` rules (for `read` and `write` tools and `lil_status`) and the `ask` rules (for
/// `destructive` and `exec` tools), each in both of Claude Code's names, sorted.
pub fn claude_rules(tools: &[ToolDescriptor]) -> (Vec<String>, Vec<String>) {
    let mut allow = Vec::new();
    let mut ask = Vec::new();
    let add = |list: &mut Vec<String>, tool: &str| {
        for prefix in CLAUDE_TOOL_PREFIXES {
            list.push(format!("{prefix}{tool}"));
        }
    };
    add(&mut allow, LIL_STATUS);
    for t in tools {
        let name = mcp_name(&t.name);
        if matches!(t.effect, EffectClass::Destructive | EffectClass::Exec) {
            add(&mut ask, &name);
        } else {
            add(&mut allow, &name);
        }
    }
    allow.sort();
    ask.sort();
    (allow, ask)
}

/// The rules `settings` already holds in its `permissions.allow`, `ask` and `deny` lists. Empty
/// text holds none. `None` when `settings` is not a JSON object, or its `permissions` or one of
/// those lists has another type (as [`with_rules`] reads it).
pub(super) fn placed_rules(settings: &str) -> Option<Vec<String>> {
    if settings.trim().is_empty() {
        return Some(Vec::new());
    }
    let root: Value = serde_json::from_str(settings).ok()?;
    let Some(permissions) = root.as_object()?.get("permissions") else {
        return Some(Vec::new());
    };
    let permissions = permissions.as_object()?;
    let mut placed = Vec::new();
    for list in ["allow", "ask", "deny"] {
        match permissions.get(list) {
            None => {}
            Some(Value::Array(rules)) => {
                placed.extend(rules.iter().filter_map(Value::as_str).map(str::to_string));
            }
            Some(_) => return None,
        }
    }
    Some(placed)
}

/// What the `claude_rules` offer's confirmation says it will add (QA-112): the tools Claude Code
/// may then use without asking (`allow`) and those it asks you about each time (`ask`), by the
/// suite's tool names, grouped in words by the part before their first dot ("asset (get, trash)"),
/// a tool without a dot by what it does, the default workspace as `workspace` words it ("the
/// default workspace \"Sketchbook\""), the settings file by its one native path in `folder`, and
/// that your own rules, the rest of the file and your user-level settings are kept. The two
/// lists and the folder are what [`DoctorChecks::claude_rules_missing`] gives.
pub fn claude_rules_will(
    label: &str,
    workspace: &str,
    folder: &Path,
    allow: &[String],
    ask: &[String],
) -> String {
    let words = |part: &str| part.replace(['_', '.'], " ");
    // The suite's tools whose names have no dot, by what they do.
    let alone_words = |name: &str| match name {
        LIL_STATUS => "the suite's status".to_string(),
        "open_in" => "opening things in another app".to_string(),
        other => format!("the {} tool", words(other)),
    };
    let list = |names: &[String]| {
        if names.is_empty() {
            return "no tools".to_string();
        }
        let mut groups: Vec<(String, Vec<String>)> = Vec::new();
        let mut alone = Vec::new();
        for name in names {
            let Some((group, rest)) = name.split_once('.') else {
                alone.push(alone_words(name));
                continue;
            };
            match groups.iter_mut().find(|(g, _)| g == group) {
                Some((_, items)) => items.push(words(rest)),
                None => groups.push((group.to_string(), vec![words(rest)])),
            }
        }
        let mut parts: Vec<String> = groups
            .into_iter()
            .map(|(group, items)| format!("{} ({})", words(&group), items.join(", ")))
            .collect();
        parts.extend(alone);
        let n = names.len();
        format!(
            "{n} {}: {}",
            if n == 1 { "tool" } else { "tools" },
            parts.join("; ")
        )
    };
    // One native path: the file's parts joined in the folder, not `/` after a `\\`.
    let settings = CLAUDE_SETTINGS
        .split('/')
        .fold(folder.to_path_buf(), |path, part| path.join(part));
    format!(
        "{label}. It adds permission rules for the suite's tools to the Claude Code settings of \
         {workspace}, in the file {}. Claude Code may use without asking {}. It asks you each \
         time before using {}. Each rule is added under both names Claude Code gives the suite's \
         tools. Your own rules and everything else in the file are kept, and your user-level \
         Claude Code settings are not touched. Nothing changes unless you approve.",
        settings.display(),
        list(allow),
        list(ask)
    )
}

/// `settings` with every rule of `allow` and `ask` that none of its `permissions.allow`, `ask`
/// or `deny` lists holds appended to its list, everything else kept, and how many were missing
/// from each list. Empty text is an empty object. `None` when `settings` is not a JSON object,
/// or its `permissions` or one of those lists has another type.
fn with_rules(settings: &str, allow: &[String], ask: &[String]) -> Option<(String, usize, usize)> {
    let mut root: Value = if settings.trim().is_empty() {
        Value::Object(serde_json::Map::new())
    } else {
        serde_json::from_str(settings).ok()?
    };
    let permissions = root
        .as_object_mut()?
        .entry("permissions")
        .or_insert_with(|| Value::Object(serde_json::Map::new()))
        .as_object_mut()?;
    let mut placed: Vec<String> = Vec::new();
    for list in ["allow", "ask", "deny"] {
        match permissions.get(list) {
            None => {}
            Some(Value::Array(rules)) => {
                placed.extend(rules.iter().filter_map(Value::as_str).map(str::to_string));
            }
            Some(_) => return None,
        }
    }
    let mut counts = [0usize; 2];
    for (count, (list, wanted)) in counts.iter_mut().zip([("allow", allow), ("ask", ask)]) {
        let missing: Vec<Value> = wanted
            .iter()
            .filter(|r| !placed.contains(r))
            .map(|r| Value::from(r.as_str()))
            .collect();
        *count = missing.len();
        if missing.is_empty() {
            continue;
        }
        permissions
            .entry(list)
            .or_insert_with(|| Value::Array(Vec::new()))
            .as_array_mut()?
            .extend(missing);
    }
    let mut text = serde_json::to_string_pretty(&root).ok()?;
    text.push('\n');
    Some((text, counts[0], counts[1]))
}

/// `claude.rules`: reports the missing rules, and adds them when `write` (the offer).
pub(super) async fn claude_rules_check(
    store: &Store,
    tools: &[ToolDescriptor],
    write: bool,
) -> DoctorCheck {
    const ID: &str = "claude.rules";
    let rel = WsPath::parse(CLAUDE_SETTINGS).expect("the doctor's file names are valid");
    let text = match store.read(&rel).await {
        Ok(Some(bytes)) => match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(_) => {
                return DoctorCheck::new(
                    ID,
                    PROBLEM,
                    format!(
                        "the Claude Code settings file is not UTF-8 text — save it as UTF-8, \
                         then run lil doctor: {CLAUDE_SETTINGS}"
                    ),
                );
            }
        },
        Ok(None) => String::new(),
        Err(e) => {
            return DoctorCheck::new(
                ID,
                SKIPPED,
                format!("the Claude Code settings file can't be read; skipped: {e}"),
            );
        }
    };
    let (allow, ask) = claude_rules(tools);
    let Some((_, missing_allow, missing_ask)) = with_rules(&text, &allow, &ask) else {
        return DoctorCheck::new(
            ID,
            PROBLEM,
            format!(
                "the Claude Code settings file is not a JSON object with permissions lists, so \
                 its rules for the suite's tools can't be checked — fix the file, then run lil \
                 doctor again: {CLAUDE_SETTINGS}"
            ),
        );
    };
    if missing_allow + missing_ask == 0 {
        return DoctorCheck::new(
            ID,
            OK,
            format!("{CLAUDE_SETTINGS} has the Claude Code rules for the suite's tools"),
        );
    }
    let counted = format!(
        "{missing_allow} allow rule(s) for the suite's reading and writing tools and \
         {missing_ask} ask rule(s) for its destructive and exec tools"
    );
    if !write {
        return DoctorCheck::new(
            ID,
            INFO,
            format!(
                "the Claude Code settings file lacks {counted}; lil doctor in a terminal adds \
                 them after you answer y: {CLAUDE_SETTINGS}"
            ),
        );
    }
    let edit = move |current: &str| -> Result<String, StoreError> {
        with_rules(current, &allow, &ask)
            .map(|(text, _, _)| text)
            .ok_or_else(|| StoreError::Io {
                path: CLAUDE_SETTINGS.to_string(),
                why: "it is not a JSON object with permissions lists".to_string(),
            })
    };
    // AI-114's file: the one path the doctor writes as you (CORE-040; P4b-R29).
    match store.edit_text(&rel, &edit, Writer::Doctor).await {
        Ok(_) => DoctorCheck::new(ID, FIXED, format!("added to {CLAUDE_SETTINGS}: {counted}")),
        Err(e) => DoctorCheck::new(
            ID,
            PROBLEM,
            format!("the Claude Code settings file can't be written — run lil doctor again: {e}"),
        ),
    }
}
