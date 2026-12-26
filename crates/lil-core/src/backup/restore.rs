//! Restore (OPS-075, OPS-087; Appendix L "Restore"): what a `backup.restore` takes from a
//! backup and where it puts it, the checks before restic runs, the verification of what came
//! back, the overlay of a whole workspace, and how a restored workspace's new local data folder
//! is filled when it is registered.
//!
//! **What** ([`What`]): the whole workspace, a project (its slug), an asset (`<project
//! slug>/<asset id>`) or a file (workspace-relative), as they were in the backup.
//!
//! **The plan** ([`plan`]) is a list of [`Include`]s: a folder of the backup (a token path of
//! the backup's `stage-map.json`), or one file in it, and the folder of the side folder it goes
//! to. Each is one `restic restore <backup>:<folder> --target <side folder part>`, so restic
//! writes only into the side folder, at the paths the restore names, never replacing a file
//! (`--overwrite never`). A backup holds the staged files (the manifests, the YAML files, the
//! logs, `progress.md`, the state databases) only as their copies in the stage folder
//! (`<local>\backup-stage\`, OPS-074):
//! - a whole workspace takes the workspace folder into `workspace\`, the settings folder into
//!   `settings\`, the stage folder as it was into `local-data\suite\backup-stage\` and each
//!   live folder of the map (`<workspace-local>/snapshots`, ...) into `local-data\workspace\`;
//!   the overlay ([`overlay`]) then puts the staged items in place from that stage (Appendix L
//!   "Overlay"), so the workspace opens as one and the staged local data lies in
//!   `local-data\`;
//! - a project or an asset takes its folder of the workspace, and its folder of the stage's
//!   `workspace/`, both into `workspace\<its path>`: the staged copies come back at their own
//!   paths, and each is checked against the map's SHA-256 ([`verify`]);
//! - a file takes that file, from the stage when the map stages it, else from the workspace.
//!
//! **Checks before restic runs** ([`check_folder`], [`check_room`]): `to` absolute, missing or
//! an empty folder, outside every registered workspace, the settings folder and the local data
//! folders, not synced, and with room for the part to restore. Their words are Appendix L's.
//!
//! **Verification** ([`verify`]): every file of a sealed version in the restored part (its
//! manifest's `hashes`, an LFS pointer compared by its `oid`, CORE-034) is hashed against its
//! manifest; a missing or different one is listed by its path relative to the side folder, and
//! the restore is `partial`.
//!
//! **Bringing work back** ([`fill_local_data`]): `<side>\workspace` opened as a workspace whose
//! local data folder doesn't exist yet (a copy beside the original, OPS-087, or in place of the
//! original on another volume) gets that folder filled from `<side>\local-data\workspace\`,
//! through a temporary folder beside it renamed into place once whole, so a fill that fails
//! leaves no local data folder and is tried again. An existing local data folder is never
//! written, replaced or moved to the trash; the side folder keeps its staged local data in
//! every case.
//!
//! No path is ever in a log line here, nor in an error message a job keeps: paths go only to
//! the `ui:*` and `cli` callers, in the job's result (Appendix L "Paths").

use std::io;
use std::path::{Component, Path, PathBuf};

use lil_platform::fs::SyncProvider;
use lil_platform::paths::folder_key;
use lil_platform::{Env, names};
use lil_protocol::codes;
use serde::{Deserialize, Serialize};

use super::stage::{
    self, DATA, ItemKind, LOCAL, STAGE_DIR, StageError, StageMap, Tokens, WORKSPACE,
    WORKSPACE_LOCAL, Within,
};
use crate::events::{Op, PlacedSink};
use crate::store::fsops;

/// The side folder's parts (Appendix L "The side folder"), `/`-separated.
pub const SIDE_WORKSPACE: &str = "workspace";
pub const SIDE_SETTINGS: &str = "settings";
pub const SIDE_SUITE_LOCAL: &str = "local-data/suite";
pub const SIDE_WORKSPACE_LOCAL: &str = "local-data/workspace";
/// Where a whole-workspace restore puts the backup's stage folder as it was.
pub const SIDE_STAGE: &str = "local-data/suite/backup-stage";
/// The file that marks a side folder of a whole workspace.
pub const RESTORE_FILE: &str = "restore.json";
/// `restore.json`'s `version`.
pub const RESTORE_VERSION: u32 = 1;

/// The refusals' words (Appendix L "Restore refusals").
pub const NOT_EMPTY: &str = "That folder isn't empty. Pick an empty or new folder.";
pub const INSIDE: &str =
    "That folder is inside a workspace or LILITH's own folders. Pick a folder outside them.";
pub const NOT_HELD: &str = "That backup doesn't hold what you picked.";
/// A restore's job that runs without what its call checked, kept in memory only: after a
/// restart that didn't interrupt it (`params.invalid`; Appendix L "Restore").
pub const RESTARTED: &str =
    "This restore can't go on, since LILITH stopped after it began. Start it again.";

/// `That backup isn't on <label> any more.`
pub fn gone_message(label: &str) -> String {
    format!("That backup isn't on {label} any more.")
}

/// `That backup id matches more than one backup on <label>. Give more of its characters.`
pub fn ambiguous_message(label: &str) -> String {
    format!("That backup id matches more than one backup on {label}. Give more of its characters.")
}

/// `That folder is synced by <provider>. Pick a folder that isn't synced.`
pub fn synced_message(provider: &str) -> String {
    format!("That folder is synced by {provider}. Pick a folder that isn't synced.")
}

/// `That drive has <size> free and the restore needs about <size>. Pick another folder.`
pub fn no_room_message(free: u64, needed: u64) -> String {
    format!(
        "That drive has {} free and the restore needs about {}. Pick another folder.",
        size_text(free),
        size_text(needed)
    )
}

/// A size as the panels show one: GiB, MiB or KiB with at most one decimal, else bytes, the
/// whole part grouped by thousands ("1.5 GiB", "2 MiB", "1,000 B").
pub fn size_text(bytes: u64) -> String {
    let group = |n: u64| {
        let digits = n.to_string();
        let mut out = String::new();
        for (i, c) in digits.chars().enumerate() {
            if i > 0 && (digits.len() - i).is_multiple_of(3) {
                out.push(',');
            }
            out.push(c);
        }
        out
    };
    for (size, unit) in [(1u64 << 30, "GiB"), (1 << 20, "MiB"), (1 << 10, "KiB")] {
        if bytes >= size {
            let (bytes, size) = (u128::from(bytes), u128::from(size));
            // Tenths, rounded half up.
            let tenths = (bytes * 20 + size) / (2 * size);
            let whole = group(u64::try_from(tenths / 10).unwrap_or(u64::MAX));
            return match tenths % 10 {
                0 => format!("{whole} {unit}"),
                tenth => format!("{whole}.{tenth} {unit}"),
            };
        }
    }
    format!("{} B", group(bytes))
}

// ---------------------------------------------------------------------------------------------
// What, and the plan.
// ---------------------------------------------------------------------------------------------

/// What a restore takes from a backup (module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum What {
    Workspace,
    Project {
        project: String,
    },
    Asset {
        project: String,
        asset: String,
    },
    /// A workspace-relative path, `/`-separated.
    File {
        path: String,
    },
}

impl What {
    /// `backup.restore`'s `what` (`kind`, `ref`, `path`), checked: a project's slug and an
    /// asset's id are single plain names, a path is plain names separated by `/` (a `\` is
    /// read as one). The error is the message of `params.invalid`.
    pub fn parse(kind: &str, r#ref: Option<&str>, path: Option<&str>) -> Result<What, String> {
        let name = |s: &str| {
            !s.is_empty() && stage::relative(s).is_ok_and(|p| p.components().count() == 1)
        };
        match (kind, r#ref, path) {
            ("workspace", None, None) => Ok(What::Workspace),
            ("project", Some(slug), None) if name(slug) => Ok(What::Project {
                project: slug.to_string(),
            }),
            ("project", Some(_), None) => Err("That project name isn't a valid one.".into()),
            ("asset", Some(r), None) => match r.split_once('/') {
                Some((p, a)) if name(p) && name(a) => Ok(What::Asset {
                    project: p.to_string(),
                    asset: a.to_string(),
                }),
                _ => Err("Name an asset as <project slug>/<asset id>.".to_string()),
            },
            ("file", None, Some(path)) => {
                let path = path.replace('\\', "/");
                let path = path.trim_matches('/');
                if path.is_empty() || stage::relative(path).is_err() {
                    return Err("Give the file's path relative to the workspace folder, \
                                such as projects/<slug>/notes.md."
                        .to_string());
                }
                Ok(What::File {
                    path: path.to_string(),
                })
            }
            ("project", _, _) => {
                Err("To restore a project, give its slug and no file path.".into())
            }
            ("asset", _, _) => {
                Err("To restore an asset, give <project slug>/<asset id> and no file path.".into())
            }
            ("file", _, _) => Err("To restore a file, give its path alone.".into()),
            ("workspace", _, _) => {
                Err("To restore the whole workspace, give no project, asset or file.".into())
            }
            _ => Err(
                "Pick what to restore: the whole workspace, a project, an asset or a file.".into(),
            ),
        }
    }

    pub fn is_whole(&self) -> bool {
        matches!(self, What::Workspace)
    }

    /// The workspace-relative folder or file it names; `""` for the whole workspace.
    pub fn rel(&self) -> String {
        match self {
            What::Workspace => String::new(),
            What::Project { project } => format!("projects/{project}"),
            What::Asset { project, asset } => format!("projects/{project}/assets/{asset}"),
            What::File { path } => path.clone(),
        }
    }

    /// Whether the workspace-relative `path` is in what it names.
    fn holds(&self, path: &str) -> bool {
        let rel = self.rel();
        match self {
            What::Workspace => true,
            What::File { .. } => path.eq_ignore_ascii_case(&rel),
            _ => under(path, &rel),
        }
    }
}

/// Whether the `/`-separated `path` lies inside the folder `folder` (case ignored).
fn under(path: &str, folder: &str) -> bool {
    path.len() > folder.len()
        && path.is_char_boundary(folder.len())
        && path[..folder.len()].eq_ignore_ascii_case(folder)
        && path.as_bytes()[folder.len()] == b'/'
}

/// One `restic restore` of a restore (module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Include {
    /// The backup's folder it restores from, as a token path of the map (`<workspace>/a/b`,
    /// `<local>/backup-stage/workspace/a`).
    pub from: String,
    /// The one name in `from` it restores alone (a file); `None`: all of `from`.
    pub only: Option<String>,
    /// The side folder's folder it restores into, `/`-separated.
    pub into: String,
}

/// The staged copies' folder for the workspace, as a token path.
fn staged_workspace() -> String {
    format!("{LOCAL}/{STAGE_DIR}/workspace")
}

/// `a/b/c` as `("a/b", "c")`; `("", "c")` for `c`.
fn split_last(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

/// `base` and `rest` joined by `/`, either may be empty.
pub(super) fn joined(base: &str, rest: &str) -> String {
    match (base.is_empty(), rest.is_empty()) {
        (_, true) => base.to_string(),
        (true, false) => rest.to_string(),
        (false, false) => format!("{base}/{rest}"),
    }
}

/// The restic restores that bring `what` back from a backup whose map is `map` (module docs).
pub fn plan(what: &What, map: &StageMap) -> Vec<Include> {
    let staged_ws = staged_workspace();
    let in_ws = |rel: &str| format!("{WORKSPACE}/{rel}");
    match what {
        What::Workspace => {
            let mut includes = vec![Include {
                from: WORKSPACE.to_string(),
                only: None,
                into: SIDE_WORKSPACE.to_string(),
            }];
            if map.roots.contains_key(DATA) {
                includes.push(Include {
                    from: DATA.to_string(),
                    only: None,
                    into: SIDE_SETTINGS.to_string(),
                });
            }
            includes.push(Include {
                from: format!("{LOCAL}/{STAGE_DIR}"),
                only: None,
                into: SIDE_STAGE.to_string(),
            });
            for item in &map.items {
                let Some(live) = item.live.as_deref() else {
                    continue;
                };
                if let Some(rest) = live.strip_prefix(&format!("{WORKSPACE_LOCAL}/")) {
                    includes.push(Include {
                        from: live.to_string(),
                        only: None,
                        into: joined(SIDE_WORKSPACE_LOCAL, rest),
                    });
                }
            }
            includes
        }
        What::Project { .. } | What::Asset { .. } => {
            let rel = what.rel();
            let mut includes = vec![Include {
                from: in_ws(&rel),
                only: None,
                into: joined(SIDE_WORKSPACE, &rel),
            }];
            let staged_inside = map.items.iter().any(|item| {
                item.staged.is_some()
                    && item
                        .restores_to
                        .strip_prefix(&format!("{WORKSPACE}/"))
                        .is_some_and(|p| what.holds(p))
            });
            if staged_inside {
                includes.push(Include {
                    from: joined(&staged_ws, &rel),
                    only: None,
                    into: joined(SIDE_WORKSPACE, &rel),
                });
            }
            includes
        }
        What::File { path } => {
            // A staged file is named as the map names it: a path's case doesn't matter on
            // Windows, and restic's does.
            let staged = map.items.iter().find_map(|item| {
                item.staged.as_ref()?;
                item.restores_to
                    .eq_ignore_ascii_case(&in_ws(path))
                    .then(|| item.restores_to.strip_prefix(&format!("{WORKSPACE}/")))
                    .flatten()
            });
            let (folder, name) = split_last(staged.unwrap_or(path));
            let from = if staged.is_some() {
                joined(&staged_ws, folder)
            } else {
                joined(WORKSPACE, folder)
            };
            vec![Include {
                from,
                only: Some(name.to_string()),
                into: joined(SIDE_WORKSPACE, folder),
            }]
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Paths in the backup.
// ---------------------------------------------------------------------------------------------

/// `path` as restic names it in a backup (`C:\a\b` is `/C/a/b`); `None` for a path that isn't
/// a drive path.
pub fn in_backup(path: &str) -> Option<String> {
    let bytes = path.as_bytes();
    if bytes.len() < 2 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' {
        return None;
    }
    let drive = &path[..1];
    let rest = path[2..].trim_matches('\\');
    Some(if rest.is_empty() {
        format!("/{drive}")
    } else {
        format!("/{drive}/{}", rest.replace('\\', "/"))
    })
}

/// The token path `token_path` (`<workspace>/a/b`) as restic names it in the backup whose
/// map's roots are `roots`.
pub fn token_in_backup(
    token_path: &str,
    roots: &std::collections::BTreeMap<String, String>,
) -> Option<String> {
    let (token, rest) = token_path.split_once('/').unwrap_or((token_path, ""));
    let root = in_backup(roots.get(token)?)?;
    Some(joined(&root, rest))
}

/// The stage folder of a backup whose paths are `paths` (as its snapshot lists them), as restic
/// names it: the one whose last name is `backup-stage`.
pub fn stage_in_backup(paths: &[String]) -> Option<String> {
    paths
        .iter()
        .find(|p| {
            p.trim_end_matches('\\')
                .rsplit('\\')
                .next()
                .is_some_and(|last| last.eq_ignore_ascii_case(STAGE_DIR))
        })
        .and_then(|p| in_backup(p))
}

/// The path, as restic names it, each of `includes` stands for (its folder, or its one file).
pub fn include_in_backup(
    include: &Include,
    roots: &std::collections::BTreeMap<String, String>,
) -> Option<String> {
    let from = token_in_backup(&include.from, roots)?;
    Some(match &include.only {
        Some(name) => joined(&from, name),
        None => from,
    })
}

// ---------------------------------------------------------------------------------------------
// Checks before restic runs.
// ---------------------------------------------------------------------------------------------

/// Why a restore's folder is refused (Appendix L "Refused before restic runs").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Not an absolute folder path (`params.invalid`).
    NotAbsolute,
    /// A file (`params.invalid`).
    NotAFolder,
    /// A folder with something in it (`params.invalid`).
    NotEmpty,
    /// Inside a registered workspace, the settings folder or a local data folder
    /// (`params.invalid`).
    Inside,
    /// Synced (`backup.synced_folder`).
    Synced(SyncProvider),
    /// Less free space than the part to restore (`store.disk_full`).
    NoRoom { free: u64, needed: u64 },
}

impl Refusal {
    /// Its words (Appendix L), or this module's for the two it doesn't word.
    pub fn message(&self) -> String {
        match self {
            Refusal::NotAbsolute => "Give the full path of the folder to restore into.".to_string(),
            Refusal::NotAFolder => {
                "That is a file, not a folder. Pick an empty or new folder.".to_string()
            }
            Refusal::NotEmpty => NOT_EMPTY.to_string(),
            Refusal::Inside => INSIDE.to_string(),
            Refusal::Synced(p) => synced_message(p.name()),
            Refusal::NoRoom { free, needed } => no_room_message(*free, *needed),
        }
    }
}

/// The folders a restore never writes into (Appendix L): the settings folder, the local data
/// folder and every workspace `suite.toml` registers. A folder named `.lilith-local` (a local
/// data folder on another volume) is refused by [`check_folder`] too.
pub fn forbidden_folders(env: &Env) -> Vec<PathBuf> {
    let mut out = vec![env.data_dir(), env.local_dir()];
    if let Ok(text) = env.read_suite_toml()
        && let Ok(suite) = lil_schema::SuiteToml::parse(&text)
    {
        out.extend(
            suite
                .default_workspace
                .iter()
                .chain(suite.workspaces.iter().map(|w| &w.path))
                .filter(|p| !p.is_empty())
                .map(PathBuf::from),
        );
    }
    out
}

/// Whether the folder key `key` is `base`'s or inside it.
fn key_inside(key: &str, base: &str) -> bool {
    key == base
        || key
            .strip_prefix(base)
            .is_some_and(|rest| base.ends_with('\\') || rest.starts_with('\\'))
}

/// The checks of `to` that need no restic, in Appendix L's order: absolute, missing or an
/// empty folder, outside `forbidden` and any `.lilith-local` folder, not synced.
pub fn check_folder(
    to: &Path,
    forbidden: &[PathBuf],
    synced_by: &super::run::SyncedBy,
) -> Result<(), Refusal> {
    if !to.is_absolute()
        || to
            .components()
            .any(|c| matches!(c, Component::CurDir | Component::ParentDir))
    {
        return Err(Refusal::NotAbsolute);
    }
    match std::fs::symlink_metadata(lil_platform::fs::long_path(to)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(_) => return Err(Refusal::NotEmpty),
        Ok(meta) if !meta.is_dir() => return Err(Refusal::NotAFolder),
        Ok(_) => {
            let mut entries = std::fs::read_dir(lil_platform::fs::long_path(to))
                .map_err(|_| Refusal::NotEmpty)?;
            if entries.next().is_some() {
                return Err(Refusal::NotEmpty);
            }
        }
    }
    let key = folder_key(to);
    let local_dir = names::LOCAL_DIR.to_lowercase();
    if key.split('\\').any(|part| part == local_dir)
        || forbidden.iter().any(|f| key_inside(&key, &folder_key(f)))
    {
        return Err(Refusal::Inside);
    }
    if let Some(provider) = synced_by(to) {
        return Err(Refusal::Synced(provider));
    }
    Ok(())
}

/// Whether the volume of `to` has room for `needed` bytes (`free_bytes` as the facts read it).
/// Free space that can't be read lets the restore go on: restic then says what it met.
pub fn check_room(
    to: &Path,
    needed: u64,
    free_bytes: &super::run::FreeBytes,
) -> Result<(), Refusal> {
    match free_bytes(to) {
        Ok(free) if free < needed => Err(Refusal::NoRoom { free, needed }),
        _ => Ok(()),
    }
}

// ---------------------------------------------------------------------------------------------
// Verification, overlay and restore.json.
// ---------------------------------------------------------------------------------------------

/// What [`verify`] found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Verified {
    /// The sealed files that match their manifests.
    pub verified: u64,
    /// The files that don't, by their path relative to the side folder (`/`-separated).
    pub mismatched: Vec<String>,
}

/// The SHA-256 a restored file is compared by: an LFS pointer's `oid`, else its bytes'.
fn hash_of(path: &Path) -> io::Result<String> {
    let len = std::fs::metadata(lil_platform::fs::long_path(path))?.len();
    if len < u64::try_from(crate::store::write::LFS_POINTER_MAX).unwrap_or(u64::MAX) {
        let bytes = std::fs::read(lil_platform::fs::long_path(path))?;
        if let Some(oid) = crate::store::lfs_pointer_oid(&bytes) {
            return Ok(oid);
        }
    }
    stage::sha256_file(path)
}

/// The workspace-relative folder of the asset whose manifest is at `manifest` (also
/// workspace-relative): `projects/<p>/assets/<a>` for `projects/<p>/assets/<a>/<name>.manifest.json`.
pub(super) fn asset_folder(manifest: &str) -> Option<&str> {
    let (folder, name) = split_last(manifest);
    let parts: Vec<&str> = folder.split('/').collect();
    (parts.len() == 4
        && parts[0] == "projects"
        && parts[2] == "assets"
        && name.len() > ".manifest.json".len()
        && name.to_ascii_lowercase().ends_with(".manifest.json"))
    .then_some(folder)
}

/// Checks what the restore into `side` brought back of `what` (module docs): each file of a
/// sealed version against its manifest, whose text `manifest` gives by its workspace-relative
/// path, and, for a part restored without the overlay, each staged copy against the map's
/// SHA-256. A manifest `manifest` can't give (`None`: `restic dump` failed, after its unlock and
/// retry) or that doesn't read as one leaves its files unverified: the manifest is listed
/// (for a file, that file), as a file that doesn't match is (Appendix L "Verification").
pub fn verify(
    side: &Path,
    what: &What,
    map: &StageMap,
    manifest: &mut dyn FnMut(&str) -> Option<String>,
) -> Verified {
    let workspace = side.join(SIDE_WORKSPACE);
    let mut found = Verified::default();
    let mismatched = |rel: &str| format!("{SIDE_WORKSPACE}/{rel}");
    // Whether the asset in `folder` (its manifest at `manifest`) and its file `file` are in
    // what was restored.
    let asset_in = |folder: &str, manifest: &str| match what {
        What::File { path } => under(path, folder),
        _ => what.holds(manifest),
    };
    let file_in = |file: &str| match what {
        What::File { path } => path.eq_ignore_ascii_case(file),
        _ => true,
    };
    for item in &map.items {
        if item.staged.is_none() || item.kind != ItemKind::File {
            continue;
        }
        let Some(rel) = item.restores_to.strip_prefix(&format!("{WORKSPACE}/")) else {
            continue;
        };
        if stage::relative(rel).is_err() {
            continue;
        }
        // A staged copy restored straight to its path is checked here; the overlay checks its
        // own.
        if !what.is_whole()
            && what.holds(rel)
            && let Some(want) = &item.sha256
        {
            let at = workspace.join(stage::relative(rel).expect("checked above"));
            if !hash_of(&at).is_ok_and(|got| got.eq_ignore_ascii_case(want)) {
                found.mismatched.push(mismatched(rel));
            }
        }
        let Some(folder) = asset_folder(rel) else {
            continue;
        };
        if !asset_in(folder, rel) {
            continue;
        }
        let unverified = match what {
            What::File { path } => path.as_str(),
            _ => rel,
        };
        let Some(text) = manifest(rel) else {
            found.mismatched.push(mismatched(unverified));
            continue;
        };
        let Ok((parsed, _)) = lil_schema::Manifest::parse(&text) else {
            found.mismatched.push(mismatched(unverified));
            continue;
        };
        for (inner, want) in &parsed.view().hashes {
            let file = joined(folder, inner);
            let Ok(at) = stage::relative(&file) else {
                continue;
            };
            if !file_in(&file) {
                continue;
            }
            let at = workspace.join(at);
            if hash_of(&at).is_ok_and(|got| got.eq_ignore_ascii_case(want)) {
                found.verified += 1;
            } else {
                found.mismatched.push(mismatched(&file));
            }
        }
    }
    found.mismatched.sort();
    found.mismatched.dedup();
    found
}

/// The token folders of the side folder `side` (Appendix L "Overlay").
pub fn side_tokens(side: &Path) -> Tokens {
    let part = |p: &str| p.split('/').fold(side.to_path_buf(), |acc, n| acc.join(n));
    Tokens {
        workspace: part(SIDE_WORKSPACE),
        data: part(SIDE_SETTINGS),
        local: part(SIDE_SUITE_LOCAL),
        workspace_local: part(SIDE_WORKSPACE_LOCAL),
    }
}

/// The side folder's part a token stands for (Appendix L "Overlay"), `/`-separated.
fn side_part(token: &str) -> Option<&'static str> {
    match token {
        WORKSPACE => Some(SIDE_WORKSPACE),
        DATA => Some(SIDE_SETTINGS),
        LOCAL => Some(SIDE_SUITE_LOCAL),
        WORKSPACE_LOCAL => Some(SIDE_WORKSPACE_LOCAL),
        _ => None,
    }
}

/// The overlay of a whole workspace restored into `side` (module docs): the map's staged items
/// from the stage restored into `local-data\suite\backup-stage\`, each to its token path under
/// the side folder. The live items were restored where they go already. A staged copy that
/// can't be read or doesn't match the map's SHA-256 isn't put in place: it is given back, by the
/// path it would have had relative to the side folder, to be listed as mismatched (Appendix L
/// "Overlay").
///
/// # Errors
/// [`stage::overlay`]'s, for the items that match; see [`overlay_message`].
pub fn overlay(side: &Path, map: &StageMap) -> Result<Vec<String>, StageError> {
    let stage_folder = SIDE_STAGE
        .split('/')
        .fold(side.to_path_buf(), |acc, n| acc.join(n));
    let mut mismatched = Vec::new();
    let mut items = Vec::new();
    for item in map.items.iter().filter(|item| item.staged.is_some()) {
        let copy = item.staged.as_deref().and_then(|s| stage::relative(s).ok());
        let matches = match (copy, &item.sha256) {
            (Some(copy), Some(want)) => stage::sha256_file(&stage_folder.join(copy))
                .is_ok_and(|got| got.eq_ignore_ascii_case(want)),
            // stage::overlay refuses it, in its words.
            _ => true,
        };
        if matches {
            items.push(item.clone());
            continue;
        }
        let (token, rest) = item
            .restores_to
            .split_once('/')
            .unwrap_or((&item.restores_to, ""));
        match side_part(token) {
            Some(part) if stage::relative(rest).is_ok() => mismatched.push(joined(part, rest)),
            // stage::overlay refuses it, in its words.
            _ => items.push(item.clone()),
        }
    }
    let targets = side_tokens(side);
    stage::overlay(
        &StageMap {
            items,
            ..map.clone()
        },
        &stage_folder,
        &targets,
        &targets,
        &Within {
            side_folder: side,
            new_local_data: None,
        },
    )?;
    Ok(mismatched)
}

/// The words of an overlay's failure during a restore (Appendix L "Restoring"): never the
/// backup's own ("The backup's copy …").
pub fn overlay_message(e: &StageError) -> String {
    match e {
        StageError::Io(why) => format!("The restored local data couldn't be put in place: {why}"),
        other => other.message(),
    }
}

/// `restore.json` (Appendix L "The side folder").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreFile {
    pub version: u32,
    pub destination: String,
    pub backup_id: String,
    pub backup_time: String,
    pub workspace_id: Option<String>,
    pub made: String,
}

/// Writes `file` as the side folder's `restore.json`.
///
/// # Errors
/// The write's.
pub fn write_restore_file(side: &Path, file: &RestoreFile) -> io::Result<()> {
    let mut text = serde_json::to_string_pretty(file).map_err(io::Error::other)?;
    text.push('\n');
    fsops::write_new_file(
        &side.join(RESTORE_FILE),
        ".restore.json.tmp",
        text.as_bytes(),
        &crate::store::FailPoints::none(),
    )
}

/// How many files the side folder holds and their bytes, `restore.json` left out.
pub fn count(side: &Path) -> (u64, u64) {
    fn walk(dir: &Path, top: bool, out: &mut (u64, u64)) {
        for name in stage::files_in(dir).unwrap_or_default() {
            if top && name.eq_ignore_ascii_case(RESTORE_FILE) {
                continue;
            }
            out.0 += 1;
            out.1 += std::fs::metadata(lil_platform::fs::long_path(&dir.join(&name)))
                .map_or(0, |m| m.len());
        }
        for name in stage::folders_in(dir).unwrap_or_default() {
            walk(&dir.join(name), false, out);
        }
    }
    let mut out = (0, 0);
    walk(side, true, &mut out);
    out
}

// ---------------------------------------------------------------------------------------------
// Bringing work back.
// ---------------------------------------------------------------------------------------------

/// The side folder of `workspace` when it is a restored whole workspace: its folder is named
/// `workspace` and the folder above holds a `restore.json` of [`RESTORE_VERSION`].
pub fn side_folder_of(workspace: &Path) -> Option<PathBuf> {
    let name = workspace.file_name()?.to_str()?;
    if !name.eq_ignore_ascii_case(SIDE_WORKSPACE) {
        return None;
    }
    let side = workspace.parent()?;
    let text =
        std::fs::read_to_string(lil_platform::fs::long_path(&side.join(RESTORE_FILE))).ok()?;
    let file: RestoreFile = serde_json::from_str(&text).ok()?;
    (file.version == RESTORE_VERSION).then(|| side.to_path_buf())
}

/// The temporary folder beside a local data folder `local` that [`fill_local_data`] fills
/// before it renames it into place.
pub fn filling_folder(local: &Path) -> Option<PathBuf> {
    let name = local.file_name()?.to_str()?;
    Some(local.with_file_name(format!("{name}.filling")))
}

/// Why [`fill_local_data`] couldn't fill a local data folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FillError {
    /// Less free space than the side folder's `local-data\workspace\` holds.
    NoRoom { free: u64, needed: u64 },
    /// A file call failed.
    Io(io::ErrorKind),
}

impl FillError {
    /// Its reason, as a warning gives it.
    pub fn why(&self) -> String {
        match self {
            FillError::NoRoom { free, needed } => format!(
                "the drive has {} free and it needs about {}",
                size_text(*free),
                size_text(*needed)
            ),
            FillError::Io(kind) => format!("a copy failed: {kind}"),
        }
    }

    /// The warning of a `workspace.create` that doesn't open the workspace (Appendix L
    /// "Bringing work back"): the fill is tried again at the next call.
    pub fn warning(&self) -> String {
        format!(
            "The restored local data couldn't be put in place ({}). It is tried again when this \
             workspace is next added or made the default.",
            self.why()
        )
    }

    /// The refusal's words of a call that would open the workspace (`workspace.set_default`, a
    /// `workspace.create` that makes it the default; Appendix L "Bringing work back"): with no
    /// room `store.disk_full`, else `store.io`.
    pub fn refusal(&self) -> String {
        let then = match self {
            FillError::NoRoom { .. } => "Free some space, then try again.",
            FillError::Io(_) => "Check the drive, then try again.",
        };
        format!(
            "The restored local data couldn't be put in place ({}). {then}",
            self.why()
        )
    }
}

/// The lock of the fill of the local data folder `local` (named by its workspace's id): one
/// fill at a time per folder in this process, so two calls on one restored workspace never
/// share its temporary folder ([`fill_local_data`]).
fn fill_lock(local: &Path) -> std::sync::Arc<std::sync::Mutex<()>> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock, PoisonError};
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    LOCKS
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .entry(folder_key(local))
        .or_default()
        .clone()
}

/// The bytes of the files under `dir`.
fn bytes_in(dir: &Path) -> io::Result<u64> {
    let mut total = 0;
    for name in stage::files_in(dir)? {
        total += std::fs::metadata(lil_platform::fs::long_path(&dir.join(&name)))?.len();
    }
    for name in stage::folders_in(dir)? {
        total += bytes_in(&dir.join(name))?;
    }
    Ok(total)
}

/// When `workspace` is a restored whole workspace ([`side_folder_of`]) and its local data
/// folder `local` doesn't exist yet, fills `local` from the side folder's
/// `local-data\workspace\` (module docs). Whether it filled it. An existing `local` is never
/// touched, and the side folder keeps its copy.
///
/// The copy goes into [`filling_folder`] first, after a check of the free space there
/// (`free_bytes`), and that folder is renamed to `local` only once it is whole, so a fill that
/// fails leaves no `local`, and the next call tries again. The temporary folder is the core's
/// own copy of what the side folder keeps: one left by an earlier fill, and one a failed fill
/// made, is deleted (CORE-110). Fills of one folder take turns ([`fill_lock`]), the check that
/// `local` exists included, so a second call finds the first's folder and leaves it. The fail
/// point `restore.before_fill_rename` is hit before the rename. A temporary folder that stays is
/// reported of the workspace `id`, so only its own next fill settles that.
///
/// # Errors
/// [`FillError`].
pub fn fill_local_data(
    workspace: &Path,
    id: &str,
    local: &Path,
    free_bytes: &super::run::FreeBytes,
    fp: &crate::store::FailPoints,
    diagnostics: &PlacedSink,
) -> Result<bool, FillError> {
    let io = |e: io::Error| FillError::Io(e.kind());
    let Some(side) = side_folder_of(workspace) else {
        return Ok(false);
    };
    let lock = fill_lock(local);
    let _turn = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match std::fs::symlink_metadata(lil_platform::fs::long_path(local)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Ok(_) => return Ok(false),
        Err(e) => return Err(io(e)),
    }
    let from = side_tokens(&side).workspace_local;
    if !from.is_dir() {
        return Ok(false);
    }
    let (Some(parent), Some(filling)) = (local.parent(), filling_folder(local)) else {
        return Err(FillError::Io(io::ErrorKind::InvalidInput));
    };
    fsops::ensure_dir(parent).map_err(io)?;
    let op = Op::new("backup.remove_filling", id);
    remove_filling(&filling).map_err(io)?;
    // Gone for good, and the next fill may never come.
    diagnostics.settled(&codes::CORE_UPKEEP_FAILED, op);
    let needed = bytes_in(&from).map_err(io)?;
    if let Ok(free) = free_bytes(parent)
        && free < needed
    {
        return Err(FillError::NoRoom { free, needed });
    }
    let filled = stage::copy_tree(&from, &filling)
        .and_then(|()| fp.hit("restore.before_fill_rename"))
        .and_then(|()| fsops::move_new(&filling, local));
    if let Err(e) = filled {
        if let Err(left) = remove_filling(&filling) {
            tracing::warn!(error_kind = ?left.kind(), "a failed fill's temporary folder stays");
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED,
                op,
                "The temporary copy of a restored workspace's local data couldn't be removed; the next try removes it.",
                serde_json::json!({"error": left.kind().to_string()}),
            );
        }
        return Err(io(e));
    }
    Ok(true)
}

/// Deletes the temporary folder `filling` of a fill ([`fill_local_data`]), if it is there: the
/// core's own copy of the side folder's local data, never a live local data folder.
fn remove_filling(filling: &Path) -> io::Result<()> {
    match fsops::remove_dir_all(filling) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::backup::stage::StageItem;

    fn map(items: Vec<StageItem>) -> StageMap {
        StageMap {
            version: 1,
            made: "2026-12-19T00:00:00Z".into(),
            roots: BTreeMap::from([
                (WORKSPACE.to_string(), r"C:\w".to_string()),
                (DATA.to_string(), r"C:\d".to_string()),
                (LOCAL.to_string(), r"C:\l".to_string()),
                (
                    WORKSPACE_LOCAL.to_string(),
                    r"C:\l\workspaces\x".to_string(),
                ),
            ]),
            items,
        }
    }

    fn staged(rel: &str) -> StageItem {
        StageItem {
            staged: Some(format!("workspace/{rel}")),
            live: None,
            restores_to: format!("<workspace>/{rel}"),
            kind: ItemKind::File,
            sha256: Some("00".repeat(32)),
        }
    }

    fn live(name: &str) -> StageItem {
        StageItem {
            staged: None,
            live: Some(format!("<workspace-local>/{name}")),
            restores_to: format!("<workspace-local>/{name}"),
            kind: ItemKind::Folder,
            sha256: None,
        }
    }

    fn include(from: &str, only: Option<&str>, into: &str) -> Include {
        Include {
            from: from.into(),
            only: only.map(str::to_string),
            into: into.into(),
        }
    }

    #[test] // spec: OPS-075
    fn what_is_read_and_checked() {
        assert_eq!(What::parse("workspace", None, None), Ok(What::Workspace));
        assert_eq!(
            What::parse("asset", Some("p/a"), None),
            Ok(What::Asset {
                project: "p".into(),
                asset: "a".into()
            })
        );
        assert_eq!(
            What::parse("file", None, Some(r"projects\p\n.md")),
            Ok(What::File {
                path: "projects/p/n.md".into()
            })
        );
        for (kind, r, p) in [
            ("project", Some("../x"), None),
            ("project", Some("a/b"), None),
            ("asset", Some("p"), None),
            ("file", None, Some("../x")),
            ("file", None, Some(r"C:\x")),
            ("file", Some("p"), Some("a")),
            ("workspace", Some("p"), None),
            ("folder", None, None),
        ] {
            assert!(What::parse(kind, r, p).is_err(), "{kind} {r:?} {p:?}");
        }
    }

    /// The includes of each `what` (Review Focus 5).
    #[test] // spec: OPS-075, OPS-087
    fn the_plan_of_each_what() {
        let m = map(vec![
            staged("lilith.yaml"),
            staged("projects/p/project.yaml"),
            staged("projects/p/assets/a/a.manifest.json"),
            live("snapshots"),
            live("assistant"),
        ]);
        assert_eq!(
            plan(&What::Workspace, &m),
            [
                include("<workspace>", None, "workspace"),
                include("<data>", None, "settings"),
                include(
                    "<local>/backup-stage",
                    None,
                    "local-data/suite/backup-stage"
                ),
                include(
                    "<workspace-local>/snapshots",
                    None,
                    "local-data/workspace/snapshots"
                ),
                include(
                    "<workspace-local>/assistant",
                    None,
                    "local-data/workspace/assistant"
                ),
            ]
        );
        assert_eq!(
            plan(
                &What::Project {
                    project: "p".into()
                },
                &m
            ),
            [
                include("<workspace>/projects/p", None, "workspace/projects/p"),
                include(
                    "<local>/backup-stage/workspace/projects/p",
                    None,
                    "workspace/projects/p"
                ),
            ]
        );
        assert_eq!(
            plan(
                &What::Asset {
                    project: "p".into(),
                    asset: "a".into()
                },
                &m
            ),
            [
                include(
                    "<workspace>/projects/p/assets/a",
                    None,
                    "workspace/projects/p/assets/a"
                ),
                include(
                    "<local>/backup-stage/workspace/projects/p/assets/a",
                    None,
                    "workspace/projects/p/assets/a"
                ),
            ]
        );
        // A project with nothing staged takes only its workspace folder.
        assert_eq!(
            plan(
                &What::Project {
                    project: "q".into()
                },
                &m
            ),
            [include(
                "<workspace>/projects/q",
                None,
                "workspace/projects/q"
            )]
        );
        // A file: from the stage when the map stages it, else from the workspace.
        assert_eq!(
            plan(
                &What::File {
                    path: "projects/p/assets/a/a.manifest.json".into()
                },
                &m
            ),
            [include(
                "<local>/backup-stage/workspace/projects/p/assets/a",
                Some("a.manifest.json"),
                "workspace/projects/p/assets/a"
            )]
        );
        // In another case: named as the map names it.
        assert_eq!(
            plan(
                &What::File {
                    path: "Projects/P/Assets/A/A.Manifest.JSON".into()
                },
                &m
            ),
            plan(
                &What::File {
                    path: "projects/p/assets/a/a.manifest.json".into()
                },
                &m
            )
        );
        assert_eq!(
            plan(
                &What::File {
                    path: "projects/p/assets/a/v1.0.0/x.png".into()
                },
                &m
            ),
            [include(
                "<workspace>/projects/p/assets/a/v1.0.0",
                Some("x.png"),
                "workspace/projects/p/assets/a/v1.0.0"
            )]
        );
        assert_eq!(
            plan(
                &What::File {
                    path: "lilith.yaml".into()
                },
                &m
            ),
            [include(
                "<local>/backup-stage/workspace",
                Some("lilith.yaml"),
                "workspace"
            )]
        );
        // Each include names a path in the backup.
        let roots = &m.roots;
        assert_eq!(
            include_in_backup(
                &include("<local>/backup-stage/workspace/projects/p", None, ""),
                roots
            )
            .as_deref(),
            Some("/C/l/backup-stage/workspace/projects/p")
        );
        assert_eq!(
            include_in_backup(&include("<workspace>/n", Some("a.txt"), ""), roots).as_deref(),
            Some("/C/w/n/a.txt")
        );
    }

    #[test] // spec: OPS-075
    fn paths_in_the_backup() {
        assert_eq!(in_backup(r"C:\w\x y").as_deref(), Some("/C/w/x y"));
        assert_eq!(in_backup(r"D:\").as_deref(), Some("/D"));
        assert_eq!(in_backup(r"\\server\share"), None);
        assert_eq!(
            stage_in_backup(&[r"C:\w".into(), r"C:\l\Backup-Stage".into()]).as_deref(),
            Some("/C/l/Backup-Stage")
        );
        assert_eq!(stage_in_backup(&[r"C:\w".into()]), None);
    }

    #[test] // spec: OPS-075
    fn sizes_read_as_the_panels_show_them() {
        assert_eq!(size_text(1000), "1,000 B");
        assert_eq!(size_text(1536), "1.5 KiB");
        assert_eq!(size_text(2 << 20), "2 MiB");
    }

    fn put(path: &Path, bytes: &[u8]) {
        fsops::ensure_dir(path.parent().unwrap()).unwrap();
        fsops::write_new_file(path, ".t.tmp", bytes, &crate::store::FailPoints::none()).unwrap();
    }

    /// A sealed file whose bytes aren't its manifest's is listed by its path in the side
    /// folder; one that matches (an LFS pointer by its `oid`) is counted; a part's staged copy
    /// is checked against the map; what lies outside the part is left alone.
    #[test] // spec: OPS-075, CORE-034
    fn verification_lists_each_file_that_doesnt_match_its_record() {
        let side = tempfile::tempdir().unwrap();
        let ws = side.path().join("workspace");
        let asset = ws.join("projects").join("p").join("assets").join("a");
        let lfs = format!(
            "version https://git-lfs.github.com/spec/v1\noid sha256:{}\nsize 3\n",
            lil_schema::sha256_hex(b"big")
        );
        put(&asset.join("v1").join("good.png"), b"good");
        put(&asset.join("v1").join("bad.png"), b"changed");
        put(&asset.join("v1").join("big.bin"), lfs.as_bytes());
        let manifest = json_manifest(&[
            ("v1/good.png", lil_schema::sha256_hex(b"good")),
            ("v1/bad.png", lil_schema::sha256_hex(b"bad")),
            ("v1/big.bin", lil_schema::sha256_hex(b"big")),
            ("v1/missing.png", lil_schema::sha256_hex(b"m")),
        ]);
        let mut wrong = staged("projects/p/assets/a/a.manifest.json");
        wrong.sha256 = Some(lil_schema::sha256_hex(b"another"));
        put(&asset.join("a.manifest.json"), manifest.as_bytes());
        let m = map(vec![wrong, staged("projects/q/assets/b/b.manifest.json")]);
        let mut asked = Vec::new();
        let mut read = |rel: &str| {
            asked.push(rel.to_string());
            Some(manifest.clone())
        };
        let found = verify(
            side.path(),
            &What::Project {
                project: "p".into(),
            },
            &m,
            &mut read,
        );
        assert_eq!(found.verified, 2);
        assert_eq!(
            found.mismatched,
            [
                "workspace/projects/p/assets/a/a.manifest.json",
                "workspace/projects/p/assets/a/v1/bad.png",
                "workspace/projects/p/assets/a/v1/missing.png",
            ]
        );
        assert_eq!(asked, ["projects/p/assets/a/a.manifest.json"]);

        // One file: only it is checked, against its asset's manifest.
        let found = verify(
            side.path(),
            &What::File {
                path: "projects/p/assets/a/v1/good.png".into(),
            },
            &m,
            &mut |_: &str| Some(manifest.clone()),
        );
        assert_eq!(
            found,
            Verified {
                verified: 1,
                mismatched: Vec::new()
            }
        );

        // A manifest that can't be read (its dump failed) or isn't one leaves its files
        // unverified: the manifest is listed, or, for one file, that file.
        for text in [None, Some("not a manifest".to_string())] {
            let found = verify(side.path(), &What::Workspace, &m, &mut |_: &str| {
                text.clone()
            });
            assert_eq!(found.verified, 0);
            assert!(
                found
                    .mismatched
                    .contains(&"workspace/projects/p/assets/a/a.manifest.json".to_string()),
                "{found:?}"
            );
            let found = verify(
                side.path(),
                &What::File {
                    path: "projects/p/assets/a/v1/good.png".into(),
                },
                &m,
                &mut |_: &str| text.clone(),
            );
            assert_eq!(
                found,
                Verified {
                    verified: 0,
                    mismatched: vec!["workspace/projects/p/assets/a/v1/good.png".into()]
                }
            );
        }
    }

    fn json_manifest(hashes: &[(&str, String)]) -> String {
        let hashes: serde_json::Map<String, serde_json::Value> = hashes
            .iter()
            .map(|(k, v)| ((*k).to_string(), serde_json::Value::from(v.clone())))
            .collect();
        serde_json::json!({ "asset_id": "a", "project": "p", "hashes": hashes }).to_string()
    }

    /// A restored workspace's new local data folder is filled from its side folder, which
    /// keeps its copy; an existing local data folder, or a workspace that isn't a restored
    /// one, is left as it is. A fill without room, or one that fails part way, leaves no local
    /// data folder and no temporary one, so the next fill starts afresh.
    #[test] // spec: OPS-087, CORE-110
    fn a_new_local_data_folder_is_filled_and_an_existing_one_never_touched() {
        let room = |_: &Path| Ok(1u64 << 40);
        let none = crate::store::FailPoints::none();
        let root = tempfile::tempdir().unwrap();
        let side = root.path().join("side");
        let ws = side.join("workspace");
        put(&ws.join("lilith.yaml"), b"id: x\n");
        put(
            &side.join("local-data").join("workspace").join("state.db"),
            b"staged",
        );
        put(
            &side
                .join("local-data")
                .join("workspace")
                .join("snapshots")
                .join("s1"),
            b"snap",
        );
        let local = root.path().join("local").join("workspaces").join("new");
        // Not a restored workspace yet: no restore.json.
        assert!(!fill_local_data(&ws, "w", &local, &room, &none, &PlacedSink::default()).unwrap());
        assert!(!local.exists());
        let file = RestoreFile {
            version: RESTORE_VERSION,
            destination: "dst_0123abcd".into(),
            backup_id: "ab".repeat(32),
            backup_time: "2026-12-19T00:00:00Z".into(),
            workspace_id: Some("x".into()),
            made: "2026-12-19T00:00:00Z".into(),
        };
        write_restore_file(&side, &file).unwrap();
        assert_eq!(side_folder_of(&ws).as_deref(), Some(side.as_path()));
        assert_eq!(side_folder_of(&side), None);
        let filling = filling_folder(&local).unwrap();
        assert_eq!(filling, local.with_file_name("new.filling"));
        // No room for its 10 bytes.
        assert_eq!(
            fill_local_data(
                &ws,
                "w",
                &local,
                &|_: &Path| Ok(3),
                &none,
                &PlacedSink::default()
            ),
            Err(FillError::NoRoom {
                free: 3,
                needed: 10
            })
        );
        assert!(!local.exists() && !filling.exists());
        // A copy that fails part way, here before the rename.
        let failing = crate::store::FailPoints::none();
        failing.on(
            "restore.before_fill_rename",
            Box::new(|| Err(io::Error::from(io::ErrorKind::StorageFull))),
        );
        assert_eq!(
            fill_local_data(&ws, "w", &local, &room, &failing, &PlacedSink::default()),
            Err(FillError::Io(io::ErrorKind::StorageFull))
        );
        assert!(!local.exists() && !filling.exists());
        // A temporary folder an earlier fill left is the fill's own: it goes.
        put(&filling.join("left"), b"x");
        assert!(fill_local_data(&ws, "w", &local, &room, &none, &PlacedSink::default()).unwrap());
        assert!(!filling.exists());
        assert!(!local.join("left").exists());
        assert_eq!(std::fs::read(local.join("state.db")).unwrap(), b"staged");
        assert_eq!(
            std::fs::read(local.join("snapshots").join("s1")).unwrap(),
            b"snap"
        );
        assert_eq!(
            std::fs::read(side.join("local-data").join("workspace").join("state.db")).unwrap(),
            b"staged",
            "the side folder keeps its copy"
        );
        // An existing local data folder: never written.
        let live = root.path().join("local").join("workspaces").join("live");
        put(&live.join("state.db"), b"live");
        assert!(!fill_local_data(&ws, "w", &live, &room, &none, &PlacedSink::default()).unwrap());
        assert_eq!(std::fs::read(live.join("state.db")).unwrap(), b"live");
        assert_eq!(stage::files_in(&live).unwrap(), ["state.db"]);
    }

    /// Two fills of one restored workspace at once (a `workspace.create` and a
    /// `workspace.set_default`) take turns: the first fills the folder, held before its rename
    /// till the second waits its turn; the second then finds the folder and leaves it, instead
    /// of deleting the first's temporary folder under it.
    #[test] // spec: OPS-087, CORE-110
    fn two_fills_of_one_workspace_take_turns() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::{Arc, Barrier};
        let root = tempfile::tempdir().unwrap();
        let side = root.path().join("side");
        let ws = side.join("workspace");
        put(&ws.join("lilith.yaml"), b"id: x\n");
        put(
            &side
                .join("local-data")
                .join("workspace")
                .join("snapshots")
                .join("s1"),
            b"snap",
        );
        write_restore_file(
            &side,
            &RestoreFile {
                version: RESTORE_VERSION,
                destination: "dst_0123abcd".into(),
                backup_id: "ab".repeat(32),
                backup_time: "2026-12-19T00:00:00Z".into(),
                workspace_id: None,
                made: "2026-12-19T00:00:00Z".into(),
            },
        )
        .unwrap();
        let local = root.path().join("local").join("workspaces").join("raced");
        // The first to reach the rename waits there till the other call comes in: it holds
        // the folder's lock too (the locks' own, the first call's, the other's and this
        // look's), or, with no turns taken, reaches the rename itself.
        let entered = Arc::new(AtomicUsize::new(0));
        let fp = crate::store::FailPoints::none();
        {
            let (entered, local) = (entered.clone(), local.clone());
            fp.on(
                "restore.before_fill_rename",
                Box::new(move || {
                    if entered.fetch_add(1, Ordering::SeqCst) == 0 {
                        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
                        while Arc::strong_count(&fill_lock(&local)) < 4
                            && entered.load(Ordering::SeqCst) < 2
                        {
                            assert!(
                                std::time::Instant::now() < until,
                                "the other call never came"
                            );
                            std::thread::sleep(std::time::Duration::from_millis(5));
                        }
                    }
                    Ok(())
                }),
            );
        }
        let start = Arc::new(Barrier::new(2));
        let fills: Vec<_> = (0..2)
            .map(|_| {
                let (ws, local, fp, start) = (ws.clone(), local.clone(), fp.clone(), start.clone());
                std::thread::spawn(move || {
                    start.wait();
                    fill_local_data(
                        &ws,
                        "w",
                        &local,
                        &|_: &Path| Ok(1u64 << 40),
                        &fp,
                        &PlacedSink::default(),
                    )
                })
            })
            .collect();
        let mut ended: Vec<Result<bool, FillError>> =
            fills.into_iter().map(|t| t.join().unwrap()).collect();
        ended.sort_by_key(|r| !matches!(r, Ok(true)));
        assert_eq!(ended, [Ok(true), Ok(false)]);
        assert_eq!(entered.load(Ordering::SeqCst), 1, "one copy was made");
        assert_eq!(
            std::fs::read(local.join("snapshots").join("s1")).unwrap(),
            b"snap"
        );
        assert!(!filling_folder(&local).unwrap().exists());
    }

    /// The folder checks, in order, before restic runs.
    #[test] // spec: OPS-075
    fn the_folder_is_checked_before_restic_runs() {
        let root = tempfile::tempdir().unwrap();
        let ws = root.path().join("ws");
        fsops::ensure_dir(&ws).unwrap();
        let forbidden = [ws.clone()];
        let none = |_: &Path| None;
        let synced = |p: &Path| {
            p.to_string_lossy()
                .contains("synced")
                .then_some(SyncProvider::OneDrive)
        };
        assert_eq!(
            check_folder(Path::new("rel"), &forbidden, &none),
            Err(Refusal::NotAbsolute)
        );
        assert_eq!(
            check_folder(
                &root.path().join("a").join("..").join("b"),
                &forbidden,
                &none
            ),
            Err(Refusal::NotAbsolute)
        );
        assert_eq!(
            check_folder(&root.path().join("new"), &forbidden, &none),
            Ok(())
        );
        put(&root.path().join("full").join("x"), b"x");
        assert_eq!(
            check_folder(&root.path().join("full"), &forbidden, &none),
            Err(Refusal::NotEmpty)
        );
        assert_eq!(
            check_folder(&root.path().join("full").join("x"), &forbidden, &none),
            Err(Refusal::NotAFolder)
        );
        assert_eq!(check_folder(&ws, &forbidden, &none), Err(Refusal::Inside));
        assert_eq!(
            check_folder(&ws.join("deep").join("er"), &forbidden, &none),
            Err(Refusal::Inside)
        );
        assert_eq!(
            check_folder(&root.path().join("WS-other"), &forbidden, &none),
            Ok(()),
            "a folder whose name only starts like the workspace's"
        );
        assert_eq!(
            check_folder(
                &root.path().join(".lilith-local").join("x"),
                &forbidden,
                &none
            ),
            Err(Refusal::Inside)
        );
        assert_eq!(
            check_folder(&root.path().join("synced"), &forbidden, &synced),
            Err(Refusal::Synced(SyncProvider::OneDrive))
        );
        assert_eq!(
            check_room(root.path(), 2000, &|_: &Path| Ok(1000)),
            Err(Refusal::NoRoom {
                free: 1000,
                needed: 2000
            })
        );
        assert_eq!(check_room(root.path(), 1000, &|_: &Path| Ok(1000)), Ok(()));
        assert_eq!(
            Refusal::NoRoom {
                free: 1000,
                needed: 2048
            }
            .message(),
            "That drive has 1,000 B free and the restore needs about 2 KiB. Pick another folder."
        );
    }
}
