//! The Jobs panel's own state (APP-114; P4c-R22, Appendix J "App state"):
//! `<local dir>\shell\jobs.json`, one for every app that shows the panel
//! ([`crate::shared_state`]), `{"version": 1, "cleared_before": {"<workspace id>": "<utc>"}}`.
//!
//! "Clear inactive" keeps a time per workspace here, and the panel's Finished list hides the jobs
//! that finished before it. No record is deleted and no core call is made. A file that doesn't
//! parse, or has another version, is set aside as `jobs.json.bad-<YYYYMMDDTHHMMSSZ>` and the panel
//! starts with nothing cleared; one that can't be read is left alone and never written over, as
//! the app's `state.json` is ([`crate::app_state`]). Writes go through `replace_file`.

use std::collections::BTreeMap;
use std::io;
use std::path::Path;

use lil_protocol::codes::APP_STATE_UNUSABLE;
use serde::{Deserialize, Serialize};

use crate::app_state::utc_now;
use crate::diagnostics::{self, At};
use crate::format::parse_utc_ms;
use crate::layout_file::{retry_shared, set_aside, write_replacing};

/// The `version` this build reads and writes.
pub const JOBS_VERSION: u64 = 1;

/// The file's name in the shared panels' state folder.
pub const JOBS_FILE: &str = "jobs.json";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct JobsFile {
    version: u64,
    cleared_before: BTreeMap<String, String>,
}

/// What the file holds: its times, or `None` when it is there and couldn't be read (another
/// program holds it, say), so that a write doesn't drop the other workspaces' times. A file that
/// can't be read, or doesn't parse and can't be set aside, is reported (`app.state_unusable`,
/// Appendix M "App reports"); a read that finds the file well, or no file, passes.
fn load(dir: &Path) -> Option<BTreeMap<String, String>> {
    let path = dir.join(JOBS_FILE);
    let at = At::file("jobs_state.load", &path);
    // Text that isn't UTF-8 is a file that doesn't parse.
    let read = match retry_shared(|| std::fs::read_to_string(&path)) {
        Err(e) if e.kind() == io::ErrorKind::InvalidData => Ok(String::new()),
        other => other,
    };
    match read {
        Ok(text) => match serde_json::from_str::<JobsFile>(&text) {
            Ok(file) if file.version == JOBS_VERSION => {
                diagnostics::passed(&APP_STATE_UNUSABLE, &at);
                Some(file.cleared_before)
            }
            Ok(_) | Err(_) => {
                if let Err(e) = set_aside(&path, &utc_now()) {
                    tracing::warn!(error = %e, "the jobs state couldn't be set aside");
                    diagnostics::report(
                        &APP_STATE_UNUSABLE,
                        &at,
                        "The Jobs panel's state doesn't parse and couldn't be set aside.",
                        diagnostics::io_data(&e),
                    );
                }
                Some(BTreeMap::new())
            }
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            diagnostics::passed(&APP_STATE_UNUSABLE, &at);
            Some(BTreeMap::new())
        }
        Err(e) => {
            tracing::warn!(error = %e, "the jobs state can't be read");
            diagnostics::report(
                &APP_STATE_UNUSABLE,
                &at,
                "The Jobs panel's state can't be read.",
                diagnostics::io_data(&e),
            );
            None
        }
    }
}

/// When "Clear inactive" was last used in workspace `ws` (RFC 3339 UTC), from the state folder
/// `dir`; `None` when never, or when what is kept doesn't read.
pub fn cleared_before(dir: &Path, ws: &str) -> Option<String> {
    load(dir)?
        .remove(ws)
        .filter(|utc| parse_utc_ms(utc).is_some())
}

/// Records `utc` (RFC 3339) as workspace `ws`'s "Clear inactive" time in `dir`, and writes the
/// file.
///
/// # Errors
/// Why it wasn't written: `utc` isn't an RFC 3339 time, the file is there and couldn't be read
/// (the write would replace the other workspaces' times with nothing), or the write failed.
pub fn set_cleared_before(dir: &Path, ws: &str, utc: &str) -> io::Result<()> {
    if parse_utc_ms(utc).is_none() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{utc:?} isn't an RFC 3339 time"),
        ));
    }
    let Some(mut cleared) = load(dir) else {
        return Err(io::Error::other(
            "the jobs state couldn't be read, so it isn't written over",
        ));
    };
    cleared.insert(ws.to_string(), utc.to_string());
    let file = JobsFile {
        version: JOBS_VERSION,
        cleared_before: cleared,
    };
    let text = serde_json::to_vec_pretty(&file).map_err(io::Error::other)?;
    write_replacing(&dir.join(JOBS_FILE), &text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(dir: &Path) -> Vec<String> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }

    #[test] // spec: APP-114
    fn jobs_json_round_trips_per_workspace() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("apps").join("image");
        assert_eq!(cleared_before(&dir, "ws_a"), None, "nothing yet");
        assert!(!dir.exists(), "asking writes nothing");

        set_cleared_before(&dir, "ws_a", "2026-12-05T10:00:00Z").unwrap();
        set_cleared_before(&dir, "ws_b", "2026-12-04T09:00:00.250Z").unwrap();
        set_cleared_before(&dir, "ws_a", "2026-12-05T11:30:00Z").unwrap();

        let text: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("jobs.json")).unwrap()).unwrap();
        assert_eq!(
            text,
            serde_json::json!({"version": 1, "cleared_before": {
                "ws_a": "2026-12-05T11:30:00Z",
                "ws_b": "2026-12-04T09:00:00.250Z"}})
        );
        assert_eq!(
            cleared_before(&dir, "ws_a").as_deref(),
            Some("2026-12-05T11:30:00Z")
        );
        assert_eq!(
            cleared_before(&dir, "ws_b").as_deref(),
            Some("2026-12-04T09:00:00.250Z")
        );
        assert_eq!(cleared_before(&dir, "ws_c"), None, "each workspace its own");

        // A time that isn't one is refused, and what is kept stays.
        assert!(set_cleared_before(&dir, "ws_a", "yesterday").is_err());
        assert_eq!(
            cleared_before(&dir, "ws_a").as_deref(),
            Some("2026-12-05T11:30:00Z")
        );
        // One written by hand that doesn't read is none.
        std::fs::write(
            dir.join("jobs.json"),
            r#"{"version": 1, "cleared_before": {"ws_a": "soon"}}"#,
        )
        .unwrap();
        assert_eq!(cleared_before(&dir, "ws_a"), None);
        assert!(
            !names(&dir).iter().any(|n| n.contains(".bad-")),
            "nothing was set aside: {:?}",
            names(&dir)
        );
    }

    #[test] // spec: APP-114
    fn an_unknown_version_is_set_aside() {
        for (n, bytes) in [
            (
                1,
                br#"{"version": 2, "cleared_before": {"ws_a": "2026-12-05T10:00:00Z"}}"#.to_vec(),
            ),
            (2, b"{nope".to_vec()),
            (3, vec![b'{', 0xFF, b'}']),
        ] {
            let root = tempfile::tempdir().unwrap();
            let dir = root.path();
            std::fs::write(dir.join("jobs.json"), bytes).unwrap();
            assert_eq!(cleared_before(dir, "ws_a"), None, "case {n}");
            let set: Vec<String> = names(dir);
            assert!(
                set.len() == 1 && set[0].starts_with("jobs.json.bad-"),
                "case {n}: {set:?}"
            );
            // Writes go on, from nothing.
            set_cleared_before(dir, "ws_b", "2026-12-05T10:00:00Z").unwrap();
            assert_eq!(
                cleared_before(dir, "ws_b").as_deref(),
                Some("2026-12-05T10:00:00Z"),
                "case {n}"
            );
            assert_eq!(cleared_before(dir, "ws_a"), None, "case {n}");
        }
    }

    /// A file that can't be read isn't written over: the other workspaces' times would go.
    #[test] // spec: APP-114
    fn an_unreadable_file_is_not_written_over() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        // A folder in its place: no portable way makes a file that can't be read but can be
        // replaced, so the error's words show the guard refused it, not the write.
        std::fs::create_dir_all(dir.join("jobs.json")).unwrap();
        assert_eq!(cleared_before(dir, "ws_a"), None);
        let e = set_cleared_before(dir, "ws_a", "2026-12-05T10:00:00Z").unwrap_err();
        assert_eq!(
            e.to_string(),
            "the jobs state couldn't be read, so it isn't written over"
        );
        assert!(dir.join("jobs.json").is_dir(), "left as it was");
    }
}
