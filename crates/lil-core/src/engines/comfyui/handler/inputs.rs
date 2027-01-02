//! The input files of a prompt: which paths a job may name, and their upload.

use std::path::{Component, Path};

use lil_protocol::codes;
use serde_json::Value;

use super::Attempt;
use super::args::PromptInput;
use super::errors::{error, unreachable, untrusted};
use crate::engines::comfyui::client::{ComfyError, off_runtime};
use crate::engines::comfyui::salvage::sha256_file;
use crate::jobs::JobFailure;
use crate::store::WsPath;

/// `path` with `root`'s components stripped, comparing names as Windows does (ignoring case);
/// `None` when `path` is not below `root`.
fn below<'p>(path: &'p Path, root: &Path) -> Option<Vec<Component<'p>>> {
    let key = |c: Component<'_>| c.as_os_str().to_string_lossy().to_lowercase();
    let mut rest = path.components();
    for want in root.components() {
        match rest.next() {
            Some(got) if key(got) == key(want) => {}
            _ => return None,
        }
    }
    Some(rest.collect())
}

/// Checks a job input's path: an absolute path, without `.` or `..`, of a regular file inside the
/// job's workspace (a valid workspace path, not in a root the store keeps to itself, by its long
/// name: either data folder, `.git`, `.trash` or the ledger) or directly in the job's cache
/// folder (`cache_dir`), reached through no link or junction. Returns the reason it is refused.
pub fn confine_input(
    path: &Path,
    workspace: Option<&Path>,
    cache_dir: &Path,
) -> Result<(), String> {
    if !path.is_absolute() {
        return Err("it is not an absolute path".to_string());
    }
    if path
        .components()
        .any(|c| matches!(c, Component::CurDir | Component::ParentDir))
    {
        return Err("it holds `.` or `..`".to_string());
    }
    let (root, rest) = if let Some(rest) = below(path, cache_dir).filter(|r| r.len() == 1) {
        (cache_dir, rest)
    } else if let Some((root, rest)) =
        workspace.and_then(|root| below(path, root).map(|rest| (root, rest)))
    {
        let names: Vec<String> = rest
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        let rel =
            WsPath::parse(&names.join("/")).map_err(|e| format!("not a workspace path: {e:?}"))?;
        // Decided on the long form too, as the store decides: an 8.3 short name (`LILITH~1`,
        // `GIT~1`, `TRASH~1`) is refused like the long name, and so is every root the store keeps
        // to itself (either data folder, `.git`, `.trash`, the ledger). A long form that can't be
        // read refuses the path.
        crate::store::paths::reserved_on_disk(
            root,
            &rel,
            "uploaded to ComfyUI",
            &lil_platform::fs::long_name,
        )
        .map_err(|e| match e {
            crate::store::StoreError::PathInvalid { why, .. } => why,
            other => other.to_string(),
        })?;
        (root, rest)
    } else {
        return Err("it is not inside the job's workspace or its cache folder".to_string());
    };
    if rest.iter().any(|c| !matches!(c, Component::Normal(_))) {
        return Err("it is not a plain path below its folder".to_string());
    }
    let mut at = root.to_path_buf();
    for (i, part) in rest.iter().enumerate() {
        at.push(part.as_os_str());
        let meta = std::fs::symlink_metadata(lil_platform::fs::long_path(&at))
            .map_err(|e| format!("it can't be read: {e}"))?;
        if meta.file_type().is_symlink() {
            return Err("a link or junction is on its way".to_string());
        }
        let last = i + 1 == rest.len();
        if (last && !meta.is_file()) || (!last && !meta.is_dir()) {
            return Err("it is not a file".to_string());
        }
    }
    Ok(())
}

impl Attempt<'_> {
    /// Checks every input (its node, its path and, where it is given, its hash) before anything is
    /// uploaded, then uploads them and writes their names into the graph. The hash counts for the
    /// bytes that are sent, too: the file may change in between.
    pub(super) async fn upload_inputs(
        &mut self,
        graph: &mut Value,
        inputs: &[PromptInput],
    ) -> Result<(), JobFailure> {
        let invalid =
            |message: String| JobFailure::Final(error(&codes::PARAMS_INVALID, message, self.job));
        let job = self.job;
        let unreadable = |why: &str| {
            let error = error(&codes::STORE_IO, "A job input can't be read.", job);
            JobFailure::Final(untrusted(error, why))
        };
        let another = |i: usize| {
            let why = format!("inputs[{i}].path is gone, or isn't the file it was any more.");
            JobFailure::Final(error(&codes::REF_HASH_MISMATCH, why, job))
        };
        let cache = self
            .comfy
            .local_dir()
            .join("cache")
            .join("jobs")
            .join(self.job.id.as_str());
        let workspace = self
            .job
            .workspace
            .as_ref()
            .map(|w| w.store.root().to_path_buf());
        for (i, input) in inputs.iter().enumerate() {
            if graph
                .get(&input.node)
                .and_then(|n| n.get("inputs"))
                .is_none_or(|i| !i.is_object())
            {
                return Err(invalid(format!(
                    "inputs[{i}]: the graph has no node {:?} with inputs",
                    input.node
                )));
            }
            // File-system lookups: on a blocking thread.
            let (path, ws, dir) = (input.path.clone(), workspace.clone(), cache.clone());
            let expected = input.sha256.clone();
            let looked = off_runtime(move || {
                let confined = confine_input(&path, ws.as_deref(), &dir);
                let as_expected = match expected {
                    Some(sha256) => confined.is_ok() && sha256_file(&path)?.1 == sha256,
                    None => true,
                };
                Ok((confined, as_expected))
            });
            let (confined, as_expected) = looked.await.map_err(|e| unreadable(&e.to_string()))?;
            if !as_expected {
                return Err(another(i));
            }
            confined.map_err(|why| {
                JobFailure::Final(untrusted(
                    error(
                        &codes::PARAMS_INVALID,
                        format!(
                            "inputs[{i}].path is refused: an input is a file inside the job's \
                             workspace or its cache folder ({why})."
                        ),
                        self.job,
                    ),
                    &input.path.display().to_string(),
                ))
            })?;
        }
        for (i, input) in inputs.iter().enumerate() {
            let name = self
                .uploads
                .acquire(
                    &self.client,
                    &input.path,
                    input.sha256.as_deref(),
                    self.endpoint.root.as_deref(),
                )
                .await
                .map_err(|e| match &e {
                    ComfyError::Io(_) => unreadable(&e.to_string()),
                    ComfyError::OtherSource => another(i),
                    _ => unreachable(&e, self.job),
                })?;
            self.uploaded.push(name.clone());
            if let Some(slot) = graph
                .get_mut(&input.node)
                .and_then(|n| n.get_mut("inputs"))
                .and_then(Value::as_object_mut)
            {
                slot.insert(input.input.clone(), Value::from(name));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An input inside a root the store keeps to itself is refused by its long name and by its
    /// 8.3 short name (`LILITH~1`, `GIT~1`, `TRASH~1`), as the store refuses it; a plain
    /// workspace file is accepted. On a volume with 8.3 names off the short-name half is skipped.
    #[test] // spec: CORE-130, ARCH-060
    fn inputs_in_reserved_roots_are_refused_by_long_and_short_name() {
        use lil_platform::names::{LEGACY_WORKSPACE_DIR, WORKSPACE_DIR};
        let dir = tempfile::tempdir().unwrap();
        let ws = dir.path().join("ws");
        let cache = dir.path().join("cache");
        let reserved = [
            format!("{WORKSPACE_DIR}/private.png"),
            format!("{LEGACY_WORKSPACE_DIR}/private.png"),
            ".git/config".to_string(),
            ".trash/t.png".to_string(),
            "registry/ledger.csv".to_string(),
        ];
        for rel in reserved
            .iter()
            .chain(std::iter::once(&"art/ok.png".to_string()))
        {
            lil_testkit::files::write_file(&ws.join(rel), b"x");
        }
        assert_eq!(
            confine_input(&ws.join(r"art\ok.png"), Some(&ws), &cache),
            Ok(())
        );
        let mut shorts = 0;
        for rel in &reserved {
            let long = ws.join(rel.replace('/', "\\"));
            assert!(confine_input(&long, Some(&ws), &cache).is_err(), "{rel}");
            let first = ws.join(rel.split('/').next().unwrap());
            let short = lil_platform::fs::short_name(&first).unwrap();
            if short != first {
                shorts += 1;
                let rest = long.strip_prefix(&first).unwrap();
                let by_short = short.join(rest);
                let refused = confine_input(&by_short, Some(&ws), &cache);
                assert!(refused.is_err(), "{}: {refused:?}", by_short.display());
            }
        }
        if shorts == 0 {
            println!("8.3 names are off on this volume: the short-name half is skipped");
        }
    }
}
