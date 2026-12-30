//! The outputs of a prompt, taken from `/history` into staging: which names are taken, the
//! verified copies, and the removal of ComfyUI's.

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

use lil_protocol::{FileRef, codes};
use serde_json::{Value, json};

use super::Attempt;
use super::errors::{error, unreachable, untrusted};
use super::follow::INGESTING_PHASE;
use crate::engines::comfyui::client::{OutputFile, off_runtime};
use crate::engines::comfyui::salvage::{self, Staging, sha256_file};
use crate::jobs::{ExecWindow, JobDone, JobFailure, Substatus};
use crate::store::{Writer, WsPath, fsops, instruction_ok, names_instruction};

/// How long a finished prompt's `/history` entry may take to appear.
const HISTORY_WAIT: Duration = Duration::from_secs(5);

/// Whether `name`, a file name ComfyUI reported (untrusted, ARCH-060), is one plain Windows
/// file name: not empty, at most 255 bytes, none of `<>:"/\|?*` or a control character, not
/// ending in `.` or a space, not `.` or `..`, and not a device name (`CON`, `NUL`, `COM1`, …).
/// Nothing is joined to a path before this holds, so a name can't leave its folder.
pub fn safe_name(name: &str) -> bool {
    if name.is_empty()
        || name.len() > 255
        || name.ends_with(['.', ' '])
        || name.chars().any(|c| {
            c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
        })
    {
        return false;
    }
    let stem = name
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    !device
}

/// The output's name (`subfolder/filename`) when `who` may not stage it: a component of it is
/// one Claude Code loads as instructions or settings ([`instruction_ok`]; CORE-040).
fn instruction_output(file: &OutputFile, who: Writer) -> Option<String> {
    let named = if file.subfolder.is_empty() {
        file.filename.clone()
    } else {
        format!("{}/{}", file.subfolder, file.filename)
    };
    let refused = match WsPath::parse(&named) {
        Ok(rel) => instruction_ok(&rel, who).is_err(),
        Err(_) => who != Writer::Owner && named.split('/').any(names_instruction),
    };
    refused.then_some(named)
}

/// Whether `subfolder` (ComfyUI's, `/`-separated) is empty or made only of [`safe_name`]s.
fn safe_subfolder(subfolder: &str) -> bool {
    subfolder.is_empty() || subfolder.split('/').all(safe_name)
}

impl Attempt<'_> {
    /// The outputs of a prompt that succeeded (module docs, step 4).
    pub(super) async fn ingest(
        &mut self,
        prompt_id: &str,
        history: Option<Value>,
    ) -> Result<JobDone, JobFailure> {
        let windows: Vec<ExecWindow> = self.window(true).into_iter().collect();
        self.job.measured();
        self.job.set_phase(INGESTING_PHASE);
        self.job.set_substatus(Substatus::Ingesting).await;
        let history = match history {
            Some(history) => history,
            None => match self.wait_history(prompt_id).await {
                Ok(history) => history,
                Err(failure) => {
                    self.report_failed_windows(&windows);
                    return Err(failure);
                }
            },
        };
        let staging = match Staging::for_job(self.job, self.comfy.local_dir()).await {
            Ok(staging) => staging,
            Err(e) => {
                self.report_failed_windows(&windows);
                return Err(JobFailure::Final(e));
            }
        };
        let mut staged: Vec<(OutputFile, PathBuf, String)> = Vec::new();
        // A job's cache folder is reused when a later core run takes the job up (ruling
        // P3-R21): a copy a dead run left there keeps its name, and this run's goes beside it.
        let dir = staging.dir.clone();
        let mut taken: HashSet<String> = off_runtime(move || Ok(salvage::names_in(&dir)))
            .await
            .unwrap_or_default();
        let mut bad: Option<String> = None;
        let mut warnings: Vec<String> = Vec::new();
        for file in output_files(&history) {
            // Untrusted names (ARCH-060): checked before anything is joined.
            if !safe_name(&file.filename) || !safe_subfolder(&file.subfolder) {
                tracing::warn!(name = ?file.filename, subfolder = ?file.subfolder, "an output with a name the suite doesn't take is left in ComfyUI");
                continue;
            }
            // A name Claude Code loads as instructions or settings is staged only for your own
            // job (CORE-040; P4b-R29); an agent's job leaves it in ComfyUI and says so.
            if let Some(named) = instruction_output(&file, self.job.writer) {
                tracing::warn!(name = %named, "an output named like Claude Code's instructions is left in ComfyUI");
                warnings.push(format!(
                    "{named} was left in ComfyUI (instruction_surface): Claude Code loads that \
                     name as instructions or settings, so only a job you start from the app \
                     stages it"
                ));
                continue;
            }
            // Two outputs of one name (in two subfolders) are staged side by side.
            let name = salvage::free_name(&mut taken, &file.filename);
            let dest = staging.dir.join(&name);
            if dest.parent() != Some(staging.dir.as_path()) {
                continue;
            }
            match self.client.view_to(&file, &dest).await {
                Ok((size, sha256)) => {
                    let at = dest.clone();
                    let read_back = off_runtime(move || sha256_file(&at)).await.ok();
                    let checked = self.job.failpoint("jobs.after_outputs");
                    staged.push((file.clone(), dest, sha256.clone()));
                    if checked.is_err() || read_back != Some((size, sha256)) {
                        bad = Some(format!("{} does not match ComfyUI's copy", file.filename));
                        break;
                    }
                }
                Err(e) => {
                    bad = Some(format!("{} could not be fetched: {e}", file.filename));
                    break;
                }
            }
        }
        if let Some(why) = bad {
            let (dir, dests): (PathBuf, Vec<PathBuf>) = (
                staging.dir.clone(),
                staged.iter().map(|(_, dest, _)| dest.clone()).collect(),
            );
            let _ = off_runtime(move || {
                for dest in &dests {
                    let _ = fsops::discard_unverified(&dir, dest);
                }
                Ok(())
            })
            .await;
            self.report_failed_windows(&windows);
            return Err(JobFailure::Final(untrusted(
                error(
                    &codes::STORE_IO,
                    "The job's outputs could not be staged; ComfyUI's copies are kept. Retry \
                     the job.",
                    self.job,
                ),
                &why,
            )));
        }
        // Verified: now the ComfyUI-side copies with the job's prefix go; the others stay.
        if let Some(root) = &self.endpoint.root {
            let mut copies = Vec::new();
            for (file, _, _) in &staged {
                if !file.filename.starts_with(&self.prefix) {
                    tracing::info!(name = ?file.filename, "an output without the job's prefix is left in ComfyUI's folder");
                    continue;
                }
                let mut at = root.join(&file.kind);
                for part in file.subfolder.split('/').filter(|p| !p.is_empty()) {
                    at.push(part);
                }
                at.push(&file.filename);
                copies.push(at);
            }
            let root = root.clone();
            let _ = off_runtime(move || {
                for at in &copies {
                    if let Err(e) = fsops::remove_engine_file(&root, at) {
                        tracing::warn!(file = %at.display(), error = %e, "an output's ComfyUI copy could not be removed");
                    }
                }
                Ok(())
            })
            .await;
        }
        let artifacts: Vec<FileRef> = staged
            .iter()
            .map(|(_, dest, sha256)| {
                let name = dest
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                staging.file_ref(&name, sha256)
            })
            .collect();
        let executed = history
            .get("prompt")
            .and_then(|p| p.get(2))
            .cloned()
            .unwrap_or(Value::Null);
        let mut structured = json!({
            "prompt_id": prompt_id,
            "outputs": artifacts.len(),
            "executed_graph": executed,
        });
        if !warnings.is_empty() {
            structured["warnings"] = json!(warnings);
        }
        Ok(JobDone {
            structured,
            artifacts,
            record: None,
            windows,
        })
    }

    /// The `/history` entry of a prompt that just ended (it may come a moment after the event).
    async fn wait_history(&self, prompt_id: &str) -> Result<Value, JobFailure> {
        let deadline = tokio::time::Instant::now() + HISTORY_WAIT;
        loop {
            match self.client.history(prompt_id).await {
                Ok(Some(history)) => return Ok(history),
                Ok(None) if tokio::time::Instant::now() < deadline => {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                Ok(None) => {
                    return Err(JobFailure::Final(error(
                        &codes::COMFYUI_EXECUTION_FAILED,
                        "ComfyUI reported the prompt done but has no history of it.",
                        self.job,
                    )));
                }
                Err(e) => return Err(unreachable(&e, self.job)),
            }
        }
    }
}

/// Whether a `/history` entry is a success.
pub(super) fn succeeded(history: &Value) -> bool {
    history["status"]["status_str"] == "success" || history["status"]["completed"] == true
}

/// The output files of a `/history` entry: every `{filename, subfolder, type: "output"}` under
/// a node's outputs, in node order (their names are checked by the caller).
fn output_files(history: &Value) -> Vec<OutputFile> {
    let mut files = Vec::new();
    for node in history["outputs"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.values())
    {
        for list in node.as_object().into_iter().flat_map(|m| m.values()) {
            for item in list.as_array().into_iter().flatten() {
                let (Some(filename), Some(kind)) = (
                    item.get("filename").and_then(Value::as_str),
                    item.get("type").and_then(Value::as_str),
                ) else {
                    continue;
                };
                if kind != "output" {
                    continue;
                }
                files.push(OutputFile {
                    filename: filename.to_string(),
                    subfolder: item
                        .get("subfolder")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    kind: kind.to_string(),
                });
            }
        }
    }
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: ARCH-060, CORE-130
    fn output_names_that_could_leave_staging_are_refused() {
        for bad in [
            "C:evil.png",
            "a.png:stream",
            "..",
            ".",
            "dir\\x.png",
            "x/y.png",
            "x.png.",
            "x.png ",
            "NUL.png",
            "com1",
            "",
            "a\u{1}b",
        ] {
            assert!(!safe_name(bad), "{bad:?}");
        }
        for good in [
            "lil_0123456789abcdef__00001_.png",
            "ComfyUI 00001.webp",
            "COM.png",
        ] {
            assert!(safe_name(good), "{good:?}");
        }
        assert!(safe_subfolder("") && safe_subfolder("a/b"));
        assert!(!safe_subfolder("C:x") && !safe_subfolder("a/../b"));
    }
}
