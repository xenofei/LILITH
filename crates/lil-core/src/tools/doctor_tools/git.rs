//! `workspace.doctor`'s git checks: the repository and its own settings, the LFS baseline block,
//! the pre-commit size guard and the binaries outside Git LFS (the doctor's module docs say what
//! each reports).

use std::collections::HashSet;
use std::ffi::OsString;
use std::time::Duration;

use super::{Doctor, DoctorCheck, FIXED, INFO, NO_OPTIONAL_LOCKS, OK, PROBLEM, SKIPPED, step};
use crate::store::git_config::{GIT_FLOOR, GitFailure, GitRunError, RepoConfig};
use crate::store::{Store, Writer, WsPath};
use crate::tools::workspace_tools::{
    HookState, LFS_BEGIN, LFS_CLASSES, LFS_END, LfsBlock, hook_state, lfs_block, with_lfs_block,
    write_hook,
};

/// What a pass's one read of the repository's config gave ([`Store::repo_config`]); `None`
/// when the workspace isn't a git repository.
pub(super) type ConfigRead = Option<Result<RepoConfig, GitFailure>>;

pub(super) async fn read_config(d: &Doctor, store: &Store) -> ConfigRead {
    // One that can't be looked at is git's to judge.
    if matches!(store.root().join(".git").try_exists(), Ok(false)) {
        return None;
    }
    Some(store.repo_config(&d.git_env, d.git_limit).await)
}

/// Check `id` when git gave no answer: it wasn't looked at, so it is `skipped` (module docs).
fn git_silent(id: &str, e: &GitRunError) -> DoctorCheck {
    let detail = match e {
        GitRunError::Missing => "this wasn't checked: git isn't on PATH — install Git for \
             Windows, then run lil doctor again; skipped"
            .to_string(),
        GitRunError::Start(e) => format!(
            "this wasn't checked: git couldn't be started — repair or reinstall Git for \
             Windows, then run lil doctor again; skipped: {e}"
        ),
        GitRunError::TimedOut => "this wasn't checked: git didn't answer in time, which happens \
             on a busy PC, and nothing is known to be wrong; skipped"
            .to_string(),
    };
    DoctorCheck::new(id, SKIPPED, detail)
}

/// Check `id` when the config couldn't be read: `git.repository` says what git said.
fn config_unread(id: &str, e: &GitFailure) -> DoctorCheck {
    match e {
        GitFailure::Run(e) => git_silent(id, e),
        GitFailure::Said(_) => DoctorCheck::new(
            id,
            SKIPPED,
            "this wasn't checked: git can't read this repository, as the check git.repository \
             says; skipped",
        ),
    }
}

/// `git.repository`, `git.core_longpaths`, `git.lfs_setlockablereadonly`, `git.core_autocrlf`.
pub(super) async fn git_checks(
    d: &Doctor,
    store: &Store,
    config: &ConfigRead,
    fix: bool,
) -> Vec<DoctorCheck> {
    const LONG_PATHS: &str = "git.core_longpaths";
    const LOCKABLE: &str = "git.lfs_setlockablereadonly";
    const AUTOCRLF: &str = "git.core_autocrlf";
    const GIT_IDS: [&str; 3] = [LONG_PATHS, LOCKABLE, AUTOCRLF];
    let Some(config) = config else {
        let mut checks = vec![DoctorCheck::new(
            "git.repository",
            OK,
            "not a git repository; git checks skipped",
        )];
        checks.extend(
            GIT_IDS
                .iter()
                .map(|id| DoctorCheck::new(id, OK, "not a git repository; skipped")),
        );
        return checks;
    };
    let repository = match config {
        Err(GitFailure::Run(e)) => git_silent("git.repository", e),
        Err(GitFailure::Said(said)) => DoctorCheck::new(
            "git.repository",
            PROBLEM,
            format!(
                "git can't read this repository, so nothing of it was checked — repair what git \
                 names, then run lil doctor again (Git {}.{}.{} or later is needed): {said}",
                GIT_FLOOR.0, GIT_FLOOR.1, GIT_FLOOR.2
            ),
        ),
        Ok(_) => DoctorCheck::new("git.repository", OK, "the workspace is a git repository"),
    };
    let config = match config {
        Ok(config) => config,
        Err(e) => {
            let unread = GIT_IDS.iter().map(|id| config_unread(id, e));
            return std::iter::once(repository).chain(unread).collect();
        }
    };
    let (long, lockable) = (config.own_longpaths, config.own_lockable);
    vec![
        repository,
        step(
            LONG_PATHS,
            git_setting(d, store, LONG_PATHS, "core.longpaths", long, true, fix),
        )
        .await,
        step(
            LOCKABLE,
            git_setting(
                d,
                store,
                LOCKABLE,
                "lfs.setlockablereadonly",
                lockable,
                false,
                fix,
            ),
        )
        .await,
        autocrlf_check(AUTOCRLF, config.autocrlf.as_deref()),
    ]
}

/// One boolean of the repository's own config (`git config --local`), `current` now: `ok` when
/// it already says `want`, else set with `fix` (`fixed`) or a `problem`.
pub(super) async fn git_setting(
    d: &Doctor,
    store: &Store,
    id: &str,
    key: &str,
    current: Option<bool>,
    want: bool,
    fix: bool,
) -> DoctorCheck {
    if current == Some(want) {
        return DoctorCheck::new(
            id,
            OK,
            format!("{key} is {want} in this repository's config"),
        );
    }
    if !fix {
        return DoctorCheck::new(
            id,
            PROBLEM,
            format!("{key} isn't {want} in this repository's config — run lil doctor to set it"),
        );
    }
    let value = want.to_string();
    let args = [NO_OPTIONAL_LOCKS, "config", "--local", key, &value];
    match store.git(&args, &d.git_env, d.git_limit).await {
        Ok(out) if out.code == Some(0) => DoctorCheck::new(
            id,
            FIXED,
            format!("{key} set to {want} in this repository's config"),
        ),
        Ok(out) => DoctorCheck::new(
            id,
            PROBLEM,
            format!(
                "`git config --local {key} {want}` failed — check the repository's config file: \
                 .git\\config: {}",
                out.stderr.trim()
            ),
        ),
        // The setting was read, and is wrong.
        Err(_) => DoctorCheck::new(
            id,
            PROBLEM,
            format!(
                "{key} isn't {want} in this repository's config, and git didn't answer when it \
                 was set — run lil doctor again"
            ),
        ),
    }
}

/// `git.core_autocrlf`: the effective `value` (every config the core's git reads), report only.
fn autocrlf_check(id: &str, value: Option<&str>) -> DoctorCheck {
    let Some(value) = value.map(str::to_ascii_lowercase) else {
        return DoctorCheck::new(id, OK, "core.autocrlf is not set");
    };
    let effect = match value.as_str() {
        "true" => "git gives text files outside projects/ CRLF line endings on checkout",
        "input" => "git turns CRLF into LF in text files outside projects/ when they are committed",
        _ => return DoctorCheck::new(id, OK, format!("core.autocrlf is {value}")),
    };
    DoctorCheck::new(
        id,
        PROBLEM,
        format!(
            "core.autocrlf is {value}, so {effect} (projects/ itself is kept as is by \
             `projects/** -text`) — run lil doctor in a terminal; it asks before it sets \
             core.autocrlf=false for this repository only"
        ),
    )
}

// ---------------------------------------------------------------------------------------------
// The LFS baseline and the size guard (ARCH-086; P4b-R31).
// ---------------------------------------------------------------------------------------------

/// The offer that adds the LFS baseline block, as `lfs.baseline` names it.
const LFS_OFFER: &str = "lfs_baseline";
/// The offer that installs the pre-commit hook, as `git.pre_commit` names it.
const HOOK_OFFER: &str = "pre_commit";

/// `lfs.baseline`: `ok` with the block, a `problem` offering [`LFS_OFFER`] without either
/// marker line (added, as [`Writer::Doctor`]'s write, only when `offered`), a `problem` to repair
/// by hand with only one marker line or the two out of order.
pub(super) async fn lfs_check(store: &Store, offered: bool) -> DoctorCheck {
    const ID: &str = "lfs.baseline";
    let rel = WsPath::parse(".gitattributes").expect("the doctor's file names are valid");
    let text = match store.read(&rel).await {
        Ok(Some(bytes)) => match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(_) => {
                return DoctorCheck::new(
                    ID,
                    PROBLEM,
                    ".gitattributes is not UTF-8 text — save it as UTF-8, then run lil doctor",
                );
            }
        },
        Ok(None) => String::new(),
        Err(e) => {
            let why = format!(".gitattributes can't be read; skipped: {e}");
            return DoctorCheck::new(ID, SKIPPED, why);
        }
    };
    match lfs_block(&text) {
        LfsBlock::Present => {
            return DoctorCheck::new(ID, OK, ".gitattributes has the LILITH LFS baseline block");
        }
        LfsBlock::Broken => {
            return DoctorCheck::new(
                ID,
                PROBLEM,
                format!(
                    ".gitattributes has only one of the LILITH LFS baseline block's marker \
                     lines, or the two out of order, so lil doctor leaves it as it is — repair \
                     the block by hand: it starts with `{LFS_BEGIN}` and ends with `{LFS_END}`"
                ),
            );
        }
        LfsBlock::Missing => {}
    }
    if !offered {
        return DoctorCheck::offering(
            ID,
            PROBLEM,
            ".gitattributes lacks the LILITH LFS baseline block, the Git LFS rows for images, \
             document chunks, thumbnails, 3D, audio, video, fonts and archives under projects/ \
             — run lil doctor in a terminal and answer y to add it",
            LFS_OFFER,
        );
    }
    match store
        .edit_text(&rel, &|current| Ok(with_lfs_block(current)), Writer::Doctor)
        .await
    {
        Ok(_) => DoctorCheck::new(
            ID,
            FIXED,
            "added the LILITH LFS baseline block to .gitattributes",
        ),
        Err(e) => DoctorCheck::new(
            ID,
            PROBLEM,
            format!(".gitattributes can't be written — run lil doctor again: {e}"),
        ),
    }
}

/// `git.pre_commit`: `ok` with the suite's hook, `info` with another hook, a set
/// `core.hooksPath` or a linked worktree (no offer), a `problem` offering [`HOOK_OFFER`] with
/// none of these (installed, create-new, only when `offered`), `skipped` without a repository
/// or when the config or the hook can't be read.
pub(super) async fn pre_commit_check(
    store: &Store,
    config: &ConfigRead,
    offered: bool,
) -> DoctorCheck {
    const ID: &str = "git.pre_commit";
    let config = match config {
        None => return DoctorCheck::new(ID, SKIPPED, "not a git repository; skipped"),
        Some(Err(e)) => return config_unread(ID, e),
        Some(Ok(config)) => config,
    };
    let state = match hook_state(store, config.hooks_path.as_deref()).await {
        Ok(state) => state,
        Err(why) => return DoctorCheck::new(ID, SKIPPED, format!("{why}; skipped")),
    };
    match state {
        HookState::Ours => DoctorCheck::new(
            ID,
            OK,
            "LILITH's pre-commit size guard is installed in .git\\hooks\\pre-commit",
        ),
        HookState::Other => DoctorCheck::new(
            ID,
            INFO,
            "another hook is installed: .git\\hooks\\pre-commit isn't LILITH's, so LILITH's \
             pre-commit size guard isn't installed; the hook is left as it is",
        ),
        HookState::HooksPath(path) => DoctorCheck::new(
            ID,
            INFO,
            format!(
                "another hook is installed: core.hooksPath is set ({path}), so git runs the \
                 hooks there, not in .git\\hooks, and LILITH's pre-commit size guard isn't \
                 installed"
            ),
        ),
        HookState::LinkedWorktree => DoctorCheck::new(
            ID,
            INFO,
            "the workspace is a linked git worktree (.git is a file), so its hooks live in the \
             main repository's git folder: install a pre-commit hook there; lil doctor installs \
             none here",
        ),
        HookState::Missing if !offered => DoctorCheck::offering(
            ID,
            PROBLEM,
            "the repository has no pre-commit hook, so nothing stops a commit of a large file \
             that isn't in Git LFS — run lil doctor in a terminal and answer y to install \
             LILITH's size guard",
            HOOK_OFFER,
        ),
        HookState::Missing => match write_hook(store.root().to_path_buf()).await {
            Ok(()) => DoctorCheck::new(
                ID,
                FIXED,
                "installed LILITH's pre-commit size guard in .git\\hooks\\pre-commit",
            ),
            Err(e) => DoctorCheck::new(
                ID,
                PROBLEM,
                format!(
                    "the pre-commit hook can't be written ({e}) — run lil doctor again: \
                     .git\\hooks\\pre-commit"
                ),
            ),
        },
    }
}

/// How many paths `git.plain_binaries` names; the rest are counted.
const PLAIN_LISTED: usize = 200;
/// A git-lfs pointer is under 1 KiB ...
const POINTER_MAX: u64 = 1024;
/// ... and starts with this line.
const POINTER_START: &[u8] = b"version https://git-lfs.github.com/spec/v1";

/// The rows of LFS baseline class `class` ([`LFS_CLASSES`]), as `.gitattributes` patterns.
pub(super) fn class_patterns(class: usize) -> Vec<String> {
    let (name, exts) = LFS_CLASSES[class];
    if exts.is_empty() {
        return vec![format!("projects/**/{name}/**")];
    }
    exts.iter()
        .flat_map(|e| [e.to_string(), e.to_uppercase()])
        .map(|e| format!("projects/**/*.{e}"))
        .collect()
}

/// The first LFS baseline class whose rows match the tracked path `path` (`/`-separated, from
/// the repository root). With `icase` (the repository's `core.ignorecase`, as git then matches
/// `.gitattributes`), letter case doesn't count; without it, a row matches its own case only,
/// so `x.Png` matches neither `*.png` nor `*.PNG`.
pub(super) fn lfs_class(path: &str, icase: bool) -> Option<usize> {
    let same = |a: &str, b: &str| {
        if icase {
            a.eq_ignore_ascii_case(b)
        } else {
            a == b
        }
    };
    let (top, rest) = path.split_once('/')?;
    if !same(top, "projects") {
        return None;
    }
    let parts: Vec<&str> = rest.split('/').collect();
    let (name, folders) = parts.split_last()?;
    LFS_CLASSES.iter().position(|(class, exts)| {
        if exts.is_empty() {
            folders.iter().any(|f| same(f, class))
        } else {
            name.rsplit_once('.').is_some_and(|(_, ext)| {
                exts.iter()
                    .any(|e| same(ext, e) || same(ext, &e.to_uppercase()))
            })
        }
    })
}

/// `git.plain_binaries` (`info`; ARCH-086): the tracked files of the baseline's classes whose
/// blob isn't a git-lfs pointer, with the command that migrates them, which it never runs.
/// `skipped` without a repository or an answering git.
pub(super) async fn plain_binaries_check(
    d: &Doctor,
    store: &Store,
    config: &ConfigRead,
) -> DoctorCheck {
    const ID: &str = "git.plain_binaries";
    let config = match config {
        None => return DoctorCheck::new(ID, SKIPPED, "not a git repository; skipped"),
        Some(Err(e)) => return config_unread(ID, e),
        Some(Ok(config)) => config,
    };
    let (plain, unchecked) = match plain_binaries(d, store, config.ignorecase).await {
        Ok(found) => found,
        Err(GitFailure::Run(e)) => return git_silent(ID, &e),
        Err(GitFailure::Said(why)) => {
            return DoctorCheck::new(ID, SKIPPED, format!("{why}; skipped"));
        }
    };
    let unchecked = if unchecked > 0 {
        format!(
            "{unchecked} tracked file(s) of these classes couldn't be checked: this clone \
             doesn't have their content (a partial clone), and lil doctor never fetches it"
        )
    } else {
        String::new()
    };
    if plain.is_empty() {
        if unchecked.is_empty() {
            return DoctorCheck::new(
                ID,
                OK,
                "no tracked file of the LFS baseline's classes is in plain git",
            );
        }
        return DoctorCheck::new(
            ID,
            INFO,
            format!(
                "no tracked file of the LFS baseline's classes that this clone has is in plain \
                 git; {unchecked}"
            ),
        );
    }
    let mut classes: Vec<usize> = plain.iter().map(|(_, class)| *class).collect();
    classes.sort_unstable();
    classes.dedup();
    let patterns: Vec<String> = classes.into_iter().flat_map(class_patterns).collect();
    let named: Vec<&str> = plain
        .iter()
        .take(PLAIN_LISTED)
        .map(|(path, _)| path.as_str())
        .collect();
    let which = if plain.len() > PLAIN_LISTED {
        format!("the first {PLAIN_LISTED} of them")
    } else {
        "the files".to_string()
    };
    let unchecked = if unchecked.is_empty() {
        unchecked
    } else {
        format!(". {unchecked}")
    };
    // The files last, on their own line: the store's path cut runs to the end of a line
    // (Appendix M "App reports").
    DoctorCheck::new(
        ID,
        INFO,
        format!(
            "{} tracked file(s) of the LFS baseline's classes are in plain git, not in Git LFS: \
             to move them and their history into LFS, run `git lfs migrate import \
             --include=\"{}\" --everything` (it rewrites the history); lil doctor never runs \
             it{unchecked}\n{which}: {}",
            plain.len(),
            patterns.join(","),
            named.join(", ")
        ),
    )
}

/// The tracked files of the baseline's classes (`git ls-files -z -s` with the classes' rows as
/// `:(glob)` pathspecs, `:(glob,icase)` with `icase`, the repository's `core.ignorecase`, since
/// git then matches `.gitattributes` without letter case) whose blob isn't a git-lfs pointer,
/// by path, with their class, and how many such files couldn't be checked. The sizes come from
/// one `git cat-file --batch-check`; only the blobs under 1 KiB are read (`git cat-file
/// --batch`) for the pointer test. Every git here runs with `GIT_NO_LAZY_FETCH=1`, so a blob
/// the repository lacks (a partial clone) is never fetched: it is left out and counted as
/// unchecked; and with `GIT_NO_REPLACE_OBJECTS=1`, so a replace ref doesn't hide the size of
/// the object actually stored (plan 4b audit, 2026-11-29).
async fn plain_binaries(
    d: &Doctor,
    store: &Store,
    icase: bool,
) -> Result<(Vec<(String, usize)>, usize), GitFailure> {
    let mut env = d.git_env.as_ref().clone();
    env.extend(
        [("GIT_NO_LAZY_FETCH", "1"), ("GIT_NO_REPLACE_OBJECTS", "1")]
            .map(|(k, v)| (OsString::from(k), OsString::from(v))),
    );
    let env = env.as_slice();
    let magic = if icase { ":(glob,icase)" } else { ":(glob)" };
    let specs: Vec<String> = (0..LFS_CLASSES.len())
        .flat_map(class_patterns)
        .map(|p| format!("{magic}{p}"))
        .collect();
    let mut args = vec![NO_OPTIONAL_LOCKS, "ls-files", "-z", "-s", "--"];
    args.extend(specs.iter().map(String::as_str));
    let listed = store.git(&args, env, d.git_limit).await?;
    if listed.code != Some(0) {
        let why = format!("`git ls-files` failed: {}", listed.stderr.trim());
        return Err(GitFailure::Said(why));
    }
    // `<mode> <oid> <stage>\t<path>`; regular files only (no links, no submodules), each path
    // once (a conflicted path has an entry per stage).
    let mut tracked: Vec<(String, String, usize)> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for entry in listed.stdout.split('\0') {
        let Some((meta, path)) = entry.split_once('\t') else {
            continue;
        };
        let mut meta = meta.split(' ');
        let (Some(mode), Some(oid)) = (meta.next(), meta.next()) else {
            continue;
        };
        if !matches!(mode, "100644" | "100755") || !seen.insert(path) {
            continue;
        }
        if let Some(class) = lfs_class(path, icase) {
            tracked.push((path.to_string(), oid.to_string(), class));
        }
    }
    if tracked.is_empty() {
        return Ok((Vec::new(), 0));
    }
    let mut oids: Vec<&str> = tracked.iter().map(|t| t.1.as_str()).collect();
    oids.sort_unstable();
    oids.dedup();
    let input: Vec<u8> = oids
        .iter()
        .flat_map(|o| format!("{o}\n").into_bytes())
        .collect();
    let checked = store
        .git_with_input(
            &[
                NO_OPTIONAL_LOCKS,
                "cat-file",
                "--batch-check=%(objectname) %(objectsize)",
            ],
            input,
            env,
            d.git_limit,
        )
        .await?;
    if checked.code != Some(0) {
        return Err(GitFailure::Said(format!(
            "`git cat-file --batch-check` failed: {}",
            String::from_utf8_lossy(&checked.stderr).trim()
        )));
    }
    let sizes: std::collections::HashMap<String, u64> = String::from_utf8_lossy(&checked.stdout)
        .lines()
        .filter_map(|l| {
            let (oid, size) = l.split_once(' ')?;
            Some((oid.to_string(), size.parse().ok()?))
        })
        .collect();
    let small: Vec<&str> = oids
        .iter()
        .copied()
        .filter(|o| sizes.get(*o).is_some_and(|s| *s < POINTER_MAX))
        .collect();
    let pointers = pointer_oids(store, &small, env, d.git_limit).await?;
    // `<oid> missing` (no size): the clone doesn't have it.
    let unchecked = tracked
        .iter()
        .filter(|(_, oid, _)| !sizes.contains_key(oid))
        .count();
    let plain = tracked
        .into_iter()
        .filter(|(_, oid, _)| sizes.contains_key(oid) && !pointers.contains(oid))
        .map(|(path, _, class)| (path, class))
        .collect();
    Ok((plain, unchecked))
}

/// Which of the blobs `oids` (each under 1 KiB) are git-lfs pointers: read with one
/// `git cat-file --batch` (`<oid> <type> <size>\n<content>\n` each).
async fn pointer_oids(
    store: &Store,
    oids: &[&str],
    env: &[(OsString, OsString)],
    limit: Duration,
) -> Result<HashSet<String>, GitFailure> {
    let mut pointers = HashSet::new();
    if oids.is_empty() {
        return Ok(pointers);
    }
    let input: Vec<u8> = oids
        .iter()
        .flat_map(|o| format!("{o}\n").into_bytes())
        .collect();
    let read = store
        .git_with_input(
            &[NO_OPTIONAL_LOCKS, "cat-file", "--batch"],
            input,
            env,
            limit,
        )
        .await?;
    if read.code != Some(0) {
        return Err(GitFailure::Said(format!(
            "`git cat-file --batch` failed: {}",
            String::from_utf8_lossy(&read.stderr).trim()
        )));
    }
    let mut rest = read.stdout.as_slice();
    while let Some(nl) = rest.iter().position(|b| *b == b'\n') {
        let header = String::from_utf8_lossy(&rest[..nl]).into_owned();
        rest = &rest[nl + 1..];
        let mut parts = header.split(' ');
        let (Some(oid), Some(_kind), Some(size)) = (parts.next(), parts.next(), parts.next())
        else {
            continue; // `<oid> missing`
        };
        let Ok(size) = size.parse::<usize>() else {
            continue;
        };
        let Some(content) = rest.get(..size) else {
            break;
        };
        if content.starts_with(POINTER_START) {
            pointers.insert(oid.to_string());
        }
        rest = rest.get(size + 1..).unwrap_or_default();
    }
    Ok(pointers)
}
