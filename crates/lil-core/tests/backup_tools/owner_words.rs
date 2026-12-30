//! The words 6c's core gives the owner, read from its sources and held to the spec's: error
//! messages, events, job kinds and phases, and the backup tool's lines.

use super::*;

/// The repository's root, for the files this test reads: the core's sources and the spec.
fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

/// A file of the repository, as text.
#[allow(clippy::disallowed_methods)] // the repository's own sources and spec, read only
fn repo_text(relative: &str) -> String {
    std::fs::read_to_string(repo_root().join(relative)).unwrap()
}

/// Appendix L of the design spec: from its heading to the next appendix's.
pub(super) fn appendix_l() -> String {
    let spec = repo_text("docs/superpowers/specs/2026-10-12-lilith-design.md");
    let start = spec
        .find("## Appendix L")
        .expect("the spec has an Appendix L");
    let rest = &spec[start..];
    let end = rest[3..]
        .find("\n## Appendix ")
        .map_or(rest.len(), |e| e + 3);
    rest[..end].to_string()
}

/// A function that builds a 6c error's message, and where its words come from: for each code it
/// gives, the functions and constants (in `files`) whose literals are that code's messages.
struct Builder {
    name: &'static str,
    files: &'static [&'static str],
    messages: &'static [(&'static str, &'static [&'static str])],
}

/// Every builder of a 6c error message that the job error sites and refusals call: each one's
/// literals are checked against its code's Appendix D row
/// ([`every_6c_message_builder_has_appendix_ds_words`]).
const MESSAGE_BUILDERS: &[Builder] = &[
    Builder {
        name: "missing_message",
        files: &["crates/lil-core/src/backup/run.rs"],
        messages: &[("backup.destination_missing", &["missing_message"])],
    },
    Builder {
        name: "backups_missing_message",
        files: &["crates/lil-core/src/backup/run.rs"],
        messages: &[("backup.destination_missing", &["backups_missing_message"])],
    },
    Builder {
        name: "wrong_password_message",
        files: &["crates/lil-core/src/backup/run.rs"],
        messages: &[("backup.wrong_password", &["wrong_password_message"])],
    },
    Builder {
        name: "busy",
        files: &[
            "crates/lil-core/src/backup/mod.rs",
            "crates/lil-core/src/backup/run.rs",
        ],
        messages: &[("backup.busy", &["busy_message"])],
    },
    Builder {
        name: "cancelled_error",
        files: &["crates/lil-core/src/jobs/runner.rs"],
        messages: &[("job.cancelled", &["cancelled_error"])],
    },
    Builder {
        name: "folder_refused",
        files: &[
            "crates/lil-core/src/backup/restore.rs",
            "crates/lil-core/src/tools/backup_tools/restore.rs",
        ],
        messages: &[
            ("backup.synced_folder", &["synced_message"]),
            ("store.disk_full", &["no_room_message"]),
            ("params.invalid", &["message"]),
        ],
    },
    Builder {
        name: "state_error",
        files: &["crates/lil-core/src/tools/backup_tools.rs"],
        messages: &[("state.unavailable", &["state_error"])],
    },
    // Its message is its caller's (a run's), checked where that is built: it has no words.
    Builder {
        name: "spec_of",
        files: &["crates/lil-core/src/tools/backup_tools.rs"],
        messages: &[],
    },
];

/// Each message builder's words are its code's: every literal of the functions and constants
/// that give a code's messages is a message Appendix D's row for that code quotes, placeholders
/// aside, wherever the row quotes any; one the row leaves to Appendix L (its words "in Appendix
/// L", "are Appendix L's") is quoted there. A builder with no words has no literal, so none is
/// left unchecked; every builder is defined where the table says.
#[test] // spec: OPS-087, OPS-103
fn every_6c_message_builder_has_appendix_ds_words() {
    let spec_l = appendix_l();
    let mut compared = 0;
    for b in MESSAGE_BUILDERS {
        let mut files: Vec<(String, String)> = b
            .files
            .iter()
            .map(|f| (f.to_string(), repo_text(f).replace("\r\n", "\n")))
            .collect();
        files.push((
            "crates/lil-core/src/tools/backup_tools.rs".into(),
            repo_text("crates/lil-core/src/tools/backup_tools.rs").replace("\r\n", "\n"),
        ));
        let own = fn_body(&files, b.name).unwrap_or_else(|| panic!("no fn {}", b.name));
        if b.messages.is_empty() {
            assert!(literals(&own).is_empty(), "{}: words to check", b.name);
            continue;
        }
        // Its own words too, not only its sources': each is a message of one of its codes (a
        // code whose row quotes none can't be compared, as below).
        for m in literals(&own)
            .iter()
            .filter(|m| lil_testkit::owner_words::is_words(m))
        {
            compared += 1;
            assert!(
                b.messages.iter().any(|(code, _)| {
                    let quoted = appendix_d_messages(code);
                    quoted.is_empty()
                        || quoted.iter().any(|q| placeheld(q) == placeheld(m))
                        || appendix_d_row(code).contains("Appendix L")
                            && spec_l
                                .split('"')
                                .skip(1)
                                .step_by(2)
                                .any(|q| placeheld(q) == placeheld(m))
                }),
                "{}: its own words {m:?} aren't a message Appendix D (or, where it defers, \
                 Appendix L) gives for {:?}",
                b.name,
                b.messages.iter().map(|(c, _)| *c).collect::<Vec<_>>()
            );
        }
        for (code, sources) in b.messages {
            let mut messages = Vec::new();
            for s in *sources {
                let body = fn_body(&files, s).unwrap_or_else(|| panic!("no fn {s}"));
                messages.extend(literals(&body));
                let (_, consts) = called(&body);
                messages.extend(consts.iter().filter_map(|c| const_value(&files, c)));
            }
            messages.retain(|m| lil_testkit::owner_words::is_words(m));
            assert!(!messages.is_empty(), "{}: no {code} message read", b.name);
            let quoted = appendix_d_messages(code);
            if quoted.is_empty() {
                continue;
            }
            let deferred = appendix_d_row(code).contains("Appendix L");
            for m in &messages {
                compared += 1;
                let in_d = quoted.iter().any(|q| placeheld(q) == placeheld(m));
                let in_l = deferred
                    && spec_l
                        .split('"')
                        .skip(1)
                        .step_by(2)
                        .any(|q| placeheld(q) == placeheld(m));
                assert!(
                    in_d || in_l,
                    "{}: {code}'s message {m:?} isn't one Appendix D gives ({quoted:?}){}",
                    b.name,
                    if deferred {
                        " or Appendix L quotes"
                    } else {
                        ""
                    }
                );
            }
        }
    }
    eprintln!("builder messages compared with Appendix D: {compared}");
    assert!(compared >= 5, "{compared} messages compared");
}

/// Appendix D's error table row for the code `code`, or "".
fn appendix_d_row(code: &str) -> String {
    let spec = repo_text("docs/superpowers/specs/2026-10-12-lilith-design.md");
    let row = format!("| `{code}` |");
    spec.lines()
        .find(|l| l.trim_start().starts_with(&row))
        .unwrap_or_default()
        .to_string()
}

/// The messages Appendix D's error table gives the code `code`: each quoted string of its row,
/// empty when the row quotes none.
fn appendix_d_messages(code: &str) -> Vec<String> {
    let spec = repo_text("docs/superpowers/specs/2026-10-12-lilith-design.md");
    let row = format!("| `{code}` |");
    let Some(line) = spec.lines().find(|l| l.trim_start().starts_with(&row)) else {
        return Vec::new();
    };
    line.split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_string)
        .collect()
}

/// The code string of the `lil_protocol::codes` constant `name` (`BACKUP_TOOL`).
fn code_of(name: &str) -> String {
    let codes = repo_text("crates/lil-protocol/src/codes.rs");
    let pat = format!("pub const {name}: CodeSpec =");
    let at = codes.find(&pat).unwrap_or_else(|| panic!("no code {name}")) + pat.len();
    literals(&codes[at..at + codes[at..].find(';').unwrap()])
        .first()
        .unwrap()
        .clone()
}

/// `text` with each placeholder, a format's `{…}` or the spec's `<…>`, made one mark, so a
/// message the code formats compares with the spec's.
fn placeheld(text: &str) -> String {
    let mut out = String::new();
    let mut close = None;
    for ch in text.chars() {
        match (close, ch) {
            (Some(c), _) if ch == c => close = None,
            (Some(_), _) => {}
            (None, '{') => (close, out) = (Some('}'), out + "\u{0}"),
            (None, '<') => (close, out) = (Some('>'), out + "\u{0}"),
            (None, _) => out.push(ch),
        }
    }
    out
}

/// The event kinds the core's backup and integrity code publishes, read from its sources: each
/// `.publish(` call there, by the kind its payload names, or `integrity_mismatch` for one built
/// by `mismatch_event`. A call whose kind can't be told is listed as `?` and fails the test.
fn published_kinds() -> Vec<String> {
    let mut kinds = Vec::new();
    for file in six_c_sources() {
        let text = repo_text(&file);
        for (at, _) in text.match_indices(".publish(") {
            let call = &text[at..text[at..].find(");").map_or(text.len(), |e| at + e)];
            let kind = if let Some(k) = call.find("\"kind\": \"") {
                let rest = &call[k + 9..];
                rest[..rest.find('"').unwrap()].to_string()
            } else if call.contains("mismatch_event(") {
                "integrity_mismatch".to_string()
            } else {
                format!("? in {file}")
            };
            kinds.push(kind);
        }
    }
    kinds.sort();
    kinds
}

/// Whether `line` is one of Appendix L's status lines (APP-134) a `backup_changed` can carry,
/// with `<when>` and `<n>` filled in; each form is checked to be in `spec` as written.
fn is_status_line(line: &str, spec: &str) -> bool {
    let fixed = [
        "No backups yet: your work exists only on this disk",
        "Last backup failed: open the Backups panel to see why",
        "Backup drive not seen for 7 days",
        "Backup drive not seen for 30 days",
        "Backing up…",
        "LILITH can't tell when you last backed up: a backup drive's entry in suite.toml isn't valid",
    ];
    let none_can_run =
        ", but no backup can run now: a backup drive's entry in suite.toml isn't valid";
    for words in fixed {
        assert!(
            spec.contains(&format!("\"{words}")),
            "{words}: not in Appendix L"
        );
    }
    for form in [
        "\"Backed up <when>\"",
        "\"Backing up… <n>%\"",
        "\"Not backed up for <n> days\"",
        &format!("\"Backed up <when>{none_can_run}\""),
    ] {
        assert!(spec.contains(form), "{form}: not in Appendix L");
    }
    let number = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    let when = |s: &str| {
        s == "just now"
            || ["minute", "hour", "day"].iter().any(|unit| {
                s == format!("1 {unit} ago")
                    || s.strip_suffix(&format!(" {unit}s ago")).is_some_and(number)
            })
    };
    fixed.contains(&line)
        || line
            .strip_prefix("Backed up ")
            .is_some_and(|l| when(l.strip_suffix(none_can_run).unwrap_or(l)))
        || line
            .strip_prefix("Backing up… ")
            .and_then(|r| r.strip_suffix('%'))
            .is_some_and(number)
        || line
            .strip_prefix("Not backed up for ")
            .and_then(|r| r.strip_suffix(" days"))
            .is_some_and(number)
}

/// Every event plan 6c's core gives the owner carries owner text, in Appendix L's
/// words. The kinds are read from the code ([`published_kinds`]): `backup_changed` (an add, an
/// undo, a run's start, phases and end, a failed run, a remove) carries its status `line`, and
/// `integrity_mismatch` carries `integrity.mismatch`'s message, for each kind of finding. A
/// kind this test doesn't know fails it, so a new one gets its words checked here. The integrity
/// job's own words (its phases and the line of a job that gave way) are Appendix L's too. The
/// panels show no event's text: on each event they read `backup.status` or `integrity.status`
/// again, whose lines `tst_backups` and `tst_diagnostics_status` check.
#[test] // spec: APP-134, OPS-109, ARCH-032
fn every_owner_visible_backups_event_carries_its_words() {
    let spec = appendix_l();
    assert_eq!(
        published_kinds(),
        ["backup_changed", "integrity_mismatch"],
        "each kind needs its words checked here"
    );

    // `integrity_mismatch`, for each kind of finding.
    let quoted = "`integrity.mismatch`'s message is \"";
    let at = spec.find(quoted).expect("Appendix L gives the message") + quoted.len();
    let message = &spec[at..at + spec[at..].find('"').unwrap()];
    for kind in ["missing", "changed", "damaged", "database"] {
        let event = lil_core::tools::integrity_tools::mismatch_event(kind, "2026-12-21T10:00:00Z");
        assert_eq!(event["kind"], "integrity_mismatch", "{event}");
        assert_eq!(event["message"], message, "{event}");
        assert_owner_words("an integrity_mismatch event", message);
    }
    use lil_core::tools::integrity_tools::{CHECKING, STOPPED_FOR_BACKUP, WAITING};
    for words in [CHECKING, WAITING, STOPPED_FOR_BACKUP] {
        assert!(spec.contains(words), "{words}: not in Appendix L");
    }

    // `backup_changed`, from each thing that sends one: an undo at the start first.
    let mut fx = Fx::new();
    let (id, _) = leave_unseen(&mut fx);
    let holding = Arc::new(AtomicBool::new(true));
    erring_while(&fx, "backup.before_unseen_pass", &holding);
    fx.start();
    let mut app = fx.app();
    let mut seen = Vec::new();
    holding.store(false, Ordering::SeqCst);
    let undone = next_change(&mut app, &mut seen);
    assert_eq!(undone["destination"], id.as_str(), "{undone}");
    fx.drive.script(&[]);
    let added = add_drive(&mut app)["destination"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(run_backup(&mut app)["status"], "succeeded");
    fx.drive.script(&[row(&["backup"], &[], 1)]);
    assert_eq!(run_backup(&mut app)["status"], "failed");
    let (removed, _) = approved(&mut app, "backup.destination_remove", json!({"id": added}));
    assert_eq!(removed["status"], "ok", "{removed}");
    // Every change those sent, each with the state it ends in.
    wait_until("the remove's change", || {
        while let Some(event) = app.next_event(Duration::from_millis(500)) {
            seen.push(event);
        }
        seen.iter().any(|e| {
            e["data"]["kind"] == "backup_changed"
                && e["data"]["state"] == "none"
                && e["data"]["destination"] == added.as_str()
        })
    });
    let changes: Vec<&Value> = seen
        .iter()
        .filter(|e| e["topic"] == "backups")
        .map(|e| &e["data"])
        .collect();
    let states: std::collections::BTreeSet<&str> =
        changes.iter().filter_map(|c| c["state"].as_str()).collect();
    assert_eq!(
        states,
        ["failed", "none", "ok", "running"].into_iter().collect(),
        "{changes:?}"
    );
    for change in &changes {
        assert_eq!(change["kind"], "backup_changed", "{change}");
        let line = change["line"].as_str().unwrap_or_default();
        assert!(!line.is_empty(), "no owner text: {change}");
        assert!(
            is_status_line(line, &spec),
            "not Appendix L's words: {change}"
        );
        assert_owner_words("a backup_changed line", line);
    }
    drop(app);
    fx.stop();
}

/// The `.rs` files under the repository folder `dir`, as repository paths, sorted.
fn rust_files(dir: &str) -> Vec<String> {
    let mut out = Vec::new();
    #[allow(clippy::disallowed_methods)] // the repository's own sources, read only
    for entry in std::fs::read_dir(repo_root().join(dir)).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            out.extend(rust_files(&format!("{dir}/{name}")));
        } else if name.ends_with(".rs") {
            out.push(format!("{dir}/{name}"));
        }
    }
    out.sort();
    out
}

/// Plan 6c's core sources: its two tool modules and the `backup` module.
fn six_c_sources() -> Vec<String> {
    let mut files = vec![
        "crates/lil-core/src/tools/backup_tools.rs".to_string(),
        "crates/lil-core/src/tools/integrity_tools.rs".to_string(),
    ];
    files.extend(rust_files("crates/lil-core/src/backup"));
    files.extend(rust_files("crates/lil-core/src/tools/backup_tools"));
    files
}

/// The end of the bracketed span that opens at `text[open]` (`(` or `{`), string and char
/// literals skipped: the index of its closing bracket.
fn span_end(text: &str, open: usize) -> usize {
    let b = text.as_bytes();
    let (up, down) = (b[open], if b[open] == b'(' { b')' } else { b'}' });
    let (mut depth, mut i) = (0usize, open);
    while i < b.len() {
        match b[i] {
            b'"' => {
                i += 1;
                while b[i] != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
            }
            b'\'' if b.get(i + 2) == Some(&b'\'') => i += 2,
            b'\'' if b.get(i + 1) == Some(&b'\\') => {
                i += 2;
                while b[i] != b'\'' {
                    i += 1;
                }
            }
            c if c == up => depth += 1,
            c if c == down => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
        i += 1;
    }
    panic!("an unclosed span at {open}")
}

/// The string literals of Rust `code`, as their text: escapes read, a `\` line continuation
/// joined. Those inside a `tracing::` macro (the log, never shown) are left out, and so are
/// those of a `core.bug` error, which names the tool for the bug's report.
fn literals(code: &str) -> Vec<String> {
    let mut code = code.to_string();
    while let Some(at) = code.find("tracing::") {
        let open = at + code[at..].find('(').unwrap();
        let end = span_end(&code, open);
        code.replace_range(at..=end, "");
    }
    while let Some(bug) = code.find("codes::CORE_BUG") {
        let at = code[..bug].rfind("ErrorBody::new(").unwrap();
        let end = span_end(&code, at + "ErrorBody::new".len());
        code.replace_range(at..=end, "");
    }
    let (b, mut out, mut i) = (code.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        if b[i] == b'\'' && b.get(i + 2) == Some(&b'\'') {
            i += 3;
            continue;
        }
        if b[i] != b'"' {
            i += 1;
            continue;
        }
        let mut lit = String::new();
        i += 1;
        while b[i] != b'"' {
            assert!(i + 1 < b.len(), "an unclosed literal in {code:?}");
            if b[i] == b'\\' {
                match b[i + 1] {
                    b'\n' | b'\r' => {
                        i += 1;
                        while b[i].is_ascii_whitespace() {
                            i += 1;
                        }
                        continue;
                    }
                    b'n' => lit.push('\n'),
                    other => lit.push(other as char),
                }
                i += 2;
            } else {
                let ch = code[i..].chars().next().unwrap();
                lit.push(ch);
                i += ch.len_utf8();
            }
        }
        out.push(lit);
        i += 1;
    }
    out
}

/// The body of the function `name` defined in one of `files`, or `None`.
fn fn_body(files: &[(String, String)], name: &str) -> Option<String> {
    for (_, text) in files {
        for pat in [format!("fn {name}("), format!("fn {name}<")] {
            if let Some(at) = text.find(&pat) {
                let open = at + text[at..].find('{')?;
                return Some(text[open..=span_end(text, open)].to_string());
            }
        }
    }
    None
}

/// The value of the string constant `name` in `files`.
fn const_value(files: &[(String, String)], name: &str) -> Option<String> {
    let pat = format!("const {name}: &str =");
    files.iter().find_map(|(_, text)| {
        let at = text.find(&pat)? + pat.len();
        let end = at + text[at..].find(";\n")?;
        let joined = literals(&text[at..end]).concat();
        Some(joined)
    })
}

/// The names `code` calls (`name(`, `.name(`, `path::name(`) and the constants it names.
fn called(code: &str) -> (Vec<String>, Vec<String>) {
    let (mut fns, mut consts) = (Vec::new(), Vec::new());
    let mut word = String::new();
    for ch in code.chars().chain([' ']) {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            word.push(ch);
            continue;
        }
        if !word.is_empty() && !word.starts_with(|c: char| c.is_ascii_digit()) {
            if ch == '(' || ch == '<' {
                fns.push(word.clone());
            } else if word.len() > 1 && word.chars().all(|c| c.is_ascii_uppercase() || c == '_') {
                consts.push(word.clone());
            }
        }
        word.clear();
    }
    (fns, consts)
}

/// Every string a job error built at `failure` may carry: its own literals, and those of the
/// functions that it and the lines before it (`site`, which make what it passes on) call, the
/// core's (`all`), then theirs in turn that 6c defines (`six_c`, three calls deep), and of the
/// constants they name. A call whose words are another tool's or the dispatcher's isn't
/// followed.
fn site_words(
    six_c: &[(String, String)],
    all: &[(String, String)],
    site: &str,
    failure: &str,
) -> Vec<String> {
    const NOT_FOLLOWED: &[&str] = &[
        "new",
        "map_err",
        "clone",
        "find",
        "iter",
        "into",
        "from",
        "unwrap_or_default",
        "unwrap_or_else",
        "unwrap_or",
        "as_str",
        "to_string",
        "format",
        "json",
        "Some",
        "Ok",
        "Err",
        "Final",
        "blocking",
        "await",
        "first",
        "all",
        "is_none",
        "spec_of",
        "lock",
        "set_phase",
    ];
    let mut words = literals(failure);
    let (mut todo, mut consts) = called(site);
    let mut seen: Vec<String> = Vec::new();
    for depth in 0..3 {
        let files = if depth == 0 { all } else { six_c };
        let mut next = Vec::new();
        for name in todo.drain(..) {
            if NOT_FOLLOWED.contains(&name.as_str()) || seen.contains(&name) {
                continue;
            }
            seen.push(name.clone());
            if let Some(body) = fn_body(files, &name) {
                words.extend(literals(&body));
                let (f, c) = called(&body);
                next.extend(f);
                consts.extend(c);
            }
        }
        todo = next;
    }
    for name in consts {
        if let Some(value) = const_value(all, &name) {
            words.push(value);
        }
    }
    words
}

/// Every job plan 6c's core runs shows the owner words: its kind, each phase it sets,
/// and each error it can end with, all read from the code, so a new one is checked here too.
/// Kinds and phase keys read through the one map the app and `lil` share
/// (`lil_protocol::words`), in Appendix L's words; a phase that is words already is Appendix
/// L's; each job error's words (from the failure, what it passes on, and the builders it calls)
/// name nothing internal, but `core.bug`'s, which names the tool for the bug's report. Every
/// job kind of the suite is listed on stderr, with those that have no words.
///
/// A site that names its code (`codes::…`) and its message (a literal, a constant, or
/// a 6c function it calls whose words are one literal), where Appendix D's row for that code
/// quotes messages, gives one of them, placeholders aside. Unchecked here: a site whose code
/// comes from a builder it calls (`busy`, `cancelled_error`, `folder_refused`, `state_error`)
/// or from what a run ended with (`spec_of`), and the runtime text in a message (restic's, an
/// io error's), which no spec can quote.
#[test] // spec: APP-114, APP-133, OPS-109
fn every_6c_job_kind_phase_and_error_has_owner_words() {
    let spec = appendix_l();
    let mut core = Vec::new();
    for file in rust_files("crates/lil-core/src") {
        let text = repo_text(&file).replace("\r\n", "\n");
        core.push((file, text));
    }
    let six_c: Vec<(String, String)> = core
        .iter()
        .filter(|(f, _)| six_c_sources().contains(f))
        .cloned()
        .collect();

    // The suite's job kinds: each handler's `fn kind`, and each `JobSpec`'s `kind`.
    let mut kinds: Vec<(String, bool)> = Vec::new();
    for (file, text) in &core {
        for pat in ["fn kind(&self) -> &'static str {", "JobSpec {"] {
            for (at, _) in text.match_indices(pat) {
                // A handler's kind: in an `impl JobHandler for`.
                let impl_line = text[..at].rfind("\nimpl").map_or("", |n| {
                    let rest = &text[n + 1..];
                    &rest[..rest.find('\n').unwrap_or(rest.len())]
                });
                if pat.starts_with("fn") && !impl_line.contains("JobHandler for") {
                    continue;
                }
                let rest = &text[at + pat.len()..];
                let expr = if pat.starts_with("fn") {
                    rest[..rest.find('}').unwrap()].trim().to_string()
                } else {
                    let Some(k) = rest[..rest.find('}').unwrap_or(rest.len())].find("kind:") else {
                        continue;
                    };
                    let after = &rest[k + 5..];
                    after[..after.find([',', '\n']).unwrap()].trim().to_string()
                };
                let kind = if let Some(lit) = literals(&expr).first() {
                    lit.clone()
                } else if let Some(value) = const_value(&[(file.clone(), text.clone())], &expr)
                    .or_else(|| const_value(&core, &expr))
                {
                    value
                } else {
                    continue; // not a job's kind (a match, or another trait's)
                };
                let is_six_c = six_c_sources().contains(file);
                if !kinds.iter().any(|(k, _)| *k == kind) {
                    kinds.push((kind, is_six_c));
                }
            }
        }
    }
    // And each `<NAME>_KIND` string constant (a kind the core submits by name).
    for (file, text) in &core {
        for (at, _) in text.match_indices("_KIND: &str = ") {
            let start = text[..at].rfind(' ').unwrap() + 1;
            let name = &text[start..at + 5];
            if let Some(kind) = const_value(&[(file.clone(), text.clone())], name)
                && !kinds.iter().any(|(k, _)| *k == kind)
            {
                kinds.push((kind, six_c_sources().contains(file)));
            }
        }
    }
    kinds.sort();
    let six_c_kinds: Vec<&str> = kinds.iter().filter(|k| k.1).map(|k| k.0.as_str()).collect();
    assert_eq!(
        six_c_kinds,
        ["backup.restore", "backup.run", "integrity.run"]
    );
    for (kind, is_six_c) in &kinds {
        let word = lil_protocol::words::job_kind_word(kind);
        eprintln!("job kind {kind}: {word:?}");
        if *is_six_c {
            let word = word.unwrap_or_else(|| panic!("{kind} has no words"));
            assert!(
                spec.contains(&format!("`{kind}` \"{word}\"")),
                "{kind} \"{word}\": not Appendix L's"
            );
            assert_owner_words("a job kind's words", word);
        } else if word.is_none() {
            eprintln!("job kind {kind}: not 6c's, and it has no words");
        }
    }

    // Each phase 6c's jobs set: a run's and a restore's are keys (each `Phase::as_str` gives,
    // and each `PHASE_*` constant), which must have words, Appendix L's; any other is words
    // already, a sentence Appendix L quotes.
    let mut phases = Vec::new();
    let mut keys = Vec::new();
    for (_, text) in &six_c {
        for pat in ["set_phase(", "set_phase_if_queued("] {
            for (at, _) in text.match_indices(pat) {
                if text[..at].ends_with("fn ") {
                    continue;
                }
                let open = at + pat.len() - 1;
                let args = &text[open + 1..span_end(text, open)];
                let arg = args.rsplit(',').next().unwrap().trim();
                if arg == "phase.as_str()" {
                    // A run's phase: each key `Phase::as_str` gives.
                    let (file, text) = six_c
                        .iter()
                        .find(|(_, t)| t.contains("\nimpl Phase {"))
                        .unwrap();
                    let from = text.find("\nimpl Phase {").unwrap();
                    let body = fn_body(&[(file.clone(), text[from..].to_string())], "as_str");
                    keys.extend(literals(&body.unwrap()));
                } else if let Some(value) = const_value(&six_c, arg) {
                    if arg.starts_with("PHASE_") {
                        keys.push(value);
                    } else {
                        phases.push(value);
                    }
                } else {
                    panic!("a phase this test can't read: {arg}");
                }
            }
        }
    }
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), 8, "{keys:?}");
    for key in &keys {
        let word = lil_protocol::words::job_phase_word(key)
            .unwrap_or_else(|| panic!("the phase {key} has no words"));
        assert!(
            spec.contains(&format!("`{key}` \"{word}\"")),
            "{key} \"{word}\": not Appendix L's"
        );
        assert_owner_words("a job phase's words", word);
    }
    phases.sort();
    phases.dedup();
    assert!(phases.len() >= 2, "{phases:?}");
    for phase in &phases {
        assert_eq!(
            lil_protocol::words::job_phase_word(phase),
            None,
            "{phase}: words already"
        );
        assert!(
            spec.contains(&format!("\"{phase}\"")),
            "{phase}: not quoted in Appendix L"
        );
        assert_owner_words("a job phase that is words", phase);
    }

    // Each error 6c's jobs can end with. Its builders are looked up in 6c's sources first, then
    // in the rest of the core (the runner's `cancelled_error`).
    let lookup: Vec<(String, String)> = six_c.iter().chain(core.iter()).cloned().collect();
    let mut sites = 0;
    let mut bugs = 0;
    let mut matched = Vec::new();
    for (file, text) in &six_c {
        for pat in [
            "JobFailure::Final",
            "JobFailure::Retryable",
            "JobFailure::Interrupted",
            "JobFailure::Unknown",
            "final_error(",
        ] {
            for (at, _) in text.match_indices(pat) {
                let line_start = text[..at].rfind('\n').map_or(0, |n| n + 1);
                let line = &text[line_start..at];
                if line.trim_start().starts_with("//") || line.trim_end().ends_with("fn") {
                    continue;
                }
                if text[at..].starts_with("JobFailure::Final(ErrorBody::new(spec, message") {
                    continue; // final_error's own body: its callers are the sites
                }
                sites += 1;
                // The failure's statement, and the fourteen lines before it, which make what it
                // passes on.
                let end = at + text[at..].find(";\n").unwrap_or(text.len() - at);
                // From a statement's end, so no literal is cut.
                let back = text[..line_start]
                    .match_indices('\n')
                    .rev()
                    .nth(14)
                    .map_or(0, |(n, _)| n);
                let before = ["{\n", ";\n", "}\n"]
                    .iter()
                    .filter_map(|m| text[back..line_start].find(m).map(|n| back + n + 2))
                    .min()
                    .unwrap_or(line_start);
                let site = &text[before..end];
                if text[at..end].contains("codes::CORE_BUG") {
                    bugs += 1;
                    continue;
                }
                let failure = &text[at..end];
                let (fns, consts) = called(failure);
                // Every 6c function the failure calls, whatever gives its code: one with more
                // than one literal builds messages, and is listed so they are checked
                // ([`every_6c_message_builder_has_appendix_ds_words`]).
                for f in &fns {
                    let Some(body) = fn_body(&six_c, f) else {
                        continue;
                    };
                    let count = literals(&body).len();
                    assert!(
                        count < 2 || MESSAGE_BUILDERS.iter().any(|b| b.name == f.as_str()),
                        "{file}: {f} has {count} literals; list it in MESSAGE_BUILDERS so they \
                         are checked"
                    );
                }
                for name in consts
                    .iter()
                    .filter(|c| failure.contains(&format!("codes::{c}")))
                {
                    let quoted = appendix_d_messages(&code_of(name));
                    if quoted.is_empty() {
                        continue;
                    }
                    let mut messages = literals(failure);
                    messages.extend(
                        consts
                            .iter()
                            .filter(|c| !failure.contains(&format!("codes::{c}")))
                            .filter_map(|c| const_value(&six_c, c)),
                    );
                    for f in &fns {
                        let Some(body) = fn_body(&six_c, f) else {
                            continue;
                        };
                        // More than one: a listed builder, checked on its own (above); one of this
                        // code alone gives this site's messages.
                        let (own, code) = (literals(&body), code_of(name));
                        let of_this_code = MESSAGE_BUILDERS.iter().any(|b| {
                            b.name == f.as_str() && matches!(b.messages, [(c, _)] if *c == code)
                        });
                        if own.len() == 1 || of_this_code {
                            messages.extend(own);
                        }
                    }
                    assert!(!messages.is_empty(), "{file}: no message read at {failure}");
                    matched.push(name.clone());
                    for message in &messages {
                        assert!(
                            quoted.iter().any(|q| placeheld(q) == placeheld(message)),
                            "{file}: {name}'s message {message:?} isn't one Appendix D gives: \
                             {quoted:?}"
                        );
                    }
                }
                let words = site_words(&six_c, &lookup, site, failure);
                assert!(
                    !words.is_empty(),
                    "{file}: a job error with no words: {site}"
                );
                for word in words
                    .iter()
                    .filter(|w| lil_testkit::owner_words::is_words(w))
                {
                    assert_owner_words(&format!("a job error's words in {file}"), word);
                }
            }
        }
    }
    eprintln!(
        "job error sites: {sites}, of which core.bug: {bugs}; matched to Appendix D: {matched:?}"
    );
    assert!(sites >= 20 && bugs == 3, "{sites} sites, {bugs} core.bug");
    assert!(
        !matched.is_empty(),
        "no job error was matched to Appendix D"
    );

    // One map: the Jobs panel, Home and `lil` all read lil-protocol's.
    let format = repo_text("crates/lil-qt/src/format.rs");
    assert!(format.contains("lil_protocol::words::job_kind_word(kind)"));
    assert!(format.contains("lil_protocol::words::job_phase_word(phase)"));
    let panel = repo_text("apps/lil-ui-kit/qml/panels/jobs/JobsPanel.qml");
    assert!(panel.contains("JobText.phaseWord(phase)"));
    let lil = repo_text("crates/lil-cli/src/user/backup.rs");
    assert!(lil.contains("lil_protocol::words::job_phase_word(phase)"));
}

/// Where the statement or argument that holds `text[at]` ends: its `;`, or the bracket that
/// closes the call or block it is in, string and char literals skipped.
fn statement_end(text: &str, at: usize) -> usize {
    let b = text.as_bytes();
    let (mut depth, mut i) = (0i32, at);
    while i < b.len() {
        match b[i] {
            b'"' => {
                i += 1;
                while b[i] != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
            }
            b'\'' if b.get(i + 2) == Some(&b'\'') => i += 2,
            b'(' | b'{' | b'[' => depth += 1,
            b')' | b'}' | b']' => {
                depth -= 1;
                if depth < 0 {
                    return i;
                }
            }
            b';' if depth == 0 => return i,
            _ => {}
        }
        i += 1;
    }
    b.len()
}

/// Every main line a `backup.tool` error can carry is a plain LILITH line, never
/// restic's text (which is only the error's `detail`, out of scope here). Each way a restic call
/// ends has its line ([`End`], every variant listed, so a new one fails to build here): owner
/// words, quoted in Appendix L, "Details below." after it only when it has a detail. And every
/// `backup.tool` error 6c's core builds is read from the sources: its words (the literals of the
/// statement, of the 6c functions it calls, two calls deep, and of the constants they name) are
/// owner words, each sentence one Appendix L quotes, placeholders aside.
#[test] // spec: OPS-076, OPS-087
fn every_backup_tool_line_is_plain_and_appendix_ls() {
    use lil_core::backup::restic::{End, Failure};
    use lil_core::backup::run::{DETAILS_BELOW, end_line, plain, tool_error, tool_message};
    let spec = appendix_l();
    let quoted = |line: &str| {
        spec.split('"')
            .skip(1)
            .step_by(2)
            .any(|q| placeheld(q) == placeheld(line))
    };
    let ends = [
        End::Fatal,
        End::Interrupted,
        End::Locked,
        End::TimedOut,
        End::DiskFull,
        End::Denied,
        End::Damaged,
        End::CantOpen,
        End::Exe(lil_core::backup::pin::MISSING),
        End::Exe(lil_core::backup::pin::LINKED),
        End::Exe(lil_core::backup::pin::MISMATCH),
        End::Exe(lil_core::backup::pin::UNREADABLE),
        End::NotStarted,
        End::Unexpected,
        End::Other,
    ];
    for end in ends {
        // Every variant: a new one must be added above.
        match end {
            End::Fatal
            | End::Interrupted
            | End::Locked
            | End::TimedOut
            | End::DiskFull
            | End::Denied
            | End::Damaged
            | End::CantOpen
            | End::Exe(_)
            | End::NotStarted
            | End::Unexpected
            | End::Other => {}
        }
        let line = end_line(end, "<label>");
        assert_owner_words("a backup tool line", &line);
        assert!(quoted(&line), "{line:?}: not quoted in Appendix L");
        assert_eq!(
            tool_message(&Failure::new(end, ""), "<label>"),
            line,
            "no detail, nothing below"
        );
        let with = tool_error(&Failure::new(end, "Fatal: it broke"), "<label>", "t");
        assert_eq!(with.message, format!("{line}{DETAILS_BELOW}"));
        assert_eq!(plain(&with.message), line);
        let detail = with.detail.expect("restic's text as the detail");
        assert_eq!(detail.text, "Fatal: it broke");
        assert!(detail.untrusted, "restic's text is untrusted (ARCH-060)");
    }
    assert!(spec.contains("Details below."));
    assert!(quoted("The backup tool stopped with an error."));

    // Every `backup.tool` error the sources build.
    let mut core = Vec::new();
    for file in rust_files("crates/lil-core/src") {
        let text = repo_text(&file).replace("\r\n", "\n");
        core.push((file, text));
    }
    let six_c: Vec<(String, String)> = core
        .iter()
        .filter(|(f, _)| six_c_sources().contains(f))
        .cloned()
        .collect();
    let mut sites = 0;
    for (file, text) in &six_c {
        for (at, _) in text.match_indices("codes::BACKUP_TOOL") {
            let line_start = text[..at].rfind('\n').map_or(0, |n| n + 1);
            let line = text[line_start..at].trim_start();
            if line.starts_with("//") || line.starts_with("use ") {
                continue;
            }
            sites += 1;
            let end = statement_end(text, at);
            let start = ["{\n", ";\n", "}\n", "=>"]
                .iter()
                .filter_map(|m| text[..line_start].rfind(m).map(|n| n + m.len()))
                .max()
                .unwrap_or(0);
            let site = &text[start..end];
            let mut words = literals(site);
            let (mut todo, mut consts) = called(site);
            let mut seen: Vec<String> = Vec::new();
            for _ in 0..2 {
                let mut next = Vec::new();
                for name in todo.drain(..) {
                    if name == "new" || seen.contains(&name) {
                        continue;
                    }
                    seen.push(name.clone());
                    if let Some(body) = fn_body(&six_c, &name) {
                        words.extend(literals(&body));
                        let (f, c) = called(&body);
                        next.extend(f);
                        consts.extend(c);
                    }
                }
                todo = next;
            }
            for name in consts.iter().filter(|c| *c != "BACKUP_TOOL") {
                if let Some(value) = const_value(&six_c, name) {
                    words.push(value);
                }
            }
            for word in words
                .iter()
                .filter(|w| lil_testkit::owner_words::is_words(w))
            {
                assert_owner_words(&format!("a backup tool line in {file}"), word);
                if word.trim() == DETAILS_BELOW.trim() || !word.ends_with('.') {
                    continue; // the suffix, or a log or a detail's own text
                }
                assert!(
                    quoted(word),
                    "{file}: {word:?} isn't a line Appendix L quotes: {site}"
                );
            }
        }
    }
    eprintln!("backup.tool sites: {sites}");
    assert!(sites >= 8, "{sites} sites");
}

/// The eight warning lines of `backup.status`, each reached through the status a
/// destination's learned facts give, or the last backup of a damaged entry's drive, word for word
/// as Appendix L writes them, its placeholders filled.
#[test] // spec: APP-134
fn every_warning_status_line_is_appendix_ls() {
    use lil_core::backup::records::{LastBackup, LastRun, Learned, Record, RunOutcome, Step};
    use lil_core::backup::status::{Known, State, status};
    let spec = appendix_l();
    const NOW: i64 = 1_900_000_000;
    const DAY: i64 = 86_400;
    let known = |label: &str, ago: i64| Known {
        record: Record {
            id: "dst_aaaaaaaa".into(),
            label: label.into(),
            created: "2026-12-19T10:00:00Z".into(),
            repo_id: "5f1e".into(),
            volume_guid: "{aaaaaaaa-0000-0000-0000-000000000001}".into(),
            marker: "dst_aaaaaaaa".into(),
            path: "LILITH-Backups\\5f1e".into(),
        },
        learned: Learned {
            last_ok: Some(NOW - ago),
            last_seen: Some(NOW - ago),
            last_run: Some(LastRun {
                at: "2026-12-19T10:00:00Z".into(),
                outcome: RunOutcome::Ok,
                code: None,
                message: None,
                detail: None,
                failed_step: None,
                partial_count: 0,
                files_unread: Vec::new(),
                away: false,
            }),
            ..Learned::default()
        },
        seen: true,
        away: false,
        backups_missing: false,
        checking: false,
        workspace_ok: Some(NOW - ago),
    };
    let message = "Some backup data on Blue is damaged.";
    let mut check = known("Blue", DAY);
    check.learned.check_failed = true;
    check.learned.check_message = Some(message.into());
    let mut unseen = known("Blue", DAY);
    unseen.learned.last_seen = Some(NOW - 8 * DAY);
    unseen.seen = false;
    let mut without_backups = unseen.clone();
    without_backups.backups_missing = true;
    let mut in_turn = unseen.clone();
    in_turn.learned.last_seen = Some(NOW - 30 * DAY);
    in_turn.away = true;
    let mut other = known("Red", DAY);
    other.record.id = "dst_bbbbbbbb".into();
    let old = known("Blue", 9 * DAY);
    let mut second = known("Blue", 3 * 3_600);
    // A stored message ends in "Details below." over its detail; a line embeds the plain line.
    second.learned.last_run = Some(LastRun {
        message: Some(format!("{message} Details below.")),
        detail: Some("Fatal: repository contains errors".into()),
        failed_step: Some(Step::SecondPass),
        ..check.learned.last_run.clone().unwrap()
    });
    let mut partial = known("Blue", DAY);
    partial.learned.last_run = Some(LastRun {
        outcome: RunOutcome::Partial,
        code: Some("backup.partial".into()),
        partial_count: 3,
        ..check.learned.last_run.clone().unwrap()
    });
    let mut pruned = known("Blue", DAY);
    pruned.learned.last_run = Some(LastRun {
        message: Some(format!("{message} Details below.")),
        detail: Some("Fatal: repository contains errors".into()),
        failed_step: Some(Step::Retention),
        ..check.learned.last_run.clone().unwrap()
    });
    let is = |known: &[Known], damaged: LastBackup, form: &str, filled: &str| {
        assert!(
            spec.contains(&format!("\"{form}\"")),
            "{form}: not in Appendix L"
        );
        let s = status(known, damaged, None, NOW, false);
        assert_eq!(
            (s.state, s.line.as_str()),
            (State::Warning, filled),
            "{form}"
        );
        assert_owner_words("a warning status line", &s.line);
    };
    let not_known = "LILITH can't tell when you last backed up: a backup drive's entry in suite.toml isn't valid";
    is(&[], LastBackup::NotKnown, not_known, not_known);
    let in_turn_line = "Backup drive not seen for 30 days";
    is(
        &[in_turn, other],
        LastBackup::None,
        in_turn_line,
        in_turn_line,
    );
    let why = "but no backup can run now: a backup drive's entry in suite.toml isn't valid";
    is(
        &[],
        LastBackup::At(NOW - DAY),
        &format!("Backed up <when>, {why}"),
        &format!("Backed up 1 day ago, {why}"),
    );
    for (k, form, filled) in [
        (
            check,
            "The last check of <label> found a problem: <the error's plain line>",
            format!("The last check of Blue found a problem: {message}"),
        ),
        (
            without_backups,
            "The backup drive <label> is connected, but its backups weren't found",
            "The backup drive Blue is connected, but its backups weren't found".to_string(),
        ),
        (
            unseen,
            "Backup drive not seen for 7 days",
            "Backup drive not seen for 7 days".to_string(),
        ),
        (
            old,
            "Not backed up for <n> days",
            "Not backed up for 9 days".to_string(),
        ),
        (
            second,
            "Backed up <when>, but the second pass didn't finish: <the error's plain line>",
            format!("Backed up 3 hours ago, but the second pass didn't finish: {message}"),
        ),
        (
            partial,
            "Partial backup: <n> files could not be read",
            "Partial backup: 3 files could not be read".to_string(),
        ),
        (
            pruned,
            "Old backups on <label> couldn't be removed: <the error's plain line>",
            format!("Old backups on Blue couldn't be removed: {message}"),
        ),
    ] {
        is(&[k], LastBackup::None, form, &filled);
    }
}
