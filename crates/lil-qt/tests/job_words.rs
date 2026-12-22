//! The jobs' owner words (APP-114; P4a-R40): the Jobs panel and Home name a job by its kind's
//! words, from the one map they read (`lil_qt::format::kind_word`, QML's `JobText.kindWord`), and
//! never by an internal name such as `comfy.prompt`.
//!
//! The test reads the core's sources, as plan 6c's `every_6c_job_kind_phase_and_error_has_owner_words`
//! (`crates/lil-core/tests/backup_tools.rs` there) does: every job kind the suite runs, from each
//! job handler's `fn kind`, each `JobSpec`'s `kind` and each `<NAME>_KIND` string constant (test
//! modules aside), must have words, and words that name nothing internal. That part is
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

/// Every `.rs` file under `dir`, with its path relative to `crates/lil-core/src` (`/`
/// separated) and its text without its test module.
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
            let code = match text.find("\n#[cfg(test)]\nmod ") {
                Some(at) => text[..at].to_string(),
                None => text,
            };
            out.push((here, code));
        }
    }
}

/// The value of the string constant `name` (`const NAME: &str = "value";`) in any file.
fn const_value(files: &[(String, String)], name: &str) -> Option<String> {
    let pat = format!("const {name}: &str = \"");
    files.iter().find_map(|(_, text)| {
        let at = text.find(&pat)? + pat.len();
        let end = text[at..].find('"')?;
        Some(text[at..at + end].to_string())
    })
}

/// A kind's expression (`"comfy.prompt"` or `PROMPT_KIND`) as its string, if it is one.
fn kind_of(files: &[(String, String)], expr: &str) -> Option<String> {
    let expr = expr.trim();
    if let Some(lit) = expr.strip_prefix('"').and_then(|e| e.strip_suffix('"')) {
        return Some(lit.to_string());
    }
    let name = expr.rsplit("::").next().unwrap_or(expr);
    let is_const = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    if is_const {
        const_value(files, name)
    } else {
        None
    }
}

/// Every job kind the core's sources name: each `JobHandler`'s `fn kind`, each `JobSpec`'s
/// `kind` and each `<NAME>_KIND` string constant, with the file each is named in.
fn job_kinds(files: &[(String, String)]) -> Vec<(String, String)> {
    let mut kinds: Vec<(String, String)> = Vec::new();
    let mut add = |kind: String, file: &str| {
        if !kinds.iter().any(|(k, _)| *k == kind) {
            kinds.push((kind, file.to_string()));
        }
    };
    for (file, text) in files {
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
            if let Some(kind) = kind_of(files, &rest[..rest.find('}').unwrap()]) {
                add(kind, file);
            }
        }
        for (at, pat) in text.match_indices("JobSpec {") {
            let rest = &text[at + pat.len()..];
            let body = &rest[..rest.find('}').unwrap_or(rest.len())];
            let Some(k) = body.find("kind:") else {
                continue; // a pattern or a type, not a value
            };
            let after = &body[k + 5..];
            let expr = &after[..after.find([',', '\n']).unwrap_or(after.len())];
            if let Some(kind) = kind_of(files, expr) {
                add(kind, file);
            }
        }
        for (at, _) in text.match_indices("_KIND: &str = \"") {
            let start = text[..at].rfind(' ').unwrap() + 1;
            if let Some(kind) = const_value(files, &text[start..at + 5]) {
                add(kind, file);
            }
        }
    }
    kinds.sort();
    kinds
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
    let kinds = job_kinds(&files);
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
