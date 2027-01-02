//! What a person is told about a profile's files: each sentence names the port, the folder or the
//! file it is about, and what to do. Names and folders come from outside and are shown cut.

use std::path::Path;

use super::files::{Absence, MissingFile};

/// The most characters of a name or a folder in a sentence.
const SHOWN_CHARS: usize = 260;

pub(super) const NO_ROOT: &str = "LILITH doesn't know where your ComfyUI is, so it can't \
    look for the model files. Set root under [engines.comfyui] in suite.toml to ComfyUI's folder.";
pub(super) const FOLDERS_UNREAD: &str = "Some of ComfyUI's model folders couldn't be read, \
    and a file may be in one of them: check ComfyUI's extra_model_paths.yaml and the folders it \
    names, and that their drives are connected.";

/// `text` from outside as a sentence shows it.
fn shown(text: &str) -> String {
    lil_parse::shown_text(text, SHOWN_CHARS)
}

/// The ComfyUI on `port` takes its models from `dir`.
pub(super) fn elsewhere(port: u16, dir: &Path) -> String {
    format!(
        "The ComfyUI that answers on port {port} takes its models from `{}`, and not from the \
         ComfyUI that LILITH is set up for. Close that ComfyUI, or set root under \
         [engines.comfyui] in suite.toml to its folder.",
        shown(&dir.display().to_string())
    )
}

/// The loaders of the ComfyUI on `port` don't list `names`, which are in the configured folder.
pub(super) fn unlisted(port: u16, names: &[String]) -> String {
    let names: Vec<String> = names.iter().map(|n| format!("`{}`", shown(n))).collect();
    format!(
        "The ComfyUI on port {port} doesn't offer {}, which your ComfyUI's folder has. \
         Another ComfyUI may be answering there: close that one, or restart yours, and try again.",
        names.join(", ")
    )
}

/// What is missing, where it belongs, and what stands in its place.
pub(super) fn missing(files: &[MissingFile]) -> String {
    let (what, put) = if files.len() == 1 {
        ("A model file is", "Put it there")
    } else {
        ("Model files are", "Put each one there")
    };
    format!(
        "{what} missing in ComfyUI's folder: {}. {put} and try again.",
        list_of(files)
    )
}

/// `files` aren't found, and may be in a folder that couldn't be read.
pub(super) fn not_found(files: &[MissingFile]) -> String {
    format!(
        "Not found in ComfyUI's folder: {}. {FOLDERS_UNREAD}",
        list_of(files)
    )
}

/// What stands in a missing file's place, and why it isn't used; `None` for nothing.
pub(super) fn instead(absence: Absence) -> Option<&'static str> {
    match absence {
        Absence::Nothing => None,
        Absence::OtherContent => Some("the file with that name there is another one"),
        Absence::Hidden => Some(
            "a file that may be it is there, but another one of the same name comes first in \
             ComfyUI's folders",
        ),
        Absence::InCloud => Some("it is there, but only in the cloud: keep it on this device"),
        Absence::Unreadable => Some("a file that may be it is there, but can't be read"),
    }
}

/// Each of `files` with its size, its folder and what stands in its place.
fn list_of(files: &[MissingFile]) -> String {
    let each: Vec<String> = files
        .iter()
        .map(|file| {
            let instead = file.instead.map_or(String::new(), |i| format!(" ({i})"));
            format!(
                "`{}`, {}, in `models\\{}`{instead}",
                shown(&file.name),
                size_text(file.size),
                shown(&file.folder)
            )
        })
        .collect();
    each.join("; ")
}

/// `bytes` as a download page gives it: 4.18 GB, 253 MB.
fn size_text(bytes: u64) -> String {
    let (hundredths, millions) = (bytes / 10_000_000, bytes / 1_000_000);
    if hundredths >= 100 {
        format!("{}.{:02} GB", hundredths / 100, hundredths % 100)
    } else if millions > 0 {
        format!("{millions} MB")
    } else {
        format!("{bytes} bytes")
    }
}
