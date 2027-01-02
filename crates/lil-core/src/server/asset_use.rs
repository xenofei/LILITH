//! Whether something uses an asset, for `asset.trash`: a sign-off, a job or a document hold
//! (CORE-157).

use std::sync::Arc;

use crate::docs::Holds;

/// `asset.trash`'s in-use check (CORE-157, P4b-R24, P4b-R32), over the call's workspace:
/// - a sign-off: the asset's version lock is held (tried without waiting, never waited on);
/// - a job: an unfinished (`queued` or `running`) job in the workspace's `state.db` whose row,
///   or whose stored arguments (`project`/`asset_id`, or `asset: {project, asset_id}`), name
///   the asset; a job's own project stands in for arguments that name none;
/// - a hold: a document hold whose path, as the hold keeps it, reaches the asset folder or
///   something under it: a relative path of a hold the workspace's sessions can see (its own and
///   loose ones), taken under the workspace, or an absolute path of any hold. It counts when its
///   plain form or its final form ([`final_form`]: trailing dots and spaces, 8.3 names and
///   junctions) lies under the folder ([`hold_uses_folder`]), and when the root or the path can't
///   be resolved (fail closed).
///
/// Names compare without regard to case, as Windows paths do. A `state.db` that can't be read
/// is an error, so the trash is refused (fail closed).
pub(super) struct ServerAssetUse {
    pub(super) holds: Arc<Holds>,
}

/// Whether `job` names `project`/`asset_id` (see [`ServerAssetUse`]).
fn job_names_asset(job: &crate::jobs::record::JobRow, project: &str, asset_id: &str) -> bool {
    let same = |a: Option<&str>, b: &str| a.is_some_and(|a| a.eq_ignore_ascii_case(b));
    fn text(v: Option<&serde_json::Value>) -> Option<&str> {
        v.and_then(serde_json::Value::as_str)
    }
    let args = &job.args;
    let nested = args.get("asset");
    let named_asset = text(nested.and_then(|a| a.get("asset_id")))
        .or_else(|| text(args.get("asset_id")))
        .or(job.asset_id.as_deref());
    let named_project = text(nested.and_then(|a| a.get("project")))
        .or_else(|| text(args.get("project")))
        .or(job.project.as_deref());
    (same(named_asset, asset_id) && same(named_project, project))
        || (same(job.asset_id.as_deref(), asset_id) && same(job.project.as_deref(), project))
}

/// How a path's existing part is resolved to its final path: `std::fs::canonicalize` in the
/// core (through `GetFinalPathNameByHandleW`), a fake in tests.
type Canonicalize<'a> = &'a dyn Fn(&std::path::Path) -> std::io::Result<std::path::PathBuf>;

/// `path` lexically normalised: under `root` when relative, `/` as `\`, the `\\?\` prefix gone,
/// `.` and `..` parts applied, each component's trailing dots and spaces stripped as Win32 strips
/// them. The head (prefix and root) and the names. `None` for a `..` above the head, and for a
/// path that [`holds_a_colon`]: rebuilding it part by part would read that part as a drive,
/// which replaces everything before it.
fn lexical(root: &std::path::Path, path: &str) -> Option<(std::path::PathBuf, Vec<String>)> {
    use std::path::{Component, PathBuf};
    if holds_a_colon(path) {
        return None;
    }
    let text = path.replace('/', "\\");
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text).to_string();
    let given = PathBuf::from(&text);
    let joined = if given.is_absolute() {
        given
    } else {
        root.join(given)
    };
    let mut head = PathBuf::new();
    let mut parts: Vec<String> = Vec::new();
    for c in joined.components() {
        match c {
            Component::Prefix(_) | Component::RootDir => head.push(c.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                parts.pop()?;
            }
            Component::Normal(name) => {
                let name = name.to_string_lossy();
                let trimmed = name.trim_end_matches(['.', ' ']);
                if !trimmed.is_empty() {
                    parts.push(trimmed.to_string());
                }
            }
        }
    }
    Some((head, parts))
}

/// Whether `path` holds a `:` anywhere but a drive path's own (`X:\` or `X:/` at its start,
/// after a `\\?\` prefix): in a later part, as a drive-relative prefix (`Z:x`), or as an
/// alternate data stream.
fn holds_a_colon(path: &str) -> bool {
    let text = path.replace('/', "\\");
    let text = text.strip_prefix(r"\\?\").unwrap_or(&text);
    let drive_colon = lil_platform::paths::is_drive_absolute(text).then_some(1);
    text.char_indices()
        .any(|(i, c)| c == ':' && Some(i) != drive_colon)
}

/// `path` as Windows reaches it ([`lexical`], then the deepest part that exists replaced by
/// its final path through `canonicalize`), so 8.3 short names and junctions resolve to the
/// folder they name. `Ok(None)` when no part of it exists.
///
/// # Errors
/// A part that exists can't be resolved (any error but "not found"): the caller fails closed.
fn final_form(
    root: &std::path::Path,
    path: &str,
    canonicalize: Canonicalize<'_>,
) -> std::io::Result<Option<std::path::PathBuf>> {
    use std::path::PathBuf;
    let Some((head, parts)) = lexical(root, path) else {
        return Ok(None);
    };
    for keep in (0..=parts.len()).rev() {
        let mut existing = head.clone();
        existing.extend(&parts[..keep]);
        match canonicalize(&existing) {
            Ok(found) => {
                let text = found.to_string_lossy().into_owned();
                let mut out = PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(&text));
                out.extend(&parts[keep..]);
                return Ok(Some(out));
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(None)
}

/// `held` relative to `root`, with `/` separators, when it is inside it; compared without
/// regard to case.
fn workspace_relative(root: &std::path::Path, held: &std::path::Path) -> Option<String> {
    let key = |c: std::path::Component| c.as_os_str().to_string_lossy().to_lowercase();
    let root_parts: Vec<String> = root.components().map(key).collect();
    let held_parts: Vec<std::path::Component> = held.components().collect();
    if held_parts.len() < root_parts.len()
        || held_parts
            .iter()
            .zip(&root_parts)
            .any(|(a, b)| key(*a) != *b)
    {
        return None;
    }
    Some(
        held_parts[root_parts.len()..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/"),
    )
}

/// Whether the hold path `hold` uses the asset folder `folder` (workspace-relative, lower case)
/// of the workspace at `root`: its plain form ([`lexical`]) or its final form ([`final_form`])
/// is the folder or lies under it (a junction inside the folder that leads out of the workspace
/// still counts by its plain path). Fails closed: `true` when the workspace root, or a part of
/// the hold path that exists, can't be resolved, and `true` with nothing looked up for a hold
/// path that [`holds_a_colon`] (whichever folder is asked about).
fn hold_uses_folder(
    root: &std::path::Path,
    folder: &str,
    hold: &str,
    canonicalize: Canonicalize<'_>,
) -> bool {
    if holds_a_colon(hold) {
        return true;
    }
    let under = |base: &std::path::Path, path: &std::path::Path| {
        workspace_relative(base, path).is_some_and(|rel| {
            let rel = rel.to_lowercase();
            rel == folder || rel.starts_with(&format!("{folder}/"))
        })
    };
    let joined = |(head, parts): (std::path::PathBuf, Vec<String>)| {
        let mut path = head;
        path.extend(parts);
        path
    };
    if let (Some(plain_root), Some(plain)) = (lexical(root, ""), lexical(root, hold))
        && under(&joined(plain_root), &joined(plain))
    {
        return true;
    }
    let final_root = match final_form(root, "", canonicalize) {
        Ok(Some(found)) => found,
        _ => return true,
    };
    match final_form(&final_root, hold, canonicalize) {
        Ok(Some(found)) => under(&final_root, &found),
        Ok(None) => false,
        Err(_) => true,
    }
}

impl crate::tools::AssetUse for ServerAssetUse {
    fn in_use<'a>(
        &'a self,
        workspace: &'a crate::workspace::OpenWorkspace,
        project: &'a str,
        asset_id: &'a str,
    ) -> futures_util::future::BoxFuture<
        'a,
        Result<Option<crate::tools::InUse>, lil_protocol::ErrorBody>,
    > {
        use crate::tools::InUse;
        Box::pin(async move {
            if workspace
                .store
                .version_lock(project, asset_id)
                .try_lock()
                .is_err()
            {
                return Ok(Some(InUse::Signoff));
            }
            let open = crate::jobs::record::open_rows(&workspace.state)
                .await
                .map_err(|e| {
                    tracing::error!(answered = true, error = %e, "the jobs couldn't be read for asset.trash's in-use check");
                    lil_protocol::ErrorBody::new(
                        &lil_protocol::codes::STATE_UNAVAILABLE,
                        "Whether a job uses this asset can't be told (the workspace's state \
                         database failed), so it isn't moved to the trash.",
                        "",
                    )
                })?;
            if open.iter().any(|j| job_names_asset(j, project, asset_id)) {
                return Ok(Some(InUse::Job));
            }
            let folder = format!("projects/{project}/assets/{asset_id}").to_lowercase();
            // A relative path is a hold of this workspace (or a loose one); an absolute path
            // counts from any workspace's hold: it names the folder it reaches.
            let own: Vec<String> = self
                .holds
                .list_for(Some(&workspace.ws.id))
                .into_iter()
                .map(|h| h.path)
                .collect();
            let absolute = self
                .holds
                .list()
                .into_iter()
                .map(|h| h.path)
                .filter(|p| std::path::Path::new(&p.replace('/', "\\")).is_absolute());
            let paths: Vec<String> = own.into_iter().chain(absolute).collect();
            let root = workspace.ws.path.clone();
            let held = tokio::task::spawn_blocking(move || {
                paths
                    .iter()
                    .any(|p| hold_uses_folder(&root, &folder, p, &|at| std::fs::canonicalize(at)))
            })
            .await
            .unwrap_or(true);
            if held {
                return Ok(Some(InUse::Hold));
            }
            Ok(None)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io;
    use std::path::{Path, PathBuf};

    const ROOT: &str = r"C:\ws";
    const FOLDER: &str = "projects/sketchbook/assets/chr_paper_crane";

    /// A fake `canonicalize`: everything under `C:\ws` exists as written, except what `missing`
    /// names; `denied` can't be resolved; `link` leads to `target`.
    fn fake<'a>(
        missing: &'a [&'a str],
        denied: &'a [&'a str],
        link: Option<(&'a str, &'a str)>,
    ) -> impl Fn(&Path) -> io::Result<PathBuf> + 'a {
        move |at: &Path| {
            let text = at.to_string_lossy().to_lowercase();
            if denied.iter().any(|d| text == d.to_lowercase()) {
                return Err(io::Error::from(io::ErrorKind::PermissionDenied));
            }
            if missing.iter().any(|m| text.starts_with(&m.to_lowercase())) {
                return Err(io::Error::from(io::ErrorKind::NotFound));
            }
            if let Some((from, to)) = link
                && text.starts_with(&from.to_lowercase())
            {
                let rest = &at.to_string_lossy()[from.len()..];
                return Ok(PathBuf::from(format!("{to}{rest}")));
            }
            Ok(at.to_path_buf())
        }
    }

    #[test] // spec: CORE-157
    fn a_hold_counts_by_its_plain_or_its_final_path() {
        let root = Path::new(ROOT);
        let none = fake(&[], &[], None);
        assert!(hold_uses_folder(
            root,
            FOLDER,
            &format!("{FOLDER}/work/a.lil"),
            &none
        ));
        assert!(!hold_uses_folder(
            root,
            FOLDER,
            "projects/sketchbook/assets/other/a.lil",
            &none
        ));
        assert!(!hold_uses_folder(
            root,
            FOLDER,
            &format!("{FOLDER}_2/a.lil"),
            &none
        ));
        // A junction inside the folder that leads outside the workspace: the final path is
        // elsewhere, the plain path is inside.
        let ext = format!(r"{ROOT}\projects\sketchbook\assets\chr_paper_crane\work\ext");
        let out = fake(&[], &[], Some((&ext, r"D:\docs")));
        assert!(hold_uses_folder(
            root,
            FOLDER,
            &format!("{FOLDER}/work/ext/doc.lil"),
            &out
        ));
        assert!(hold_uses_folder(
            root,
            FOLDER,
            &format!(r"{ext}\doc.lil"),
            &out
        ));
        // A junction from outside into the folder counts by its final path.
        let target = format!(r"{ROOT}\{}", FOLDER.replace('/', "\\"));
        let into = fake(&[], &[], Some((r"D:\alias", &target)));
        assert!(hold_uses_folder(root, FOLDER, r"D:\alias\doc.lil", &into));
        // A hold on a path where nothing exists: not this workspace's.
        let gone = fake(&[r"Q:\"], &[], None);
        assert!(!hold_uses_folder(root, FOLDER, r"Q:\nowhere\a.lil", &gone));
    }

    #[test] // spec: CORE-157
    fn a_hold_with_a_colon_in_a_part_counts_as_a_use_before_any_lookup() {
        let root = Path::new(ROOT);
        let never = |at: &Path| -> io::Result<PathBuf> {
            panic!(
                "{}: nothing is looked up for a hold with a colon",
                at.display()
            )
        };
        for hold in [
            r"projects\p\assets\a\Z:\x.lil",
            "projects/p/assets/a/Z:/x.lil",
            r"x\Z:x.lil",
            r"C:\ws\a.lil:stream",
            r"\\?\C:\ws\Z:\x.lil",
            "Z:x.lil",
        ] {
            assert_eq!(lexical(root, hold), None, "{hold}");
            for folder in [FOLDER, "projects/other/assets/chr_other"] {
                assert!(
                    hold_uses_folder(root, folder, hold, &never),
                    "{hold} for {folder}"
                );
            }
        }
        // A drive path's own colon is no part's, also after `\\?\`: it is looked up as before,
        // so it counts for its own folder and not for another asset's.
        let none = fake(&[], &[], None);
        assert!(hold_uses_folder(
            root,
            FOLDER,
            &format!(r"\\?\C:\ws\{}\a.lil", FOLDER.replace('/', "\\")),
            &none
        ));
        assert!(!hold_uses_folder(
            root,
            FOLDER,
            r"\\?\C:\ws\projects\sketchbook\assets\chr_other\a.lil",
            &none
        ));
        // A `..` above the head is still free, as before.
        assert_eq!(lexical(root, r"..\..\x.lil"), None);
        assert!(!hold_uses_folder(root, FOLDER, r"..\..\x.lil", &none));
    }

    #[test] // spec: CORE-157
    fn a_hold_that_cant_be_resolved_counts_as_a_use() {
        let root = Path::new(ROOT);
        // The workspace root can't be resolved: every hold counts.
        let root_denied = fake(&[], &[ROOT], None);
        assert!(hold_uses_folder(
            root,
            FOLDER,
            r"D:\elsewhere\a.lil",
            &root_denied
        ));
        // Resolution stops partway (a folder on the way can't be resolved): it counts.
        let partway = fake(&[r"D:\docs\deep"], &[r"D:\docs"], None);
        assert!(hold_uses_folder(
            root,
            FOLDER,
            r"D:\docs\deep\a.lil",
            &partway
        ));
    }
}
