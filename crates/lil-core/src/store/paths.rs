//! Workspace-relative paths (CORE-040), the paths the store never writes (ARCH-082,
//! CORE-026), the instruction-file names only you write (CORE-040; P4b-R29) and the ones the
//! trash never touches (ARCH-058), each also checked by its long form so an 8.3 short name
//! can't get past them.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use lil_platform::names::{LEGACY_WORKSPACE_DIR, is_workspace_dir};
use lil_protocol::CallerKind;
use lil_schema::{CandidateFile, Version, check_rel_path};

use super::trash::TRASH_DIR;
use super::write::StoreError;

/// A checked workspace-relative path with `/` separators (CORE-040: at most 180 characters,
/// no reserved names, no bad components, never outside the workspace).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WsPath(String);

impl WsPath {
    /// Checks `rel` with `lil_schema::check_rel_path`; a refused path is `store.path_invalid`.
    pub fn parse(rel: &str) -> Result<WsPath, StoreError> {
        check_rel_path(rel).map_err(|problem| StoreError::PathInvalid {
            path: rel.to_string(),
            why: problem.to_string(),
        })?;
        Ok(WsPath(rel.to_string()))
    }

    /// A path the store built itself from names on disk (a temp or backup file beside a
    /// target, a conflict copy): its components are already valid, but it may be longer than
    /// the budget, which applies to the paths callers ask for.
    pub(crate) fn from_disk(rel: String) -> WsPath {
        WsPath(rel)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The absolute path under `root`, with `\` separators.
    pub fn abs(&self, root: &Path) -> PathBuf {
        let mut path = root.to_path_buf();
        for component in self.0.split('/') {
            path.push(component);
        }
        path
    }

    /// `self/segment` (`segment` may hold `/`), checked as a whole.
    pub fn join(&self, segment: &str) -> Result<WsPath, StoreError> {
        WsPath::parse(&format!("{}/{segment}", self.0))
    }

    /// The last component.
    pub fn file_name(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or(&self.0)
    }

    /// The folder part, or `None` at the workspace root.
    pub fn parent(&self) -> Option<&str> {
        self.0.rsplit_once('/').map(|(dir, _)| dir)
    }

    /// The case-folded form ([`path_key`]): Windows names are case-insensitive, so two
    /// spellings of one file share one key.
    pub(crate) fn key(&self) -> String {
        path_key(&self.0)
    }
}

impl fmt::Display for WsPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The case-folded key of a workspace-relative path: `lil_platform::paths::upcase_name`, the
/// system uppercase table Windows compares file names by (one UTF-16 unit to one unit), so two
/// spellings share a key exactly when they name one file (`ᾳ`/`ᾼ` do, `ς`/`σ` don't). The path
/// locks and the `generated` and `generated_pending` rows use this one folding.
pub fn path_key(rel: &str) -> String {
    lil_platform::paths::upcase_name(rel)
}

/// The key the store matches a run file's `path` or a `from` value by: its bare name under
/// [`path_key`] ([`lil_schema::takes::name_key`]).
pub fn name_key(path: &str) -> String {
    lil_schema::takes::name_key(path, path_key)
}

/// The file of a run's `files` that a `from` value names, as the seal finds it
/// ([`lil_schema::takes::from_file`] under [`path_key`]).
pub fn from_file<'a>(files: &'a [CandidateFile], from: &str) -> Option<&'a CandidateFile> {
    lil_schema::takes::from_file(files, from, path_key)
}

/// `v<major.minor.patch>`, the name of a sealed version folder (the `v` in either case, since
/// Windows names are case-insensitive).
fn is_version_folder(name: &str) -> bool {
    name.strip_prefix(['v', 'V'])
        .is_some_and(|rest| rest.parse::<Version>().is_ok())
}

/// Who a store write is for (CORE-040; P4b-R29). Every store writer takes one, with no
/// default, so each call site chooses: [`Writer::of`] the session's caller for a call, `Other`
/// for the core's own writes (the watcher, maintenance, the inbox), and the submitting
/// caller's writer for a job's completion (`RecordPlan.writer`; a retry's is the stricter of
/// its own and the retried job's).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Writer {
    /// You, in an app (a verified `ui:*` session): writes any name.
    Owner,
    /// Everyone else: an agent, a script, the core itself. Never writes an instruction name.
    Other,
    /// `workspace.doctor`'s AI-114 fix: [`DOCTOR_EXEMPT_PATH`], and `Other` everywhere else.
    Doctor,
}

impl Writer {
    /// `Owner` for a verified `ui:*` caller, `Other` for everyone else.
    pub fn of(caller: &CallerKind) -> Writer {
        match caller {
            CallerKind::Ui(_) => Writer::Owner,
            _ => Writer::Other,
        }
    }
}

/// The one file [`Writer::Doctor`] writes like you: AI-114's `.claude/settings.json` at the
/// workspace root (compared by [`path_key`]).
pub const DOCTOR_EXEMPT_PATH: &str = ".claude/settings.json";

/// A path component Claude Code loads as instructions or settings, compared by [`path_key`]
/// (the file system's own fold): `CLAUDE*.md` (`CLAUDE.local.md` too), `AGENTS.md`, `.claude`
/// and `.mcp.json` (CORE-040).
pub fn is_instruction_name(component: &str) -> bool {
    let key = path_key(component);
    (key.starts_with("CLAUDE") && key.ends_with(".MD"))
        || ["AGENTS.MD", ".CLAUDE", ".MCP.JSON"].contains(&key.as_str())
}

/// [`is_instruction_name`], or one of the store's own temp, backup or conflict-copy names
/// standing for one (`.CLAUDE.md.lil-bak-1-1`, `CLAUDE.md.lil-conflict-<utc>`, the legacy
/// `.ww-` forms, a backup of such a backup), read by recovery's own parser (`write::stood_for`):
/// recovery would restore such a backup as the instruction file (CORE-040; P4b-R29, audit
/// H-1). Each name, the component and every target on the way, is compared as Win32 opens it
/// ([`win32_name`], as the workspace-folder check does), so `.CLAUDE.md .lil-bak-1-1` is one
/// too (audit H-2). A store-shaped name of any other file isn't one.
pub fn names_instruction(component: &str) -> bool {
    let mut name = component.to_string();
    loop {
        let opened = win32_name(&name);
        if is_instruction_name(opened) {
            return true;
        }
        match super::write::stood_for(opened) {
            Some(target) => name = target,
            None => return false,
        }
    }
}

/// The first component of the folder path `path` that is an instruction name
/// ([`is_instruction_name`]) as Win32 opens it ([`win32_name`]), if any, as given: a workspace
/// folder there would put everything the store writes under it (CORE-040; the workspace tools
/// refuse it, the doctor reports it as a problem).
pub fn instruction_component(path: &Path) -> Option<String> {
    path.components()
        .filter_map(|c| match c {
            std::path::Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            _ => None,
        })
        .find(|name| is_instruction_name(win32_name(name)))
}

/// The folder or file name Win32 opens for the path component `name`: cut at the first `:`
/// (a stream suffix such as `::$INDEX_ALLOCATION`), then without trailing dots and spaces.
fn win32_name(name: &str) -> &str {
    let name = name.split(':').next().unwrap_or(name);
    name.trim_end_matches(['.', ' '])
}

/// `store.path_invalid` (reason `instruction_surface`) when `who` may not write `rel`: a
/// component of it is an instruction name, or a store name for one ([`names_instruction`]),
/// and `who` isn't `Owner`,
/// nor `Doctor` at [`DOCTOR_EXEMPT_PATH`] (CORE-040; P4b-R29). Checks the path as given; the
/// on-disk check points also run it on the long form ([`instruction_on_disk`]).
pub fn instruction_ok(rel: &WsPath, who: Writer) -> Result<(), StoreError> {
    match who {
        Writer::Owner => return Ok(()),
        Writer::Doctor if path_key(rel.as_str()) == path_key(DOCTOR_EXEMPT_PATH) => return Ok(()),
        Writer::Doctor | Writer::Other => {}
    }
    match rel.as_str().split('/').find(|c| names_instruction(c)) {
        Some(component) => Err(StoreError::InstructionSurface {
            path: rel.as_str().to_string(),
            component: component.to_string(),
        }),
        None => Ok(()),
    }
}

/// [`instruction_ok`] on `rel` as given and on its long form ([`long_rel`] with `resolve`), so
/// an 8.3 short name (`CLAUDE~1.MD`, `CLAUDE~1`) can't reach an instruction file or folder. A
/// refusal of the long form names `rel`; a resolver error refuses the path (fail closed).
/// `Owner` writes any name, so its long form isn't looked up.
pub(crate) fn instruction_on_disk(
    root: &Path,
    rel: &WsPath,
    who: Writer,
    resolve: &dyn Fn(&Path) -> io::Result<PathBuf>,
) -> Result<(), StoreError> {
    instruction_ok(rel, who)?;
    if who == Writer::Owner {
        return Ok(());
    }
    let long = long_rel(root, rel, resolve)?;
    instruction_ok(&long, who).map_err(|e| e.naming(rel))
}

/// Refuses the paths the store never writes, compared without regard to case:
/// - `registry/ledger.csv`, which only the user edits (ARCH-082);
/// - anything in a sealed version folder, `projects/<p>/assets/<a>/v<semver>/…` (CORE-026),
///   and a file named like that folder;
/// - the root's workspace data folder from before the rename and anything in it (R4: only
///   read; it stays reserved after the rename's cleanup);
/// - an instruction-file name, unless `who` may write it ([`instruction_ok`]), checked last
///   so every other refusal stays as it was.
pub fn writable(rel: &WsPath, who: Writer) -> Result<(), StoreError> {
    let parts: Vec<String> = rel.as_str().split('/').map(str::to_lowercase).collect();
    let refuse = |why: &str| {
        Err(StoreError::PathInvalid {
            path: rel.as_str().to_string(),
            why: why.to_string(),
        })
    };
    if parts.len() == 2 && parts[0] == "registry" && parts[1] == "ledger.csv" {
        return refuse("registry/ledger.csv is the user's own file; the suite never writes it");
    }
    if parts.len() >= 5
        && parts[0] == "projects"
        && parts[2] == "assets"
        && is_version_folder(&parts[4])
    {
        return refuse("a sealed version folder is never written; start a new version instead");
    }
    if parts[0].eq_ignore_ascii_case(LEGACY_WORKSPACE_DIR) {
        return refuse(
            "the workspace data folder from before the rename is only read; the suite never writes in it",
        );
    }
    instruction_ok(rel, who)
}

/// The long form of `rel` under `root`, workspace-relative: `resolve` (`Probe::long_form` in
/// the store) expands every 8.3 short component of the part that exists, so `LILITH~1/x` comes
/// back as `.lilith/x`. A resolver error, or a long form that isn't under the long form of
/// `root`, is `store.path_invalid` (fail closed).
pub(crate) fn long_rel(
    root: &Path,
    rel: &WsPath,
    resolve: &dyn Fn(&Path) -> io::Result<PathBuf>,
) -> Result<WsPath, StoreError> {
    let refuse = |why: String| StoreError::PathInvalid {
        path: rel.as_str().to_string(),
        why,
    };
    let long =
        |p: &Path| resolve(p).map_err(|e| refuse(format!("its long form can't be read: {e}")));
    let (long_root, long_abs) = (long(root)?, long(&rel.abs(root))?);
    let (lr, la) = (
        long_root
            .to_string_lossy()
            .trim_end_matches('\\')
            .to_string(),
        long_abs.to_string_lossy().into_owned(),
    );
    let inside_root = la.len() > lr.len()
        && la.is_char_boundary(lr.len())
        && path_key(&la[..lr.len()]) == path_key(&lr)
        && la[lr.len()..].starts_with('\\');
    if !inside_root {
        return Err(refuse(
            "its long form is not under the workspace folder".to_string(),
        ));
    }
    let parts: Vec<String> = Path::new(&la[lr.len()..])
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    Ok(WsPath::from_disk(parts.join("/")))
}

/// `store.path_invalid` for the paths the trash never touches, compared without regard to case:
/// the trash itself, either workspace data folder ([`is_workspace_dir`]), `.git` and the ledger.
/// `what` finishes the reason ("moved to the trash", "restored to").
fn refuse_reserved(rel: &WsPath, what: &str) -> Result<(), StoreError> {
    let first = rel.as_str().split('/').next().unwrap_or_default();
    let refused = is_workspace_dir(first)
        || [TRASH_DIR, ".git"]
            .iter()
            .any(|area| first.eq_ignore_ascii_case(area))
        || path_key(rel.as_str()) == path_key("registry/ledger.csv");
    if refused {
        return Err(StoreError::PathInvalid {
            path: rel.as_str().to_string(),
            why: format!(
                "the trash, the suite's own folders, .git and the ledger are never {what}"
            ),
        });
    }
    Ok(())
}

/// The trash's reserved-path check ([`refuse_reserved`]) on `rel` as given and on its long form
/// ([`long_rel`] with `resolve`), so an 8.3 short name (`LILITH~1`, `GIT~1`) is refused like
/// the long name. A resolver error refuses the path (fail closed). Returns the long form, for
/// the caller's other checks.
pub(crate) fn reserved_on_disk(
    root: &Path,
    rel: &WsPath,
    what: &str,
    resolve: &dyn Fn(&Path) -> io::Result<PathBuf>,
) -> Result<WsPath, StoreError> {
    refuse_reserved(rel, what)?;
    let long = long_rel(root, rel, resolve)?;
    refuse_reserved(&long, what).map_err(|e| match e {
        StoreError::PathInvalid { why, .. } => StoreError::PathInvalid {
            path: rel.as_str().to_string(),
            why,
        },
        other => other,
    })?;
    Ok(long)
}

/// Whether `name` has the shape of an 8.3 alias. It has at most one `.`, which splits it into
/// a base and an extension of 0–3 characters with no space (a `~` may be in it,
/// `PROMPT~1.~OL`). The base splits at its last `~`: before it a stem of 1–6 characters with
/// no space (a `~` may be in it, `A~BCDE~1`); after it 1–6 ASCII digits and nothing else
/// (`PROMPT~1`, `PR3A7F~1`, `A~1.TXT`).
pub(crate) fn alias_shaped(name: &str) -> bool {
    let (base, ext) = match name.split_once('.') {
        Some((base, ext)) => (base, Some(ext)),
        None => (name, None),
    };
    let Some((stem, digits)) = base.rsplit_once('~') else {
        return false;
    };
    (1..=6).contains(&stem.chars().count())
        && !stem.contains(' ')
        && (1..=6).contains(&digits.len())
        && digits.bytes().all(|b| b.is_ascii_digit())
        && ext.is_none_or(|ext| ext.chars().count() <= 3 && !ext.contains(['.', ' ']))
}

/// A manifest `locks` entry as Win32 opens it: `\` read as `/`, without empty and `.`
/// components (so without a trailing `/`), each other component as [`win32_name`] reads it
/// (`PROMPT~1.` and `promptsfolder ` name `PROMPT~1` and `promptsfolder`), joined with `/` for
/// [`WsPath::parse`]. A `..` component is kept, so [`WsPath::parse`] refuses the entry.
pub(crate) fn lock_entry_path(entry: &str) -> String {
    entry
        .split(['/', '\\'])
        .filter(|c| !c.is_empty() && *c != ".")
        .map(|c| if c == ".." { c } else { win32_name(c) })
        .collect::<Vec<_>>()
        .join("/")
}

/// A report's `data` about the file or folder `rel` of a workspace: its `path`, which the
/// diagnostics store keeps no part of, and the `project` and `asset_id` it is in, which say
/// which of several files of one name it is.
pub fn path_data(rel: &str) -> serde_json::Value {
    let mut data = serde_json::json!({ "path": rel });
    let mut parts = rel.split('/');
    if let (Some("projects"), Some(project)) = (parts.next(), parts.next())
        && lil_schema::is_slug(project)
    {
        data["project"] = project.into();
        if let (Some("assets"), Some(asset)) = (parts.next(), parts.next())
            && lil_schema::is_asset_id(asset)
        {
            data["asset_id"] = asset.into();
        }
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The unresolved-alias rule of a restore (`Store::trash_restore_to`): which names have
    /// the 8.3 alias shape. A `locks` entry is read as Win32 opens each component.
    #[test] // spec: CORE-035, CORE-037, ARCH-058
    fn alias_shape_and_lock_entry_text() {
        for alias in [
            "PROMPT~1",
            "PR3A7F~1",
            "A~1.TXT",
            "A~BCDE~1",
            "AB~1FO~1",
            "603B~1",
            "prompt~1",
            "A~1.",
            "PROMPT~1.~OL",
            "PROMPT~1.A~B",
        ] {
            assert!(alias_shaped(alias), "{alias}");
        }
        for not_alias in [
            "PROMPT~",
            "PROMPTS~1",
            "PROM PT~1",
            "promptsfolder",
            "~1",
            "PROMPT~1A",
            "PROMPT~1234567",
            "A~1.TEXT",
            "A.B~1",
            "A~1.B.C",
            "A~1.ABCD",
        ] {
            assert!(!alias_shaped(not_alias), "{not_alias}");
        }
        assert_eq!(lock_entry_path("PROMPT~1./"), "PROMPT~1");
        assert_eq!(lock_entry_path("held_folder /x.txt."), "held_folder/x.txt");
        assert_eq!(lock_entry_path("prompts/crane.txt"), "prompts/crane.txt");
        // `\` is a separator, and empty and `.` components name nothing (final review A,
        // Task 21 M-4).
        assert_eq!(lock_entry_path(r"prompts\crane.txt"), "prompts/crane.txt");
        assert_eq!(
            lock_entry_path("./prompts/./crane.txt"),
            "prompts/crane.txt"
        );
        assert_eq!(lock_entry_path(r"prompts\\crane.txt\"), "prompts/crane.txt");
        // `..` stays, so the entry is no workspace path and is skipped.
        assert!(WsPath::parse(&lock_entry_path(r"..\prompts/crane.txt")).is_err());
    }

    #[test] // spec: CORE-040
    fn parse_join_and_abs() {
        let p = WsPath::parse("notes/a.txt").unwrap();
        assert_eq!(p.as_str(), "notes/a.txt");
        assert_eq!(p.file_name(), "a.txt");
        assert_eq!(p.parent(), Some("notes"));
        assert_eq!(WsPath::parse("a.txt").unwrap().parent(), None);
        assert_eq!(
            p.abs(Path::new(r"C:\ws")),
            PathBuf::from(r"C:\ws\notes\a.txt")
        );
        let dir = WsPath::parse("notes").unwrap();
        assert_eq!(dir.join("b/c.txt").unwrap().as_str(), "notes/b/c.txt");
        assert!(dir.join("../x").is_err());
        for bad in ["", "/x", "C:/x", r"a\b", "a/../b", "con.txt", "a/b."] {
            assert!(
                matches!(WsPath::parse(bad), Err(StoreError::PathInvalid { .. })),
                "{bad}"
            );
        }
    }

    #[test] // spec: CORE-040
    fn path_keys_fold_case_like_windows_names() {
        assert_eq!(path_key("notes/Ärger.txt"), path_key("NOTES/ärger.TXT"));
        assert_eq!(path_key("a/b"), "A/B");
        assert_eq!(
            path_key("\u{1fb3}"),
            path_key("\u{1fbc}"),
            "one name on NTFS"
        );
        assert_ne!(
            path_key("\u{3c2}"),
            path_key("\u{3c3}"),
            "two names on NTFS"
        );
        assert_ne!(path_key("a.txt"), path_key("b.txt"));
        let p = WsPath::parse("Notes/Ä.txt").unwrap();
        assert_eq!(p.key(), path_key("notes/ä.TXT"));
    }

    #[test] // spec: ARCH-082, CORE-026
    fn ledger_and_sealed_folders_are_not_writable() {
        for refused in [
            "registry/ledger.csv",
            "Registry/LEDGER.CSV",
            "projects/p/assets/a/v1.0.0/x.png",
            "projects/p/assets/a/V2.10.3/deep/x.png",
            "projects/p/assets/a/v1.0.0",
        ] {
            let p = WsPath::parse(refused).unwrap();
            assert!(writable(&p, Writer::Owner).is_err(), "{refused}");
        }
        // The legacy workspace data folder, in any case (R4).
        for refused in [
            LEGACY_WORKSPACE_DIR.to_string(),
            format!("{LEGACY_WORKSPACE_DIR}/state.json"),
            format!("{}/x", LEGACY_WORKSPACE_DIR.to_uppercase()),
        ] {
            let p = WsPath::parse(&refused).unwrap();
            assert!(writable(&p, Writer::Owner).is_err(), "{refused}");
        }
        let deeper = WsPath::parse(&format!("notes/{LEGACY_WORKSPACE_DIR}/x")).unwrap();
        assert!(writable(&deeper, Writer::Other).is_ok());
        for allowed in [
            "registry/ledger.csv.bak",
            "registry/other/ledger.csv",
            "projects/p/assets/a/a.manifest.json",
            "projects/p/assets/a/candidates/r_1/v1.0.0/x.png",
            "projects/p/assets/a/v01.0.0/x.png",
            "projects/p/assets/a/v1.0/x.png",
            "projects/p/notes/v1.0.0/x.png",
        ] {
            let p = WsPath::parse(allowed).unwrap();
            assert!(writable(&p, Writer::Other).is_ok(), "{allowed}");
        }
    }

    /// The reserved-name check runs on the long form a resolver gives, so it holds on a
    /// volume with 8.3 names off too: the stub maps short names the way `GetLongPathNameW`
    /// would. A resolver that fails refuses the path (fail closed).
    #[test] // spec: ARCH-058, CORE-040
    fn reserved_check_runs_on_the_long_name() {
        let ws = Path::new(r"C:\ws");
        let legacy = format!(r"{LEGACY_WORKSPACE_DIR}\x");
        let map: Vec<(&str, String)> = vec![
            (r"LILITH~1\x", r".lilith\x".to_string()),
            (r"WORLDW~1\x", legacy),
            (r"GIT~1\x", r".git\x".to_string()),
            (r"TRASH~1\x", r".trash\x".to_string()),
            (r"NOTES~1\x", r"notes.lilith\x".to_string()),
        ];
        let resolve = |p: &Path| -> io::Result<PathBuf> {
            if p == ws {
                return Ok(ws.to_path_buf());
            }
            let inside = p.strip_prefix(ws).map_err(io::Error::other)?;
            map.iter()
                .find(|(short, _)| inside == Path::new(short))
                .map(|(_, long)| ws.join(long))
                .ok_or_else(|| io::Error::other("not in the stub"))
        };
        for short in ["LILITH~1/x", "WORLDW~1/x", "GIT~1/x", "TRASH~1/x"] {
            let got = reserved_on_disk(ws, &WsPath::parse(short).unwrap(), "moved", &resolve);
            assert!(
                matches!(got, Err(StoreError::PathInvalid { .. })),
                "{short}: {got:?}"
            );
        }
        let notes = reserved_on_disk(ws, &WsPath::parse("NOTES~1/x").unwrap(), "moved", &resolve);
        assert_eq!(
            notes.map(|long| long.as_str().to_string()),
            Ok("notes.lilith/x".to_string())
        );
        let failing = |_: &Path| -> io::Result<PathBuf> { Err(io::Error::from_raw_os_error(5)) };
        let closed = reserved_on_disk(ws, &WsPath::parse("notes/x").unwrap(), "moved", &failing);
        assert!(
            matches!(closed, Err(StoreError::PathInvalid { .. })),
            "{closed:?}"
        );
    }

    /// The names Claude Code loads, in any case, and the edges that aren't them.
    #[test] // spec: CORE-040
    fn instruction_names_and_their_edges() {
        for name in [
            "CLAUDE.md",
            "claude.md",
            "ClAuDe.Md",
            "CLAUDE.local.md",
            "claude-x.md",
            "AGENTS.md",
            "agents.MD",
            ".claude",
            ".Claude",
            ".mcp.json",
            ".MCP.JSON",
        ] {
            assert!(is_instruction_name(name), "{name}");
        }
        for name in [
            "claude_notes.txt",
            "agents.md.bak",
            "xclaude.md",
            ".claude.bak",
            "claude",
            "claude.mdx",
            "my_agents.md",
            "mcp.json",
            ".mcp.json.bak",
            "claude.md.txt",
        ] {
            assert!(!is_instruction_name(name), "{name}");
        }
    }

    /// A folder's components are compared as Win32 opens them: cut at `:`, without trailing
    /// dots and spaces; the component is named as given.
    #[test] // spec: CORE-040
    fn instruction_component_compares_as_win32_opens_it() {
        for (path, found) in [
            (r"C:\p\.claude\rules", Some(".claude")),
            (r"C:\p\.claude \rules", Some(".claude ")),
            (r"C:\p\.CLAUDE. .\rules", Some(".CLAUDE. .")),
            (
                r"C:\p\.claude::$INDEX_ALLOCATION\rules",
                Some(".claude::$INDEX_ALLOCATION"),
            ),
            (r"C:\p\AGENTS.md:x\y", Some("AGENTS.md:x")),
            (r"C:\p\.claude.bak\rules", None),
            (r"C:\p\claude\rules", None),
            (r"C:\p\...\rules", None),
        ] {
            assert_eq!(
                instruction_component(Path::new(path)).as_deref(),
                found,
                "{path}"
            );
        }
    }

    /// The store's own temp, backup and conflict-copy names stand for their target, as recovery
    /// reads them (audit H-1): one for an instruction name is one, in any case and nested;
    /// one for any other name, or a name that only looks like one, isn't.
    #[test] // spec: CORE-040
    fn store_names_for_instruction_files_are_instruction_names() {
        for name in [
            ".CLAUDE.md.lil-bak-1-1",
            ".claude.local.md.lil-tmp-12-7",
            "..mcp.json.ww-bak-3-4",
            ".AGENTS.md.ww-tmp-1-2",
            "..Claude.lil-bak-1-1",
            "CLAUDE.md.lil-conflict-20270101T000000Z",
            "AGENTS.md.ww-conflict-20270101T000000Z-2",
            "..CLAUDE.md.lil-bak-1-1.lil-bak-2-2",
            ".CLAUDE.md.lil-conflict-x.lil-bak-1-1",
            // Win32 opens a target with trailing dots and spaces without them (audit H-2).
            ".CLAUDE.md .lil-bak-1-1",
            ".AGENTS.md..lil-bak-1-2",
            "..mcp.json. .lil-bak-1-3",
            "..CLAUDE.local.md .lil-bak-1-5.lil-bak-2-2",
            ".CLAUDE.md. .lil-tmp-1-1",
            "CLAUDE.md .lil-conflict-20270101T000000Z",
            ".CLAUDE.md.lil-bak-1-1.",
            ".CLAUDE.md.lil-bak-1-1::$DATA",
        ] {
            assert!(names_instruction(name), "{name}");
        }
        for name in [
            ".kite.png.lil-bak-1-1",
            "notes.md.lil-conflict-20270101T000000Z",
            ".CLAUDE.md.lil-bak-1",
            "CLAUDE.md.lil-bak-1-1",
            ".lil-conflict-x",
            "kite.png",
        ] {
            assert!(!names_instruction(name), "{name}");
        }
        let refused = instruction_ok(
            &WsPath::parse("notes/.CLAUDE.md.lil-bak-1-1").unwrap(),
            Writer::Other,
        );
        assert!(
            matches!(&refused, Err(StoreError::InstructionSurface { component, .. })
                if component == ".CLAUDE.md.lil-bak-1-1"),
            "{refused:?}"
        );
    }

    /// `Owner` writes any name; `Other` none, in any component; `Doctor` exactly AI-114's root
    /// file, compared by the store's fold. The refusal names the component.
    #[test] // spec: CORE-040, AI-114
    fn instruction_ok_by_writer() {
        let p = |s: &str| WsPath::parse(s).unwrap();
        for rel in ["CLAUDE.md", "x/.Claude/y", "notes/AGENTS.md", ".mcp.json"] {
            assert!(instruction_ok(&p(rel), Writer::Owner).is_ok(), "{rel}");
            assert!(writable(&p(rel), Writer::Owner).is_ok(), "{rel}");
            for who in [Writer::Other, Writer::Doctor] {
                assert!(
                    matches!(
                        writable(&p(rel), who),
                        Err(StoreError::InstructionSurface { .. })
                    ),
                    "{rel} {who:?}"
                );
            }
        }
        assert_eq!(
            instruction_ok(&p("x/.Claude/y"), Writer::Other),
            Err(StoreError::InstructionSurface {
                path: "x/.Claude/y".to_string(),
                component: ".Claude".to_string(),
            })
        );
        assert!(instruction_ok(&p(".claude/settings.json"), Writer::Doctor).is_ok());
        assert!(instruction_ok(&p(".CLAUDE/Settings.JSON"), Writer::Doctor).is_ok());
        for refused in [
            "x/.claude/settings.json",
            ".claude/settings.local.json",
            "CLAUDE.md",
        ] {
            assert!(
                instruction_ok(&p(refused), Writer::Doctor).is_err(),
                "{refused}"
            );
        }
        assert!(instruction_ok(&p(".claude/settings.json"), Writer::Other).is_err());
        assert!(instruction_ok(&p("notes/claude_notes.txt"), Writer::Other).is_ok());
        // A path the other rules refuse keeps its old answer, whoever writes.
        assert!(matches!(
            writable(&p("registry/ledger.csv"), Writer::Other),
            Err(StoreError::PathInvalid { .. })
        ));
        assert_eq!(
            Writer::of(&CallerKind::Ui("image".to_string())),
            Writer::Owner
        );
        for caller in [CallerKind::Mcp, CallerKind::Cli, CallerKind::Assistant] {
            assert_eq!(Writer::of(&caller), Writer::Other, "{caller:?}");
        }
    }

    /// The instruction-name check runs on the long form a resolver gives too: a short name of
    /// an instruction file or folder is refused, naming the path as given. `Owner` never looks
    /// the long form up; a resolver that fails refuses anyone else (fail closed).
    #[test] // spec: CORE-040
    fn instruction_check_runs_on_the_long_name() {
        let ws = Path::new(r"C:\ws");
        let map: Vec<(&str, &str)> = vec![
            (r"CLAUDE~1.MD", r"CLAUDE.md"),
            (r"CLAUDE~1\x", r".claude\x"),
            (r"notes\AGENTS~1.MD", r"notes\AGENTS.md"),
            (r"NOTES~1\x", r"notes.claude\x"),
        ];
        let resolve = |p: &Path| -> io::Result<PathBuf> {
            if p == ws {
                return Ok(ws.to_path_buf());
            }
            let inside = p.strip_prefix(ws).map_err(io::Error::other)?;
            map.iter()
                .find(|(short, _)| inside == Path::new(short))
                .map(|(_, long)| ws.join(long))
                .ok_or_else(|| io::Error::other("not in the stub"))
        };
        for short in ["CLAUDE~1.MD", "CLAUDE~1/x", "notes/AGENTS~1.MD"] {
            let got =
                instruction_on_disk(ws, &WsPath::parse(short).unwrap(), Writer::Other, &resolve);
            match got {
                Err(StoreError::InstructionSurface { path, .. }) => assert_eq!(path, short),
                other => panic!("{short}: {other:?}"),
            }
            let doctor =
                instruction_on_disk(ws, &WsPath::parse(short).unwrap(), Writer::Doctor, &resolve);
            assert!(doctor.is_err(), "{short}: {doctor:?}");
            let owner =
                instruction_on_disk(ws, &WsPath::parse(short).unwrap(), Writer::Owner, &resolve);
            assert_eq!(owner, Ok(()), "{short}");
        }
        let other = instruction_on_disk(
            ws,
            &WsPath::parse("NOTES~1/x").unwrap(),
            Writer::Other,
            &resolve,
        );
        assert_eq!(other, Ok(()));
        let failing = |_: &Path| -> io::Result<PathBuf> { Err(io::Error::from_raw_os_error(5)) };
        let closed = instruction_on_disk(
            ws,
            &WsPath::parse("notes/x").unwrap(),
            Writer::Other,
            &failing,
        );
        assert!(
            matches!(closed, Err(StoreError::PathInvalid { .. })),
            "{closed:?}"
        );
        let owner = instruction_on_disk(
            ws,
            &WsPath::parse("notes/x").unwrap(),
            Writer::Owner,
            &failing,
        );
        assert_eq!(owner, Ok(()));
    }
}
