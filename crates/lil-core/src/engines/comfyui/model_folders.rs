//! The folders ComfyUI looks for models in, in its order (CORE-130, PFP-R15): its own below
//! `<root>\models`, and those of the extra paths files it reads. Of two files with one kind and
//! name it loads the one whose folder comes first, so the order is its own, step by step:
//!
//! 1. Each kind starts with the root's folders (`ROOT_FOLDERS`).
//! 2. The files are read one after the other: `<root>\extra_model_paths.yaml`, then each one
//!    `--extra-model-paths-config` names.
//! 3. In a file, sections, keys and lines count in their order
//!    ([`lil_schema::extra_model_paths`]).
//! 4. A folder counts from its section's `base_path`, which may hold `~` and environment
//!    variables; that one, or the folder without it, counts from the file's own folder.
//! 5. The kinds `unet` and `clip` are `diffusion_models` and `text_encoders`.
//! 6. A folder goes to the end of its kind, or to the very front when its section
//!    `is_default`: two default folders stand in reverse. One that is listed already keeps its
//!    place, unless it is a default one now.
//!
//! What isn't followed: `--base-directory` and `--models-directory`, which move the root's
//! folders, and the folders below ComfyUI's output folder and those a custom node adds, which
//! no file names.

use std::collections::HashSet;
use std::io::Read as _;
use std::path::{Component, Path, PathBuf};

use lil_platform::fs::{Probe, SystemProbe};
use lil_platform::paths::strip_verbatim;
use lil_schema::extra_model_paths::{ExtraSection, MAX_BYTES, read_extra_model_paths};

use super::model_unread::{Unread, UnreadKind};
use super::model_walk::folder_key;
use crate::engines::config::is_flag;

/// The flag that names more extra paths files.
const EXTRA_PATHS_FLAG: &str = "--extra-model-paths-config";

/// ComfyUI's kinds of model and the folders it gives each below `models`, in its order. The
/// kinds of [`NOT_MODELS`] are left out.
const ROOT_FOLDERS: [(&str, &str); 27] = [
    ("checkpoints", "checkpoints"),
    ("loras", "loras"),
    ("vae", "vae"),
    ("text_encoders", "text_encoders"),
    ("text_encoders", "clip"),
    ("diffusion_models", "unet"),
    ("diffusion_models", "diffusion_models"),
    ("clip_vision", "clip_vision"),
    ("style_models", "style_models"),
    ("embeddings", "embeddings"),
    ("diffusers", "diffusers"),
    ("vae_approx", "vae_approx"),
    ("controlnet", "controlnet"),
    ("controlnet", "t2i_adapter"),
    ("gligen", "gligen"),
    ("upscale_models", "upscale_models"),
    ("latent_upscale_models", "latent_upscale_models"),
    ("hypernetworks", "hypernetworks"),
    ("photomaker", "photomaker"),
    ("classifiers", "classifiers"),
    ("model_patches", "model_patches"),
    ("audio_encoders", "audio_encoders"),
    ("background_removal", "background_removal"),
    ("frame_interpolation", "frame_interpolation"),
    ("geometry_estimation", "geometry_estimation"),
    ("optical_flow", "optical_flow"),
    ("detection", "detection"),
];

/// The kinds whose folders hold no models. Extra files often name the checkpoints' folder for
/// `configs` too, which only takes its `.yaml` files.
const NOT_MODELS: [&str; 3] = ["custom_nodes", "configs", "datasets"];

/// A folder ComfyUI looks for models in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelFolder {
    /// `checkpoints`, `loras`, …
    pub kind: String,
    pub dir: PathBuf,
}

/// ComfyUI's model folders ([`model_folders()`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModelFolders {
    /// Kind by kind, each kind's in the order ComfyUI looks in them; a real folder once in a
    /// kind. The root's own are here whether or not they exist.
    pub folders: Vec<ModelFolder>,
    /// The extra paths files that couldn't be read, and the folders they name that couldn't,
    /// those that aren't there included: models may be there.
    pub unread: Vec<Unread>,
}

/// The kind of the root's folder `models\<name>`; one ComfyUI doesn't know is its own.
pub fn kind_below_models(name: &str) -> &str {
    ROOT_FOLDERS
        .iter()
        .find(|(_, folder)| folder.eq_ignore_ascii_case(name))
        .map_or(name, |(kind, _)| *kind)
}

/// The model folders of the ComfyUI in `root` with the command line `args` (its `sys.argv`, or
/// the arguments it will be started with; [`crate::engines::Engines::model_args`]). Reads files
/// and folders: call it off the runtime's threads. Nothing in an extra paths file stops it.
pub fn model_folders(root: &Path, args: &[String]) -> ModelFolders {
    let models = root.join("models");
    let mut kinds: Vec<(String, Vec<PathBuf>)> = Vec::new();
    for (kind, folder) in ROOT_FOLDERS {
        add(&mut kinds, kind, models.join(folder), false);
    }
    let own: HashSet<PathBuf> = kinds.iter().flat_map(|(_, dirs)| dirs.clone()).collect();
    let mut out = ModelFolders::default();
    for file in extra_files(root, args) {
        let read = match &file.counts_from {
            Some(dir) => read_file(&file.path).map(|sections| (dir, sections)),
            None => Err("it is relative, and where ComfyUI was started isn't known".to_string()),
        };
        match read {
            Ok((dir, sections)) => {
                for section in sections {
                    add_section(&mut kinds, dir, section);
                }
            }
            Err(why) => {
                out.unread.push(Unread {
                    path: file.path,
                    kind: UnreadKind::PathsFile,
                    why: Some(why),
                });
            }
        }
    }
    for (kind, dirs) in kinds {
        let mut seen = HashSet::new();
        for dir in dirs {
            if !own.contains(&dir)
                && let Err(e) = SystemProbe.read_dir(&dir)
            {
                if !out.unread.iter().any(|u| u.path == dir) {
                    out.unread.push(Unread::folder(dir, &e));
                }
            } else if seen.insert(folder_key(&dir, &SystemProbe)) {
                let kind = kind.clone();
                out.folders.push(ModelFolder { kind, dir });
            }
        }
    }
    out
}

/// Lists `dir` for `kind` (step 6 of the module docs).
fn add(kinds: &mut Vec<(String, Vec<PathBuf>)>, kind: &str, dir: PathBuf, is_default: bool) {
    let at = kinds.iter().position(|(k, _)| k == kind);
    let at = at.unwrap_or_else(|| {
        kinds.push((kind.to_string(), Vec::new()));
        kinds.len() - 1
    });
    let dirs = &mut kinds[at].1;
    if is_default {
        dirs.retain(|d| *d != dir);
        dirs.insert(0, dir);
    } else if !dirs.contains(&dir) {
        dirs.push(dir);
    }
}

/// Lists the folders of a file's `section` (steps 4 and 5); `file_dir` is the file's folder.
fn add_section(kinds: &mut Vec<(String, Vec<PathBuf>)>, file_dir: &Path, section: ExtraSection) {
    let var = |name: &str| std::env::var(name).ok();
    let base = section.base_path.map_or_else(
        || file_dir.to_path_buf(),
        |base| file_dir.join(expand_vars(&expand_home(&base, &var), &var)),
    );
    for (key, folder) in section.folders {
        let kind = match key.as_str() {
            "unet" => "diffusion_models",
            "clip" => "text_encoders",
            other => other,
        };
        if !NOT_MODELS.contains(&kind) {
            add(kinds, kind, normal(&base.join(folder)), section.is_default);
        }
    }
}

/// `path` without `.`, `..` and a separator at its end, links not followed.
fn normal(path: &Path) -> PathBuf {
    std::path::absolute(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .components()
        .collect()
}

/// An extra paths file ComfyUI reads.
struct ExtraFile {
    path: PathBuf,
    /// The folder its relative paths count from; `None` when where the file is isn't known.
    counts_from: Option<PathBuf>,
}

/// The extra paths files in ComfyUI's order (step 2).
fn extra_files(root: &Path, args: &[String]) -> Vec<ExtraFile> {
    let mut files = Vec::new();
    let path = root.join("extra_model_paths.yaml");
    // Only a file counts; one that can't be looked at is found out by reading it.
    let there = match std::fs::metadata(&path) {
        Ok(found) => found.is_file(),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    };
    if there {
        // ComfyUI takes the root's own place, past a link to it.
        let real = std::fs::canonicalize(root).map(|real| strip_verbatim(&real));
        let counts_from = Some(real.unwrap_or_else(|_| root.to_path_buf()));
        files.push(ExtraFile { path, counts_from });
    }
    let started_in = started_in(root, args);
    for named in extra_paths_values(args).into_iter().map(PathBuf::from) {
        let path = match &started_in {
            _ if named.is_absolute() => normal(&named),
            Some(dir) => normal(&dir.join(&named)),
            None => {
                files.push(ExtraFile {
                    path: named,
                    counts_from: None,
                });
                continue;
            }
        };
        let counts_from = path.parent().map(Path::to_path_buf);
        files.push(ExtraFile { path, counts_from });
    }
    files
}

/// The values of [`EXTRA_PATHS_FLAG`] in `args`, in order, as argparse takes them: the flag
/// whole or shortened, any number of times; `--flag=value` has one, `--flag` every argument up
/// to the next flag.
fn extra_paths_values(args: &[String]) -> Vec<&str> {
    let mut values = Vec::new();
    let mut taking = false;
    for arg in args {
        if arg.starts_with('-') {
            let ours = is_flag(arg, EXTRA_PATHS_FLAG);
            let joined = arg.split_once('=').map(|(_, value)| value);
            taking = ours && joined.is_none();
            values.extend(joined.filter(|_| ours));
        } else if taking {
            values.push(arg);
        }
    }
    values
}

/// The folder ComfyUI was started in, from its script as the command line has it (`main.py` in
/// `root`, `ComfyUI\main.py` beside it, as the portable package does); `root` when `args` names
/// none, since the core starts it there. `None`: the script doesn't tell.
fn started_in(root: &Path, args: &[String]) -> Option<PathBuf> {
    let Some(script) = args.first().filter(|a| !a.starts_with('-')) else {
        return Some(root.to_path_buf());
    };
    let mut at = root;
    for part in Path::new(script).parent()?.components().rev() {
        match part {
            Component::CurDir => {}
            Component::Normal(name) if at.file_name()?.eq_ignore_ascii_case(name) => {
                at = at.parent()?;
            }
            _ => return None,
        }
    }
    Some(at.to_path_buf())
}

/// The sections of the extra paths file at `path`.
fn read_file(path: &Path) -> Result<Vec<ExtraSection>, String> {
    let file = SystemProbe.open_read(path).map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    // One byte more than is read, so a larger file is told from one that fits.
    file.take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_BYTES {
        return Err("it is too large".to_string());
    }
    read_extra_model_paths(&String::from_utf8(bytes).map_err(|e| e.to_string())?)
}

/// `path` with a leading `~` as Python expands it on Windows: `USERPROFILE`, else `HOMEDRIVE`
/// and `HOMEPATH`. Another user's (`~name`) is left as it is.
fn expand_home(path: &str, var: &dyn Fn(&str) -> Option<String>) -> String {
    let home = || {
        var("USERPROFILE")
            .or_else(|| Some(var("HOMEDRIVE").unwrap_or_default() + &var("HOMEPATH")?))
    };
    match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(['/', '\\']) => {
            home().map_or_else(|| path.to_string(), |home| home + rest)
        }
        _ => path.to_string(),
    }
}

/// `path` with its environment variables as Python expands them on Windows: `%NAME%`, `$NAME`
/// and `${NAME}`; `%%` and `$$` are one sign, what stands in single quotes is left alone, and
/// so is a variable that isn't set.
fn expand_vars(path: &str, var: &dyn Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = path;
    while let Some(at) = rest.find(['\'', '%', '$']) {
        out.push_str(&rest[..at]);
        let sign = &rest[at..=at];
        let after = &rest[at + 1..];
        // What the sign starts: its name, and how long it is after the sign.
        let (name, len) = if sign != "'" && after.starts_with(sign) {
            out.push_str(sign);
            rest = &after[1..];
            continue;
        } else if let Some(braced) = after.strip_prefix('{').filter(|_| sign == "$") {
            let Some(end) = braced.find('}') else {
                return out + &rest[at..];
            };
            (&braced[..end], end + 2)
        } else if sign == "$" {
            let end = after
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                .unwrap_or(after.len());
            (&after[..end], end)
        } else {
            let Some(end) = after.find(sign) else {
                return out + &rest[at..];
            };
            (&after[..end], end + 1)
        };
        match var(name).filter(|_| sign != "'" && !name.is_empty()) {
            Some(value) => out.push_str(&value),
            None => out.push_str(&rest[at..at + 1 + len]),
        }
        rest = &after[len..];
    }
    out + rest
}

#[cfg(test)]
mod tests {
    use super::*;

    fn var(name: &str) -> Option<String> {
        match name {
            "USERPROFILE" => Some(r"C:\home".to_string()),
            "DISK" => Some("D:".to_string()),
            "a-b" => Some("dash".to_string()),
            _ => None,
        }
    }

    #[test] // spec: CORE-130
    fn home_is_the_profile_folder() {
        for (path, expanded) in [
            ("~", r"C:\home"),
            ("~/models", r"C:\home/models"),
            (r"~\models", r"C:\home\models"),
            ("~other/models", "~other/models"),
            ("models/~", "models/~"),
        ] {
            assert_eq!(expand_home(path, &var), expanded);
        }
        let older = |name: &str| match name {
            "HOMEDRIVE" => Some("E:".to_string()),
            "HOMEPATH" => Some(r"\me".to_string()),
            _ => None,
        };
        assert_eq!(expand_home("~/m", &older), r"E:\me/m");
        assert_eq!(expand_home("~/m", &|_| None), "~/m");
    }

    #[test] // spec: CORE-130
    fn variables_are_expanded_as_python_does_on_windows() {
        for (path, expanded) in [
            ("plain/é", "plain/é"),
            (r"%DISK%\m", r"D:\m"),
            ("$DISK/m", "D:/m"),
            ("${DISK}/m-$a-b", "D:/m-dash"),
            ("é%DISK%é$DISK", "éD:éD:"),
            (
                "%NOT_SET%/$NOT_SET/${NOT_SET}",
                "%NOT_SET%/$NOT_SET/${NOT_SET}",
            ),
            ("100%%/$$DISK", "100%/$DISK"),
            ("50%/m", "50%/m"),
            ("a/${DISK", "a/${DISK"),
            ("'%DISK%'/$DISK", "'%DISK%'/D:"),
            ("it's/%DISK%", "it's/%DISK%"),
            ("a$/b", "a$/b"),
        ] {
            assert_eq!(expand_vars(path, &var), expanded, "{path}");
        }
    }

    /// The kinds of the root's folders, whatever case the disk has them in.
    #[test] // spec: CORE-130
    fn a_root_folder_has_its_kind() {
        for (name, kind) in [
            ("unet", "diffusion_models"),
            ("Clip", "text_encoders"),
            ("t2i_adapter", "controlnet"),
            ("loras", "loras"),
            ("my_kind", "my_kind"),
        ] {
            assert_eq!(kind_below_models(name), kind);
        }
    }
}
