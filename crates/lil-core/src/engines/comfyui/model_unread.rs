//! What the looks at ComfyUI's model folders couldn't read ([`super::model_folders`] and
//! [`super::model_walk`] return it), and how Diagnostics hears of it (CORE-130, QA-106): models
//! may be there that LILITH doesn't list.

use std::collections::HashSet;
use std::path::PathBuf;

use lil_protocol::codes;
use serde_json::json;

use crate::events::{DiagnosticsSink, Op, PlaceComponent};
use crate::jobs::EngineKind;

/// What an [`Unread`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnreadKind {
    /// An extra paths file.
    PathsFile,
    Folder,
    /// A model file.
    File,
}

/// Something ComfyUI may load models from that wasn't read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread {
    pub path: PathBuf,
    pub kind: UnreadKind,
    /// Why it can't be read. `None` for a folder that isn't there, which is no fault: example
    /// files name one for every kind, and most people have a few of them.
    pub why: Option<String>,
}

impl Unread {
    /// The folder at `path`, which couldn't be opened because of `e`.
    pub(super) fn folder(path: PathBuf, e: &std::io::Error) -> Unread {
        let gone = e.kind() == std::io::ErrorKind::NotFound;
        Unread {
            path,
            kind: UnreadKind::Folder,
            why: (!gone).then(|| e.to_string()),
        }
    }

    /// The folder at `path`, whose look ended in a panic.
    pub(super) fn unfinished(path: PathBuf) -> Unread {
        Unread {
            path,
            kind: UnreadKind::Folder,
            why: Some("the look at it broke off".to_string()),
        }
    }
}

/// Reports each of `unread` that has a fault, a path once; without one, passes: the look read
/// everything there is. `sink` is the core's route to Diagnostics.
pub(super) fn report(sink: &DiagnosticsSink, unread: &[Unread]) {
    let engine = EngineKind::ComfyUi.wire();
    let mut told = HashSet::new();
    for Unread { path, kind, why } in unread {
        let Some(why) = why.as_ref().filter(|_| told.insert(path)) else {
            continue;
        };
        let (what, words) = match kind {
            UnreadKind::PathsFile => ("paths_file", "A file that lists extra model folders"),
            UnreadKind::Folder => ("folder", "A folder of models"),
            UnreadKind::File => ("file", "A model file"),
        };
        let path = path.display().to_string();
        tracing::warn!(path, what, why, "ComfyUI's models can't all be read");
        sink.report(
            &codes::MODEL_UNREADABLE,
            PlaceComponent::Engine,
            engine,
            Op::of("engines.find_models"),
            &format!(
                "{words} can't be read, so models may be missing from the lists ({why}): {path}"
            ),
            json!({"path": path, "what": what}),
        );
    }
    if told.is_empty() {
        sink.passed(
            &codes::MODEL_UNREADABLE,
            PlaceComponent::Engine,
            engine,
            Op::of("engines.find_models"),
        );
    }
}
