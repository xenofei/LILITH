//! What the shared panels' state files have in common (Appendix J "App state"): one JSON file with a
//! `version` in the shared folder ([`crate::shared_state`]), read and written the same way by
//! [`crate::jobs_state`], [`crate::browser_state`] and [`crate::generate_state`].
//!
//! A file that isn't one the panel reads is set aside as `<name>.bad-<YYYYMMDDTHHMMSSZ>`; one that
//! can't be read is left alone and never written over, as the app's `state.json` is
//! ([`crate::app_state`]). No log line and no report holds any of a file's text: one of them holds
//! your prompt.

use std::io;
use std::path::Path;

use lil_protocol::codes::APP_STATE_UNUSABLE;
use serde::Serialize;

use crate::app_state::utc_now;
use crate::diagnostics::{self, At};
use crate::layout_file::{retry_shared, set_aside, write_replacing};

/// One of the files, and what it is called.
pub(crate) struct StateFile {
    pub name: &'static str,
    /// The read's operation in a report, such as `jobs_state.load`.
    pub load_op: &'static str,
    /// In the log and in an error: `jobs state`.
    pub kept: &'static str,
    /// In a report, at the start of a sentence: `The Jobs panel's state`.
    pub title: &'static str,
}

impl StateFile {
    /// The file in `dir` as `parse` takes its text; `Some(None)` when there is none, or `parse`
    /// doesn't take it (it is set aside first); `None` when it is there and couldn't be read (another
    /// program holds it, say), so that a write doesn't drop what it holds.
    /// A file that can't be read, or isn't taken and can't be set aside, is reported
    /// (`app.state_unusable`, Appendix M "App reports"); a read that finds the file well, or no file,
    /// passes.
    pub fn read<T>(&self, dir: &Path, parse: impl FnOnce(&str) -> Option<T>) -> Option<Option<T>> {
        let path = dir.join(self.name);
        let at = At::file(self.load_op, &path);
        let title = self.title;
        // Text that isn't UTF-8 is a file that doesn't parse.
        let text = match retry_shared(|| std::fs::read_to_string(&path)) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::InvalidData => String::new(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                diagnostics::passed(&APP_STATE_UNUSABLE, &at);
                return Some(None);
            }
            Err(e) => {
                tracing::warn!(error = %e, "the {} can't be read", self.kept);
                diagnostics::report(
                    &APP_STATE_UNUSABLE,
                    &at,
                    &format!("{title} can't be read."),
                    diagnostics::io_data(&e),
                );
                return None;
            }
        };
        let taken = parse(&text);
        if taken.is_some() {
            diagnostics::passed(&APP_STATE_UNUSABLE, &at);
        } else if let Err(e) = set_aside(&path, &utc_now()) {
            tracing::warn!(error = %e, "the {} couldn't be set aside", self.kept);
            diagnostics::report(
                &APP_STATE_UNUSABLE,
                &at,
                &format!("{title} doesn't parse and couldn't be set aside."),
                diagnostics::io_data(&e),
            );
        }
        Some(taken)
    }

    /// Why a file that [`StateFile::read`] couldn't read isn't written.
    pub fn unread(&self) -> io::Error {
        io::Error::other(format!(
            "the {} couldn't be read, so it isn't written over",
            self.kept
        ))
    }

    /// Writes `file` into `dir` through `replace_file`.
    ///
    /// # Errors
    /// The write's own.
    pub fn write(&self, dir: &Path, file: &impl Serialize) -> io::Result<()> {
        let text = serde_json::to_vec_pretty(file).map_err(io::Error::other)?;
        write_replacing(&dir.join(self.name), &text)
    }
}
