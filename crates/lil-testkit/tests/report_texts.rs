//! What Diagnostics keeps of a report's message (spec Appendix M "App reports"; QA-101).
//!
//! The store cuts every path out of a message, each line on its own: from the path's root, or,
//! for a path with no root, from the last clear break before it (the line's start, a tab, `: `
//! or `"`), to the end of the line. So a message says its words first, its reason next, and a
//! path last, after `: `. A message that holds a path anywhere else loses what it says.
//!
//! [`every_reports_words_and_reason_outlive_the_cut`] reads each `report(…)` call in the
//! production source ([`DIRS`]) and builds its message as it would be written: a
//! reason ([`is_reason`]) becomes an error that names a path of its own, last; a `const` its
//! value; an expression of [`PLAIN`] a word; **anything else a workspace path**. After the cut,
//! every word the source spells and every reason must still be there, in order. So a new site is
//! covered with no list to add it to: one that puts a name with no separator (a count, an id)
//! into its words adds that expression to [`PLAIN`], and one that puts a path there can't pass.
//!
//! What it can't see: the text of a message built elsewhere and passed in as a variable. Those
//! sites are counted per file ([`PASSED_ON`]), so a new one is looked at.
//!
//! [`no_log_line_holds_a_whole_value`] holds the log lines to the rule the shareable bundle
//! needs (Appendix M "Bundles and the redaction preview"; QA-084): a project's, asset's or
//! collection's name is numbered by the key it stands under, so a line that writes a whole
//! value in one string (a call's JSON, an error's data, a list of warnings, a struct's debug
//! form) hides the names in it.

use std::collections::BTreeMap;

use lil_platform::path_text::{Profile, without_paths};
use lil_testkit::diagnostics_allow::production_sources;

const DIRS: &[&str] = &[
    "crates/lil-core/src",
    "crates/lil-qt/src",
    "crates/lil-mcp/src",
];

/// Expressions in messages that never hold a path (a log's file name, an app's or a tool's name,
/// an id, a cap): a file, and what stands in its messages. A count is known by its shape
/// ([`is_count`]).
const PLAIN: &[(&str, &[&str])] = &[
    ("crates/lil-core/src/diagnostics/bundle.rs", &["file"]),
    (
        "crates/lil-core/src/engines/comfyui/model_unread.rs",
        &["words"],
    ),
    ("crates/lil-core/src/inbox/entry.rs", &["id"]),
    (
        "crates/lil-core/src/interchange/handlers.rs",
        &["name", "reg.app"],
    ),
    (
        "crates/lil-core/src/interchange/thumbs/service.rs",
        &["i.renderer.id()"],
    ),
    ("crates/lil-core/src/jobs/runner.rs", &["row.kind"]),
    (
        "crates/lil-core/src/meter/caps.rs",
        &["cap", "level", "named"],
    ),
    (
        "crates/lil-core/src/meter/mod.rs",
        &["what", "when", PROVIDER],
    ),
    ("crates/lil-core/src/projects/staleness.rs", &["version"]),
    ("crates/lil-core/src/server/suite_settings.rs", &["section"]),
    ("crates/lil-core/src/tools/dispatcher.rs", &["d.name"]),
    ("crates/lil-core/src/tools/record_stage.rs", &["d.name"]),
    ("crates/lil-qt/src/state_file.rs", &["title"]),
];
const PROVIDER: &str =
    "row.record.get(\"provider\").and_then(Value::as_str).unwrap_or(\"a provider\")";

/// The sites whose message is a variable: a file, and how many it has.
const PASSED_ON: &[(&str, usize)] = &[
    ("crates/lil-core/src/diagnostics/checks.rs", 1),
    ("crates/lil-core/src/diagnostics/detectors/mod.rs", 1),
    ("crates/lil-core/src/diagnostics/fixes.rs", 2),
    ("crates/lil-core/src/diagnostics/mod.rs", 1),
    ("crates/lil-core/src/events/report.rs", 3),
    ("crates/lil-core/src/rpc/app_reports.rs", 1),
    ("crates/lil-core/src/tools/integrity_tools.rs", 1),
    ("crates/lil-core/src/tools/pick_log.rs", 1),
    ("crates/lil-core/src/watch/mod.rs", 1),
    ("crates/lil-qt/src/diagnostics.rs", 2),
];

/// The sources whose log lines a bundle holds.
const LOGGED: &[&str] = &[
    "crates/lil-core/src",
    "crates/lil-qt/src",
    "crates/lil-mcp/src",
    "crates/lil-cli/src",
    "crates/lil-client/src",
    "crates/lil-notes/src",
    "crates/lil-platform/src",
];

/// The debug forms (`?value`) log lines write, by file: each a number, a time or a word of a
/// fixed set, an id, a name ComfyUI gave a file, or workspace paths, which the path rule cuts.
/// None has a field for the name of a project, an asset or a collection. An error's kind
/// (`e.kind()`) and a time that passed (`start.elapsed()`) need no entry.
const DEBUGGED: &[(&str, &[&str])] = &[
    ("crates/lil-core/src/backup/records.rs", &["e.line"]),
    ("crates/lil-core/src/backup/restic.rs", &["streamed.code"]),
    (
        "crates/lil-core/src/backup/run.rs",
        &["end", "r.outcome", "r.failed_step", "step.step"],
    ),
    ("crates/lil-core/src/docs/holds.rs", &["e"]),
    (
        "crates/lil-core/src/engines/comfyui/handler/ingest.rs",
        &["file.filename", "file.subfolder"],
    ),
    (
        "crates/lil-core/src/engines/comfyui/supervisor.rs",
        &["found"],
    ),
    ("crates/lil-core/src/inbox/mod.rs", &["trashed"]),
    ("crates/lil-core/src/interchange/notify.rs", &["outcome"]),
    (
        "crates/lil-core/src/interchange/thumbs/service.rs",
        &["self.deadline"],
    ),
    (
        "crates/lil-core/src/jobs/runner.rs",
        &[
            "after.substatus",
            "row.external_id",
            "existing.first().map(|e| &e.job_id)",
            "outcome",
            "to",
        ],
    ),
    ("crates/lil-core/src/lifecycle.rs", &["step.phase()"]),
    ("crates/lil-core/src/meter/caps.rs", &["outside", "spent"]),
    ("crates/lil-core/src/resources/mod.rs", &["purged"]),
    ("crates/lil-core/src/rpc.rs", &["timeout"]),
    ("crates/lil-core/src/server/notices.rs", &["outcome"]),
    ("crates/lil-core/src/server/shutdown.rs", &["report.steps"]),
    ("crates/lil-core/src/store/order.rs", &["unlisted"]),
    ("crates/lil-core/src/store/suite_toml.rs", &["moved_from"]),
    ("crates/lil-core/src/store/versions.rs", &["stays"]),
    ("crates/lil-core/src/store/write.rs", &["unlisted"]),
    (
        "crates/lil-core/src/tools/doctor_tools/legacy.rs",
        &["renamed"],
    ),
    ("crates/lil-core/src/watch/mod.rs", &["code"]),
    (
        "crates/lil-core/src/workspace.rs",
        &["recovered", "put_back", "warnings", "access"],
    ),
    (
        "crates/lil-qt/src/qt/confirm_input.rs",
        &["kind", "msg.origin", "msg.device"],
    ),
];

/// What a whole value is called where a log line writes it, but for the end `_json`: any of
/// these but a part of it that is asked for (`warnings.len()`, `data["project"]`).
const WHOLE: &[&str] = &[
    "args",
    "arguments",
    "body",
    "data",
    "json",
    "output",
    "params",
    "pending",
    "request",
    "response",
    "result",
    "structured",
    "warnings",
];

/// A reason as the core's errors spell one: its words, then a path that may follow them.
const REASON: &str = "Access is denied (os error 5)";
const REASONS_PATH: &str = r"C:\Users\Fake\Sample Name\One, Two.png";
/// A path with no root and spaces, as a workspace path of a project or an asset file is.
const PATH: &str = "projects/sample/One, Two and Three.png";

#[test]
fn every_reports_words_and_reason_outlive_the_cut() {
    let sources: Vec<(String, String)> = DIRS.iter().flat_map(|d| production_sources(d)).collect();
    let mut named = sources.clone();
    named.extend(production_sources("crates/lil-platform/src"));
    let consts = consts(&named);
    let mut lost = Vec::new();
    let mut passed_on: BTreeMap<&str, usize> = BTreeMap::new();
    let mut read = 0;
    for (file, code) in &sources {
        let plain = PLAIN
            .iter()
            .find(|(f, _)| f == file)
            .map_or(&[][..], |(_, list)| *list);
        for (at, args) in calls(code) {
            // `(code, …, message, data)`; other things named `report` take fewer.
            if args.len() < 4 {
                continue;
            }
            let Some(message) = Message::of(&args[args.len() - 2], plain, &consts) else {
                *passed_on.entry(file).or_default() += 1;
                continue;
            };
            read += 1;
            let kept = cut(&message.text);
            if let Some(word) = message.first_lost(&kept) {
                let line = code[..at].matches('\n').count() + 1;
                lost.push(format!("{file}:{line}: `{word}` is lost\n    {kept}"));
            }
        }
    }
    assert!(read > 100, "the reports are read ({read})");
    assert!(
        lost.is_empty(),
        "Diagnostics keeps these messages without some of their words or their reason. Say the \
         words first, the reason next and the path last, after `: ` (or, when it never holds a \
         path, name the expression in PLAIN):\n{}",
        lost.join("\n")
    );
    let listed: BTreeMap<&str, usize> = PASSED_ON.iter().copied().collect();
    assert_eq!(
        passed_on, listed,
        "a report whose message is a variable: check the text where it is built, then count it \
         in PASSED_ON"
    );
}

/// The rule the test holds the source to, on the shapes it must tell apart.
#[test]
fn the_shapes_read_as_they_are_kept() {
    let consts = BTreeMap::from([("NAME".to_string(), "suite.toml".to_string())]);
    let lost = |source: &str| {
        let (_, args) = calls(source).remove(0);
        let m = Message::of(&args[args.len() - 2], &["n.len()"], &consts).expect("a message");
        m.first_lost(&cut(&m.text)).map(str::to_string)
    };
    let site = |message: &str| format!("sink.report(&CODE, OP, {message}, json!({{}}));");
    for kept in [
        r#""Nothing here names a path.""#,
        r#"&format!("It can't be read ({e}): {rel}")"#,
        r#"&format!("It can't be read: {}", e.message)"#,
        r#"&format!("{NAME} has {} lines", n.len())"#,
        "&format!(\n// A comment, with \"quotes\".\n\"Not \\\n   listed:\\n{}\", a.map(|(d, why)| format!(\"{why}: {d}\")))",
    ] {
        assert_eq!(lost(&site(kept)), None, "{kept}");
    }
    for cut in [
        r#"&format!("The file {rel} can't be read")"#,
        r#"&format!("It can't be read: {rel}: {e}")"#,
        r#"&format!("It can't be read ({e}), so it is left out")"#,
        r#"&format!("{} of {rel} left", n.len())"#,
    ] {
        assert!(lost(&site(cut)).is_some(), "{cut}");
    }
}

#[test] // spec: QA-084
fn no_log_line_holds_a_whole_value() {
    let mut whole = Vec::new();
    let mut read = 0;
    for (file, code) in LOGGED.iter().flat_map(|d| production_sources(d)) {
        let debugged = DEBUGGED
            .iter()
            .find(|(f, _)| *f == file)
            .map_or(&[][..], |(_, list)| *list);
        for (at, args) in log_lines(&code) {
            read += 1;
            for value in written(&args) {
                if holds_whole(&value, file.starts_with("crates/lil-qt/"), debugged) {
                    let line = code[..at].matches('\n').count() + 1;
                    whole.push(format!("{file}:{line}: {value}"));
                }
            }
        }
    }
    assert!(read > 500, "the log lines are read ({read})");
    assert!(
        whole.is_empty(),
        "These log lines write a whole value in one string, where the shareable bundle can't \
         number the names in it. Log its ids or its count, and a name under `project`, \
         `asset_id` or `collection` (or, when a debug form can hold no name, list it in \
         DEBUGGED):\n{}",
        whole.join("\n")
    );
}

/// The rule for log lines, on the shapes it must tell apart.
#[test] // spec: QA-084
fn the_whole_values_are_told_from_their_parts() {
    let whole = |source: &str| {
        let (_, args) = log_lines(source).remove(0);
        written(&args)
            .iter()
            .any(|v| holds_whole(v, true, &["step.phase()"]))
    };
    for bad in [
        r#"tracing::warn!(error = %error_json, "failed");"#,
        r#"tracing::warn!(pending = %pending_json.to_string(), "asked");"#,
        r#"tracing::warn!(error = %error, "failed");"#,
        r#"tracing::warn!(warnings = ?recorded.warnings, "recorded");"#,
        r#"tracing::warn!(%data, "{message}");"#,
        r#"tracing::warn!(?error, "failed");"#,
        r#"tracing::warn!("failed: {error:?}");"#,
        r#"tracing::warn!("failed: {}", args.result);"#,
        r#"tracing::warn!("failed: {data}");"#,
        r#"tracing::warn!("failed: {:?}", outcome);"#,
        r#"tracing::warn!("{} failed: {:#?}", tool, outcome);"#,
        r#"tracing::warn!("failed: {0:?}", outcome);"#,
        r#"tracing::warn!(said = %format!("{outcome:?}"), "failed");"#,
        r#"tracing::warn!(said = format!("{:?}", result), "failed");"#,
        r#"tracing::warn!(error = %serde_json::to_string(&e).unwrap(), "failed");"#,
        r#"tracing::warn!(answer = tracing::field::debug(&outcome), "failed");"#,
        r#"tracing::warn!(error = %e.data.clone().unwrap_or_default(), "failed");"#,
    ] {
        assert!(whole(bad), "{bad}");
    }
    for good in [
        r#"tracing::warn!(code = %error.code, trace_id, "failed");"#,
        r#"tracing::warn!(warnings = recorded.warnings.len(), "recorded");"#,
        r#"tracing::warn!(kind = ?e.kind(), error = %e, "failed");"#,
        r#"tracing::warn!(took = ?start.elapsed(), phase = ?step.phase(), "failed");"#,
        r#"tracing::warn!("{} failed after {:?}: {}", tool, start.elapsed(), e);"#,
        r#"tracing::warn!(folder = %format!("{rel}/x"), "failed");"#,
        r#"tracing::warn!(project = data["project"].as_str(), "{message}: {}", e.message);"#,
    ] {
        assert!(!whole(good), "{good}");
    }
}

/// Every `tracing::<level>!(…)` of `code`: where, and its arguments.
fn log_lines(code: &str) -> Vec<(usize, Vec<String>)> {
    let mut out = Vec::new();
    for (at, name) in code.match_indices("tracing::") {
        let after = &code[at + name.len()..];
        let line = code[..at].rsplit('\n').next().unwrap_or_default();
        let level = ["trace!(", "debug!(", "info!(", "warn!(", "error!("]
            .into_iter()
            .find(|l| after.starts_with(l));
        if let Some(level) = level.filter(|_| !line.trim_start().starts_with("//")) {
            out.push((at, arguments(&after[level.len()..]).0));
        }
    }
    out
}

/// The values a log line writes, each with its sigil: a field's (`name = %value`, `?value`), a
/// placeholder's in its message, and one its message is given (`{:?}` or `{0:?}` a `?`).
fn written(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    // Which of the values after the message, by their order, a placeholder writes with `?`.
    let mut debugs: Option<Vec<usize>> = None;
    let mut given = 0..;
    for arg in args.iter().map(|a| a.trim()) {
        if arg.starts_with('"') {
            let (text, _) = literal(arg);
            let mut next = 0..;
            let debugs = debugs.insert(Vec::new());
            for part in text.replace("{{", "").split('{').skip(1) {
                let inside = part.split('}').next().unwrap_or(part);
                let (name, format) = inside.split_once(':').unwrap_or((inside, ""));
                let debug = format.contains('?');
                let place = if name.is_empty() {
                    next.next()
                } else {
                    name.parse().ok()
                };
                match place {
                    Some(place) if debug => debugs.push(place),
                    Some(_) => {}
                    None => out.push(format!("{}{name}", if debug { '?' } else { '%' })),
                }
            }
            continue;
        }
        let field = arg.split_once(" = ").filter(|(name, _)| {
            name.chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '.')
        });
        let value = field.map_or(arg, |(_, value)| value.trim());
        let place = debugs
            .as_ref()
            .and_then(|d| given.next().map(|g| d.contains(&g)));
        let sigil = if place == Some(true) { "?" } else { "" };
        out.push(format!("{sigil}{value}"));
    }
    out
}

/// Whether `value` writes a whole value: a debug form `debugged` doesn't list (an error's kind
/// and a time that passed need no entry), a debug form or JSON made in the line itself, or one
/// of [`WHOLE`]. In the app (`app`) an `error` is the core's JSON too.
fn holds_whole(value: &str, app: bool, debugged: &[&str]) -> bool {
    if let Some(expr) = value.strip_prefix('?') {
        let plain = expr.ends_with(".kind()") || expr.ends_with(".elapsed()");
        return !plain && !debugged.contains(&expr);
    }
    let made = value.contains("format!(") && (value.contains(":?}") || value.contains(":#?}"));
    if made || value.contains("serde_json::to_string") || value.contains("field::debug") {
        return true;
    }
    let mut expr = value.trim_start_matches(['%', '&']);
    // What only turns the same value into text or a copy.
    while let Some(of) = [".to_string()", ".clone()", ".unwrap_or_default()"]
        .iter()
        .find_map(|end| expr.strip_suffix(end))
    {
        expr = of;
    }
    let last = expr.rsplit('.').next().unwrap_or(expr);
    last.ends_with("_json") || WHOLE.contains(&last) || (app && last == "error")
}

/// `text` as the store keeps it: each line through the one path rule.
fn cut(text: &str) -> String {
    let none = Profile::default();
    text.lines()
        .map(|l| without_paths(l, &none))
        .collect::<Vec<_>>()
        .join("\n")
}

/// A message as it would be written, and the pieces of it that must be kept.
#[derive(Default)]
struct Message {
    text: String,
    keep: Vec<String>,
}

impl Message {
    /// The message of the argument `arg`; `None` when it is a variable.
    fn of(arg: &str, plain: &[&str], consts: &BTreeMap<String, String>) -> Option<Message> {
        let quote = arg.find('"')?;
        let mut out = Message::default();
        if !arg.contains("format!") {
            out.words(&literal(&arg[quote..]).0);
            return Some(out);
        }
        out.format(arg, plain, consts);
        Some(out)
    }

    /// Adds what the first `format!(…)` in `source` writes.
    fn format(&mut self, source: &str, plain: &[&str], consts: &BTreeMap<String, String>) {
        let open = source.find("format!(").expect("a format!") + "format!(".len();
        let args = arguments(&source[open..]).0;
        let (text, _) = literal(&args[0]);
        let mut given = args[1..].iter();
        let mut rest = text.as_str();
        while let Some(i) = rest.find(['{', '}']) {
            self.words(&rest[..i]);
            if rest[i..].starts_with("{{") || rest[i..].starts_with("}}") {
                self.words(&rest[i..=i]);
                rest = &rest[i + 2..];
                continue;
            }
            let end = i + rest[i..].find('}').expect("a closed placeholder");
            let name = rest[i + 1..end].split(':').next().unwrap_or_default();
            let expr = if name.is_empty() {
                given.next().expect("an argument for `{}`").as_str()
            } else {
                name
            };
            self.value(expr.trim(), plain, consts);
            rest = &rest[end + 1..];
        }
        self.words(rest);
    }

    fn value(&mut self, expr: &str, plain: &[&str], consts: &BTreeMap<String, String>) {
        if expr.contains("format!(") {
            self.format(expr, plain, consts);
        } else if let Some(value) = consts.get(expr) {
            // A name is a word of the message; a path is a path.
            if value.contains('/') {
                self.text += value;
            } else {
                self.words(value);
            }
        } else if plain.contains(&expr) || is_count(expr) {
            self.words("sample");
        } else if is_reason(expr) {
            self.words(REASON);
            self.text += ": ";
            self.text += REASONS_PATH;
        } else {
            self.text += PATH;
        }
    }

    fn words(&mut self, text: &str) {
        self.text += text;
        self.keep
            .extend(text.split_whitespace().map(str::to_string));
    }

    /// The first piece `kept` doesn't hold, in order. Punctuation right after a path goes with it.
    fn first_lost(&self, kept: &str) -> Option<&str> {
        let mut rest = kept;
        for word in &self.keep {
            let word = word.trim_matches(|c: char| !c.is_alphanumeric());
            match rest.find(word) {
                Some(i) => rest = &rest[i + word.len()..],
                None => return Some(word),
            }
        }
        None
    }
}

/// Whether `expr` is an error or a reason, by the names the code gives them.
fn is_reason(expr: &str) -> bool {
    let last = expr.rsplit('.').next().unwrap_or(expr);
    ["e", "error", "why", "message", "problem", "dropped"].contains(&last)
}

/// Whether `expr` is a number, or the noun or verb that goes with one.
fn is_count(expr: &str) -> bool {
    [".len()", ".as_secs()"]
        .iter()
        .any(|end| expr.ends_with(end))
        || ["counted(", "is_are("]
            .iter()
            .any(|f| expr.rsplit("::").any(|p| p.starts_with(f)))
}

/// Every `const NAME: &str = "…";` of the sources.
fn consts(sources: &[(String, String)]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (_, code) in sources {
        for (i, _) in code.match_indices("const ") {
            if let Some((name, value)) = code[i + 6..].split_once(": &str = \"")
                && name.bytes().all(|b| b.is_ascii_uppercase() || b == b'_')
            {
                let value = value.split('"').next().unwrap_or_default();
                out.insert(name.to_string(), value.to_string());
            }
        }
    }
    out
}

/// Every call `….report…(…)` or `…::report…(…)` of `code`: where, and its arguments.
fn calls(code: &str) -> Vec<(usize, Vec<String>)> {
    let mut out = Vec::new();
    for (at, name) in code.match_indices("report") {
        let before = &code[..at];
        let after = &code[at + name.len()..];
        let ident = after
            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
            .unwrap_or(after.len());
        let line = before.rsplit('\n').next().unwrap_or_default();
        if (before.ends_with('.') || before.ends_with("::"))
            && after[ident..].starts_with('(')
            && !line.trim_start().starts_with("//")
        {
            out.push((at, arguments(&after[ident + 1..]).0));
        }
    }
    out
}

/// The arguments from just after a `(` to the `)` that closes it, comments left out, and how
/// long they are.
fn arguments(source: &str) -> (Vec<String>, usize) {
    let mut args = vec![String::new()];
    let mut depth = 0;
    let mut i = 0;
    while let Some(c) = source[i..].chars().next() {
        let mut width = c.len_utf8();
        match c {
            '"' => width = literal(&source[i..]).1,
            '/' if source[i..].starts_with("//") => {
                i += source[i..].find('\n').unwrap_or(source.len() - i);
                continue;
            }
            '\'' if source[i + 1..].chars().nth(1) == Some('\'') => {
                width += source[i + 1..]
                    .chars()
                    .take(2)
                    .map(char::len_utf8)
                    .sum::<usize>();
            }
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' if depth == 0 => break,
            ')' | ']' | '}' => depth -= 1,
            ',' if depth == 0 => {
                args.push(String::new());
                i += width;
                continue;
            }
            _ => {}
        }
        args.last_mut()
            .expect("one at least")
            .push_str(&source[i..i + width]);
        i += width;
    }
    args.retain(|a| !a.trim().is_empty());
    (args, i)
}

/// The text of the string literal in `source`, from its first `"`, and its length up to and with
/// the closing quote.
fn literal(source: &str) -> (String, usize) {
    let open = source.find('"').expect("a string literal");
    let mut text = String::new();
    let mut chars = source[open + 1..].char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match c {
            '"' => return (text, open + 1 + i + 1),
            '\\' => match chars.next() {
                Some((_, 'n')) => text.push('\n'),
                Some((_, '\n' | '\r')) => {
                    while chars.next_if(|(_, c)| c.is_whitespace()).is_some() {}
                }
                Some((_, c)) => text.push(c),
                None => break,
            },
            c => text.push(c),
        }
    }
    panic!("a string literal that doesn't end: {source}");
}
