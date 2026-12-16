//! "Run checks" (QA-096; P4e-R13; Appendix K, "Run checks"): the owner's request to run a
//! proposed small note's suites and make its before and after pictures, once they have read its
//! change, and the record of how that went, `run/checks.json`.
//!
//! No code the model wrote runs before the owner has read the change (owner decision,
//! 2026-12-15): the runner only builds a note before proposing it, and runs its suites and its
//! grabs only after "Run checks" in the Point and note panel or `lil dev notes check <id>`. The
//! worker does it ([`crate::runner::Runner::check_next`]); this module holds the request, the
//! record, which grab tests take a changed file's pictures ([`grabs_for`]) and how their
//! pictures become the note's `run/before-<n>.png` and `run/after-<n>.png` ([`copy_pictures`]).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::store::{now_utc, write_json};
use crate::{NoteError, NoteId, Result, Size, State, Store};

/// The record of a note's checks, in its `run/`.
pub const CHECKS_JSON: &str = "checks.json";

/// The most grab tests one "Run checks" runs (each twice: on the base's build and on the
/// note's); the rest are named in `grabs_left_out`.
pub const MAX_GRABS: usize = 6;

/// The most before and after pairs one "Run checks" keeps.
pub const MAX_PICTURES: usize = 24;

/// The largest picture a grab may leave that is copied into the note.
const MAX_PICTURE_BYTES: u64 = 32 * 1024 * 1024;

/// Where a note's checks are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChecksState {
    /// Not run yet: the owner reads the change first.
    NotRun,
    /// Asked for; the worker runs them next.
    Requested,
    /// The worker is running them.
    Running,
    Passed,
    /// Failed, and why in words.
    Failed(String),
}

/// One check's command and how it went.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckReport {
    pub command: Vec<String>,
    pub passed: bool,
    /// Its last lines of output.
    pub tail: String,
}

/// A changed file and the grab tests that take its pictures (none: no picture for this part).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileGrabs {
    pub path: String,
    pub grabs: Vec<String>,
}

/// One pair of pictures: `run/before-<n>.png` and `run/after-<n>.png`, from the grab `grab`'s
/// picture `name`. Either may be missing (a picture only one build made).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PictureRecord {
    pub n: usize,
    pub grab: String,
    pub name: String,
}

/// The Point and note panel's status line for `state`, also `lil dev notes work`'s.
pub fn checks_words(state: &ChecksState) -> String {
    match state {
        ChecksState::NotRun => "Checks not run yet. Read the change, then run them.".into(),
        ChecksState::Requested | ChecksState::Running => "Checks running\u{2026}".into(),
        ChecksState::Passed => "Checks passed".into(),
        ChecksState::Failed(why) => format!("Checks failed: {why}"),
    }
}

/// `run/checks.json`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ChecksRecord {
    pub schema: u32,
    /// `requested`, `running`, `passed` or `failed`.
    pub state: String,
    pub requested_utc: Option<String>,
    pub started_utc: Option<String>,
    pub ended_utc: Option<String>,
    /// The proposed commit the checks were asked for and ran on: the note's `commit.json` when
    /// the owner asked. A request for any other commit never runs.
    pub commit: Option<String>,
    /// Why they failed, in words.
    pub detail: Option<String>,
    /// The suites the run's report named.
    pub suites: Vec<String>,
    /// The changed files outside tests, each with its grab tests.
    pub files: Vec<FileGrabs>,
    /// The grab tests past [`MAX_GRABS`], which didn't run.
    pub grabs_left_out: Vec<String>,
    pub pictures: Vec<PictureRecord>,
    /// Every command, in order: the builds, the suites and the grabs.
    pub checks: Vec<CheckReport>,
}

impl Store {
    fn checks_path(&self, id: &NoteId) -> PathBuf {
        self.note_dir(id).join("run").join(CHECKS_JSON)
    }

    /// The note's `run/checks.json`; `None` when it has none (or it can't be read).
    pub fn checks(&self, id: &NoteId) -> Option<ChecksRecord> {
        let bytes = std::fs::read(self.checks_path(id)).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    /// Where the note's checks are.
    pub fn checks_state(&self, id: &NoteId) -> ChecksState {
        let Some(record) = self.checks(id) else {
            return ChecksState::NotRun;
        };
        match record.state.as_str() {
            "requested" => ChecksState::Requested,
            "running" => ChecksState::Running,
            "passed" => ChecksState::Passed,
            "failed" => ChecksState::Failed(record.detail.unwrap_or_default()),
            _ => ChecksState::NotRun,
        }
    }

    /// "Run checks", the owner's (the app's button or `lil dev notes check <id>`), never the
    /// worker's or the model's: under the note's lock, a proposed small note's checks are asked
    /// for its proposed commit (its `commit.json`, recorded in the request), and the worker runs
    /// them next. Any other note is refused in words ([`NoteError::NotProposed`]), and so are
    /// checks that run already ([`NoteError::ChecksRunning`]) and a note with no commit recorded;
    /// nothing is written then. Asking again for checks that ran asks for them again.
    pub fn request_checks(&self, id: &NoteId) -> Result<()> {
        let _held = self.lock(id)?;
        let record = self.read_state(id)?;
        if record.size != Size::Small || record.state != State::Proposed {
            return Err(NoteError::NotProposed {
                id: id.clone(),
                size: record.size,
                state: record.state,
            });
        }
        if self.checks_state(id) == ChecksState::Running {
            return Err(NoteError::ChecksRunning(id.clone()));
        }
        let Some(commit) = self.commit(id) else {
            return Err(NoteError::Run(format!(
                "note {id} has no commit recorded by the runner, so there is nothing to check"
            )));
        };
        let path = self.checks_path(id);
        if let Some(run) = path.parent() {
            std::fs::create_dir_all(run).map_err(|e| NoteError::Io(run.to_path_buf(), e))?;
        }
        write_json(
            &path,
            &ChecksRecord {
                schema: 1,
                state: "requested".into(),
                requested_utc: Some(now_utc()),
                commit: Some(commit),
                ..ChecksRecord::default()
            },
        )
    }

    /// The worker's start of the note's checks, under its lock: only while the note is a
    /// proposed small note whose checks were asked for its commit now ([`Store::request_for`]),
    /// which then run (`started` is the time). Whether they start.
    pub(crate) fn start_checks(&self, id: &NoteId, started: &str) -> Result<bool> {
        let _held = self.lock(id)?;
        let record = self.read_state(id)?;
        if !self.request_for_commit(id)? {
            return Ok(false);
        }
        let Some(mut checks) = self.checks(id) else {
            return Ok(false);
        };
        if record.size != Size::Small || record.state != State::Proposed {
            return Ok(false);
        }
        checks.state = "running".into();
        checks.started_utc = Some(started.to_string());
        write_json(&self.checks_path(id), &checks)?;
        Ok(true)
    }

    /// Whether the note's checks are asked for its proposed commit now, under its lock: a request
    /// for another commit (or none), which no owner made for the change there now, is removed
    /// with any pictures ([`Store::clear_checks`]) and never runs.
    pub(crate) fn request_for(&self, id: &NoteId) -> Result<bool> {
        let _held = self.lock(id)?;
        self.request_for_commit(id)
    }

    /// [`Store::request_for`], under the note's lock already.
    fn request_for_commit(&self, id: &NoteId) -> Result<bool> {
        let Some(checks) = self.checks(id).filter(|c| c.state == "requested") else {
            return Ok(false);
        };
        let now = self.commit(id);
        if now.is_some() && checks.commit == now {
            return Ok(true);
        }
        self.clear_checks(id)?;
        Ok(false)
    }

    /// Writes the note's `run/checks.json` (already scrubbed), under its lock.
    pub(crate) fn write_checks(&self, id: &NoteId, value: &Value) -> Result<()> {
        let _held = self.lock(id)?;
        write_json(&self.checks_path(id), value)
    }

    /// Removes the note's checks and pictures (`checks.json`, `before-<n>.png`,
    /// `after-<n>.png`): a new run starts with none.
    pub(crate) fn clear_checks(&self, id: &NoteId) -> Result<()> {
        let run = self.note_dir(id).join("run");
        let Ok(entries) = std::fs::read_dir(&run) else {
            return Ok(());
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let picture = name.ends_with(".png")
                && (name.starts_with("before-") || name.starts_with("after-"));
            if name == CHECKS_JSON || picture {
                let path = entry.path();
                std::fs::remove_file(&path).map_err(|e| NoteError::Io(path, e))?;
            }
        }
        Ok(())
    }

    /// The first note whose checks are running, if any: `land` and
    /// `accept-checkout-git` wait for them, as for a running note.
    pub fn checks_running(&self) -> Option<NoteId> {
        self.list()
            .into_iter()
            .map(|note| note.id)
            .find(|id| self.checks_state(id) == ChecksState::Running)
    }

    /// At the worker's start: checks left running (the PC slept, or the worker was ended)
    /// failed, in words.
    pub(crate) fn end_stale_checks(&self) -> Result<()> {
        while let Some(id) = self.checks_running() {
            let mut record = self.checks(&id).unwrap_or_default();
            record.state = "failed".into();
            record.detail = Some(
                "the worker stopped during the checks (the PC slept, or it was ended): run them \
                 again"
                    .into(),
            );
            let value = serde_json::to_value(&record)
                .map_err(|e| NoteError::Json(self.checks_path(&id), e))?;
            self.write_checks(&id, &value)?;
        }
        Ok(())
    }
}

/// Whether `name` is a grab test's name: `grab_` and lowercase letters, digits or `_`, as the
/// test's file `grab_<name>.qml` names it.
pub fn is_grab_name(name: &str) -> bool {
    name.strip_prefix("grab_").is_some_and(|rest| {
        !rest.is_empty()
            && rest
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
    })
}

/// Which grab tests take which changed file's pictures ([`grabs_for`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GrabPlan {
    /// The changed files outside tests, each with its grab tests.
    pub files: Vec<FileGrabs>,
    /// The grab tests to run, by name, at most [`MAX_GRABS`].
    pub run: Vec<String>,
    /// The grab tests past [`MAX_GRABS`].
    pub left_out: Vec<String>,
}

/// The grab tests that take the pictures of the `changed` files (repo-relative, `/`), as
/// `worktree` holds them (the base, the owner's own code). A changed file's component is its
/// file name without `.qml` or `.js` (`TopBar` for `TopBar.qml`); its grab tests are the
/// `grab_*.qml` files in a `tests` or `bench` folder under `apps/` whose text names that
/// component as a whole word. A file under a `tests` folder is a test, not a part, and is left
/// out. Grab tests run in name order, at most [`MAX_GRABS`].
pub fn grabs_for(worktree: &Path, changed: &[String]) -> GrabPlan {
    let mut grab_files = Vec::new();
    find_grabs(&worktree.join("apps"), &mut grab_files);
    grab_files.sort();
    let mut plan = GrabPlan::default();
    let mut all: Vec<String> = Vec::new();
    for path in changed {
        let path = path.replace('\\', "/");
        if path.split('/').any(|part| part == "tests") {
            continue;
        }
        let file = path.rsplit('/').next().unwrap_or_default();
        let stem = file
            .strip_suffix(".qml")
            .or_else(|| file.strip_suffix(".js"))
            .unwrap_or_default();
        let grabs: Vec<String> = grab_files
            .iter()
            .filter(|(_, text)| !stem.is_empty() && names_word(text, stem))
            .map(|(name, _)| name.clone())
            .collect();
        for grab in &grabs {
            if !all.contains(grab) {
                all.push(grab.clone());
            }
        }
        plan.files.push(FileGrabs { path, grabs });
    }
    all.sort();
    plan.left_out = all.split_off(all.len().min(MAX_GRABS));
    plan.run = all;
    plan
}

/// Every `grab_*.qml` in a `tests` or `bench` folder under `dir`, as `(name, text)`.
fn find_grabs(dir: &Path, into: &mut Vec<(String, String)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if meta.is_dir() {
            find_grabs(&entry.path(), into);
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let in_tests = dir
            .file_name()
            .is_some_and(|folder| folder == "tests" || folder == "bench");
        let Some(stem) = name.strip_suffix(".qml") else {
            continue;
        };
        if in_tests
            && meta.is_file()
            && is_grab_name(stem)
            && let Ok(text) = std::fs::read_to_string(entry.path())
        {
            into.push((stem.to_string(), text));
        }
    }
}

/// Whether `text` holds `word` with no letter, digit or `_` either side of it.
fn names_word(text: &str, word: &str) -> bool {
    let part = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    text.match_indices(word).any(|(at, _)| {
        !part(text[..at].chars().next_back()) && !part(text[at + word.len()..].chars().next())
    })
}

/// The pictures of the `grabs`, in their order, from `before` and `after` (`<folder>\<grab>\`,
/// each grab's `LIL_GRAB_DIR`), copied into the note's `run/` as `before-<n>.png` and
/// `after-<n>.png`: a picture's pair is the same file name from the same grab. Only plain
/// `.png` files up to 32 MiB are taken, links never, and at most [`MAX_PICTURES`] pairs.
pub(crate) fn copy_pictures(
    store: &Store,
    id: &NoteId,
    before: &Path,
    after: &Path,
    grabs: &[String],
) -> Result<Vec<PictureRecord>> {
    let run = store.note_dir(id).join("run");
    let mut pictures = Vec::new();
    for grab in grabs {
        let (made_before, made_after) = (pngs(&before.join(grab)), pngs(&after.join(grab)));
        let mut names: Vec<&String> = made_before.iter().chain(&made_after).collect();
        names.sort();
        names.dedup();
        for name in names {
            if pictures.len() == MAX_PICTURES {
                return Ok(pictures);
            }
            let n = pictures.len() + 1;
            for (made, folder, side) in [
                (&made_before, before, "before"),
                (&made_after, after, "after"),
            ] {
                if made.contains(name) {
                    let from = folder.join(grab).join(name);
                    let to = run.join(format!("{side}-{n}.png"));
                    std::fs::copy(&from, &to).map_err(|e| NoteError::Io(from.clone(), e))?;
                }
            }
            pictures.push(PictureRecord {
                n,
                grab: grab.clone(),
                name: name.clone(),
            });
        }
    }
    Ok(pictures)
}

/// The plain `.png` files of `dir` (no link, at most [`MAX_PICTURE_BYTES`]), by name.
fn pngs(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| {
            std::fs::symlink_metadata(entry.path())
                .is_ok_and(|m| m.is_file() && m.len() <= MAX_PICTURE_BYTES)
        })
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".png"))
        .collect();
    names.sort();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: QA-096
    fn a_changed_file_maps_to_the_grabs_that_name_its_component() {
        let tmp = tempfile::tempdir().unwrap();
        let tests = tmp.path().join("apps/lil-ui-kit/tests");
        let bench = tmp.path().join("apps/lil-ui-kit/bench");
        std::fs::create_dir_all(&tests).unwrap();
        std::fs::create_dir_all(&bench).unwrap();
        for (dir, name, text) in [
            (&tests, "grab_top_bar.qml", "TopBar { id: bar }\n"),
            (
                &tests,
                "grab_shell.qml",
                "ShellWindow {}\n// TopBarItem is another\n",
            ),
            (
                &tests,
                "grab_jobs.qml",
                "JobsPanel {}\nimport \"NoteStates.js\" as NoteStates\n",
            ),
            (&bench, "grab_wide.qml", "TopBar {}\n"),
            (&tests, "tst_top_bar.qml", "TopBar {}\n"),
            (&tests, "grab_Bad.qml", "TopBar {}\n"),
        ] {
            std::fs::write(dir.join(name), text).unwrap();
        }
        let changed = [
            "apps/lil-ui-kit/qml/shell/TopBar.qml".to_string(),
            "apps/lil-ui-kit/qml/notes/NoteStates.js".to_string(),
            "apps/lil-ui-kit/qml/Elsewhere.qml".to_string(),
            "apps/lil-ui-kit/tests/tst_top_bar.qml".to_string(),
        ];
        let plan = grabs_for(tmp.path(), &changed);
        assert_eq!(
            plan.files,
            [
                FileGrabs {
                    path: changed[0].clone(),
                    grabs: vec!["grab_top_bar".into(), "grab_wide".into()],
                },
                FileGrabs {
                    path: changed[1].clone(),
                    grabs: vec!["grab_jobs".into()],
                },
                FileGrabs {
                    path: changed[2].clone(),
                    grabs: vec![],
                },
            ]
        );
        assert_eq!(plan.run, ["grab_jobs", "grab_top_bar", "grab_wide"]);
        assert!(plan.left_out.is_empty());
    }

    #[test] // spec: QA-096
    fn at_most_max_grabs_run_and_the_rest_are_named() {
        let tmp = tempfile::tempdir().unwrap();
        let tests = tmp.path().join("apps/x/tests");
        std::fs::create_dir_all(&tests).unwrap();
        for n in 0..MAX_GRABS + 2 {
            std::fs::write(tests.join(format!("grab_{n}.qml")), "Panel {}\n").unwrap();
        }
        let plan = grabs_for(tmp.path(), &["apps/x/qml/Panel.qml".to_string()]);
        assert_eq!(plan.run.len(), MAX_GRABS);
        assert_eq!(plan.left_out, ["grab_6", "grab_7"]);
        assert_eq!(plan.files[0].grabs.len(), MAX_GRABS + 2);
    }

    #[test]
    fn grab_names_are_lowercase_words() {
        assert!(is_grab_name("grab_top_bar"));
        assert!(is_grab_name("grab_2"));
        for bad in [
            "grab_", "grab_Top", "grab-x", "tst_a", "grab_a b", "grab_a;b",
        ] {
            assert!(!is_grab_name(bad), "{bad}");
        }
    }
}
