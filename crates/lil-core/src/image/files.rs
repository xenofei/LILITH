//! Whether the files a profile names are there (Appendix H "Model profiles": "Whether its files
//! are there" and "Another program's ComfyUI"). A file is found by the kind of its folder, its
//! size and its hash, never by its name: a renamed file is still the file.
//!
//! [`state`] says what is known without reading a file or asking the engine. [`check`] is the
//! job's: it makes the engine ready, reads what nobody has read yet, and ends the job before
//! anything is sent when the engine isn't the one with these files.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::Path;
use std::sync::Arc;

use lil_protocol::{CodeSpec, Detail, ErrorBody, codes};
use lil_schema::model_profile::{AddOn, FileRole, ModelProfile, ProfileFile};
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::json;

use super::words;
use crate::engines::comfyui::ComfyError;
use crate::engines::comfyui::model_files::{HashError, Shelf, ShelfFile, hash_file, shelf};
use crate::engines::comfyui::model_source::{command_line, elsewhere, listed};
use crate::engines::{EngineClass, Engines};
use crate::jobs::{EngineKind, JobCtx, JobFailure, cancelled_error};

/// ComfyUI's kind of folder for add-ons.
const ADD_ON_FOLDER: &str = "loras";

/// The files of a profile as ComfyUI's loaders take them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Installed {
    pub files: Vec<(FileRole, String)>,
    /// Each add-on's file and strength, in the profile's order.
    pub add_ons: Vec<(String, f64)>,
}

/// What is known of a profile's files without reading one.
#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Installed(Installed),
    /// A file of the right size stands in the right folder for each, and nobody has read all of
    /// them yet: [`check`] does.
    Unchecked,
    Missing(Vec<MissingFile>),
    /// Why it isn't known.
    Unknown(String),
}

/// A file a profile names and ComfyUI doesn't have.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct MissingFile {
    /// Its path below `folder`, with `/`.
    pub name: String,
    /// In bytes.
    pub size: u64,
    /// ComfyUI's kind of model, a folder below its `models`.
    pub folder: String,
    /// What stands in its place and why that isn't used; left out when nothing is there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instead: Option<&'static str>,
}

/// What stands in a missing file's place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Absence {
    Nothing,
    /// A file of its name with another content.
    OtherContent,
    /// A file that may be it, which ComfyUI doesn't see: one of the same name in a folder that
    /// comes first hides it.
    Hidden,
    /// A file that may be it, whose content is only in the cloud: reading it would download it.
    InCloud,
    /// A file that may be it and can't be read.
    Unreadable,
}

/// The files the finish of `profile` loads, besides its add-ons: its own model and upscaler, and the
/// drafts' text encoder and VAE. `None` when it has no finish.
pub fn finish_files(profile: &ModelProfile) -> Option<Vec<ProfileFile>> {
    let finish = profile.finish.as_ref()?;
    let of_drafts = profile.files.iter().filter(|f| f.role != FileRole::Model);
    Some(finish.files.iter().chain(of_drafts).cloned().collect())
}

/// A file to look for.
struct Wanted<'a> {
    name: &'a str,
    size: u64,
    sha256: &'a str,
    folder: &'a str,
    /// The loader that takes it: its class and its input.
    loader: (&'static str, &'static str),
}

/// The files of a profile, then its add-ons.
fn wanted<'a>(files: &'a [ProfileFile], add_ons: &'a [AddOn]) -> Vec<Wanted<'a>> {
    let files = files.iter().map(|file| Wanted {
        name: &file.name,
        size: file.size,
        sha256: &file.sha256,
        folder: &file.folder,
        loader: match file.role {
            FileRole::Model | FileRole::FinishModel => ("UNETLoader", "unet_name"),
            FileRole::TextEncoder => ("CLIPLoader", "clip_name"),
            FileRole::Vae => ("VAELoader", "vae_name"),
            FileRole::Upscaler => ("UpscaleModelLoader", "model_name"),
        },
    });
    let add_ons = add_ons.iter().map(|add_on| Wanted {
        name: &add_on.name,
        size: add_on.size,
        sha256: &add_on.sha256,
        folder: ADD_ON_FOLDER,
        loader: ("LoraLoaderModelOnly", "lora_name"),
    });
    files.chain(add_ons).collect()
}

/// `names` ([`wanted`]'s order) with the roles of `files` and the strengths of `add_ons`.
fn installed(files: &[ProfileFile], add_ons: &[AddOn], names: Vec<String>) -> Installed {
    let mut names = names.into_iter();
    Installed {
        files: files.iter().map(|f| f.role).zip(names.by_ref()).collect(),
        add_ons: names.zip(add_ons.iter().map(|a| a.strength)).collect(),
    }
}

/// Whether two names are one file's below its folder: ComfyUI on Windows writes `\` where a
/// profile has `/`, and the file system doesn't tell upper from lower case.
fn same_name(a: &str, b: &str) -> bool {
    let plain = |name: &str| name.replace('\\', "/").to_lowercase();
    plain(a) == plain(b)
}

/// What a shelf has for a wanted file.
enum Find<'a> {
    Here(&'a ShelfFile),
    /// Those that may be it and that nobody has read, the one with its name first.
    Unread(Vec<&'a ShelfFile>),
    Absent(Absence),
}

fn find<'a>(shelf: &'a Shelf, want: &Wanted) -> Find<'a> {
    let mut fit: Vec<&ShelfFile> = shelf
        .of_kind(want.folder)
        .iter()
        .filter(|f| f.size == want.size && !f.hidden && !f.in_cloud)
        .collect();
    fit.sort_by_key(|f| !same_name(&f.name, want.name));
    if let Some(here) = fit
        .iter()
        .find(|f| f.sha256.as_deref() == Some(want.sha256))
    {
        return Find::Here(here);
    }
    fit.retain(|f| f.sha256.is_none());
    if fit.is_empty() {
        Find::Absent(absence(shelf, want))
    } else {
        Find::Unread(fit)
    }
}

/// What stands in the place of a file that isn't there.
fn absence(shelf: &Shelf, want: &Wanted) -> Absence {
    let files = shelf.of_kind(want.folder);
    let may_be = |f: &&ShelfFile| {
        f.size == want.size && f.sha256.as_deref().is_none_or(|sha| sha == want.sha256)
    };
    if files.iter().filter(may_be).any(|f| f.in_cloud && !f.hidden) {
        Absence::InCloud
    } else if files.iter().filter(may_be).any(|f| f.hidden) {
        Absence::Hidden
    } else if files
        .iter()
        .any(|f| !f.hidden && same_name(&f.name, want.name))
    {
        Absence::OtherContent
    } else {
        Absence::Nothing
    }
}

fn missing(want: &Wanted, absence: Absence) -> MissingFile {
    MissingFile {
        name: want.name.to_string(),
        size: want.size,
        folder: want.folder.to_string(),
        instead: words::instead(absence),
    }
}

/// The look [`state`] takes, for the files of more than one profile.
pub(super) struct Look(Result<Shelf, String>);

impl Look {
    /// Looks into ComfyUI's folders of `kinds`, once.
    pub(super) async fn take(engines: &Engines, kinds: &[&str]) -> Look {
        Look(look(engines, kinds).await)
    }

    /// As [`state`]; the files' folders are among the kinds looked into.
    pub(super) fn state(&self, files: &[ProfileFile], add_ons: &[AddOn]) -> State {
        let shelf = match &self.0 {
            Ok(shelf) => shelf,
            Err(why) => return State::Unknown(why.clone()),
        };
        let (mut names, mut unread, mut absent) = (Vec::new(), false, Vec::new());
        for want in wanted(files, add_ons) {
            match find(shelf, &want) {
                Find::Here(file) => names.push(file.name.clone()),
                Find::Unread(_) => unread = true,
                Find::Absent(absence) => absent.push(missing(&want, absence)),
            }
        }
        if !absent.is_empty() && !shelf.all_read {
            State::Unknown(words::not_found(&absent))
        } else if !absent.is_empty() {
            State::Missing(absent)
        } else if unread {
            State::Unchecked
        } else {
            State::Installed(installed(files, add_ons, names))
        }
    }
}

async fn look(engines: &Engines, kinds: &[&str]) -> Result<Shelf, String> {
    let root = root_of(engines)?;
    let args = engines.model_args();
    let comfy = engines.comfy();
    if comfy.status().class != EngineClass::None
        && let Some(dir) = elsewhere(root, &args).await
    {
        return Err(words::elsewhere(port_of(engines), &dir));
    }
    shelf(root, args, kinds, &comfy.suite_state())
        .await
        .map_err(|_| "What the core knows of the model files can't be read just now.".to_string())
}

/// The folders to look into for `files` and `add_ons`.
pub(super) fn kinds_of<'a>(files: &'a [ProfileFile], add_ons: &[AddOn]) -> Vec<&'a str> {
    let add_ons = (!add_ons.is_empty()).then_some(ADD_ON_FOLDER);
    files
        .iter()
        .map(|f| f.folder.as_str())
        .chain(add_ons)
        .collect()
}

/// Whether `files` and `add_ons` are there, as far as that is known now. It opens no file and
/// asks the engine nothing.
pub async fn state(engines: &Engines, files: &[ProfileFile], add_ons: &[AddOn]) -> State {
    Look::take(engines, &kinds_of(files, add_ons))
        .await
        .state(files, add_ons)
}

/// Makes sure, in `job`, that the engine that will draw has `files` and `add_ons`: makes it
/// ready, asks it where its models come from, looks for the files and reads those nobody has
/// read, and looks for them in its loaders' lists. Nothing is sent to be drawn.
///
/// # Errors
/// `engine.not_configured`, and the engine's own errors when it doesn't become ready;
/// `comfyui.unreachable` when it stops answering (retried), and, for good, when its models come
/// from another folder or its loaders don't list the files; [`missing_error`]; `cancelled`.
pub async fn check(
    job: &JobCtx,
    engines: &Arc<Engines>,
    files: &[ProfileFile],
    add_ons: &[AddOn],
) -> Result<Installed, JobFailure> {
    let refuse = |spec: &CodeSpec, message: String| {
        JobFailure::Final(ErrorBody::new(spec, message, job.trace_id.clone()))
    };
    let stopped = |e: ComfyError| {
        let mut error = ErrorBody::new(
            &codes::COMFYUI_UNREACHABLE,
            "ComfyUI stopped answering before the picture was sent to it.",
            job.trace_id.clone(),
        );
        error.detail = Some(Detail {
            text: lil_parse::shown_text(&e.to_string(), 2000),
            untrusted: true,
        });
        JobFailure::Retryable(error)
    };
    make_ready(job, engines).await?;
    let comfy = engines.comfy();
    let root = root_of(engines).map_err(|why| refuse(&codes::ENGINE_NOT_CONFIGURED, why))?;
    let Some(client) = comfy.client() else {
        return Err(refuse(
            &codes::ENGINE_NOT_CONFIGURED,
            words::NO_ROOT.to_string(),
        ));
    };
    let args = command_line(client).await.map_err(stopped)?;
    if let Some(dir) = elsewhere(root, &args).await {
        let why = words::elsewhere(port_of(engines), &dir);
        return Err(refuse(&codes::COMFYUI_UNREACHABLE, why));
    }
    let db = comfy.suite_state();
    let shelf = shelf(root, args, &kinds_of(files, add_ons), &db)
        .await
        .map_err(|_| not_kept(job))?;
    let wants = wanted(files, add_ons);
    let (mut names, mut absent) = (Vec::new(), Vec::new());
    for want in &wants {
        match find(&shelf, want) {
            Find::Here(file) => names.push(file.name.clone()),
            Find::Absent(absence) => absent.push(missing(want, absence)),
            Find::Unread(candidates) => {
                let (mut found, mut unreadable) = (None, false);
                for file in candidates {
                    let cancel = job.cancel.clone();
                    match hash_file(file, &db, Arc::new(move || *cancel.borrow())).await {
                        Ok(sha256) if sha256 == want.sha256 => {
                            found = Some(file.name.clone());
                            break;
                        }
                        Ok(_) => {}
                        Err(HashError::Unreadable) => unreadable = true,
                        Err(HashError::Cancelled) => return Err(cancelled(job)),
                        Err(HashError::State(_)) => return Err(not_kept(job)),
                    }
                }
                match found {
                    Some(name) => names.push(name),
                    None if unreadable => absent.push(missing(want, Absence::Unreadable)),
                    None => absent.push(missing(want, absence(&shelf, want))),
                }
            }
        }
    }
    if !absent.is_empty() {
        let mut error = missing_error(&absent, &job.trace_id);
        if !shelf.all_read {
            error.message = format!("{} {}", error.message, words::FOLDERS_UNREAD);
        }
        return Err(JobFailure::Final(error));
    }
    let mut lists: HashMap<(&str, &str), Vec<String>> = HashMap::new();
    let mut unlisted = Vec::new();
    for (want, name) in wants.iter().zip(&mut names) {
        if *job.cancel.borrow() {
            return Err(cancelled(job));
        }
        let (class, input) = want.loader;
        let list = match lists.entry(want.loader) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(new) => new.insert(listed(client, class, input).await.map_err(stopped)?),
        };
        match list.iter().find(|l| same_name(l, name)) {
            Some(theirs) => name.clone_from(theirs),
            None => unlisted.push(name.clone()),
        }
    }
    if !unlisted.is_empty() {
        let why = words::unlisted(port_of(engines), &unlisted);
        return Err(refuse(&codes::COMFYUI_UNREACHABLE, why));
    }
    Ok(installed(files, add_ons, names))
}

/// Makes the engine ready. A start can take minutes: a cancel ends the job at once, and the
/// start, which other jobs share, goes on.
async fn make_ready(job: &JobCtx, engines: &Arc<Engines>) -> Result<(), JobFailure> {
    let mut start = {
        let engines = engines.clone();
        tokio::spawn(async move { engines.ensure_ready(EngineKind::ComfyUi).await })
    };
    let mut cancel = job.cancel.clone();
    let ready = tokio::select! {
        biased;
        Ok(_) = cancel.wait_for(|c| *c) => return Err(cancelled(job)),
        ready = &mut start => ready,
    };
    let mut error = match ready {
        Ok(Ok(_)) => return Ok(()),
        Ok(Err(e)) => e,
        Err(e) => ErrorBody::new(
            &codes::CORE_BUG,
            format!("ComfyUI's readiness check ended: {e}. This is a bug in LILITH."),
            "",
        ),
    };
    error.trace_id.clone_from(&job.trace_id);
    Err(if error.code == codes::COMFYUI_UNREACHABLE.code {
        JobFailure::Retryable(error)
    } else {
        JobFailure::Final(error)
    })
}

fn cancelled(job: &JobCtx) -> JobFailure {
    JobFailure::Final(cancelled_error(&job.trace_id))
}

/// The cached hashes can't be read or written: transient, as for the inventory's job.
fn not_kept(job: &JobCtx) -> JobFailure {
    JobFailure::Retryable(ErrorBody::new(
        &codes::STATE_UNAVAILABLE,
        "What the core knows of the model files can't be read or kept just now.",
        job.trace_id.clone(),
    ))
}

/// The configured ComfyUI's folder.
///
/// # Errors
/// The sentence that says why there is none.
fn root_of(engines: &Engines) -> Result<&Path, String> {
    match engines.comfy_config().and_then(|c| c.root.as_deref()) {
        Some(root) => Ok(root),
        None if engines.comfy_unread() => Err("ComfyUI's settings can't be used, so LILITH \
            can't look for the model files. Correct [engines.comfyui] in suite.toml."
            .to_string()),
        None => Err(words::NO_ROOT.to_string()),
    }
}

fn port_of(engines: &Engines) -> u16 {
    engines.comfy_config().map_or(0, |c| c.port)
}

/// `model.missing`, naming each of `files` with its size and where it belongs.
pub fn missing_error(files: &[MissingFile], trace_id: &str) -> ErrorBody {
    let mut error = ErrorBody::new(&codes::MODEL_MISSING, words::missing(files), trace_id);
    error.data = Some(json!({ "missing": files }));
    error
}
