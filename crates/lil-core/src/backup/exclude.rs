//! What a backup leaves out (OPS-071, OPS-072; Appendix L "What a backup holds"): one function,
//! [`list`], with one test row per line of both rules.
//!
//! A run backs up the workspace folder, the settings folder, the stage and the live folders of
//! the workspace's local data (Appendix L): the local data folders themselves are never backed
//! up whole, so most of OPS-072's list is out because no backed-up folder holds it. [`list`]
//! names each of them all the same, so a later change of what is backed up can't bring one in.
//!
//! Each line is a restic `--iexclude` pattern (Windows paths compare without case): an
//! absolute path, where a `[` of the path is written `[[]` (restic reads `[` as the start of a
//! character class; `*` and `?` can't be in a Windows path), and `*` only where the rule means
//! any name. A folder's pattern leaves out the folder and everything in it.

use std::path::Path;

use lil_platform::Env;

/// The restic `--iexclude` patterns of a backup of `workspace` (module docs), in the order of
/// OPS-071 then OPS-072 and Appendix L:
/// - the workspace's `.lilith\core.lock`, `.lilith\staging` and `.git\*.lock` (OPS-071);
/// - `index.db` in the workspace's local data folder and `telemetry.db` in the local data
///   folder, each with its `-wal` and `-shm` files (OPS-072);
/// - the caches: the local data folder's `cache` (restic's own cache among them) and the
///   workspace's thumbnail cache `thumbs` (OPS-072);
/// - the recovery files, `recovery` (OPS-072, APP-089);
/// - the Claude Code profile folders: the suite's `claude-profiles` and your own `.claude`
///   (OPS-072, §4.6a);
/// - the local data folder's other files Appendix L names: the core's `logs`,
///   `diagnostics.db`, the bundles' `diagnostics`, the `pre-migration` copies and the notes
///   folders `dev-notes`.
///
/// Model files are out because they lie in the engines' folders, which no backup reads; the
/// set of model files with no download source is the off-site part's (reserved). The rows of
/// the workspace's local data folder are left out when that folder can't be worked out (the
/// workspace isn't there), since nothing of it is backed up then.
pub fn list(workspace: &Path, env: &Env) -> Vec<String> {
    let local = env.local_dir();
    let mut out = vec![
        pattern(&workspace.join(".lilith").join("core.lock"), ""),
        pattern(&workspace.join(".lilith").join("staging"), ""),
        pattern(&workspace.join(".git"), "*.lock"),
    ];
    let workspace_local = env.workspace_local_dir(workspace).ok();
    if let Some(wl) = &workspace_local {
        out.push(pattern(&wl.join("index.db"), "*"));
    }
    out.push(pattern(&local.join("telemetry.db"), "*"));
    out.push(pattern(&local.join("cache"), ""));
    if let Some(wl) = &workspace_local {
        out.push(pattern(&wl.join("thumbs"), ""));
    }
    out.push(pattern(&local.join("recovery"), ""));
    out.push(pattern(&env.claude_profiles_dir(), ""));
    out.push(pattern(&env.claude_default_profile_dir(), ""));
    out.push(pattern(&env.logs_dir(), ""));
    out.push(pattern(&local.join("diagnostics.db"), "*"));
    out.push(pattern(&env.diagnostics_dir(), ""));
    out.push(pattern(&env.pre_migration_dir(), ""));
    out.push(pattern(&env.dev_notes_dir(), ""));
    out
}

/// The pattern of `path` (each `[` written `[[]`) followed by `tail`: `""` for the path
/// itself, `*` to take any name that continues it, or `*.lock` for the names in it that end
/// so.
fn pattern(path: &Path, tail: &str) -> String {
    let literal = path.display().to_string().replace('[', "[[]");
    match tail {
        "" => literal,
        "*" => format!("{literal}*"),
        name => format!("{literal}\\{name}"),
    }
}

/// The lines of an `--iexclude-file` that leaves out each of `paths` exactly (the staged
/// originals, OPS-074): one pattern each, where restic also reads `$` as the start of a
/// variable's name, so each `$` of a path is written `$$`.
pub fn exactly(paths: &[std::path::PathBuf]) -> Vec<String> {
    paths
        .iter()
        .map(|p| pattern(p, "").replace('$', "$$"))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// Whether `pattern` (as [`list`] writes them) leaves out `path`: the pattern's literal part
    /// is the path or one of its folders, or with a trailing `*` any name that continues it,
    /// or with `\*.lock` a `.lock` name in the folder. Case is ignored, as `--iexclude` does.
    fn leaves_out(pattern: &str, path: &Path) -> bool {
        let path = path.display().to_string().to_lowercase();
        let pattern = pattern.replace("[[]", "[").to_lowercase();
        if let Some(folder) = pattern.strip_suffix("\\*.lock") {
            return path
                .strip_prefix(&format!("{folder}\\"))
                .is_some_and(|name| !name.contains('\\') && name.ends_with(".lock"));
        }
        if let Some(start) = pattern.strip_suffix('*') {
            return path.starts_with(start);
        }
        path == pattern || path.starts_with(&format!("{pattern}\\"))
    }

    fn left_out(list: &[String], path: &Path) -> bool {
        list.iter().any(|p| leaves_out(p, path))
    }

    /// One row per line of OPS-071's and OPS-072's lists (and Appendix L's other local data
    /// files): each is left out, while the files next to it stay in.
    #[test] // spec: OPS-071, OPS-072
    fn each_line_of_ops_071_and_ops_072_is_left_out() {
        let env = lil_testkit::TestEnv::new();
        let ws = env.make_workspace("ws [one]");
        let list = list(&ws, &env.env);
        let local = env.env.local_dir();
        let wl = env.env.workspace_local_dir(&ws).unwrap();
        let rows: [(&str, PathBuf); 18] = [
            // OPS-071: the workspace, but these.
            ("core.lock", ws.join(".lilith").join("core.lock")),
            ("staging", ws.join(".lilith").join("staging").join("x.tmp")),
            ("git locks", ws.join(".git").join("index.lock")),
            ("git ref locks", ws.join(".git").join("HEAD.lock")),
            // OPS-072.
            ("index.db", wl.join("index.db")),
            ("index.db-wal", wl.join("index.db-wal")),
            ("telemetry.db", local.join("telemetry.db")),
            ("telemetry.db-shm", local.join("telemetry.db-shm")),
            ("caches", local.join("cache").join("restic").join("x")),
            (
                "thumbnail cache",
                wl.join("thumbs").join("ab").join("x.png"),
            ),
            (
                "recovery files",
                local.join("recovery").join("lil-image").join("a"),
            ),
            (
                "Claude Code profiles",
                env.env.claude_profiles_dir().join("p1").join("x.json"),
            ),
            (
                "your Claude Code profile",
                env.env.claude_default_profile_dir().join("x.json"),
            ),
            // Appendix L's other local data files.
            ("logs", env.env.logs_dir().join("core.log")),
            ("diagnostics.db", local.join("diagnostics.db")),
            ("bundles", env.env.diagnostics_dir().join("b.zip")),
            (
                "pre-migration copies",
                env.env.pre_migration_dir().join("a"),
            ),
            ("notes", env.env.dev_notes_dir().join("n.md")),
        ];
        for (row, path) in &rows {
            assert!(
                left_out(&list, path),
                "{row}: {} in {list:#?}",
                path.display()
            );
        }
        for kept in [
            ws.join("lilith.yaml"),
            ws.join(".git").join("HEAD"),
            ws.join(".git").join("objects").join("x.lock"),
            ws.join(".lilith").join("other"),
            ws.join(".trash").join("a.png"),
            wl.join("snapshots").join("c1"),
            wl.join("assistant").join("c.jsonl"),
            wl.join("picks").join("thumbs").join("a.png"),
            env.env.data_dir().join("suite.toml"),
        ] {
            assert!(!left_out(&list, &kept), "{} is kept", kept.display());
        }
    }

    /// A `[` in a folder's name is written `[[]`, so restic reads it as itself.
    #[test] // spec: OPS-071
    fn a_bracket_in_a_path_is_escaped() {
        assert_eq!(
            pattern(Path::new(r"C:\w [a]\x"), ""),
            r"C:\w [[]a]\x".to_string()
        );
        assert_eq!(
            pattern(Path::new(r"C:\w\.git"), "*.lock"),
            r"C:\w\.git\*.lock"
        );
        assert_eq!(
            exactly(&[PathBuf::from(r"C:\[x]\m.json"), PathBuf::from(r"C:\a$b\c")]),
            [r"C:\[[]x]\m.json".to_string(), r"C:\a$$b\c".to_string()]
        );
    }
}
