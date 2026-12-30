//! Which files hold tests that run: the ones that `mod` lines reach from a crate or test root,
//! and the `tst_*.qml` files that a CMake list takes up. For the approval report (QA-021).
//!
//! **Roots** are the library, the programs and the test programs of every `Cargo.toml`, as cargo
//! finds them by their place (from edition 2018 on; `autotests = false` and the like leave them
//! out) or as the manifest names them, and an example with `test = true`; not one with
//! `test = false` or `harness = false`. `required-features` are conditions on the way.
//! **A `mod` line** counts where the compiler takes
//! it as it stands: not in a macro call or a function. `#[path]` counts, also within a `cfg_attr`.
//!
//! **What this doesn't see:** whether the workspace or CI builds the crate, a `mod` line that a
//! macro writes or `include!` brings in (such a file counts as not reached), a folder that a CMake
//! list gives to Qt Quick Test as a whole (the same), and whether that list is part of the build or
//! uses the file where it names it.

use super::super::fix_check::Texts;
use super::{ModLine, is_qml_test, read_rust};
use anyhow::Result;
use std::collections::{BTreeSet, HashMap, HashSet};

/// The files of a commit whose tests run, each with the ways that lead to it: the conditions
/// ([`super::conditions`]) on the `mod` lines of one way, and the features that its root needs.
pub(super) type Ways = HashMap<String, Vec<BTreeSet<String>>>;

/// The ways to every file that runs, of a commit with these `files`; `read` gives the texts of
/// some of them, by path.
pub(super) fn ways(files: &HashSet<&str>, read: &dyn Fn(&[&str]) -> Result<Texts>) -> Result<Ways> {
    let named = |name: &str| -> Vec<&str> {
        let is_it = |f: &&str| f.rsplit('/').next() == Some(name);
        files.iter().copied().filter(is_it).collect()
    };
    let mut out = Ways::new();
    for (list, text) in read(&named("CMakeLists.txt"))? {
        for file in qml_files(&list, &text.unwrap_or_default(), files) {
            out.insert(file, vec![BTreeSet::new()]);
        }
    }
    // Each file to follow, the folder its modules stand in, and the conditions on the way to it.
    let mut next: Vec<(String, String, BTreeSet<String>)> = Vec::new();
    for (manifest, text) in read(&named("Cargo.toml"))? {
        for (root, conditions) in roots(&manifest, &text.unwrap_or_default(), files) {
            next.push((root.clone(), folder(&root).into(), conditions));
        }
    }
    let mut lines: HashMap<String, Vec<ModLine>> = HashMap::new();
    let mut seen = HashSet::new();
    while !next.is_empty() {
        let new = next.iter().map(|(path, ..)| path.as_str());
        let new: BTreeSet<&str> = new.filter(|p| !lines.contains_key(*p)).collect();
        for (path, text) in read(&Vec::from_iter(new))? {
            lines.insert(path, mod_lines(&text.unwrap_or_default()));
        }
        for way in std::mem::take(&mut next) {
            if !seen.insert(way.clone()) {
                continue;
            }
            let (path, dir, conditions) = way;
            for line in lines.get(&path).into_iter().flatten() {
                let mut on_it = conditions.clone();
                on_it.extend(line.conditions.iter().cloned());
                let dir = line.within.iter().fold(dir.clone(), |d, m| joined(&d, m));
                // The files it may name, each with the folder of that file's own modules.
                let named = if let Some(file) = &line.file {
                    let in_module = !line.within.is_empty();
                    let file = joined(if in_module { &dir } else { folder(&path) }, file);
                    vec![(file.clone(), folder(&file).to_string())]
                } else {
                    let own = joined(&dir, &line.name);
                    vec![
                        (format!("{own}.rs"), own.clone()),
                        (format!("{own}/mod.rs"), own),
                    ]
                };
                let named = named.into_iter().map(|(f, dir)| (f, dir, on_it.clone()));
                next.extend(named.filter(|(f, ..)| files.contains(f.as_str())));
            }
            out.entry(path).or_default().push(conditions);
        }
    }
    Ok(out)
}

/// The `mod` lines of a file. Reading it token by token is slow, so a text without a `mod` before
/// a word and a semicolon isn't read.
fn mod_lines(text: &str) -> Vec<ModLine> {
    let word = |c: char| c.is_alphanumeric() || c == '_' || c.is_whitespace();
    let may_be_one = |(at, _)| text[at + 3..].trim_start_matches(word).starts_with(';');
    if text.match_indices("mod").any(may_be_one) {
        read_rust("", text).mods
    } else {
        Vec::new()
    }
}

/// The files that hold the tests cargo runs for the manifest at `path`, before their modules,
/// each with the features it needs, as conditions.
fn roots(path: &str, text: &str, files: &HashSet<&str>) -> Vec<(String, BTreeSet<String>)> {
    let manifest: toml::Table = text.parse().unwrap_or_default();
    let package = |key: &str| manifest.get("package")?.get(key);
    let package_name = package("name").and_then(toml::Value::as_str).unwrap_or("");
    let inside = path.strip_suffix("Cargo.toml").unwrap_or("");
    let mut out = Vec::new();
    for (kind, auto) in [
        ("lib", "autolib"),
        ("bin", "autobins"),
        ("test", "autotests"),
        ("example", "autoexamples"),
    ] {
        // The targets that stand where cargo looks for this kind: name and file.
        let by_place = files.iter().filter_map(|file| {
            let name = name_by_place(kind, file.strip_prefix(inside)?, package_name)?;
            Some((name, file.to_string()))
        });
        let by_place = Vec::from_iter(by_place);
        let mut unlisted = by_place.clone();
        let targets = match manifest.get(kind) {
            Some(toml::Value::Array(all)) => all.iter().collect(),
            one => Vec::from_iter(one),
        };
        for target in targets {
            let text = |key| target.get(key).and_then(toml::Value::as_str);
            let on = |key| target.get(key).and_then(toml::Value::as_bool);
            let name = text("name")
                .filter(|_| kind != "lib")
                .unwrap_or(package_name);
            let named = by_place.iter().find(|(n, _)| *n == name);
            let file = match text("path") {
                Some(path) => joined(inside, path),
                None => named.map(|(_, file)| file.clone()).unwrap_or_default(),
            };
            // A listed target takes the place of one of its name, and of one of its file.
            unlisted.retain(|(n, f)| *n != name && *f != file);
            let runs = on("test").unwrap_or(kind != "example") && on("harness") != Some(false);
            if runs && files.contains(file.as_str()) {
                let needs = target
                    .get("required-features")
                    .and_then(toml::Value::as_array);
                let needs = needs.into_iter().flatten().filter(|_| kind != "lib");
                let needs = needs.map(|feature| format!("required-features = [{feature}]"));
                out.push((file, needs.collect()));
            }
        }
        let found = package(auto).and_then(toml::Value::as_bool) != Some(false);
        if kind != "example" && found {
            out.extend(
                unlisted
                    .into_iter()
                    .map(|(_, file)| (file, BTreeSet::new())),
            );
        }
    }
    out
}

/// The name of the target of this kind that cargo sees in `file` by its place in the package.
fn name_by_place<'a>(kind: &str, file: &'a str, package: &'a str) -> Option<&'a str> {
    match (kind, &file.split('/').collect::<Vec<_>>()[..]) {
        ("lib", ["src", "lib.rs"]) | ("bin", ["src", "main.rs"]) => Some(package),
        ("bin", ["src", "bin", file])
        | ("test", ["tests", file])
        | ("example", ["examples", file]) => file.strip_suffix(".rs"),
        ("bin", ["src", "bin", dir, "main.rs"])
        | ("test", ["tests", dir, "main.rs"])
        | ("example", ["examples", dir, "main.rs"]) => Some(dir),
        _ => None,
    }
}

/// The `tst_*.qml` files that the CMake list at `path` names, or takes up with `tst_*.qml`.
fn qml_files(path: &str, text: &str, files: &HashSet<&str>) -> Vec<String> {
    let code = text.lines().map(|l| l.split('#').next().unwrap_or(""));
    let words = code.flat_map(|l| l.split(|c: char| c.is_whitespace() || "()\"".contains(c)));
    let mut out = Vec::new();
    for word in words.filter(|w| w.ends_with(".qml")) {
        let named = joined(
            folder(path),
            word.trim_start_matches("${CMAKE_CURRENT_SOURCE_DIR}/"),
        );
        let taken =
            |f: &&&str| **f == named || named.ends_with("tst_*.qml") && folder(f) == folder(&named);
        out.extend(
            files
                .iter()
                .filter(|f| is_qml_test(f))
                .filter(taken)
                .map(|f| f.to_string()),
        );
    }
    out
}

/// The folder a path stands in; empty at the top.
fn folder(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// `path` as seen from the folder `from`, with its `.` and `..` followed.
fn joined(from: &str, path: &str) -> String {
    let mut out: Vec<&str> = from.split('/').filter(|p| !p.is_empty()).collect();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                out.pop();
            }
            _ => out.push(part),
        }
    }
    out.join("/")
}

#[cfg(test)]
mod tests {
    use super::super::tests::{CLEAN, STAYS, report, said};

    const WORKS: &str = "#[test]\nfn works() {\n    assert!(two());\n}\n";

    /// What the report says when `works` leaves `tests/a.rs` and these are the files afterwards;
    /// `tests/a.rs` keeps its other test and gets `line` at its start.
    fn moved(line: &str, files: &[(&str, &str)]) -> String {
        let kept = format!("{line}{STAYS}");
        let mut new = vec![("tests/a.rs", kept.as_str())];
        new.extend(files);
        said(&[("tests/a.rs", &format!("{STAYS}\n{WORKS}"))], &new)
    }

    /// The report's lines on one test that moved to `path`.
    fn went_to(path: &str) -> String {
        format!(
            "Moved to another file without a change: 1 tests, and 0 lines with a sleep, a retry or a lint suppression.\n- `{path}`: 1 tests"
        )
    }

    #[test] // spec: QA-021
    fn a_test_moved_to_a_file_that_no_mod_line_reaches_is_a_warning() {
        for path in [
            "tests/a/dead.rs",
            "docs/a.rs",
            "src/dead.rs",
            "examples/a.rs",
        ] {
            assert_eq!(
                moved("", &[(path, WORKS)]),
                format!(
                    "Warning: no `mod` line leads from a crate or test root to `{path}`, so its 1 tests may never run\n{}",
                    went_to(path)
                )
            );
        }
        // A `mod` line in a comment, a text, a macro call or a function is none.
        for line in [
            "// mod deep { mod part; }\n",
            "const A: &str = \"mod deep { mod part; }\";\n",
            "drops! { mod deep { mod part; } }\n",
            "fn f() { mod deep { mod part; } }\n",
        ] {
            let text = moved(line, &[("tests/deep/part.rs", WORKS)]);
            assert!(text.starts_with("Warning: no `mod` line leads"), "{text}");
        }
    }

    #[test] // spec: QA-021
    fn a_file_is_reached_as_rustc_finds_it() {
        let nothing_wrong = |path: &str| format!("Nothing needs approval.\n{}", went_to(path));
        for (line, path, others) in [
            // A test program of its own, and the module files of one.
            ("", "tests/b.rs", &[][..]),
            ("", "tests/b/main.rs", &[]),
            ("mod part;\n", "tests/part/mod.rs", &[]),
            (
                "#[path = \"a/part.rs\"]\nmod part;\n",
                "tests/a/part.rs",
                &[],
            ),
            (
                "#[path = \"../other/part.rs\"]\npub(crate) mod part;\n",
                "other/part.rs",
                &[],
            ),
            ("mod deep { mod part; }\n", "tests/deep/part.rs", &[]),
            // A file that `#[path]` names finds its own modules beside it, any other one in the
            // folder of its name.
            (
                "#[path = \"a/part.rs\"]\nmod part;\n",
                "tests/a/leaf.rs",
                &[("tests/a/part.rs", "mod leaf;\n")],
            ),
            (
                "mod part;\n",
                "tests/part/leaf.rs",
                &[("tests/part.rs", "mod leaf;\n")],
            ),
            // The library, its `cfg(test)` module, a program.
            (
                "",
                "src/x/tests.rs",
                &[
                    ("src/lib.rs", "pub mod x;\n"),
                    ("src/x.rs", "#[cfg(test)]\nmod tests;\n"),
                ],
            ),
            ("", "src/bin/b.rs", &[]),
            // Targets that the manifest names.
            (
                "",
                "odd/place.rs",
                &[(
                    "Cargo.toml",
                    "[package]\nname = \"x\"\n[[test]]\nname = \"p\"\npath = \"odd/place.rs\"\n",
                )],
            ),
            (
                "",
                "examples/e.rs",
                &[(
                    "Cargo.toml",
                    "[package]\nname = \"x\"\n[[example]]\nname = \"e\"\ntest = true\n",
                )],
            ),
        ] {
            let mut files = vec![(path, WORKS)];
            files.extend(others);
            assert_eq!(moved(line, &files), nothing_wrong(path));
        }
        // A target whose tests the manifest leaves out.
        for off in [
            "[[test]]\nname = \"b\"\ntest = false\n",
            "[[test]]\nname = \"b\"\nharness = false\n",
        ] {
            let manifest = format!("[package]\nname = \"x\"\n{off}");
            let text = moved("", &[("tests/b.rs", WORKS), ("Cargo.toml", &manifest)]);
            assert!(text.starts_with("Warning: no `mod` line leads"), "{text}");
        }
    }

    /// The report's line on `works`, which stands under a new `cfg` in `path`.
    fn under(cfgs: &str, path: &str) -> String {
        format!(
            "Warning: tests in `{path}` now stand under `{cfgs}`, which they didn't before: works"
        )
    }

    #[test] // spec: QA-021
    fn a_test_moved_under_a_cfg_is_a_warning() {
        let part = "#[path = \"a/part.rs\"]\nmod part;\n";
        for (line, path, text) in [
            // On the `mod` line, the file, a module around it and a `proptest!`.
            (
                &*format!("#[cfg(any())]\n{part}"),
                "tests/a/part.rs",
                WORKS.to_string(),
            ),
            (part, "tests/a/part.rs", format!("#![cfg(any())]\n{WORKS}")),
            (
                "",
                "tests/b.rs",
                format!("#[cfg(any())]\npub(crate) mod m {{\n{WORKS}}}\n"),
            ),
            (
                "",
                "tests/b.rs",
                format!("mod m {{\n#![cfg(any())]\n{WORKS}}}\n"),
            ),
            (
                "",
                "tests/b.rs",
                format!("#[cfg(any())]\nproptest! {{\n{WORKS}}}\n"),
            ),
        ] {
            assert_eq!(
                moved(line, &[(path, &text)]),
                format!("{}\n{}", under("cfg(any())", path), went_to(path)),
                "{text}"
            );
        }
        // On the test itself it is a change too.
        assert_eq!(
            moved("", &[("tests/b.rs", &format!("#[cfg(any())]\n{WORKS}"))]),
            format!(
                "Warning: a test moved and changed: `works`, from `tests/a.rs` to `tests/b.rs`\n{}",
                under("cfg(any())", "tests/b.rs")
            )
        );
        // `cfg(test)` is no news, and a `cfg` on another item isn't the test's.
        let text = format!("#[cfg(any())]\nuse a::b;\n#[cfg(test)]\nmod tests {{\n{WORKS}}}\n");
        assert_eq!(
            moved("", &[("tests/b.rs", &text)]),
            format!("Nothing needs approval.\n{}", went_to("tests/b.rs"))
        );
    }

    #[test] // spec: QA-021
    fn a_cfg_that_was_there_before_the_move_is_no_warning() {
        let old = format!("#![cfg(windows)]\n{STAYS}\n{WORKS}");
        let new = format!("#![cfg(windows)]\n#[path = \"a/part.rs\"]\nmod part;\n{STAYS}");
        assert_eq!(
            said(
                &[("tests/a.rs", &old)],
                &[("tests/a.rs", &new), ("tests/a/part.rs", WORKS)]
            ),
            format!("Nothing needs approval.\n{}", went_to("tests/a/part.rs"))
        );
    }

    #[test] // spec: QA-021
    fn a_test_put_under_a_cfg_in_place_is_a_warning() {
        let path = "tests/a.rs";
        let module = |cfg: &str| format!("{cfg}mod m {{\n{WORKS}}}\n");
        for (old, new) in [
            (WORKS.to_string(), format!("#[cfg(any())]\n{WORKS}")),
            (WORKS.to_string(), format!("#![cfg(any())]\n{WORKS}")),
            (module(""), module("#[cfg(any())]\n")),
            (module(""), module("#[cfg_attr(all(), cfg(any()))]\n")),
        ] {
            let text = said(&[(path, &old)], &[(path, &new)]);
            let cfg = if new.contains("cfg_attr") {
                "cfg_attr(all(),cfg(any()))"
            } else {
                "cfg(any())"
            };
            assert_eq!(text, under(cfg, path), "{new}");
            // The other way round it stands more freely.
            let text = said(&[(path, &new)], &[(path, &old)]);
            assert!(!text.contains("Warning"), "{text}");
        }
    }

    #[test] // spec: QA-021
    fn a_test_in_a_macro_call_or_a_function_is_a_warning() {
        let within = |open: &str| format!("{open} {{\n{WORKS}}}\n");
        let warning = "Warning: tests in `tests/b.rs` stand in a macro call or a function, where nothing says that they run: works";
        for open in ["drops!", "fn nobody()", "const _: () ="] {
            assert_eq!(
                moved("", &[("tests/b.rs", &within(open))]),
                format!("{warning}\n{}", went_to("tests/b.rs"))
            );
        }
        // One that stood in such a place before is no news.
        let path = "tests/b.rs";
        assert_eq!(
            said(
                &[(path, &within("fn one()"))],
                &[(path, &within("fn two()"))]
            ),
            CLEAN
        );
    }

    /// What the report says when these files change and `path`, with two tests, doesn't.
    fn beside(path: &str, old: &[(&str, &str)], new: &[(&str, &str)]) -> String {
        let text = format!("{STAYS}\n{WORKS}");
        said(&[&[(path, text.as_str())], old].concat(), new)
    }

    #[test] // spec: QA-021
    fn an_untouched_file_that_nothing_leads_to_any_more_is_a_warning() {
        let manifest = |more: &str| format!("[package]\nname = \"x\"\n{more}");
        let off = manifest("[[test]]\nname = \"b\"\ntest = false\n");
        let no_harness = manifest("[[test]]\nname = \"b\"\nharness = false\n");
        for (path, old, new) in [
            // Its `mod` line went, or the one of the file that leads there.
            (
                "src/part.rs",
                &[("src/lib.rs", "mod part;\n")][..],
                &[("src/lib.rs", "\n")][..],
            ),
            (
                "src/a/part.rs",
                &[("src/lib.rs", "mod a;\n"), ("src/a.rs", "mod part;\n")],
                &[("src/lib.rs", "// mod a;\n")],
            ),
            // The manifest leaves its program out.
            ("tests/b.rs", &[], &[("Cargo.toml", &off)]),
            ("tests/b.rs", &[], &[("Cargo.toml", &no_harness)]),
        ] {
            assert_eq!(
                beside(path, old, new),
                format!(
                    "Warning: no `mod` line leads from a crate or test root to `{path}`, so its 2 tests may never run"
                )
            );
        }
        // A file without a test loses nothing.
        let old = [
            ("src/lib.rs", "mod part;\n"),
            ("src/part.rs", "pub fn a() {}\n"),
        ];
        assert_eq!(said(&old, &[("src/lib.rs", "\n")]), CLEAN);
    }

    /// As cargo itself showed for each of these manifests (`cargo metadata`, `cargo test`).
    #[test] // spec: QA-021
    fn a_manifest_decides_which_files_are_programs() {
        let part = ("src/lib.rs", "mod part;\n");
        for (path, package, targets, runs) in [
            // Nothing is taken up by its place any more, unless the manifest lists it.
            ("tests/b.rs", "autotests = false", "", false),
            ("tests/b/main.rs", "autotests = false", "", false),
            ("src/bin/b.rs", "autobins = false", "", false),
            ("src/main.rs", "autobins = false", "", false),
            ("src/part.rs", "autolib = false", "", false),
            (
                "tests/b.rs",
                "autotests = false",
                "[[test]]\nname = \"b\"",
                true,
            ),
            (
                "tests/b/main.rs",
                "autotests = false",
                "[[test]]\nname = \"b\"",
                true,
            ),
            (
                "src/main.rs",
                "autobins = false",
                "[[bin]]\nname = \"x\"",
                true,
            ),
            (
                "src/part.rs",
                "autolib = false",
                "[lib]\nname = \"y\"",
                true,
            ),
            ("tests/b.rs", "autobins = false", "", true),
            // The target of that name is another file.
            ("src/part.rs", "", "[lib]\npath = \"odd/new.rs\"", false),
            (
                "src/main.rs",
                "",
                "[[bin]]\nname = \"x\"\npath = \"odd/new.rs\"",
                false,
            ),
            (
                "tests/b.rs",
                "",
                "[[test]]\nname = \"b\"\npath = \"odd/new.rs\"",
                false,
            ),
            (
                "tests/b.rs",
                "",
                "[[test]]\nname = \"z\"\npath = \"odd/new.rs\"",
                true,
            ),
            // The file has another name now.
            (
                "tests/b.rs",
                "",
                "[[test]]\nname = \"z\"\npath = \"tests/b.rs\"",
                true,
            ),
            (
                "tests/b.rs",
                "",
                "[[test]]\nname = \"z\"\npath = \"tests/b.rs\"\ntest = false",
                false,
            ),
            (
                "src/main.rs",
                "",
                "[[bin]]\nname = \"x\"\ntest = false",
                false,
            ),
            // Two targets in one file, one of them with tests.
            (
                "tests/b.rs",
                "",
                "[[test]]\nname = \"z\"\npath = \"tests/b.rs\"\ntest = false\n[[test]]\nname = \"b\"",
                true,
            ),
        ] {
            let manifest = format!("[package]\nname = \"x\"\n{package}\n{targets}\n");
            let new = [("Cargo.toml", manifest.as_str()), ("odd/new.rs", "\n")];
            let expected = if runs {
                CLEAN.to_string()
            } else {
                format!(
                    "Warning: no `mod` line leads from a crate or test root to `{path}`, so its 2 tests may never run"
                )
            };
            assert_eq!(beside(path, &[part], &new), expected, "{manifest}");
        }
        // A test that moves to a place that the manifest has never taken up.
        let manifest = "[package]\nname = \"x\"\nautotests = false\n[[test]]\nname = \"a\"\n";
        let text = said(
            &[
                ("Cargo.toml", manifest),
                ("tests/a.rs", &format!("{STAYS}\n{WORKS}")),
            ],
            &[("tests/a.rs", STAYS), ("tests/b.rs", WORKS)],
        );
        assert!(text.starts_with("Warning: no `mod` line leads"), "{text}");
    }

    #[test] // spec: QA-021
    fn a_target_that_newly_needs_a_feature_is_a_warning() {
        let needs = |features: &str| {
            format!(
                "[package]\nname = \"x\"\n[[test]]\nname = \"b\"\nrequired-features = {features}\n"
            )
        };
        let change = |path: &str, old: &str, new: &str| {
            beside(
                path,
                &[
                    ("Cargo.toml", &needs(old)),
                    ("tests/b.rs", "#[path = \"b/part.rs\"]\nmod part;\n"),
                ],
                &[("Cargo.toml", &needs(new))],
            )
        };
        let path = "tests/b/part.rs";
        let now = |feature: &str| {
            format!(
                "Warning: tests in `{path}` now stand under `required-features = [\"{feature}\"]`, which they didn't before: stays, works"
            )
        };
        assert_eq!(change(path, "[]", "[\"f\"]"), now("f"));
        assert_eq!(change(path, "[\"f\"]", "[\"g\", \"f\"]"), now("g"));
        for (old, new) in [
            ("[\"f\"]", "[ \"f\" ] # why"),
            ("[\"f\", \"g\"]", "[\"g\"]"),
            ("[\"f\"]", "[]"),
        ] {
            assert_eq!(change(path, old, new), CLEAN);
        }
    }

    #[test] // spec: QA-021
    fn an_untouched_file_whose_mod_line_gets_a_cfg_is_a_warning() {
        let path = "src/a/part.rs";
        let now_under = |cfg: &str| {
            format!(
                "Warning: tests in `{path}` now stand under `{cfg}`, which they didn't before: stays, works"
            )
        };
        let leads = ("src/a.rs", "mod part;\n");
        for new in [
            ("src/a.rs", "#[cfg(any())]\nmod part;\n"),
            ("src/lib.rs", "#[cfg(any())]\nmod a;\n"),
        ] {
            assert_eq!(
                beside(path, &[("src/lib.rs", "mod a;\n"), leads], &[new]),
                now_under("cfg(any())")
            );
        }
        // Two programs take it up, one of them under a condition: only that one is left.
        let main = ("src/main.rs", "#[cfg(windows)]\nmod a;\n");
        assert_eq!(
            beside(
                path,
                &[("src/lib.rs", "mod a;\n"), main, leads],
                &[("src/lib.rs", "\n")]
            ),
            now_under("cfg(windows)")
        );
        // A `cfg(test)`, or one that goes, is no loss.
        for (old, new) in [
            ("mod a;\n", "#[cfg(test)]\nmod a;\n"),
            ("#[cfg(any())]\nmod a;\n", "mod a;\n"),
        ] {
            assert_eq!(
                beside(path, &[("src/lib.rs", old), leads], &[("src/lib.rs", new)]),
                CLEAN
            );
        }
    }

    #[test] // spec: QA-021
    fn an_untouched_file_that_another_file_takes_up_is_no_warning() {
        let elsewhere = "#[path = \"part.rs\"]\nmod renamed;\n";
        assert_eq!(
            beside(
                "src/part.rs",
                &[
                    ("src/lib.rs", "mod part;\nmod other;\n"),
                    ("src/other.rs", "\n")
                ],
                &[("src/lib.rs", "mod other;\n"), ("src/other.rs", elsewhere)],
            ),
            CLEAN
        );
    }

    /// No changed file holds a test here.
    #[test] // spec: QA-021
    fn a_change_of_one_mod_line_is_judged_in_a_repository() {
        assert_eq!(
            report(
                &[("src/lib.rs", "mod part;\n"), ("src/part.rs", STAYS)],
                &[("src/lib.rs", "// mod part;\n")],
            ),
            "Warning: no `mod` line leads from a crate or test root to `src/part.rs`, so its 1 tests may never run"
        );
    }

    #[test] // spec: QA-021
    fn an_untouched_qml_file_that_no_cmake_list_takes_up_any_more_is_a_warning() {
        let path = "ui/tst_a.qml";
        let test = "TestCase {\n    function test_a() {\n        verify(true)\n    }\n}\n";
        let list = (
            "ui/CMakeLists.txt",
            "lil_qml_test(a tst_a.qml)\nlil_qml_test(b tst_b.qml)\n",
        );
        assert_eq!(
            said(
                &[(path, test), list],
                &[(list.0, "lil_qml_test(b tst_b.qml)\n")]
            ),
            format!("Warning: no CMake list takes up `{path}`, so its 1 tests may never run")
        );
        let glob = "file(GLOB all ${CMAKE_CURRENT_SOURCE_DIR}/tst_*.qml)\n";
        assert_eq!(said(&[(path, test), list], &[(list.0, glob)]), CLEAN);
    }

    #[test] // spec: QA-021
    fn a_qml_test_moved_where_no_cmake_list_takes_it_up_is_a_warning() {
        let case = |tests: &str| format!("TestCase {{\n{tests}}}\n");
        let test = |name: &str| format!("    function {name}() {{\n        verify(true)\n    }}\n");
        let list = "# ui/dead/tst_*.qml\nfile(GLOB found ${CMAKE_CURRENT_SOURCE_DIR}/tst_*.qml\n    ${CMAKE_CURRENT_SOURCE_DIR}/../bench/tst_*.qml)\nlil_qml_test(named named/tst_c.qml)\n";
        let to = |path: &str| {
            said(
                &[
                    ("ui/CMakeLists.txt", list),
                    ("ui/tst_a.qml", &case(&(test("test_a") + &test("test_b")))),
                ],
                &[
                    ("ui/tst_a.qml", &case(&test("test_a"))),
                    (path, &case(&test("test_b"))),
                ],
            )
        };
        for path in ["ui/tst_b.qml", "bench/tst_b.qml", "ui/named/tst_c.qml"] {
            assert_eq!(
                to(path),
                format!("Nothing needs approval.\n{}", went_to(path))
            );
        }
        let path = "ui/dead/tst_b.qml";
        assert_eq!(
            to(path),
            format!(
                "Warning: no CMake list takes up `{path}`, so its 1 tests may never run\n{}",
                went_to(path)
            )
        );
    }
}
