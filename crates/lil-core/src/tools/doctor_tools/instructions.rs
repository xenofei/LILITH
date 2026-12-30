//! Instruction files (CORE-040): `instruction.workspace_folder` and `instruction.files`.

use std::path::Path;

use lil_protocol::codes;
use lil_protocol::words::counted;
use serde_json::json;

use super::{DoctorCheck, INFO, PROBLEM, SKIPPED};
use crate::events::{Op, PlacedSink};
use crate::store::{DOCTOR_EXEMPT_PATH, instruction_component, names_instruction, path_key};
use crate::workspace::OpenWorkspace;

/// The most paths `instruction.files` names; the rest are counted.
const INSTRUCTION_LIST_MAX: usize = 200;

/// `instruction.workspace_folder` (module docs): `None` unless the workspace folder has an
/// instruction-named component.
pub(super) fn instruction_folder_check(open: &OpenWorkspace) -> Option<DoctorCheck> {
    let root = open.store.root();
    instruction_component(root).map(|component| {
        DoctorCheck::new(
            "instruction.workspace_folder",
            PROBLEM,
            format!(
                "the workspace folder is in \"{component}\", which Claude Code reads as \
                 instructions or settings, so every file the suite writes in the workspace \
                 lands there — move the workspace out of that folder (and register it again \
                 with lil workspace use): {}",
                root.display()
            ),
        )
    })
}

/// `instruction.files` (module docs): `None` when the workspace has none.
pub(super) async fn instruction_check(open: &OpenWorkspace) -> Option<DoctorCheck> {
    const ID: &str = "instruction.files";
    let root = open.store.root().to_path_buf();
    let diagnostics = open.store.diagnostics().clone();
    let found = tokio::task::spawn_blocking(move || instruction_paths(&root, &diagnostics))
        .await
        .unwrap_or_else(|e| Err(std::io::Error::other(e)));
    match found {
        Ok((paths, unread)) => {
            let unread = (!unread.is_empty()).then(|| {
                format!(
                    "{} can't be read, so files Claude Code loads as instructions may be there: {}",
                    counted(unread.len(), "folder", "folders"),
                    unread.join(", ")
                )
            });
            match (instruction_detail(&paths), unread) {
                (None, None) => None,
                (None, Some(unread)) => Some(DoctorCheck::new(ID, SKIPPED, unread)),
                (Some(found), None) => Some(DoctorCheck::new(ID, INFO, found)),
                (Some(found), Some(unread)) => {
                    Some(DoctorCheck::new(ID, INFO, format!("{found}\n{unread}")))
                }
            }
        }
        Err(e) => Some(DoctorCheck::new(
            ID,
            SKIPPED,
            format!("the files Claude Code loads as instructions couldn't be listed: {e}"),
        )),
    }
}

/// Every workspace-relative path under `root` with an instruction-named component, or the
/// store's own name for one ([`names_instruction`]): files, links (never followed) and empty
/// folders, sorted, except
/// [`DOCTOR_EXEMPT_PATH`] and anything in a `.git` folder. A folder below the root that can't
/// be read is left out, reported to `diagnostics` and named beside the paths; the root itself
/// is an error.
fn instruction_paths(
    root: &Path,
    diagnostics: &PlacedSink,
) -> std::io::Result<(Vec<String>, Vec<String>)> {
    const READ_FOLDER: &str = "doctor.read_instruction_folder";
    let (mut found, mut unread) = (Vec::new(), Vec::new());
    let mut folders = vec![(String::new(), root.to_path_buf(), false)];
    while let Some((prefix, folder, inside)) = folders.pop() {
        let listed = std::fs::read_dir(lil_platform::fs::long_path(&folder))
            .and_then(Iterator::collect::<std::io::Result<Vec<_>>>);
        let entries = match listed {
            Ok(entries) => {
                // Each folder is its own subject: a good run of reading that one (QA-114).
                if !prefix.is_empty() {
                    diagnostics
                        .file(&prefix)
                        .passed(&codes::STORE_FILE_UNUSABLE, Op::of(READ_FOLDER));
                }
                entries
            }
            Err(e) if prefix.is_empty() => return Err(e),
            Err(e) => {
                tracing::warn!(folder = %prefix, error = %e, "a folder can't be read for instruction files");
                let diagnostics = diagnostics.file(&prefix);
                diagnostics.report(
                    &codes::STORE_FILE_UNUSABLE,
                    Op::of(READ_FOLDER),
                    &format!("A folder of the workspace can't be read, so it isn't checked for files Claude Code reads as instructions: {e}"),
                    json!({"folder": prefix}),
                );
                unread.push(prefix.trim_end_matches('/').to_string());
                continue;
            }
        };
        let mut empty = true;
        for entry in entries {
            empty = false;
            let own = entry.file_name().to_string_lossy().into_owned();
            if own.eq_ignore_ascii_case(".git") {
                continue;
            }
            let rel = format!("{prefix}{own}");
            let here = inside || names_instruction(&own);
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => {
                    folders.push((format!("{rel}/"), folder.join(entry.file_name()), here));
                }
                _ if here && path_key(&rel) != path_key(DOCTOR_EXEMPT_PATH) => found.push(rel),
                _ => {}
            }
        }
        if empty && inside {
            found.push(prefix.trim_end_matches('/').to_string());
        }
    }
    found.sort();
    Ok((found, unread))
}

/// `instruction.files`'s detail for `paths`: `None` for none; at most
/// [`INSTRUCTION_LIST_MAX`] named, last (the store's path cut runs to the end of a line).
pub(super) fn instruction_detail(paths: &[String]) -> Option<String> {
    if paths.is_empty() {
        return None;
    }
    let shown = paths.len().min(INSTRUCTION_LIST_MAX);
    let named = if paths.len() > shown {
        format!(", the first {shown} named")
    } else {
        String::new()
    };
    Some(format!(
        "{} path(s) Claude Code loads as instructions or settings{named}: {}",
        paths.len(),
        paths[..shown].join(", ")
    ))
}
