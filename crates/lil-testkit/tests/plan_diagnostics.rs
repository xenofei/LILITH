//! Build check 7 (QA-122; plan DF, PDF-R2): every feature plan lists the diagnostics it adds.
//!
//! A feature plan is any `docs/superpowers/plans/*.md` except the roadmap ([`ROADMAP`]) and the
//! plans written before this check ([`WRITTEN_BEFORE`], a list that only shrinks: a listed file
//! that is gone, or that now has the section, fails the test until its row is removed).
//!
//! A plan has the section ([`diagnostics_section`]) when a line, outside code fences, is exactly
//! [`HEADING`] (trailing spaces aside), and the section under it, up to the next `#` or `##`
//! heading, has at least one line that is neither blank nor a rule (`---`, `***`, `___`): the
//! plan's events, error codes, detectors and diagnostics checks, or "None.".

use std::path::{Path, PathBuf};

/// The heading a feature plan's diagnostics section starts with.
const HEADING: &str = "## Diagnostics this plan adds";

/// The roadmap is not a feature plan.
const ROADMAP: &str = "2026-10-12-roadmap.md";

/// The plans written before this check, without the section. Only ever remove rows.
const WRITTEN_BEFORE: &[&str] = &[
    "2026-10-12-m0-spikes.md",
    "2026-10-13-plan-1-repo-foundation.md",
    "2026-10-15-plan-2a-core-platform-i.md",
    "2026-10-16-plan-2b-core-platform-i-b.md",
    "2026-10-17-lilith-rename.md",
    "2026-10-18-plan-3-core-platform-ii.md",
    "2026-10-21-plan-4a-shell-and-plumbing.md",
    "2026-11-04-plan-4b-core.md",
    "2026-12-04-plan-4c-panels.md",
    "2026-12-14-plan-4e-point-and-note.md",
];

fn plans_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/superpowers/plans")
}

/// Whether a line opens or closes a code fence.
fn is_fence(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("```") || t.starts_with("~~~")
}

/// Whether a line is a level-1 or level-2 heading.
fn is_top_heading(line: &str) -> bool {
    line.starts_with("# ") || line.starts_with("## ")
}

/// Whether a line is a thematic break (`---`, `***`, `___`).
fn is_rule(line: &str) -> bool {
    let t: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    t.len() >= 3 && ['-', '*', '_'].iter().any(|&c| t.chars().all(|x| x == c))
}

/// `Ok` when `text` has the diagnostics section with something in it; `Err` says what's wrong.
fn diagnostics_section(text: &str) -> Result<(), String> {
    let mut in_fence = false;
    let mut in_section = false;
    let mut found = false;
    for line in text.lines() {
        if is_fence(line) {
            in_fence = !in_fence;
            if in_section {
                return Ok(());
            }
            continue;
        }
        if in_fence {
            continue;
        }
        if in_section {
            if is_top_heading(line) {
                break;
            }
            if !line.trim().is_empty() && !is_rule(line) {
                return Ok(());
            }
        } else if line.trim_end() == HEADING {
            in_section = true;
            found = true;
        }
    }
    if found {
        Err(format!(
            "its \"{HEADING}\" section is empty: list the events, error codes, detectors and diagnostics checks the plan adds, or write \"None.\""
        ))
    } else {
        Err(format!(
            "it has no line \"{HEADING}\": add the section listing the events, error codes, detectors and diagnostics checks the plan adds, or \"None.\""
        ))
    }
}

/// Every `*.md` file directly in the plans folder, by file name.
fn plan_files() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir(plans_dir()).expect("the plans folder") {
        let path = entry.unwrap().path();
        if path.is_file() && path.extension().is_some_and(|e| e == "md") {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let text = std::fs::read_to_string(&path).expect("a plan is UTF-8");
            out.push((name, text));
        }
    }
    out.sort();
    out
}

#[test] // spec: QA-122
fn feature_plans_list_their_diagnostics() {
    let plans = plan_files();
    let mut problems = Vec::new();
    let mut checked = Vec::new();
    for (name, text) in &plans {
        if name == ROADMAP {
            continue;
        }
        let section = diagnostics_section(text);
        if WRITTEN_BEFORE.contains(&name.as_str()) {
            if section.is_ok() {
                problems.push(format!(
                    "{name} now has its \"{HEADING}\" section: remove it from WRITTEN_BEFORE"
                ));
            }
            continue;
        }
        checked.push(name.as_str());
        if let Err(why) = section {
            problems.push(format!("{name}: {why}"));
        }
    }
    for listed in WRITTEN_BEFORE {
        if !plans.iter().any(|(n, _)| n == listed) {
            problems.push(format!(
                "{listed} is in WRITTEN_BEFORE but no longer exists: remove its row"
            ));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    // This plan's own section is checked, so the test is never empty.
    assert!(
        checked.contains(&"2026-12-19-plan-df-diagnostics-foundation.md"),
        "{checked:?}"
    );
}

#[test] // spec: QA-122
fn the_section_is_found_and_checked_on_fixture_text() {
    let with = "# Plan X\n\n## Goal\n\nThings.\n\n## Diagnostics this plan adds\n\n- **Events:** `x_changed`.\n\n---\n\n## Part A\n";
    assert_eq!(diagnostics_section(with), Ok(()));
    assert_eq!(
        diagnostics_section("# Plan X\n\n## Diagnostics this plan adds  \nNone.\n"),
        Ok(())
    );

    // A fixture plan without the section fails.
    let without = "# Plan X\n\n## Goal\n\nThings.\n\n## Part A\n\n### Task 1\n";
    assert!(
        diagnostics_section(without)
            .unwrap_err()
            .contains("has no line \"## Diagnostics this plan adds\""),
    );
    // Only the exact heading, outside code fences, counts.
    for not_it in [
        "# Plan X\n\n## Diagnostics this plan adds (later)\n\nNone.\n",
        "# Plan X\n\n### Diagnostics this plan adds\n\nNone.\n",
        "# Plan X\n\nA heading \"## Diagnostics this plan adds\" lists them.\n",
        "# Plan X\n\n```markdown\n## Diagnostics this plan adds\n\nNone.\n```\n",
    ] {
        assert!(diagnostics_section(not_it).is_err(), "{not_it}");
    }
    // An empty section fails: nothing but blanks and a rule before the next heading.
    for empty in [
        "# Plan X\n\n## Diagnostics this plan adds\n\n---\n\n## Part A\n\nThings.\n",
        "# Plan X\n\n## Diagnostics this plan adds\n\n",
    ] {
        assert!(
            diagnostics_section(empty).unwrap_err().contains("is empty"),
            "{empty}"
        );
    }
    // A level-3 heading inside the section is content.
    assert_eq!(
        diagnostics_section("## Diagnostics this plan adds\n### Events\n"),
        Ok(())
    );
}
