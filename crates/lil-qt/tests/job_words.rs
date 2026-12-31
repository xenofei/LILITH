//! The jobs' owner words (APP-114; P4a-R40): the Jobs panel and Home name a job by its kind's
//! words, from the one map they read (`lil_qt::format::kind_word`, QML's `JobText.kindWord`), and
//! never by an internal name such as `comfy.prompt`.
//!
//! The test reads the core's sources, as plan 6c's `every_6c_job_kind_phase_and_error_has_owner_words`
//! (`crates/lil-core/tests/backup_tools/owner_words.rs`) does: every job kind the suite runs, from
//! each job handler's `fn kind`, each `JobSpec`'s `kind` and each `<NAME>_KIND` string constant
//! (test modules aside), must have words, and words that name nothing internal. That part is
//! suite-wide, so a kind any plan adds is checked here too. Then the diagnostics foundation's own
//! parts (the `diagnostics` module and the files it added beside it: the event heartbeats,
//! reports and spans, the orphan put-back and its tools) run no job at all: its checks, fixes,
//! bundles and orphan scans are tool calls answered inline, not jobs. So it adds no job kind, no
//! phase and no job error, and the test fails if one of those parts starts one.

use std::path::Path;

const CORE_SRC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../lil-core/src");

/// The diagnostics foundation's own sources, relative to `crates/lil-core/src` (a folder ends
/// with `/`).
const DIAGNOSTICS_SOURCES: &[&str] = &[
    "diagnostics/",
    "events/heartbeats.rs",
    "events/report.rs",
    "events/span.rs",
    "store/put_back.rs",
    "tools/orphan_tools.rs",
];

/// The kinds of a `JobSpec` or a `JobHandler` that the scan can't read because they are passed
/// through from a variable, by file and expression, each with its reason. Any other kind it can't
/// read fails the test.
const PASSED_THROUGH: &[(&str, &str, &str)] = &[
    (
        "jobs/record.rs",
        "kind",
        "`JobRow::spec(kind)` rebuilds a stored job's spec under the kind its registered handler \
         names (the runner passes the handler's `kind()`), and every handler's `fn kind` is scanned",
    ),
    (
        "image/job.rs",
        "self.kind",
        "`PictureHandler` serves every kind of picture job; each gives it its `<NAME>_KIND` \
         constant, which is scanned",
    ),
    (
        "image/job.rs",
        "kind",
        "`submit` is given the same constants",
    ),
];

/// Every `.rs` file under `dir`, with its path relative to `crates/lil-core/src` (`/`
/// separated) and its text without its inline test module. A `tests.rs` file is a test module
/// of its own (`#[cfg(test)] mod tests;`), so it is left out.
fn sources(dir: &Path, rel: &str, out: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(dir).expect("the core's sources read") {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        let here = if rel.is_empty() {
            name.clone()
        } else {
            format!("{rel}/{name}")
        };
        if entry.file_type().unwrap().is_dir() {
            sources(&entry.path(), &here, out);
        } else if name.ends_with(".rs") && name != "tests.rs" {
            let text = std::fs::read_to_string(entry.path())
                .expect("a source reads")
                .replace("\r\n", "\n");
            let code = match inline_test_module(&text) {
                Some(at) => text[..at].to_string(),
                None => text,
            };
            out.push((here, code));
        }
    }
}

/// Where `text`'s inline test module starts: a `#[cfg(test)]` line followed by a `mod <name> {`
/// line. An out-of-line one (`mod tests;`) is no cut: the file goes on after it.
fn inline_test_module(text: &str) -> Option<usize> {
    text.match_indices("\n#[cfg(test)]\n")
        .find_map(|(at, pat)| {
            let next = text[at + pat.len()..].lines().next().unwrap_or("").trim();
            let decl = next.strip_prefix("pub ").unwrap_or(next);
            (decl.starts_with("mod ") && decl.ends_with('{')).then_some(at)
        })
}

/// The string literal that starts `text` after any white space (a line break included), if
/// there is one.
fn literal_at(text: &str) -> Option<String> {
    let rest = text.trim_start().strip_prefix('"')?;
    Some(rest[..rest.find('"')?].to_string())
}

/// The value of the string constant `name` (`const NAME: &str = "value";`, the value on the same
/// line or the next) in `text`.
fn const_in(text: &str, name: &str) -> Option<String> {
    let pat = format!("const {name}: &str =");
    text.match_indices(&pat)
        .find_map(|(at, _)| literal_at(&text[at + pat.len()..]))
}

/// A kind's expression in `file` (`"comfy.prompt"`, `PROMPT_KIND` or `module::RUN_KIND`) as its
/// string: a constant is looked up in `file` first, then in the file of the module its path
/// names, then in the other files, where it must have one value (two files' constants of one
/// name can't be told apart). `None` when it can't be read.
fn kind_of(files: &[(String, String)], file: &(String, String), expr: &str) -> Option<String> {
    let expr = expr.trim();
    if expr.starts_with('"') {
        return literal_at(expr);
    }
    let segments: Vec<&str> = expr.split("::").map(str::trim).collect();
    let name = *segments.last()?;
    let is_const = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    if !is_const {
        return None;
    }
    if let Some(value) = const_in(&file.1, name) {
        return Some(value);
    }
    if let Some(module) = segments.len().checked_sub(2).map(|i| segments[i]) {
        let named = files.iter().find_map(|(f, text)| {
            let stem = f.trim_end_matches(".rs").trim_end_matches("/mod");
            (stem == module || stem.ends_with(&format!("/{module}")))
                .then(|| const_in(text, name))
                .flatten()
        });
        if named.is_some() {
            return named;
        }
    }
    let mut values: Vec<String> = files
        .iter()
        .filter_map(|(_, t)| const_in(t, name))
        .collect();
    values.sort();
    values.dedup();
    (values.len() == 1).then(|| values.remove(0))
}

/// What the scan finds: every job kind, with the file it is named in, and the kind expressions
/// it can't read, with their file.
struct Scan {
    kinds: Vec<(String, String)>,
    unread: Vec<(String, String)>,
}

/// Every job kind the core's sources name: each `JobHandler`'s `fn kind`, each `JobSpec`'s
/// `kind` and each `<NAME>_KIND` string constant. A `JobHandler`'s or a `JobSpec`'s kind it can't
/// read is `unread`, unless it is in [`PASSED_THROUGH`].
fn job_kinds(files: &[(String, String)]) -> Scan {
    let mut scan = Scan {
        kinds: Vec::new(),
        unread: Vec::new(),
    };
    let add = |scan: &mut Scan, kind: String, file: &str| {
        if !scan.kinds.iter().any(|(k, _)| *k == kind) {
            scan.kinds.push((kind, file.to_string()));
        }
    };
    let passed_through = |file: &str, expr: &str| {
        PASSED_THROUGH
            .iter()
            .any(|(f, e, _)| *f == file && *e == expr)
    };
    for entry in files {
        let (file, text) = entry;
        for (at, pat) in text.match_indices("fn kind(&self) -> &'static str {") {
            // Only a job handler's: in an `impl JobHandler for`.
            let in_handler = text[..at].rfind("\nimpl").is_some_and(|n| {
                text[n..at]
                    .lines()
                    .nth(1)
                    .unwrap_or("")
                    .contains("JobHandler for")
            });
            if !in_handler {
                continue;
            }
            let rest = &text[at + pat.len()..];
            let expr = rest[..rest.find('}').unwrap()].trim();
            match kind_of(files, entry, expr) {
                Some(kind) => add(&mut scan, kind, file),
                None if passed_through(file, expr) => {}
                None => scan.unread.push((file.clone(), expr.to_string())),
            }
        }
        for (at, pat) in text.match_indices("JobSpec {") {
            if text[..at].ends_with("struct ") {
                continue; // the type itself
            }
            let rest = &text[at + pat.len()..];
            let body = &rest[..rest.find('}').unwrap_or(rest.len())];
            // The field `kind:` itself, not one ending in it (`caller_kind:`).
            let field = body.match_indices("kind:").find(|(k, _)| {
                body[..*k]
                    .chars()
                    .next_back()
                    .is_none_or(|c| !c.is_alphanumeric() && c != '_')
            });
            // Or the shorthand `kind`: the kind passed through from a variable named `kind`, on a
            // line of its own or beside other fields (`JobSpec { kind, ..base }`).
            let shorthand = body.split([',', '\n']).any(|part| part.trim() == "kind");
            let expr = match field {
                Some((k, _)) => {
                    let after = &body[k + 5..];
                    after[..after.find([',', '\n']).unwrap_or(after.len())].trim()
                }
                None if shorthand => "kind",
                None => continue, // no kind named here (a return type, or a pattern)
            };
            match kind_of(files, entry, expr) {
                Some(kind) => add(&mut scan, kind, file),
                None if passed_through(file, expr) => {}
                None => scan.unread.push((file.clone(), expr.to_string())),
            }
        }
        for (at, pat) in text.match_indices("_KIND: &str =") {
            if let Some(kind) = literal_at(&text[at + pat.len()..]) {
                add(&mut scan, kind, file);
            }
        }
    }
    scan.kinds.sort();
    scan
}

fn is_diagnostics_source(file: &str) -> bool {
    DIAGNOSTICS_SOURCES.iter().any(|s| {
        if s.ends_with('/') {
            file.starts_with(s)
        } else {
            file == *s
        }
    })
}

/// Whether `words` name something internal: a dotted code (`comfy.prompt`) or a `snake_case`
/// word.
fn names_internal(words: &str) -> bool {
    words.split_whitespace().any(|w| {
        let w = w.trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '.');
        w.contains('_') || w.trim_end_matches('.').contains('.')
    })
}

/// Every job kind of the suite reads as owner words in the Jobs panel and Home, and the
/// diagnostics foundation adds no job kind, phase or job error of its own (it runs no job). Every
/// job kind is listed on stderr with its words.
#[test] // spec: APP-114
fn every_df_job_kind_phase_and_error_has_owner_words() {
    let mut files = Vec::new();
    sources(Path::new(CORE_SRC), "", &mut files);
    assert!(
        files.len() > 100,
        "the core's sources: {} files",
        files.len()
    );

    // Suite-wide: every kind has words that name nothing internal.
    let scan = job_kinds(&files);
    assert!(
        scan.unread.is_empty(),
        "job kinds the scan can't read (list one passed through from a variable in PASSED_THROUGH, \
         with its reason): {:?}",
        scan.unread
    );
    let kinds = scan.kinds;
    for must in ["comfy.prompt", "test.job", "assistant_task"] {
        assert!(
            kinds.iter().any(|(k, _)| k == must),
            "the scan finds {must}: {kinds:?}"
        );
    }
    for (kind, file) in &kinds {
        let word = lil_qt::format::kind_word(kind);
        eprintln!("job kind {kind} ({file}): {word:?}");
        let word = word.unwrap_or_else(|| {
            panic!("{kind} ({file}) has no words: the Jobs panel would show its raw name")
        });
        assert!(
            !names_internal(word),
            "{kind}'s words name something internal: {word}"
        );
    }

    // The diagnostics foundation's own parts: no job kind, no phase, no job error.
    let own: Vec<&(String, String)> = files
        .iter()
        .filter(|(f, _)| is_diagnostics_source(f))
        .collect();
    for s in DIAGNOSTICS_SOURCES {
        assert!(
            own.iter()
                .any(|(f, _)| f.starts_with(s.trim_end_matches('/'))),
            "{s} is one of the core's sources"
        );
    }
    let own_kinds: Vec<&(String, String)> = kinds
        .iter()
        .filter(|(_, f)| is_diagnostics_source(f))
        .collect();
    assert!(
        own_kinds.is_empty(),
        "a diagnostics job kind: {own_kinds:?}"
    );
    for (file, text) in own {
        for job_part in [
            "impl JobHandler for",
            "JobSpec {",
            "set_phase(",
            "set_phase_if_queued(",
            "JobFailure",
        ] {
            assert!(
                !text.contains(job_part),
                "{file} runs a job ({job_part}): give its kind, phases and errors owner words, \
                 and check them here"
            );
        }
    }
}

#[test] // spec: APP-114
fn the_internal_name_check_finds_codes_and_snake_case() {
    assert!(names_internal("backup.run"));
    assert!(names_internal("the assistant_task job"));
    assert!(!names_internal("ComfyUI prompt"));
    assert!(!names_internal("Node pack install."));
}

#[test] // spec: APP-114
fn a_shorthand_kind_on_one_line_is_unread_as_on_several() {
    let unread = |text: &str| {
        let files = vec![("sample/spec.rs".to_string(), text.to_string())];
        job_kinds(&files).unread
    };
    let one_line = unread("fn f(base: JobSpec) { let s = JobSpec { kind, ..base }; }\n");
    assert_eq!(
        one_line,
        [("sample/spec.rs".to_string(), "kind".to_string())]
    );
    let several = unread(
        "fn f(base: JobSpec) {\n    let s = JobSpec {\n        kind,\n        ..base\n    };\n}\n",
    );
    assert_eq!(several, one_line);
    // A field that only ends in `kind` is no shorthand.
    assert!(unread("let s = JobSpec { caller_kind, ..base };\n").is_empty());
}
