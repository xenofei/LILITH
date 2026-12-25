//! `diagnostics.bundle` (ARCH-121, QA-084, QA-120; P4a-R19, PDF-R17; Appendix G "Diagnostics",
//! Appendix M "Bundles and the redaction preview"): one zip,
//! `<local dir>\diagnostics\lilith-diagnostics-<YYYYMMDDTHHMMSSZ>.zip` (or `-2`, `-3` … when a
//! bundle of that second is there: it is never replaced), holding
//!
//! - `health.json`, first: Diagnostics' own health ([`super::Health`], QA-117);
//! - `manifest.json`: `{bundle: 1, created, build_id, channel, protocol}`;
//! - `suite.toml`, redacted ([`crate::redact::Redactor::toml`]), left out when there is none;
//! - `versions.json`: the core, each app that said hello, ComfyUI, the Qt pair and
//!   KDDockWidgets (`null`: the protocol carries no such version) and the driver;
//! - `errors.json`: `diagnostics.recent` with limit 200;
//! - `hardware.json`: the telemetry `Snapshot`;
//! - `engines.json`: `{status: engines.status, environment: engines.environment}`;
//! - from a finding, `finding.json`: `{finding, known_issue, what_changed, occurrences,
//!   left_out?, logs_not_kept?}`, the finding as `diagnostics.finding` shows it with its newest 100
//!   occurrence rows, oldest first, each with its environment record (`record`), its "what changed"
//!   (the fields of its record that differ from the record of the run the finding's `what_changed`
//!   compares against) and the known issue its record matches. Each "what changed" names its run as
//!   `against: {kind, run, ended}`, `run` being the first 12 hex digits of the SHA-256 of the run's
//!   key (a job's id, a core start's span id), never the key. `logs_not_kept` lists the times of
//!   the occurrences whose own time's lines of the core's log are gone (its day file, and any kept
//!   one that covers it);
//! - with a job, `job.json`: `{job: {kind, status, code, created, updated, started?,
//!   finished?}}`, never its arguments, and, in the full form only, `job_full.json`:
//!   `{job, tool, arguments, untrusted: true}` (the `JobSummary` and the tool call's arguments);
//! - `logs/<file>`: without a finding, the newest [`LOG_TAIL_BYTES`] of each process's newest
//!   `<process>.<YYYY-MM-DD>.log`; from a finding, every process's lines within
//!   [`INCIDENT_MARGIN`] of one of the occurrences shown, from every day file that time
//!   covers, or the lines kept of it once it is gone ([`super::kept_logs`]) (the newest
//!   [`LOG_TAIL_BYTES`] of each); cut at a line start and redacted line by
//!   line, at most [`LOGS_TOTAL_BYTES`] in all (`lil-core`'s first, then by name and date).
//!
//! **Two forms** (QA-084): the **shareable** bundle, the default, holds every entry but
//! `job_full.json`, with names numbered ([`Numbering`], [`number_nodes`]); the **full** bundle
//! holds that too and keeps every name, and is made only by name, from a preview made for it
//! or saved as it ([`Diagnostics::bundle_save`] with [`Form::Full`]); a preview made for it
//! carries [`FULL_WARNING`]. Neither holds a confirmation or the event log: the bundle reads
//! neither `state.db` nor the store's `events` table.
//!
//! **One funnel.** Every entry, every name and string in it, passes through the redaction
//! ([`crate::redact`]) once, the logs line by line, and then through the path rule the core
//! and the apps share ([`lil_platform::path_text::without_paths`], [`without_paths`]): each
//! JSON string on its own, so the JSON stays whole, and each other line, with the rule's three
//! known gaps and two accepted free-text cases; all but the full form's `job_full.json`, which
//! holds what the job was given, folder paths among them ([`FULL_WARNING`]); a finding's file
//! or QML place is kept whole. `redactions` counts the replacements, each path left out and
//! each numbered name among them. No entry strips a path of its own. Never a workspace file.
//! In the shareable form only, each
//! custom node's name (its `custom_nodes` folder) becomes `custom node <n>` in `engines.json`
//! and `finding.json` ([`number_nodes`]), its version and commit kept, and a
//! model file not from a hub, a file or QML place's name that isn't the suite's own and the id
//! of a finding at such a place are swapped for their labels wherever their exact text stands,
//! with a backstop that numbers the model names the bundle doesn't know ([`Numbering`]), and
//! each project's, asset's and collection's name becomes `project <n>`, `asset <n>` or
//! `collection <n>` by the key it stands under ([`NameFields`]); and what a crash said, which
//! can quote a prompt or a title, becomes [`CRASH_LEFT_OUT`] ([`without_crash_messages`]); the
//! full form keeps them all. Where a crash happened stays in both forms when it is in the
//! suite's own source or a library's ([`shared_location`]). Removing
//! names is best effort: LILITH removes the names and paths it can
//! recognise; a name in free text that is no place's and no model file's can slip through, and
//! so can the bare 8.3 short name (`SAMPLE~1.PNG`) of a file whose full name it does recognise,
//! so the preview is there to check before you share it.
//!
//! **The preview** ([`Diagnostics::bundle_preview`]) builds the bundle into
//! `<diagnostics folder>\previews\<bp_…>\files\` (with an `index.json` beside it) and
//! answers each file's name, size and redactions: the shareable form's files, and
//! `job_full.json` too in a preview made for the full form. Where each replacement is (its
//! marks) is in `index.json` only: 32 MiB of logs can hold more marks than one line takes, so
//! the app reads them from there. A file
//! the full form holds otherwise (its names not numbered), and `job_full.json` in a preview
//! made for the shareable form, is kept beside them in the preview's hidden `full\` folder,
//! neither listed nor shown. Nothing is written outside the diagnostics folder until
//! [`Diagnostics::bundle_save`] writes the zip of one form from those files (the full form's
//! from its hidden copy where one is kept), as they were gathered, to the folder or to a path
//! you pick (never replacing a file there);
//! [`Diagnostics::bundle_discard`] removes the preview's folder. A preview made more than
//! [`PREVIEW_KEEP`] earlier (by the core's clock, the time its index records) is removed when
//! the next one is made.
//!
//! **What it leaves out is a finding.** `suite.toml` or a log it can't read, and a log past
//! [`LOGS_TOTAL_BYTES`], are each a `diagnostics.bundle_incomplete` occurrence at
//! `process:lil-core`, through the reporting route, keyed by the file (operation
//! `diagnostics.bundle` on `suite.toml` or `logs/<file>`). A bundle or preview that leaves
//! nothing out passes that code for what it tested again: its finding is verified at once
//! unless a file one of its occurrences left out is still in the logs folder and this bundle
//! didn't read it. A bundle from a finding reads only its time's day files, a plain one each
//! process's newest, so neither verifies what only the other reads; a log gone from the
//! folder can't be left out again. An old bundle the pruning can't remove is
//! `core.upkeep_failed` through the reporting route (operation `diagnostics.prune_bundles`).
//!
//! A zip in the diagnostics folder is written by the store's cache writer
//! (`fsops::write_new_suite_cache_file`: a temp file in the diagnostics folder, then a move
//! that never replaces). No path is handed out twice: a taken name, or one this core handed
//! out already, is skipped for the next number. Then the folder keeps the newest
//! [`KEEP_BUNDLES`] bundles, ordered by time stamp, then number (as a number); a bundle whose
//! file was made less than [`YOUNG_BUNDLE`] ago (by the file system's creation time, not its
//! name's time stamp) is never removed, nor the one created most recently before the new one,
//! whatever the clocks say, so a burst keeps every bundle of it and no bundle removes the one
//! made just before it. A log whose file name a rule changes is named
//! `logs/redacted-<n>.<date>.log`. Nothing is sent anywhere (ARCH-122).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{BufRead as _, Cursor, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lil_platform::Env;
use lil_protocol::{BUILD_ID, ErrorBody, PROTOCOL, codes, schema_hash};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use sha2::{Digest as _, Sha256};

use super::envrecord::{EnvRecord, NoComparison, WhatChanged, diff};
use super::kept_logs::{incident_files, lines_kept};
use super::place::{MAX_EXTENSION_CHARS, MAX_SUBJECT_CHARS};
use super::{
    Component, Diagnostics, MAX_MESSAGE_CHARS, MAX_RECENT, Place, STORE_PROCESS, cut_message,
    known, lock,
};
use crate::engines::comfyui::environment;
use crate::events::panics::shared_location;
use crate::events::{CORE_PROCESS, DiagnosticsSink, Op, PlaceComponent};
use crate::jobs::{JobId, JobSummary};
use crate::redact::{Compiled, Edit, Removed, kind, move_marks, redactor_for};
use crate::store::{FailPoints, fsops};
use crate::telemetry::parse_ts;
use crate::tools::CallCtx;

/// How much of each process's newest log goes in.
pub const LOG_TAIL_BYTES: u64 = 5 * 1024 * 1024;
/// How much of the logs goes in, in all.
pub const LOGS_TOTAL_BYTES: u64 = 32 * 1024 * 1024;
/// How many bundles the diagnostics folder keeps, beyond those made less than
/// [`YOUNG_BUNDLE`] ago.
pub const KEEP_BUNDLES: usize = 10;
/// A bundle made less than this long ago (by its file's creation time) is never removed.
pub const YOUNG_BUNDLE: Duration = Duration::from_secs(60);
/// A bundle from a finding holds the log lines this close to one of its occurrences.
pub const INCIDENT_MARGIN: Duration = Duration::from_secs(10 * 60);
/// A preview made this long ago (by the core's clock) is removed when the next one is made.
pub const PREVIEW_KEEP: Duration = Duration::from_secs(24 * 60 * 60);
/// What a full preview says before it is saved (QA-084): the save step shows it as it is.
pub const FULL_WARNING: &str = "This full bundle holds what each job was given. That can \
    include your prompts, adult content and folder paths, so keep it for yourself or share it \
    only with someone you trust.";
/// The pruning of old bundles, as the reporting route names it (`core.upkeep_failed`).
const PRUNE_OP: Op<'static> = Op::of("diagnostics.prune_bundles");
/// A bundle's or a preview's making, the operation of a `diagnostics.bundle_incomplete`
/// occurrence, on the file it left out ([`left_out_key`]).
const BUNDLE_OP_ID: &str = "diagnostics.bundle";
/// A bundle's name before its time stamp.
const BUNDLE_PREFIX: &str = "lilith-diagnostics-";
/// The manifest's `bundle` version.
const BUNDLE_VERSION: u32 = 1;
/// A preview id's prefix.
const PREVIEW_PREFIX: &str = "bp_";
/// The preview's list of its files, beside its `files` folder.
const PREVIEW_INDEX: &str = "index.json";
/// A preview's folder of the files it shows.
const PREVIEW_FILES: &str = "files";
/// A preview's hidden folder beside [`PREVIEW_FILES`]: the full form's copy of each file the
/// forms hold differently, and `job_full.json` when the preview is made for the shareable
/// form (module docs).
const PREVIEW_FULL: &str = "full";
/// The operation that takes ComfyUI's outputs into the Inbox (`inbox::watch`): a file place it
/// met is an Inbox file ([`Numbering`]).
const INBOX_TAKE_OP: &str = "inbox.take_output";
/// The suite's own fixed file names, the one list of them: a file place
/// with one of these names is shown as it is in both forms. Any other file's name could be a
/// person's, so the shareable form numbers it ([`Numbering`]).
pub const SUITE_FILE_NAMES: &[&str] = &[
    // The core's.
    "suite.toml",
    "state.db",
    "diagnostics.db",
    "telemetry.db",
    "core.lock",
    "restore.json",
    "inbox.json",
    "manifest.snapshot.json",
    "redirects.yaml",
    "collections.yaml",
    ".git",
    // A workspace's (`lil_platform::names`).
    "lilith.yaml",
    "worldwright.yaml",
    "project.yaml",
    "state.json",
    // The resource kinds (`crate::resources::RESOURCE_KINDS`), each a file place of its own.
    "swatch",
    "palette",
    "prompt_preset",
    "style_preset",
    "model_profile",
    "prompt_brief",
    "workflow",
    // The apps' (`lil_qt`).
    "layout.json",
    "browser.json",
    "jobs.json",
    "unsent-reports.json",
];
/// The media extensions a numbered file keeps besides
/// [`lil_platform::path_text::KEPT_EXTENSIONS`].
const MEDIA_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "gif", "mp4", "webm", "wav", "mp3", "flac",
];

/// `diagnostics.bundle`'s result, and `diagnostics.bundle_save`'s.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct BundleResult {
    /// The zip.
    pub path: String,
    pub bytes: u64,
    /// The zip's entries, in order (`logs/<file>` for the logs).
    pub files: Vec<String>,
    /// How many values were replaced.
    pub redactions: u32,
}

/// A bundle's form (module docs).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Form {
    /// Without a job's arguments: the default.
    #[default]
    Shareable,
    /// With them; made only when asked for by name.
    Full,
}

/// `diagnostics.bundle`'s answer with `preview: true`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Preview {
    /// `bp_<16 hex>`: what `diagnostics.bundle_save` and `.bundle_discard` take.
    pub preview: String,
    /// The folder holding the files, each under its name (`logs\<file>` for a log).
    pub dir: String,
    /// The form it is made for: what `diagnostics.bundle_save` writes unless told otherwise.
    pub form: Form,
    /// For the full form, [`FULL_WARNING`], which the save step shows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// The shareable form's files in the bundle's order, and `job_full.json` too for the full
    /// form.
    pub files: Vec<PreviewFile>,
}

/// `diagnostics.bundle_destination`'s answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Destination {
    /// The folder is on a network or cloud-synced volume: a sync client may copy the bundle
    /// elsewhere. `null` when that can't be told.
    pub synced: Option<bool>,
}

/// One file of a [`Preview`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PreviewFile {
    pub name: String,
    pub bytes: u64,
    /// How many values were replaced, by kind (`crate::redact::kind`); empty for none. They add
    /// up to the file's redactions.
    pub redactions: BTreeMap<String, u32>,
    /// Only the full form holds it (`job_full.json`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub full_only: bool,
}

/// A replaced span of a preview's file.
#[derive(Serialize, Deserialize)]
struct Mark {
    kind: String,
    start: u64,
    len: u64,
}

/// One file of a bundle, redacted.
struct Entry {
    /// Its name, in the preview and in the zip.
    name: String,
    /// Its text and redactions: the shareable form's, or for a file only the full form holds,
    /// the full form's.
    text: String,
    redactions: u32,
    /// Each of its text's replacements (PDF-R17): as many as `redactions`.
    marks: Vec<Removed>,
    /// Only the full form holds it.
    full_only: bool,
    /// The full form's text and redactions, when they differ from the shareable form's.
    full: Option<(String, u32)>,
}

impl Entry {
    /// Whether the zip of `form` holds it.
    fn in_form(&self, form: Form) -> bool {
        form == Form::Full || !self.full_only
    }

    /// Its text and redactions in `form`.
    fn of(&self, form: Form) -> (&str, u32) {
        match (&self.full, form) {
            (Some((text, n)), Form::Full) => (text, *n),
            _ => (&self.text, self.redactions),
        }
    }

    /// Whether a preview made for `form` lists and shows it (in its `files` folder).
    fn shown(&self, form: Form) -> bool {
        !self.full_only || form == Form::Full
    }
}

/// What the bundle holds besides the files it reads itself.
struct Parts {
    unix_secs: i64,
    /// Each entry with whether only the full form holds it.
    entries: Vec<(&'static str, Value, bool)>,
    /// From a finding: its occurrences' times (Unix ms, ascending); the logs are of the time
    /// around them.
    incident: Option<Vec<i64>>,
    /// The model files the engine's inventory knows, each name with its SHA-256 when known:
    /// the shareable form numbers those not from a hub.
    models: Vec<(String, Option<String>)>,
}

/// A preview's `index.json`.
#[derive(Serialize, Deserialize)]
struct Index {
    /// The bundle's time, Unix seconds (the core's clock).
    created: i64,
    /// The form it was made for.
    #[serde(default)]
    form: Form,
    files: Vec<IndexFile>,
}

#[derive(Serialize, Deserialize)]
struct IndexFile {
    name: String,
    redactions: u32,
    /// Its redactions by kind, as [`PreviewFile::redactions`].
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    kinds: BTreeMap<String, u32>,
    /// The replaced spans still in its text (what stands in for each), in order: `start` and
    /// `len` in bytes of its UTF-8 text. A replacement whose text a cut took, or that was in a
    /// log file's name, is counted and not marked.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    marks: Vec<Mark>,
    #[serde(default)]
    full_only: bool,
    /// The redactions of its full-form copy in the hidden folder, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    full_redactions: Option<u32>,
}

/// `f` on a blocking thread; a thread that stopped is a bug.
async fn blocking<T: Send + 'static>(
    trace_id: &str,
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, ErrorBody> {
    tokio::task::spawn_blocking(f).await.map_err(|e| {
        ErrorBody::new(
            &codes::CORE_BUG,
            format!("the diagnostics bundle stopped: {e}. This is a bug in LILITH."),
            trace_id.to_string(),
        )
    })
}

/// A bundle that couldn't be written, as `store.io`.
fn not_written(e: &std::io::Error, trace_id: &str) -> ErrorBody {
    ErrorBody::new(
        &codes::STORE_IO,
        format!("The diagnostics bundle could not be written: {e}"),
        trace_id.to_string(),
    )
}

/// Where a save failed: reading the preview, writing to the path you picked, or writing into
/// the diagnostics folder.
enum Failed {
    Preview(std::io::Error),
    To(std::io::Error),
    Write(std::io::Error),
}

/// Where Diagnostics reports what it meets itself: `process:lil-core`.
fn core_place() -> Place {
    Place::new(Component::Process, STORE_PROCESS)
}

/// An id that names no preview Diagnostics holds.
fn unknown_preview(id: &str, trace_id: &str) -> ErrorBody {
    ErrorBody::new(
        &codes::DIAGNOSTICS_FINDING_UNKNOWN,
        format!("Diagnostics holds no bundle preview {id}"),
        trace_id.to_string(),
    )
}

impl Diagnostics {
    /// Writes the shareable bundle (module docs) into the diagnostics folder, from finding
    /// `finding` and with job `job` when given.
    ///
    /// # Errors
    /// `job.unknown` for a job of another scope or none, `diagnostics.finding_unknown` for no
    /// such finding (nothing is written); `state.unavailable`; `store.io` when the zip can't be
    /// written.
    pub async fn bundle(
        self: &Arc<Self>,
        ctx: &CallCtx,
        job: Option<&JobId>,
        finding: Option<&str>,
    ) -> Result<BundleResult, ErrorBody> {
        let parts = self.gather(ctx, job, finding).await?;
        let diagnostics = self.clone();
        let trace_id = ctx.trace_id.clone();
        let written = blocking(&trace_id, move || {
            let unix_secs = parts.unix_secs;
            let entries = assemble(&diagnostics, parts)?;
            let shareable: Vec<&Entry> = entries
                .iter()
                .filter(|e| e.in_form(Form::Shareable))
                .collect();
            let bytes = zip_entries(&shareable, Form::Shareable, unix_secs)?;
            let path = diagnostics.place_in_diagnostics(&bytes, unix_secs)?;
            Ok::<_, std::io::Error>(result(&path, &bytes, &shareable, Form::Shareable))
        })
        .await?;
        let result = written.map_err(|e| not_written(&e, &trace_id))?;
        tracing::info!(
            files = result.files.len(),
            bytes = result.bytes,
            redactions = result.redactions,
            "diagnostics bundle written"
        );
        Ok(result)
    }

    /// Builds the bundle (module docs) into a new preview folder under the diagnostics folder
    /// for `form`, and answers the files it shows, with [`FULL_WARNING`] for the full form.
    /// Nothing is written anywhere else.
    ///
    /// # Errors
    /// As [`Diagnostics::bundle`].
    pub async fn bundle_preview(
        self: &Arc<Self>,
        ctx: &CallCtx,
        job: Option<&JobId>,
        finding: Option<&str>,
        form: Form,
    ) -> Result<Preview, ErrorBody> {
        let parts = self.gather(ctx, job, finding).await?;
        let diagnostics = self.clone();
        let trace_id = ctx.trace_id.clone();
        let id = lil_platform::ids::IdSource::id(&lil_platform::ids::RandomIds, "bp");
        let preview_id = id.clone();
        let written = blocking(&trace_id, move || {
            let unix_secs = parts.unix_secs;
            let entries = assemble(&diagnostics, parts)?;
            let dir = write_preview(&diagnostics.env, &preview_id, unix_secs, form, &entries)?;
            let files = entries
                .iter()
                .filter(|e| e.shown(form))
                .map(|e| PreviewFile {
                    name: e.name.clone(),
                    bytes: e.text.len() as u64,
                    redactions: by_kind(&e.marks),
                    full_only: e.full_only,
                })
                .collect();
            Ok::<_, std::io::Error>(Preview {
                preview: preview_id,
                dir: dir.display().to_string(),
                form,
                warning: (form == Form::Full).then(|| FULL_WARNING.to_string()),
                files,
            })
        })
        .await?;
        let preview = written.map_err(|e| not_written(&e, &trace_id))?;
        tracing::info!(preview = %id, files = preview.files.len(), "diagnostics bundle previewed");
        Ok(preview)
    }

    /// Writes preview `preview`'s zip of `form` (the preview's own form when `None`) from its
    /// files as they are: to the new file `to` when given (never replacing one), else into the
    /// diagnostics folder. The preview is kept until it is discarded.
    ///
    /// # Errors
    /// `diagnostics.finding_unknown` for a preview Diagnostics doesn't hold (also one removed
    /// while it is read); `params.invalid` for a `to` that isn't an absolute file path in a
    /// folder that exists (also one removed before the zip is written), or that a file holds
    /// already; `store.io` when the preview can't be read or the zip can't be written.
    pub async fn bundle_save(
        self: &Arc<Self>,
        trace_id: &str,
        preview: &str,
        form: Option<Form>,
        to: Option<&str>,
    ) -> Result<BundleResult, ErrorBody> {
        let dir = self.preview_dir(preview, trace_id)?;
        let invalid =
            |message: String| ErrorBody::new(&codes::PARAMS_INVALID, message, trace_id.to_string());
        let no_folder =
            |to: &str| invalid(format!("the folder of this file doesn't exist: {to:?}"));
        let to = match to {
            Some(to) => {
                let path = PathBuf::from(to);
                if !path.is_absolute() || path.file_name().is_none() {
                    return Err(invalid(format!("to is an absolute file path, not {to:?}")));
                }
                if !path.parent().is_some_and(Path::is_dir) {
                    return Err(no_folder(to));
                }
                Some(path)
            }
            None => None,
        };
        let to_shown = to.as_ref().map(|p| p.display().to_string());
        let diagnostics = self.clone();
        let id = preview.to_string();
        let written = blocking(trace_id, move || {
            let (unix_secs, made_for, entries) = read_preview(&dir).map_err(Failed::Preview)?;
            let form = form.unwrap_or(made_for);
            let chosen: Vec<&Entry> = entries.iter().filter(|e| e.in_form(form)).collect();
            let bytes = zip_entries(&chosen, form, unix_secs).map_err(Failed::Write)?;
            let path = match to {
                Some(to) => {
                    let temp = format!(
                        ".{}.{}.tmp",
                        to.file_name().unwrap_or_default().to_string_lossy(),
                        std::process::id()
                    );
                    fsops::write_new_file(&to, &temp, &bytes, &FailPoints::none())
                        .map_err(Failed::To)?;
                    to
                }
                None => diagnostics
                    .place_in_diagnostics(&bytes, unix_secs)
                    .map_err(Failed::Write)?,
            };
            Ok::<_, Failed>(result(&path, &bytes, &chosen, form))
        })
        .await?;
        let result = written.map_err(|failed| match failed {
            Failed::Preview(e) if e.kind() == std::io::ErrorKind::NotFound => {
                unknown_preview(&id, trace_id)
            }
            Failed::To(e) if e.kind() == std::io::ErrorKind::AlreadyExists => invalid(format!(
                "a file is already there; a diagnostics bundle never replaces one: {e}"
            )),
            Failed::To(e) if e.kind() == std::io::ErrorKind::NotFound => {
                no_folder(to_shown.as_deref().unwrap_or_default())
            }
            Failed::Preview(e) | Failed::To(e) | Failed::Write(e) => not_written(&e, trace_id),
        })?;
        tracing::info!(
            preview = %id,
            files = result.files.len(),
            bytes = result.bytes,
            "diagnostics bundle saved"
        );
        Ok(result)
    }

    /// Whether a bundle saved to `to` (an absolute file path), or into the diagnostics folder
    /// without it, goes into a folder on a network or cloud-synced volume (PDF-R18: OPS-061's
    /// test, [`crate::workspace::synced`]), asked of that folder, or of the nearest folder above
    /// it that exists; `None` when that can't be told. It reads nothing else and writes nothing.
    ///
    /// # Errors
    /// `params.invalid` for a `to` that isn't an absolute file path.
    pub async fn bundle_destination(
        &self,
        trace_id: &str,
        to: Option<&str>,
    ) -> Result<Destination, ErrorBody> {
        let folder = match to {
            Some(to) => {
                let path = PathBuf::from(to);
                if !path.is_absolute() || path.file_name().is_none() {
                    return Err(ErrorBody::new(
                        &codes::PARAMS_INVALID,
                        format!("to is an absolute file path, not {to:?}"),
                        trace_id.to_string(),
                    ));
                }
                path.parent().map(Path::to_path_buf).unwrap_or(path)
            }
            None => self.env.diagnostics_dir(),
        };
        let probe = self
            .sources
            .probe
            .clone()
            .unwrap_or_else(|| Arc::new(lil_platform::fs::SystemProbe));
        let synced = blocking(trace_id, move || {
            let folder = folder
                .ancestors()
                .find(|p| p.is_dir())
                .map_or(folder.clone(), Path::to_path_buf);
            crate::workspace::synced(probe.as_ref(), &folder)
        })
        .await?;
        Ok(Destination { synced })
    }

    /// Removes preview `preview`'s folder.
    ///
    /// # Errors
    /// `diagnostics.finding_unknown` for a preview Diagnostics doesn't hold; `store.io` when its
    /// folder can't be removed.
    pub async fn bundle_discard(&self, trace_id: &str, preview: &str) -> Result<(), ErrorBody> {
        let dir = self.preview_dir(preview, trace_id)?;
        blocking(trace_id, move || fsops::remove_dir_all(&dir))
            .await?
            .map_err(|e| {
                ErrorBody::new(
                    &codes::STORE_IO,
                    format!("The diagnostics bundle preview could not be removed: {e}"),
                    trace_id.to_string(),
                )
            })
    }

    /// Preview `id`'s folder, when Diagnostics holds it: a `bp_<16 hex>` folder under the
    /// previews folder with its index.
    fn preview_dir(&self, id: &str, trace_id: &str) -> Result<PathBuf, ErrorBody> {
        let well_formed = id.strip_prefix(PREVIEW_PREFIX).is_some_and(|hex| {
            hex.len() == 16
                && hex
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        });
        let dir = previews_dir(&self.env).join(id);
        if well_formed && dir.join(PREVIEW_INDEX).is_file() {
            Ok(dir)
        } else {
            Err(unknown_preview(id, trace_id))
        }
    }

    /// What the bundle holds besides the files it reads itself (module docs).
    async fn gather(
        self: &Arc<Self>,
        ctx: &CallCtx,
        job: Option<&JobId>,
        finding: Option<&str>,
    ) -> Result<Parts, ErrorBody> {
        let jobs = match job {
            Some(id) => {
                let (summary, origin) = ctx.jobs.get_with_origin(&ctx.job_caller(), id).await?;
                let shareable = shareable_job(&summary);
                let full = json!({
                    "job": summary,
                    "tool": origin.as_ref().map(|o| o.tool.clone()),
                    "arguments": origin.map(|o| o.arguments),
                    "untrusted": true,
                });
                Some((shareable, full))
            }
            None => None,
        };
        let now = self
            .clock
            .utc_now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let unix_ms = i64::try_from(now.as_millis()).unwrap_or(i64::MAX);
        let unix_secs = unix_ms.div_euclid(1000);
        let engines = self
            .sources
            .engines
            .as_ref()
            .and_then(|slot| slot.get().cloned());
        let (status, environment) = match &engines {
            Some(engines) => {
                let status = engines.status().await;
                let environment = match environment::environment(engines).await {
                    Ok(view) => serde_json::to_value(view).unwrap_or(Value::Null),
                    Err(e) => json!({ "error": e.message }),
                };
                (
                    serde_json::to_value(status).unwrap_or(Value::Null),
                    environment,
                )
            }
            None => (json!([]), Value::Null),
        };
        let d = self.clone();
        let wanted = finding.map(str::to_string);
        let (errors, health, incident) = blocking(&ctx.trace_id, move || {
            let errors = super::recent_uncut(&d.store, MAX_RECENT);
            let health = d.health();
            let incident = wanted.map(|id| d.incident(&id));
            (errors, health, incident)
        })
        .await?;
        let incident = match (incident, finding) {
            (Some(None), Some(_)) => {
                return Err(ErrorBody::new(
                    &codes::DIAGNOSTICS_FINDING_UNKNOWN,
                    "Diagnostics holds no finding with that id",
                    ctx.trace_id.clone(),
                ));
            }
            (incident, _) => incident.flatten(),
        };
        let snapshot = self.sources.telemetry.as_ref().map(|t| t.snapshot());
        let comfyui = status
            .as_array()
            .into_iter()
            .flatten()
            .find_map(|s| s["version"].as_str().map(str::to_string))
            .or_else(|| newest_capture(&environment, "comfyui"));
        let driver = snapshot
            .as_ref()
            .and_then(|s| s.gpu.as_ref().map(|g| g.driver.clone()))
            .or_else(|| newest_capture(&environment, "driver"));
        let apps: Vec<Value> = self
            .apps()
            .into_iter()
            .map(|(app, build_id)| json!({"app": app, "build_id": build_id}))
            .collect();
        let mut entries = vec![
            (
                "health.json",
                serde_json::to_value(health).unwrap_or(Value::Null),
                false,
            ),
            (
                "manifest.json",
                json!({
                    "bundle": BUNDLE_VERSION,
                    "created": crate::telemetry::format_ts(unix_ms),
                    "build_id": BUILD_ID,
                    "channel": self.env.channel().to_string(),
                    "protocol": PROTOCOL.to_string(),
                }),
                false,
            ),
            (
                "versions.json",
                json!({
                    "core": {"build_id": BUILD_ID, "protocol": PROTOCOL.to_string(),
                             "schema_hash": schema_hash()},
                    "apps": apps,
                    "comfyui": comfyui,
                    "qt": null,
                    "qt_webengine": null,
                    "kddockwidgets": null,
                    "driver": driver,
                }),
                false,
            ),
            ("errors.json", json!({ "errors": errors }), false),
            (
                "hardware.json",
                snapshot.map_or(Value::Null, |s| {
                    serde_json::to_value(s).unwrap_or(Value::Null)
                }),
                false,
            ),
            (
                "engines.json",
                json!({ "status": status, "environment": environment }),
                false,
            ),
        ];
        let times = incident.map(|(entry, times)| {
            entries.push(("finding.json", entry, false));
            times
        });
        if let Some((shareable, full)) = jobs {
            entries.push(("job.json", shareable, false));
            entries.push(("job_full.json", full, true));
        }
        // The engine's model files: this run's newest inventory, else those
        // the suite state.db keeps from an earlier run's, read once per core run.
        let mut files = Vec::new();
        if let Some(engines) = &engines {
            let comfy = engines.comfy();
            files = match comfy.last_inventory() {
                Some(inventory) => inventory.files.clone(),
                None => comfy
                    .stored_files()
                    .get_or_init(|| async {
                        Arc::new(
                            crate::engines::comfyui::inventory::stored_files(&comfy.suite_state())
                                .await,
                        )
                    })
                    .await
                    .to_vec(),
            };
        }
        let models = {
            files
                .into_iter()
                .filter_map(|f| {
                    let name = f.path.rsplit(['\\', '/']).next()?.trim().to_string();
                    let hash = f.sha256.map(|h| {
                        let h = h.trim().to_ascii_lowercase();
                        h.strip_prefix("sha256:").unwrap_or(&h).to_string()
                    });
                    (!name.is_empty()).then_some((name, hash))
                })
                .collect()
        };
        Ok(Parts {
            unix_secs,
            entries,
            incident: times,
            models,
        })
    }

    /// `finding.json` of finding `id` (module docs) and its occurrences' times (Unix ms,
    /// ascending); `None` for no such finding. It reads the store: call it on a blocking
    /// thread.
    fn incident(&self, id: &str) -> Option<(Value, Vec<i64>)> {
        let detail = self.finding(id)?;
        let key = lock(&self.findings).get(id).map(|(_, key)| key)?;
        let code = detail.finding.code.clone();
        let issue = known::for_finding(self, &detail.finding);
        // The record of the run "what changed" compares against.
        let base = self
            .store
            .changed_runs(&key, id)
            .and_then(|runs| runs.base?.env_hash)
            .and_then(|hash| self.store.env_record(&hash))
            .and_then(|text| serde_json::from_str::<EnvRecord>(&text).ok());
        let finding_changes = &detail.what_changed;
        let mut times = Vec::new();
        let occurrences: Vec<Value> = detail
            .occurrences
            .iter()
            .map(|o| {
                times.extend(parse_ts(&o.at));
                let record = o.env_record.as_deref().and_then(|h| self.env_record(h));
                let parsed = record
                    .clone()
                    .and_then(|r| serde_json::from_value::<EnvRecord>(r).ok());
                let what_changed = match (&finding_changes.against, &base, &parsed) {
                    (Some(against), Some(base), Some(now)) => WhatChanged {
                        against: Some(against.clone()),
                        fields: diff(base, now),
                        reason: None,
                    },
                    (Some(against), _, _) => WhatChanged {
                        against: Some(against.clone()),
                        fields: Vec::new(),
                        reason: Some(NoComparison::RecordUnknown),
                    },
                    (None, _, _) => WhatChanged {
                        against: None,
                        fields: Vec::new(),
                        reason: finding_changes.reason,
                    },
                };
                let records: Vec<Value> = record.iter().cloned().collect();
                let matching = known::shipped().matching(&code, &records);
                let mut shown = serde_json::to_value(o).unwrap_or(Value::Null);
                shown["record"] = record.unwrap_or(Value::Null);
                shown["what_changed"] = changes_shown(&what_changed);
                shown["known_issue"] = serde_json::to_value(matching).unwrap_or(Value::Null);
                shown
            })
            .collect();
        times.sort_unstable();
        let mut entry = json!({
            "finding": detail.finding,
            "known_issue": issue,
            "what_changed": changes_shown(&detail.what_changed),
            "occurrences": occurrences,
        });
        if detail.left_out > 0 {
            entry["left_out"] = json!(detail.left_out);
        }
        // The occurrences whose own time the core's log lines are gone of.
        let gone: Vec<&str> = detail
            .occurrences
            .iter()
            .map(|o| o.at.as_str())
            .filter(|at| parse_ts(at).is_some_and(|at| !lines_kept(&self.env, at)))
            .collect();
        if !gone.is_empty() {
            entry["logs_not_kept"] = json!(gone);
        }
        Some((entry, times))
    }
}

/// `changes` as a bundle shows them: the run they compare against named by `run`, the first 12
/// hex digits of the SHA-256 of its key (a job's id or a core start's span id), instead of the
/// key itself, so the run is told apart from others and its name is never shown.
fn changes_shown(changes: &WhatChanged) -> Value {
    let mut shown = serde_json::to_value(changes).unwrap_or(Value::Null);
    if let Some(against) = shown.get_mut("against").and_then(Value::as_object_mut)
        && let Some(Value::String(key)) = against.shift_remove("key")
    {
        let digest = Sha256::digest(key.as_bytes());
        let run: String = digest[..6].iter().map(|b| format!("{b:02x}")).collect();
        against.insert("run".to_string(), Value::String(run));
    }
    shown
}

/// A job's shareable summary: its kind, status, error code and times, never its arguments,
/// messages or results (QA-084).
#[derive(Serialize)]
struct ShareableJob<'a> {
    kind: &'a str,
    status: &'a crate::jobs::JobStatus,
    /// Its error's code, if it failed.
    code: Option<&'a str>,
    created: &'a str,
    updated: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    started: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    finished: Option<&'a str>,
}

/// `job.json`: `{job: <ShareableJob>}`.
fn shareable_job(summary: &JobSummary) -> Value {
    let job = ShareableJob {
        kind: &summary.kind,
        status: &summary.status,
        code: summary.error.as_ref().map(|e| e.code.as_str()),
        created: &summary.created,
        updated: &summary.updated,
        started: summary.started.as_deref(),
        finished: summary.finished.as_deref(),
    };
    json!({ "job": job })
}

/// `key` of the newest engine capture in an `engines.environment` view, if known.
fn newest_capture(environment: &Value, key: &str) -> Option<String> {
    environment["captures"]
        .get(0)
        .and_then(|c| c[key].as_str())
        .map(str::to_string)
}

/// The result for the zip `bytes` of `entries` at `path`.
fn result(path: &Path, bytes: &[u8], entries: &[&Entry], form: Form) -> BundleResult {
    BundleResult {
        path: path.display().to_string(),
        bytes: bytes.len() as u64,
        files: entries.iter().map(|e| e.name.clone()).collect(),
        redactions: entries.iter().map(|e| e.of(form).1).sum(),
    }
}

/// How many of `marks` there are of each kind.
fn by_kind(marks: &[Removed]) -> BTreeMap<String, u32> {
    let mut kinds = BTreeMap::new();
    for m in marks {
        *kinds.entry(m.kind.to_string()).or_insert(0) += 1;
    }
    kinds
}

/// The `marks` that span text, as a preview answers them.
fn shown_marks(marks: &[Removed]) -> Vec<Mark> {
    marks
        .iter()
        .filter(|m| m.len > 0)
        .map(|m| Mark {
            kind: m.kind.to_string(),
            start: m.start as u64,
            len: m.len as u64,
        })
        .collect()
}

/// A file's text and its replacements (the marked pass, PDF-R17).
#[derive(Debug, Default)]
struct Marked {
    text: String,
    marks: Vec<Removed>,
}

impl Marked {
    fn count(&self) -> u32 {
        u32::try_from(self.marks.len()).unwrap_or(u32::MAX)
    }
}

/// The kinds a preview counts, in a fixed order: [`Sentinels`] writes each as a character.
const KINDS: [&str; 20] = [
    kind::NAME,
    kind::PROFILE,
    kind::SID,
    kind::LINK,
    kind::TOKEN,
    kind::SECRET,
    kind::CREDENTIAL,
    kind::EMAIL,
    kind::USER,
    kind::MACHINE,
    kind::KEY,
    kind::PATH,
    kind::CUSTOM_NODE,
    kind::MODEL,
    kind::FILE,
    kind::INBOX_FILE,
    kind::FINDING,
    kind::PROJECT,
    kind::ASSET,
    kind::COLLECTION,
];

/// Private-use characters the bundle's entries don't hold, which mark a replacement made in an
/// entry's value before it is written as text (a numbered name, a redaction of an
/// `errors.json` message): one per kind of [`KINDS`] opens it, the next closes it. They are
/// taken out of the text again before any rule reads it, so the text is the plain pass's.
#[derive(Debug, Clone, Copy)]
struct Sentinels {
    base: u32,
}

impl Sentinels {
    /// The first run of private-use characters none of `texts` holds.
    fn free(texts: &[String]) -> std::io::Result<Sentinels> {
        let run = KINDS.len() as u32 + 1;
        let used: HashSet<u32> = texts
            .iter()
            .flat_map(|t| t.chars())
            .map(|c| c as u32)
            .filter(|c| (0xE000..=0xF8FF).contains(c) || *c >= 0xF0000)
            .collect();
        (0xF0000u32..=0x10FFFD - run)
            .step_by(run as usize)
            .chain((0xE000u32..=0xF8FF - run).step_by(run as usize))
            .find(|base| (0..run).all(|i| !used.contains(&(base + i))))
            .map(|base| Sentinels { base })
            .ok_or_else(crate::redact::no_free_marks)
    }

    fn open(self, kind: &str) -> char {
        let i = KINDS.iter().position(|k| *k == kind).unwrap_or(0);
        char::from_u32(self.base + i as u32).unwrap_or('\u{f0000}')
    }

    fn close(self) -> char {
        char::from_u32(self.base + KINDS.len() as u32).unwrap_or('\u{f0000}')
    }

    /// `text` marked as a replacement of `kind`.
    fn wrap(self, kind: &str, text: &str) -> String {
        format!("{}{text}{}", self.open(kind), self.close())
    }

    /// `text` with what [`Sentinels::wrap`] put in taken out, and each replacement it marked.
    fn strip(self, text: &str) -> Marked {
        let mut out = String::with_capacity(text.len());
        let mut marks = Vec::new();
        let mut open: Option<Removed> = None;
        let close = self.close();
        for c in text.chars() {
            let at = (c as u32).wrapping_sub(self.base) as usize;
            if c == close {
                if let Some(mut m) = open.take() {
                    m.len = out.len() - m.start;
                    marks.push(m);
                }
            } else if at < KINDS.len() {
                open = Some(Removed {
                    kind: KINDS[at],
                    start: out.len(),
                    len: 0,
                });
            } else {
                out.push(c);
            }
        }
        Marked { text: out, marks }
    }
}

/// Redacts `parts` into the bundle's entries and adds the logs (blocking: it reads the logs and
/// `suite.toml`). A file it leaves out (`suite.toml` or a log it can't read, a log past the
/// logs' [`LOGS_TOTAL_BYTES`]) is a `diagnostics.bundle_incomplete` occurrence, keyed by that
/// file ([`left_out_key`]). When it leaves none out it passes that code for what it tested
/// again: the finding is verified at once (not a background code) unless a file one of its
/// occurrences left out is still in the logs folder and this bundle didn't read it, as a
/// bundle of the other scope reads other logs (module docs).
fn assemble(diagnostics: &Diagnostics, parts: Parts) -> std::io::Result<Vec<Entry>> {
    let dir = diagnostics.env.logs_dir();
    let gathered = gather(diagnostics, parts)?;
    if gathered.left_out == 0 {
        // `suite.toml` was read or isn't there; each log still there that this bundle didn't
        // read isn't tested.
        let untested: HashSet<String> = log_files(&dir)
            .into_iter()
            .map(|(process, date)| format!("logs/{process}.{date}.log"))
            .filter(|name| !gathered.read.contains(name))
            .map(|name| left_out_key(&name))
            .collect();
        diagnostics.pass_tested(
            &codes::DIAGNOSTICS_BUNDLE_INCOMPLETE,
            &core_place(),
            &untested,
        );
    }
    Ok(gathered.entries)
}

/// The key of a `diagnostics.bundle_incomplete` occurrence for the file `name` left out
/// (`suite.toml`, `logs/<file>`): operation `diagnostics.bundle` on that file, hashed.
fn left_out_key(name: &str) -> String {
    Op::new(BUNDLE_OP_ID, name).key(CORE_PROCESS)
}

/// A bundle's entries, how many files it left out, and the logs it read (`logs/<file>`).
struct Gathered {
    entries: Vec<Entry>,
    left_out: u32,
    read: HashSet<String>,
}

/// [`assemble`]'s entries, each file left out reported.
fn gather(diagnostics: &Diagnostics, mut parts: Parts) -> std::io::Result<Gathered> {
    let env = &diagnostics.env;
    let sink = diagnostics.events.diagnostics_sink();
    let mut left_out = 0u32;
    let mut tested = HashSet::new();
    let suite_toml = match env.read_suite_toml() {
        Ok(text) => Some(text),
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(error = %e, "suite.toml can't be read; the bundle leaves it out");
                left_out += 1;
                sink.report(
                    &codes::DIAGNOSTICS_BUNDLE_INCOMPLETE,
                    PlaceComponent::Process,
                    CORE_PROCESS,
                    Op::new(BUNDLE_OP_ID, "suite.toml"),
                    &format!("The diagnostics bundle left out suite.toml: it can't be read: {e}"),
                    json!({"file": "suite.toml", "why": "unreadable"}),
                );
            }
            None
        }
    };
    let redactor = redactor_for(env, suite_toml.as_deref()).compile();
    // What marks a replacement made in an entry's value before it is text: none that an
    // entry holds, nor an `errors.json` message once redacted, which may decode an escape into
    // one ([`rendered`] wraps the redacted message).
    let mut texts: Vec<String> = parts
        .entries
        .iter()
        .map(|(_, value, _)| value.to_string())
        .collect();
    for (name, value, _) in &parts.entries {
        if *name == "errors.json" {
            texts.extend(
                value["errors"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|group| group["last_message"].as_str())
                    .map(|message| redactor.text(message).0),
            );
        }
    }
    let sentinels = Sentinels::free(&texts)?;
    let locations = crash_locations(&mut parts.entries);
    // The shareable form's entries: each custom node, each model file not from a hub and each
    // file place numbered.
    let mut shared = parts.entries.clone();
    number_nodes(&mut shared, sentinels);
    let mut numbering = Numbering::of(diagnostics);
    let (hub, mut seen) = registry_models(env);
    seen.extend(parts.models.iter().cloned());
    numbering.number_models(&mut shared, &hub, &seen, sentinels);
    // The strings the path rule leaves whole.
    let keep = &numbering.places | &locations;
    let mut names = NameFields::default();
    let none = HashSet::new();
    let mut entries: Vec<Entry> = Vec::new();
    for ((name, value, full_only), (_, shared, _)) in parts.entries.into_iter().zip(shared) {
        if full_only {
            // The full form's own entry holds what the job was given, folder paths among them
            // ([`FULL_WARNING`]).
            let full = rendered(name, value, &redactor, None, sentinels)?;
            entries.push(Entry {
                name: name.to_string(),
                redactions: full.count(),
                text: full.text,
                marks: full.marks,
                full_only: true,
                full: None,
            });
            continue;
        }
        let full = rendered(name, value, &redactor, Some(&keep), sentinels)?;
        let shareable = rendered(name, shared, &redactor, Some(&keep), sentinels)?;
        let shareable = without_crash_messages(&shareable.text, shareable.marks, false);
        let shareable = names.entry(&shareable.text, shareable.marks);
        let (text, marks) = numbering.marked(&shareable.text, shareable.marks);
        push_forms(&mut entries, name, Marked { text, marks }, full);
        if name == "manifest.json"
            && let Some(doc) = &suite_toml
        {
            let (text, marks) = redactor.toml_marked(doc)?;
            let full = without_paths(&text, false, &none, marks);
            let (shared, marks) = numbering.marked(&full.text, full.marks.clone());
            push_forms(
                &mut entries,
                "suite.toml",
                Marked {
                    text: shared,
                    marks,
                },
                full,
            );
        }
    }
    let dir = env.logs_dir();
    let times = parts.incident.filter(|t| !t.is_empty());
    let logs = match &times {
        Some(times) => incident_files(env, times),
        None => newest_logs(&dir),
    };
    let mut budget = LOGS_TOTAL_BYTES;
    let mut renamed = 0u32;
    for path in logs {
        let Some(file) = path.file_name().map(|f| f.to_string_lossy().into_owned()) else {
            continue;
        };
        if budget == 0 {
            tracing::warn!(log = %file, "the bundle's logs are full; it leaves this one out");
            left_out += 1;
            let name = format!("logs/{file}");
            sink.report(
                &codes::DIAGNOSTICS_BUNDLE_INCOMPLETE,
                PlaceComponent::Process,
                CORE_PROCESS,
                Op::new(BUNDLE_OP_ID, &name),
                &format!("The diagnostics bundle left out the log {file}: its logs are full"),
                json!({"file": name, "why": "logs_full"}),
            );
            continue;
        }
        let max = LOG_TAIL_BYTES.min(budget);
        let read = match &times {
            Some(times) => read_near(&path, times, max),
            None => fsops::read_tail(&path, max),
        };
        let bytes = match read {
            Ok(bytes) => bytes,
            Err(e) => {
                tracing::warn!(log = %file, error = %e, "a log can't be read; the bundle leaves it out");
                left_out += 1;
                let name = format!("logs/{file}");
                sink.report(
                    &codes::DIAGNOSTICS_BUNDLE_INCOMPLETE,
                    PlaceComponent::Process,
                    CORE_PROCESS,
                    Op::new(BUNDLE_OP_ID, &name),
                    &format!(
                        "The diagnostics bundle left out the log {file}: it can't be read: {e}"
                    ),
                    json!({"file": name, "why": "unreadable"}),
                );
                continue;
            }
        };
        budget = budget.saturating_sub(bytes.len() as u64);
        tested.insert(format!("logs/{file}"));
        let mut full = redact_lines(&redactor, &String::from_utf8_lossy(&bytes));
        // The file name too (a process name can hold the account name): its replacements are
        // counted, at the text's start, spanning none of it.
        let (shown, in_name) = redactor.marked(&file, Vec::new());
        let name = if shown == file {
            format!("logs/{file}")
        } else {
            full.marks.extend(in_name.into_iter().map(|m| Removed {
                start: 0,
                len: 0,
                ..m
            }));
            full.marks.sort_by_key(|m| (m.start, m.len));
            renamed += 1;
            let date = log_name(&file).map_or("unknown", |(_, date)| date);
            format!("logs/redacted-{renamed}.{date}.log")
        };
        let shared = without_crash_messages(&full.text, full.marks.clone(), true);
        let shared = names.lines(&shared.text, shared.marks);
        let (shared, marks) = numbering.marked(&shared.text, shared.marks);
        push_forms(
            &mut entries,
            &name,
            Marked {
                text: shared,
                marks,
            },
            full,
        );
    }
    Ok(Gathered {
        entries,
        left_out,
        read: tested,
    })
}

/// Entry `name`'s `value` as a file's text, redacted, with each value replaced marked: an
/// `errors.json`'s messages each redacted whole, then cut; then, unless `places` is `None`
/// (the full form's own entry), each string through the path rule but for a place of
/// `places`, kept whole ([`without_paths`]). What `sentinels` marks in `value` (the numbered
/// names) is marked too.
fn rendered(
    name: &str,
    mut value: Value,
    redactor: &Compiled,
    places: Option<&HashSet<String>>,
    sentinels: Sentinels,
) -> std::io::Result<Marked> {
    if name == "errors.json" {
        // Each message redacted whole, then cut: a cut first could leave a fragment no rule
        // knows.
        for group in value["errors"].as_array_mut().into_iter().flatten() {
            if let Some(message) = group["last_message"].as_str() {
                let (message, marks) = redactor.marked(message, Vec::new());
                let cut = cut_message(&message, MAX_MESSAGE_CHARS);
                group["last_message"] = json!(cut_marked(&message, &cut, &marks, sentinels));
            }
        }
    }
    let text = serde_json::to_string_pretty(&value).map_err(std::io::Error::other)?;
    let before = sentinels.strip(&text);
    let (text, marks) = redactor.marked(&before.text, before.marks);
    Ok(match places {
        Some(places) => without_paths(&text, true, places, marks),
        None => Marked { text, marks },
    })
}

/// The message `cut` (`message` cut by [`cut_message`]) with each of `marks` (the message's
/// replacements) marked by `sentinels`: one the cut took, or the part of one it kept, spans
/// what of it is left before the `…`.
fn cut_marked(message: &str, cut: &str, marks: &[Removed], sentinels: Sentinels) -> String {
    let kept = if cut == message {
        message.len()
    } else {
        cut.len() - '…'.len_utf8()
    };
    let mut out = String::with_capacity(cut.len());
    let mut last = 0;
    for m in marks {
        let start = m.start.min(kept).max(last);
        let end = (m.start + m.len).min(kept).max(start);
        out.push_str(&message[last..start]);
        out.push_str(&sentinels.wrap(m.kind, &message[start..end]));
        last = end;
    }
    out.push_str(&cut[last..]);
    out
}

/// Adds file `name` to `entries` as each form holds it, a text and its replacements each: the
/// full form's kept apart only when it differs from the shareable form's.
fn push_forms(entries: &mut Vec<Entry>, name: &str, shareable: Marked, full: Marked) {
    let full_count = full.count();
    entries.push(Entry {
        name: name.to_string(),
        full: (full.text != shareable.text).then_some((full.text, full_count)),
        redactions: shareable.count(),
        text: shareable.text,
        marks: shareable.marks,
        full_only: false,
    });
}

/// The zip of `entries` as `form` holds them, each dated `unix_secs`.
fn zip_entries(entries: &[&Entry], form: Form, unix_secs: i64) -> std::io::Result<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(zip_time(unix_secs));
    for e in entries {
        zip.start_file(e.name.as_str(), options)
            .map_err(std::io::Error::other)?;
        zip.write_all(e.of(form).0.as_bytes())?;
    }
    Ok(zip.finish().map_err(std::io::Error::other)?.into_inner())
}

impl Diagnostics {
    /// Writes the zip `bytes` into the diagnostics folder as a new bundle of `unix_secs` (module
    /// docs: a name never handed out twice), then keeps the folder's newest bundles.
    fn place_in_diagnostics(&self, bytes: &[u8], unix_secs: i64) -> std::io::Result<PathBuf> {
        let env = &self.env;
        let path = env.diagnostics_dir().join(format!(
            "{BUNDLE_PREFIX}{}.zip",
            lil_schema::time::compact(unix_secs)
        ));
        // A path handed out once is never handed out again (compared lower-cased).
        let key = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
        let set = || {
            self.handed
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        let path = fsops::write_new_suite_cache_file(env, &path, bytes, &|candidate| {
            set().contains(&key(candidate))
        })?;
        set().insert(key(&path));
        prune_bundles(env, &path, &self.events.diagnostics_sink());
        Ok(path)
    }
}

/// The folder of the previews.
fn previews_dir(env: &Env) -> PathBuf {
    env.diagnostics_dir().join("previews")
}

/// `name` (`/`-separated) under `dir`.
fn under(dir: &Path, name: &str) -> PathBuf {
    name.split('/')
        .fold(dir.to_path_buf(), |p, part| p.join(part))
}

/// Whether `name` is a preview file's name as the bundle makes them: `/`-separated parts, none
/// empty, `.` or `..`, of no character Windows reads as something else.
fn safe_name(name: &str) -> bool {
    name.split('/').all(|part| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && !part
                .chars()
                .any(|c| c.is_control() || "\\:*?\"<>|".contains(c))
    })
}

/// Writes preview `id` of `entries`, made at `unix_secs` for `form` (module docs): the files
/// it shows into its [`PREVIEW_FILES`] folder, the full form's others into its hidden
/// [`PREVIEW_FULL`] one, then its index; answers its `files` folder. A preview made more than
/// [`PREVIEW_KEEP`] before `unix_secs` is removed first; a preview half written is removed
/// again.
fn write_preview(
    env: &Env,
    id: &str,
    unix_secs: i64,
    form: Form,
    entries: &[Entry],
) -> std::io::Result<PathBuf> {
    let root = previews_dir(env);
    fsops::ensure_dir(&root)?;
    prune_previews(&root, unix_secs);
    let dir = root.join(id);
    fsops::create_dir_new(&dir)?;
    let files = dir.join(PREVIEW_FILES);
    let hidden = dir.join(PREVIEW_FULL);
    let written = (|| {
        let none = FailPoints::none();
        for e in entries {
            let shown = if e.shown(form) { &files } else { &hidden };
            fsops::write_new_file(
                &under(shown, &e.name),
                ".preview.tmp",
                e.text.as_bytes(),
                &none,
            )?;
            if let Some((full, _)) = &e.full {
                fsops::write_new_file(
                    &under(&hidden, &e.name),
                    ".preview.tmp",
                    full.as_bytes(),
                    &none,
                )?;
            }
        }
        let index = Index {
            created: unix_secs,
            form,
            files: entries
                .iter()
                .map(|e| IndexFile {
                    name: e.name.clone(),
                    redactions: e.redactions,
                    kinds: by_kind(&e.marks),
                    marks: shown_marks(&e.marks),
                    full_only: e.full_only,
                    full_redactions: e.full.as_ref().map(|(_, n)| *n),
                })
                .collect(),
        };
        let index = serde_json::to_vec(&index).map_err(std::io::Error::other)?;
        fsops::write_new_file(&dir.join(PREVIEW_INDEX), ".index.tmp", &index, &none)
    })();
    if let Err(e) = written {
        let _ = fsops::remove_dir_all(&dir);
        return Err(e);
    }
    Ok(files)
}

/// The preview in `dir`: its bundle's time, the form it was made for and its files, as they
/// are now, the hidden full-form copies among them.
fn read_preview(dir: &Path) -> std::io::Result<(i64, Form, Vec<Entry>)> {
    let index: Index = serde_json::from_slice(&std::fs::read(dir.join(PREVIEW_INDEX))?)
        .map_err(std::io::Error::other)?;
    let files = dir.join(PREVIEW_FILES);
    let hidden = dir.join(PREVIEW_FULL);
    let mut entries = Vec::with_capacity(index.files.len());
    for f in index.files {
        if !safe_name(&f.name) {
            return Err(std::io::Error::other(format!(
                "the preview names a file {:?} it can't hold",
                f.name
            )));
        }
        let shown = if !f.full_only || index.form == Form::Full {
            &files
        } else {
            &hidden
        };
        let text = std::fs::read_to_string(under(shown, &f.name))?;
        let full = match f.full_redactions {
            Some(n) => Some((std::fs::read_to_string(under(&hidden, &f.name))?, n)),
            None => None,
        };
        entries.push(Entry {
            name: f.name,
            text,
            redactions: f.redactions,
            // The zip needs only the text.
            marks: Vec::new(),
            full_only: f.full_only,
            full,
        });
    }
    Ok((index.created, index.form, entries))
}

/// Removes every preview in `root` made more than [`PREVIEW_KEEP`] before `now` (Unix seconds,
/// the core's clock), by the time its index records. One whose index can't be read is left,
/// and so is one that can't be removed, for the next time.
fn prune_previews(root: &Path, now: i64) {
    let keep = i64::try_from(PREVIEW_KEEP.as_secs()).unwrap_or(i64::MAX);
    for entry in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(PREVIEW_PREFIX) {
            continue;
        }
        let made = std::fs::read(entry.path().join(PREVIEW_INDEX))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Index>(&bytes).ok())
            .map(|index| index.created);
        if made.is_some_and(|made| now.saturating_sub(made) > keep) {
            let _ = fsops::remove_dir_all(&entry.path());
        }
    }
}

/// `name`'s time stamp and number, when it is a bundle's name
/// (`lilith-diagnostics-<YYYYMMDDTHHMMSSZ>[-<n>].zip`; no suffix is number 1).
fn bundle_order(name: &str) -> Option<(String, u64)> {
    let stem = name.strip_prefix(BUNDLE_PREFIX)?.strip_suffix(".zip")?;
    let (stamp, number) = match stem.split_once('-') {
        Some((stamp, k)) => (stamp, k.parse().ok()?),
        None => (stem, 1),
    };
    let b = stamp.as_bytes();
    let stamped = b.len() == 16
        && b.iter().enumerate().all(|(i, c)| match i {
            8 => *c == b'T',
            15 => *c == b'Z',
            _ => c.is_ascii_digit(),
        });
    stamped.then(|| (stamp.to_string(), number))
}

/// Whether the file at `path` was made less than [`YOUNG_BUNDLE`] ago, by the file system's
/// creation time (real time, whatever the name's time stamp says); a time that can't be read
/// counts as young.
fn is_young(path: &Path) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.created())
        .map_or(true, |created| {
            SystemTime::now()
                .duration_since(created)
                .map_or(true, |age| age < YOUNG_BUNDLE)
        })
}

/// The file system's creation time of the file at `path`, if it can be read.
fn created(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.created()).ok()
}

/// Keeps the newest [`KEEP_BUNDLES`] bundles of the diagnostics folder after the bundle `new`
/// was written: while there are more, the oldest is removed (by time stamp, then number), but
/// never one made less than [`YOUNG_BUNDLE`] ago ([`is_young`]), and never the one created most
/// recently before `new` (by creation time, whatever the clocks and the names say), so no
/// bundle removes the one made just before it. Other files are never touched; one that can't
/// be removed is left, and is a `core.upkeep_failed` occurrence through `sink` (a pruning
/// that removed all it had to passes that operation).
fn prune_bundles(env: &Env, new: &Path, sink: &DiagnosticsSink) {
    let dir = env.diagnostics_dir();
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return;
    };
    let mut bundles: Vec<((String, u64), String)> = entries
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter_map(|name| bundle_order(&name).map(|order| (order, name)))
        .collect();
    bundles.sort();
    let new_name = new.file_name().map(|n| n.to_string_lossy().into_owned());
    let new_created = created(new).unwrap_or_else(SystemTime::now);
    let previous = bundles
        .iter()
        .filter(|(_, name)| Some(name) != new_name.as_ref())
        .filter_map(|(_, name)| created(&dir.join(name)).map(|at| (at, name)))
        .filter(|(at, _)| *at <= new_created)
        .max()
        .map(|(_, name)| name.clone());
    let mut excess = bundles.len().saturating_sub(KEEP_BUNDLES);
    let mut failed = false;
    for (_, name) in &bundles {
        if excess == 0 {
            break;
        }
        let path = dir.join(name);
        if Some(name) == previous.as_ref() || is_young(&path) {
            continue;
        }
        match fsops::remove_suite_cache_file(env, &path) {
            Ok(()) => excess -= 1,
            Err(e) => {
                tracing::warn!(bundle = %name, error = %e, "an old diagnostics bundle could not be removed");
                sink.report(
                    &codes::CORE_UPKEEP_FAILED,
                    PlaceComponent::Process,
                    CORE_PROCESS,
                    PRUNE_OP,
                    &format!("An old diagnostics bundle could not be removed: {e}"),
                    json!({"bundle": name}),
                );
                failed = true;
            }
        }
    }
    if !failed {
        sink.passed(
            &codes::CORE_UPKEEP_FAILED,
            PlaceComponent::Process,
            CORE_PROCESS,
            PRUNE_OP,
        );
    }
}

/// The custom nodes of the shareable form's entries as `custom node <n>`: a
/// node's name is its `custom_nodes` folder, which may be one you made, and the suite keeps no
/// list of the nodes it knows, so no name stays; each node's version and commit stay. A name
/// has one number in every entry (`engines.json`'s captures and changes, `finding.json`'s
/// records and "what changed" fields), from 1 in the order of the names. The full form keeps
/// the names.
fn number_nodes(entries: &mut [(&'static str, Value, bool)], sentinels: Sentinels) {
    let mut names = BTreeSet::new();
    for (name, value, full_only) in entries.iter_mut() {
        if !*full_only {
            each_node_name(name, value, &mut |node| {
                names.insert(node.clone());
            });
        }
    }
    let numbers: BTreeMap<String, usize> = names
        .into_iter()
        .enumerate()
        .map(|(i, name)| (name, i + 1))
        .collect();
    for (name, value, full_only) in entries.iter_mut() {
        if !*full_only {
            each_node_name(name, value, &mut |node| {
                if let Some(n) = numbers.get(node.as_str()) {
                    *node = sentinels.wrap(kind::CUSTOM_NODE, &format!("custom node {n}"));
                }
            });
        }
    }
}

/// The names of your projects, assets and collections in the shareable form, numbered where
/// the suite writes one as a field: the value of a JSON key [`NameFields::kind_of`] lists, in
/// an entry (a finding's data) or in a log's JSON line. A name gets its number at first sight,
/// from 1 for each kind, and has that label everywhere in the bundle. The suite never writes
/// such a name into a sentence of its own (`ErrorBody::about`), so no text is searched for it.
#[derive(Debug, Default)]
struct NameFields {
    /// Each name seen, with its kind, lower-cased, and its number.
    numbers: HashMap<(&'static str, String), usize>,
}

impl NameFields {
    /// The kind of the name under `key`, and what of the value stands before the name.
    fn kind_of(key: &str) -> Option<(&'static str, &'static str)> {
        match key {
            "project" => Some((kind::PROJECT, "")),
            "asset" | "asset_id" => Some((kind::ASSET, "")),
            "collection" => Some((kind::COLLECTION, "")),
            // An event's topic: `project:<slug>` is the one that holds a name with no path.
            "topic" => Some((kind::PROJECT, "project:")),
            _ => None,
        }
    }

    /// The JSON `text`, its replacements `marks`, with its names numbered and marked.
    fn entry(&mut self, text: &str, marks: Vec<Removed>) -> Marked {
        self.numbered(std::iter::once(text), marks)
    }

    /// [`NameFields::entry`] of a log's text, each line on its own.
    fn lines(&mut self, text: &str, marks: Vec<Removed>) -> Marked {
        self.numbered(text.split_inclusive('\n'), marks)
    }

    fn numbered<'a>(
        &mut self,
        parts: impl Iterator<Item = &'a str>,
        mut marks: Vec<Removed>,
    ) -> Marked {
        let mut out = String::new();
        let mut swaps = Swaps::default();
        let mut at = 0;
        for part in parts {
            // Where the value of a key of the list starts, with its kind and prefix.
            let mut value: Option<(usize, &'static str, &'static str)> = None;
            let (mut from, mut copied) = (0, 0);
            while let Some(open) = part[from..].find('"').map(|i| from + i) {
                let Some(end) = string_end(part, open) else {
                    break;
                };
                let token = &part[open + 1..end - 1];
                let after = part[end..].trim_start();
                from = end;
                if let Some(rest) = after.strip_prefix(':') {
                    let starts = part.len() - rest.trim_start().len();
                    value = Self::kind_of(token).map(|(kind, prefix)| (starts, kind, prefix));
                    continue;
                }
                let Some((_, kind, prefix)) = value.take().filter(|(starts, ..)| *starts == open)
                else {
                    continue;
                };
                let Some(name) = token.strip_prefix(prefix) else {
                    continue;
                };
                // Nothing to number: no name, or one a rule or the path rule took whole.
                if name.is_empty() || (name.starts_with('<') && name.ends_with('>')) {
                    continue;
                }
                let known = (kind, name.to_lowercase());
                let n = if let Some(n) = self.numbers.get(&known) {
                    *n
                } else {
                    let n = 1 + self.numbers.keys().filter(|(k, _)| *k == kind).count();
                    self.numbers.insert(known, n);
                    n
                };
                let start = open + 1 + prefix.len();
                out.push_str(&part[copied..start]);
                let label = format!("{kind} {n}");
                swaps.push(at + start, at + end - 1, &out, &label);
                out.push_str(&label);
                copied = end - 1;
            }
            out.push_str(&part[copied..]);
            at += part.len();
        }
        move_marks(&mut marks, &swaps.edits);
        marks.append(&mut swaps.removed);
        marks.sort_by_key(|m| (m.start, m.len));
        Marked { text: out, marks }
    }
}

/// The end of the JSON string that opens at byte `open` of `text`, after its closing quote (the
/// next `"` no `\` escapes).
fn string_end(text: &str, open: usize) -> Option<usize> {
    let mut escaped = false;
    text[open + 1..].char_indices().find_map(|(i, c)| {
        let end = c == '"' && !escaped;
        escaped = c == '\\' && !escaped;
        end.then_some(open + 1 + i + 1)
    })
}

/// The dotted path of a node's field in "what changed" (`comfyui.nodes.<name>`), before its
/// name.
const NODE_FIELD: &str = "comfyui.nodes.";

/// `f` on each custom node's name in the entry `entry` ([`number_nodes`]).
fn each_node_name(entry: &str, value: &mut Value, f: &mut dyn FnMut(&mut String)) {
    fn in_list(list: Option<&mut Value>, f: &mut dyn FnMut(&mut String)) {
        for node in list.and_then(Value::as_array_mut).into_iter().flatten() {
            if let Some(Value::String(name)) = node.get_mut("name") {
                f(name);
            }
        }
    }
    fn in_changes(changes: Option<&mut Value>, f: &mut dyn FnMut(&mut String)) {
        let fields = changes
            .and_then(|c| c.get_mut("fields"))
            .and_then(Value::as_array_mut);
        for field in fields.into_iter().flatten() {
            if let Some(Value::String(path)) = field.get_mut("field")
                && let Some(name) = path.strip_prefix(NODE_FIELD)
            {
                let mut name = name.to_string();
                f(&mut name);
                *path = format!("{NODE_FIELD}{name}");
            }
        }
    }
    match entry {
        "engines.json" => {
            let Some(environment) = value.get_mut("environment") else {
                return;
            };
            let captures = environment
                .get_mut("captures")
                .and_then(Value::as_array_mut);
            for capture in captures.into_iter().flatten() {
                in_list(capture.get_mut("nodes"), f);
            }
            let changes = environment.get_mut("changes").and_then(Value::as_array_mut);
            for change in changes.into_iter().flatten() {
                if change["what"] == "node"
                    && let Some(Value::String(name)) = change.get_mut("name")
                {
                    f(name);
                }
            }
        }
        "finding.json" => {
            in_changes(value.get_mut("what_changed"), f);
            let occurrences = value.get_mut("occurrences").and_then(Value::as_array_mut);
            for occurrence in occurrences.into_iter().flatten() {
                let nodes = occurrence
                    .get_mut("record")
                    .and_then(|r| r.get_mut("comfyui"))
                    .and_then(|c| c.get_mut("nodes"));
                in_list(nodes, f);
                in_changes(occurrence.get_mut("what_changed"), f);
            }
        }
        _ => {}
    }
}

/// The default workspace's `registry/models.yaml`: the
/// SHA-256s (bare lowercase hex) of the model files it records as from a hub (a file's
/// `source`), and each file's name with its SHA-256 when it has one; none without a workspace
/// or a registry that can be read. Nothing is looked up anywhere else.
fn registry_models(env: &Env) -> (HashSet<String>, Vec<(String, Option<String>)>) {
    let workspace = crate::workspace::default_of(env).map(|w| w.path);
    let (registry, _) = crate::engines::comfyui::inventory::read_registry(workspace.as_deref());
    let mut hub = HashSet::new();
    let mut names = Vec::new();
    for model in registry {
        hub.extend(model.hub_files.into_iter().map(|(hash, _)| hash));
        names.extend(model.file_names);
    }
    (hub, names)
}

/// The model file extensions the backstop reads a name by ([`Numbering::text`]), longest first
/// where one starts another.
const MODEL_EXTENSIONS: &[&str] = &["safetensors", "ckpt", "pth", "pt", "bin", "gguf", "sft"];

/// The suite's QML files, repo-relative, one a line: every `.qml`, `.js` and `.mjs` file the
/// build ships in a Qt resource. Checked in, and checked against the build's own generated
/// resource files at PR-ready (the CTest `suite_qml_list_matches_cmake`, label `deploy`, which
/// writes the new text to `build/<preset>/suite_qml.new.txt` on a mismatch; copy it over the
/// list). It can't see QML CMake doesn't build: a cxx-qt module's in a `build.rs`, QML read
/// from disk, or a hand-written `.qrc` (none exists). The lil-core test `suite_qml_list` checks
/// that each listed file exists and that the list is sorted, with no duplicate.
const SUITE_QML_FILES: &str = include_str!("suite_qml.txt");

/// What the shareable form numbers: each exact name it swaps for its label in every entry,
/// the file and QML places both forms keep whole from the path rule, and what the model
/// backstop keeps.
///
/// - **A file place** (`file:<name>`) of a finding Diagnostics holds keeps its name when the
///   name is one of [`SUITE_FILE_NAMES`]. Any other becomes `file:inbox file <n>` when the
///   Inbox's taking of ComfyUI's outputs ever met it ([`INBOX_TAKE_OP`]), else
///   `file:file <n>`, the two counted apart from 1 in the order of the names, with its
///   extension when that is one of [`lil_platform::path_text::KEPT_EXTENSIONS`] or
///   [`MEDIA_EXTENSIONS`].
/// - **A QML place** (`qml:<file>[:<line>][ (<category>)]`) keeps its file when it is the suite's own: one
///   of [`SUITE_QML_FILES`], the files of the QML modules the apps bundle, by its repo path or
///   its name alone, or `<path>`. Any other file, whatever its shape, is
///   numbered as a file place's name is, the same name one label; a relative path's name
///   alone is swapped for that label too.
/// - The name of a numbered place is swapped for its label wherever that exact text stands
///   (in any case, not inside a longer run of letters and digits): in the finding, its
///   messages and details, `errors.json` and the logs. A name the place cut (over
///   [`MAX_SUBJECT_CHARS`]) is swapped whole: its kept start, then anything within one name up
///   to its extension. The id of a finding at such a place, a hash of the
///   place, becomes `finding <n>`.
/// - **A model file** ([`Numbering::number_models`]) keeps its name only when its SHA-256 is
///   a hub file's; any other is `model <n>.<extension>`, its name swapped wherever it stands
///   as a whole model name; any other model name is numbered after them by the backstop
///   ([`Numbering::unknown_models`]).
#[derive(Debug, Default)]
struct Numbering {
    /// Each name or finding id swapped, ASCII lower-cased, and its label.
    words: BTreeMap<String, String>,
    /// The names of [`Numbering::words`] that are model files' (swapped only as whole model
    /// names).
    model_words: HashSet<String>,
    /// Each name a place cut: its kept stem and its `.<extension>`, both
    /// ASCII lower-cased, and its label.
    long: Vec<(String, String, String)>,
    /// Every finding's file and QML place, kept whole from the path rule in both forms.
    places: HashSet<String>,
    /// The names of the model files from a hub, ASCII lower-cased: the backstop keeps them.
    hub_names: HashSet<String>,
    /// The model files' labels, ASCII lower-cased: the backstop keeps them.
    model_labels: HashSet<String>,
    /// How many model files are numbered: the backstop's numbers come after.
    models: usize,
    /// Each model name the backstop numbered, lower-cased, and its number.
    unknown: Mutex<BTreeMap<String, usize>>,
}

/// A QML place's file: `<file>` of `<file>:<line>`, or the whole subject with no line, without
/// the Qt category after it ([`crate::diagnostics::place::qml_category`]).
fn qml_place_file(subject: &str) -> &str {
    let (subject, _) = crate::diagnostics::place::qml_category(subject);
    match subject.rsplit_once(':') {
        Some((file, line)) if !line.is_empty() && line.bytes().all(|b| b.is_ascii_digit()) => file,
        _ => subject,
    }
}

/// Whether a QML place's file is the suite's own ([`Numbering`]): `<path>`, or one of
/// [`SUITE_QML_FILES`] by its repo path or its name alone.
fn suite_qml_file(file: &str) -> bool {
    file == lil_platform::path_text::PATH
        || SUITE_QML_FILES.lines().map(str::trim).any(|suite| {
            !suite.is_empty()
                && (suite == file || suite.rsplit('/').next().is_some_and(|name| name == file))
        })
}

impl Numbering {
    /// The file and QML places of the findings `diagnostics` holds, numbered (above). It takes
    /// the findings' lock: call it with no other lock held.
    fn of(diagnostics: &Diagnostics) -> Numbering {
        let found = lock(&diagnostics.findings).at_places(INBOX_TAKE_OP);
        let mut numbering = Numbering::default();
        // Each numbered name, whether the Inbox met it, and its findings' ids.
        let mut names: BTreeMap<String, (bool, BTreeSet<String>)> = BTreeMap::new();
        for (id, place, inbox) in found {
            let (name, own) = match place.split_once(':') {
                Some(("file", name)) => (
                    name.to_string(),
                    SUITE_FILE_NAMES
                        .iter()
                        .any(|f| f.eq_ignore_ascii_case(name)),
                ),
                Some(("qml", subject)) => {
                    let file = qml_place_file(subject);
                    (file.to_string(), suite_qml_file(file))
                }
                _ => continue,
            };
            numbering.places.insert(place);
            if name.is_empty() || own {
                continue;
            }
            let held = names.entry(name).or_default();
            held.0 |= inbox;
            held.1.insert(id);
        }
        let (mut inbox_files, mut other_files, mut ids) = (0, 0, 0);
        for (name, (inbox, place_ids)) in names {
            let label = if inbox {
                inbox_files += 1;
                format!("inbox file {inbox_files}{}", kept_extension(&name))
            } else {
                other_files += 1;
                format!("file {other_files}{}", kept_extension(&name))
            };
            let key = name.to_ascii_lowercase();
            if name.chars().count() >= MAX_SUBJECT_CHARS {
                // Its kept extension as `cut_name` keeps one, else none: the rest of the name.
                let (stem, extension) = match key.rsplit_once('.') {
                    Some((stem, extension))
                        if !stem.is_empty()
                            && !extension.is_empty()
                            && extension.chars().count() <= MAX_EXTENSION_CHARS
                            && extension.chars().all(char::is_alphanumeric) =>
                    {
                        (stem.to_string(), format!(".{extension}"))
                    }
                    _ => (key.clone(), String::new()),
                };
                numbering.long.push((stem, extension, label.clone()));
            }
            if let Some((_, last)) = key.rsplit_once('/') {
                numbering
                    .words
                    .entry(last.to_string())
                    .or_insert(label.clone());
            }
            numbering.words.entry(key).or_insert(label);
            for id in place_ids {
                ids += 1;
                numbering
                    .words
                    .entry(id.to_ascii_lowercase())
                    .or_insert(format!("finding {ids}"));
            }
        }
        numbering
    }

    /// The model files the shareable form shows: those of
    /// `entries` (`finding.json`'s records and "what changed" fields) and of `seen` (the
    /// inventory's and the registry's files, each name with its SHA-256 when known). A file
    /// whose SHA-256 is one of `hub` keeps its name; any other is `model <n>`, with its name's
    /// extension, the same file (by its SHA-256, or by its name when it has none) one number
    /// in every entry, from 1 in the order of the names. A name that only files not from a
    /// hub hold is swapped wherever it stands too.
    fn number_models(
        &mut self,
        entries: &mut [(&'static str, Value, bool)],
        hub: &HashSet<String>,
        seen: &[(String, Option<String>)],
        sentinels: Sentinels,
    ) {
        // The file a site names: the SHA-256 of its first file not from a hub, or its name
        // when it has no hash; `None` when every file it names is from a hub.
        let file_of = |id: &str, hashes: &[String]| -> Option<String> {
            if hashes.is_empty() {
                return Some(format!("name:{}", id.to_ascii_lowercase()));
            }
            hashes.iter().find(|h| !hub.contains(*h)).cloned()
        };
        let mut files: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut hub_names: HashSet<String> = HashSet::new();
        let mut add = |id: &str, hashes: &[String]| match file_of(id, hashes) {
            Some(file) => {
                files
                    .entry(id.to_ascii_lowercase())
                    .or_default()
                    .insert(file);
            }
            None => {
                hub_names.insert(id.to_ascii_lowercase());
            }
        };
        for (name, value, full_only) in entries.iter_mut() {
            if !*full_only {
                each_model(name, value, &mut |id, hashes| add(id, hashes));
            }
        }
        for (name, hash) in seen {
            if !name.trim().is_empty() {
                add(name.trim(), hash.as_slice());
            }
        }
        // Each file's number; a name's label is that number with the name's own extension.
        let mut numbers: HashMap<String, usize> = HashMap::new();
        for ids_files in files.values() {
            for file in ids_files {
                let n = numbers.len() + 1;
                numbers.entry(file.clone()).or_insert(n);
            }
        }
        let mut made: HashSet<String> = HashSet::new();
        let mut label = |id: &str, n: usize| {
            let label = format!("model {n}{}", extension_of(id));
            made.insert(label.to_ascii_lowercase());
            label
        };
        for (name, value, full_only) in entries.iter_mut() {
            if !*full_only {
                each_model(name, value, &mut |id, hashes| {
                    if let Some(n) = file_of(id, hashes).and_then(|f| numbers.get(&f)) {
                        *id = sentinels.wrap(kind::MODEL, &label(id, *n));
                    }
                });
            }
        }
        for (id, ids_files) in files {
            if hub_names.contains(&id) {
                continue;
            }
            if let Some(n) = ids_files.iter().next().and_then(|f| numbers.get(f)) {
                let label = label(&id, *n);
                self.model_words.insert(id.clone());
                self.words.entry(id).or_insert(label);
            }
        }
        self.models = numbers.len();
        self.model_labels.extend(made);
        self.hub_names.extend(hub_names);
    }

    /// `text` as the shareable form holds it, and how many values were replaced: first each
    /// name and id of [`Numbering::words`] swapped for its label wherever it stands
    /// ([`Numbering::swap`]), then, in the text between the labels, each model file name the
    /// bundle doesn't know numbered ([`Numbering::unknown_models`]). So a known name is swapped
    /// whole before the backstop could cut it, and the backstop never reads a label.
    #[cfg(test)]
    fn text(&self, text: &str) -> (String, u32) {
        let (out, n) = self.numbered(text, None);
        let (marked, marks) = self.marked(text, Vec::new());
        assert_eq!(marked, out, "the marked swaps of {text:?}");
        assert_eq!(marks.len(), n as usize, "{text:?}: {marks:?}");
        (out, n)
    }

    /// The marked pass of [`Numbering::text`] (PDF-R17): its text, and `marks` (the
    /// replacements made in `text` before, in its bytes) moved with its swaps, then a
    /// [`Removed`] for each swap, of its label's kind ([`label_kind`]), sorted by where they
    /// start.
    fn marked(&self, text: &str, mut marks: Vec<Removed>) -> (String, Vec<Removed>) {
        let mut swaps = Swaps::default();
        let (out, _) = self.numbered(text, Some(&mut swaps));
        move_marks(&mut marks, &swaps.edits);
        marks.append(&mut swaps.removed);
        marks.sort_by_key(|m| (m.start, m.len));
        (out, marks)
    }

    /// [`Numbering::text`], its swaps recorded in `swaps` when given.
    fn numbered(&self, text: &str, mut swaps: Option<&mut Swaps>) -> (String, u32) {
        let mut out = String::with_capacity(text.len());
        let mut n = 0u32;
        let mut at = 0;
        for piece in self.swap(text) {
            match piece {
                Piece::Label(label, len) => {
                    if let Some(swaps) = swaps.as_deref_mut() {
                        swaps.push(at, at + len, &out, label);
                    }
                    out.push_str(label);
                    n += 1;
                    at += len;
                }
                Piece::Text(text) => {
                    n += self.unknown_models(text, at, &mut out, swaps.as_deref_mut());
                    at += text.len();
                }
            }
        }
        (out, n)
    }

    /// `text` cut into its own text and the labels of the names of [`Numbering::words`] and
    /// [`Numbering::long`] it holds, each swapped wherever that exact text stands, in any case,
    /// but within a longer run of letters and digits. A word of letters alone right before a
    /// `:` and a character that isn't white space, with no `:` right before it, is a place's
    /// component or a scheme (`file:`, `process:`), not a name. A model file's name is swapped
    /// only where it stands as a whole model name, its words back to where the backstop would
    /// start it its own ([`name_start`]); elsewhere the backstop numbers the whole name. Any
    /// other name inside the model name the backstop takes at the next model extension on its
    /// line (`Sample.safetensors` or `Other Sample Name.safetensors` for a place `Sample`) is
    /// left to the backstop, which numbers that model name whole.
    fn swap<'a>(&'a self, text: &'a str) -> Vec<Piece<'a>> {
        if self.words.is_empty() && self.long.is_empty() {
            return vec![Piece::Text(text)];
        }
        // The words by their first character in lower case, longest first.
        let mut by_first: HashMap<char, Vec<(&str, &str)>> = HashMap::new();
        for (word, label) in &self.words {
            if let Some(first) = word.chars().next() {
                by_first
                    .entry(lower(first))
                    .or_default()
                    .push((word, label));
            }
        }
        for list in by_first.values_mut() {
            list.sort_by_key(|(word, _)| std::cmp::Reverse(word.len()));
        }
        let mut pieces = Vec::new();
        // Where the text not yet cut starts, where the next character is, and the one before.
        let (mut from, mut i) = (0, 0);
        let mut before: Option<char> = None;
        while let Some(c) = text[i..].chars().next() {
            let starts = before.is_none_or(|b| !b.is_alphanumeric());
            let after_colon = before == Some(':');
            let long = || {
                self.long.iter().find_map(|(stem, extension, label)| {
                    let stem_end = i + matched(&text[i..], stem)?;
                    // A stem whose cut only seemed to keep an extension ends as one with none.
                    long_end(text, stem_end, extension)
                        .or_else(|| long_end(text, stem_end, ""))
                        .map(|end| (end, label.as_str()))
                })
            };
            let word = || {
                by_first.get(&lower(c)).and_then(|list| {
                    list.iter().find_map(|(word, label)| {
                        let end = i + matched(&text[i..], word)?;
                        // A model file's name only as a whole model name; any other name
                        // not inside a model name, which the backstop numbers whole.
                        let whole = if self.model_words.contains(*word) {
                            let line = text[..i].rfind('\n').map_or(0, |at| at + 1);
                            name_start(&text[line..], i - line) == i - line
                        } else {
                            !self.in_model_name(text, i)
                        };
                        (whole && ends_name(text, end, word, after_colon)).then_some((end, *label))
                    })
                })
            };
            match starts.then(|| long().or_else(word)).flatten() {
                Some((end, label)) => {
                    if from < i {
                        pieces.push(Piece::Text(&text[from..i]));
                    }
                    pieces.push(Piece::Label(label, end - i));
                    before = text[..end].chars().next_back();
                    (from, i) = (end, end);
                }
                None => {
                    before = Some(c);
                    i += c.len_utf8();
                }
            }
        }
        if from < text.len() {
            pieces.push(Piece::Text(&text[from..]));
        }
        pieces
    }

    /// The backstop for model names: pushes `text` to `out` with each name
    /// that ends in a model extension ([`MODEL_EXTENSIONS`], not inside a longer run of letters
    /// and digits) numbered `model <n>.<extension>`, after the model files' numbers, one
    /// number per name in the bundle, unless the whole name is a hub file's name or a model
    /// label (kept) or a known model file's name (its label). A name reaches back as
    /// [`name_start`] says, and at least to the start of a known model file's name it ends
    /// in, whatever marks that holds; one with no letter or digit before its extension
    /// (`*.safetensors`) is no name. It errs toward hiding: words before a name with no mark
    /// or lead-in between go with it. Returns how many it replaced.
    /// `text` stands at byte `offset` of what is numbered; each swap is recorded in `swaps`
    /// when given.
    fn unknown_models(
        &self,
        text: &str,
        offset: usize,
        out: &mut String,
        mut swaps: Option<&mut Swaps>,
    ) -> u32 {
        let mut n = 0u32;
        let mut line_at = offset;
        for line in text.split_inclusive('\n') {
            // Where the text not yet pushed starts.
            let mut from = 0;
            let mut i = 0;
            while let Some(dot) = line[i..].find('.').map(|d| i + d) {
                i = dot + 1;
                let Some(end) = model_extension_end(line, dot) else {
                    continue;
                };
                i = end;
                let mut start = name_start(line, dot);
                if let Some(known) = self.model_word_start(line, end)
                    && known < start
                {
                    start = name_start(line, known);
                }
                if !line[start..dot].chars().any(char::is_alphanumeric) {
                    continue;
                }
                let name = &line[start..end].to_ascii_lowercase();
                let label = if self.hub_names.contains(name) || self.model_labels.contains(name) {
                    continue;
                } else if let Some(label) = self.words.get(name) {
                    label.clone()
                } else {
                    self.unknown_label(&line[start..end])
                };
                out.push_str(&line[from..start]);
                if let Some(swaps) = swaps.as_deref_mut() {
                    swaps.push(line_at + start, line_at + end, out, &label);
                }
                out.push_str(&label);
                n += 1;
                from = end;
            }
            out.push_str(&line[from..]);
            line_at += line.len();
        }
        n
    }

    /// Whether byte `i` of `text` is inside the model name the backstop
    /// ([`Numbering::unknown_models`]) takes at the next model extension on its line.
    fn in_model_name(&self, text: &str, i: usize) -> bool {
        let start = text[..i].rfind('\n').map_or(0, |at| at + 1);
        let line = &text[start..text[i..].find('\n').map_or(text.len(), |at| i + at)];
        let at = i - start;
        let Some((dot, end)) = line[at..]
            .match_indices('.')
            .find_map(|(d, _)| model_extension_end(line, at + d).map(|end| (at + d, end)))
        else {
            return false;
        };
        let mut from = name_start(line, dot);
        if let Some(known) = self.model_word_start(line, end)
            && known < from
        {
            from = name_start(line, known);
        }
        from <= at
    }

    /// Where the longest known model file's name ([`Numbering::model_words`]) that `line`
    /// holds ending at byte `end` starts, in any ASCII case and not inside a longer run of
    /// letters and digits.
    fn model_word_start(&self, line: &str, end: usize) -> Option<usize> {
        let head = line[..end].to_ascii_lowercase();
        self.model_words
            .iter()
            .filter(|word| {
                head.ends_with(word.as_str())
                    && !head[..end - word.len()]
                        .chars()
                        .next_back()
                        .is_some_and(char::is_alphanumeric)
            })
            .map(|word| end - word.len())
            .min()
    }

    /// The label of a model name the bundle doesn't know: `model <n>.<extension>`, its number
    /// after the model files' ([`Numbering::models`]), one per name in any case.
    fn unknown_label(&self, name: &str) -> String {
        let mut unknown = lock(&self.unknown);
        let next = self.models + unknown.len() + 1;
        let n = *unknown.entry(name.to_lowercase()).or_insert(next);
        format!("model {n}{}", extension_of(name))
    }
}

/// A stretch of text as [`Numbering::swap`] cuts it: the text's own, or a label it put in for
/// that many bytes.
enum Piece<'a> {
    Text(&'a str),
    Label(&'a str, usize),
}

/// The swaps [`Numbering::marked`] made: each an edit of the text, and its [`Removed`] in the
/// text it makes.
#[derive(Default)]
struct Swaps {
    edits: Vec<Edit>,
    removed: Vec<Removed>,
}

impl Swaps {
    /// Bytes `start..end` became `label`, which goes at the end of `out`.
    fn push(&mut self, start: usize, end: usize, out: &str, label: &str) {
        self.edits.push((start, end, label.len()));
        self.removed.push(Removed {
            kind: label_kind(label),
            start: out.len(),
            len: label.len(),
        });
    }
}

/// The kind of a numbered name by its label ([`Numbering`]): `custom node <n>`,
/// `model <n>[.ext]`, `inbox file <n>[.ext]`, `file <n>[.ext]` or `finding <n>`; or by a name
/// field's ([`NameFields`]).
fn label_kind(label: &str) -> &'static str {
    [
        ("custom node ", kind::CUSTOM_NODE),
        ("model ", kind::MODEL),
        ("inbox file ", kind::INBOX_FILE),
        ("file ", kind::FILE),
        ("finding ", kind::FINDING),
        ("project ", kind::PROJECT),
        ("asset ", kind::ASSET),
        ("collection ", kind::COLLECTION),
    ]
    .into_iter()
    .find_map(|(prefix, kind)| label.starts_with(prefix).then_some(kind))
    .unwrap_or(kind::FILE)
}

/// The ComfyUI phrases a model name follows in its log lines, in lower case:
/// the backstop never reaches back past one that opens a line or a
/// message ([`lead_in_end`]).
const MODEL_LEAD_INS: &[&str] = &[
    "requested to load",
    "loading",
    "loaded",
    "unloading",
    "unloaded",
];

/// The end of the model extension ([`MODEL_EXTENSIONS`]) after the `.` at byte `dot` of
/// `line`, when one is there and no letter or digit follows it.
fn model_extension_end(line: &str, dot: usize) -> Option<usize> {
    let rest = &line[dot + 1..];
    let ext = MODEL_EXTENSIONS.iter().find(|e| {
        rest.get(..e.len())
            .is_some_and(|r| r.eq_ignore_ascii_case(e))
            && !rest[e.len()..]
                .chars()
                .next()
                .is_some_and(char::is_alphanumeric)
    })?;
    Some(dot + 1 + ext.len())
}

/// Where the model name that ends at byte `dot` of `line` (its extension's dot) starts
/// ([`Numbering::unknown_models`]). It reaches back to the nearest of:
/// - a closing bracket whose opening bracket is before the model name before it, with a letter
///   or digit after it (`(A.pt), B`; the words before it are prose), an opening bracket that
///   no closing bracket of its kind after it closes (unless the stretch holds a closing
///   bracket that no opening bracket opens), a `"`, a backtick, a `=`, a `: `, or a `'` with
///   no letter or digit right before it (an apostrophe is in a name: `O'Brien`);
///   within a bracketed part (`(SDXL)`, `[v2]`, `(1)`) none of these ends it, and a closing
///   bracket that no opening bracket opens is part of the name (`Name v2)`);
/// - the end of a ComfyUI lead-in ([`lead_in_end`]);
/// - the end of the model name before it on the line;
/// - the line's start;
///
/// and leaves out the white space, `,` and `;` after that.
fn name_start(line: &str, dot: usize) -> usize {
    let head = &line[..dot];
    // The end of the model name before it.
    let from = head
        .match_indices('.')
        .filter_map(|(at, _)| model_extension_end(line, at).filter(|end| *end <= dot))
        .next_back()
        .unwrap_or(0);
    // The line's brackets up to the name, paired from the left, each closing bracket with the
    // nearest open one of its kind. Of the closing brackets after `from`: those whose opening
    // bracket is before `from` (they close around the name before), and whether one has none.
    let (mut open, mut paired) = (Vec::<(usize, char)>::new(), HashSet::new());
    let (mut outer, mut stray) = (HashSet::new(), false);
    for (at, c) in head.char_indices() {
        let opener = match c {
            '(' | '[' | '{' | '<' => {
                open.push((at, c));
                continue;
            }
            ')' => '(',
            ']' => '[',
            '}' => '{',
            '>' => '<',
            _ => continue,
        };
        if open.last().is_some_and(|(_, o)| *o == opener) {
            let (o, _) = open.pop().expect("an open bracket");
            if o >= from {
                paired.insert(o);
                paired.insert(at);
            } else if at >= from {
                outer.insert(at);
            }
        } else if at >= from {
            stray = true;
        }
    }
    let head = &line[from..dot];
    let mut depth = 0usize;
    let mut mark = None;
    let mut chars = head.char_indices().rev().peekable();
    while let Some((at, c)) = chars.next() {
        let free = depth == 0;
        match c {
            ')' | ']' | '}' | '>' if paired.contains(&(from + at)) => depth += 1,
            '(' | '[' | '{' | '<' if paired.contains(&(from + at)) => depth -= 1,
            // Right before the extension it closes around the name itself (`(A.pt, B).pt`).
            ')' | ']' | '}' | '>'
                if outer.contains(&(from + at))
                    && head[at + 1..].chars().any(char::is_alphanumeric) =>
            {
                mark = Some(at + 1);
                break;
            }
            '(' | '[' | '{' | '<' if !stray => {
                mark = Some(at + 1);
                break;
            }
            '"' | '`' | '=' if free => {
                mark = Some(at + 1);
                break;
            }
            '\'' if free && !chars.peek().is_some_and(|(_, b)| b.is_alphanumeric()) => {
                mark = Some(at + 1);
                break;
            }
            ':' if free && head[at + 1..].starts_with(' ') => {
                mark = Some(at + 2);
                break;
            }
            _ => {}
        }
    }
    let start = (from + mark.unwrap_or(0)).max(lead_in_end(line, dot));
    let rest = &line[start..dot];
    start + (rest.len() - rest.trim_start_matches([' ', '\t', ',', ';']).len())
}

/// The end of the ComfyUI lead-in ([`MODEL_LEAD_INS`]) before byte `dot` of `line`, with
/// white space after it, at the start of the line or of a quoted string (a JSON message),
/// after white space alone or after a log prefix that ends in `] ` or `: `;
/// 0 with none. A lead-in phrase anywhere else is the text's own, a
/// name's words among it.
fn lead_in_end(line: &str, dot: usize) -> usize {
    let lower = line[..dot].to_ascii_lowercase();
    MODEL_LEAD_INS
        .iter()
        .filter_map(|phrase| {
            lower
                .match_indices(phrase)
                .filter(|(at, _)| {
                    let before = &lower[..*at];
                    let trimmed = before.trim_end();
                    let opens = trimmed.is_empty()
                        || trimmed.ends_with('"')
                        || (trimmed.len() < before.len() && trimmed.ends_with([']', ':']));
                    opens && lower[at + phrase.len()..].starts_with(char::is_whitespace)
                })
                .map(|(at, _)| at + phrase.len())
                .last()
        })
        .max()
        .unwrap_or(0)
}

/// The end of a long name ([`Numbering::long`]) whose stem's kept start ends at `stem_end` of
/// `text`: the end of the first `extension` (with its dot, in any case) after it that ends a
/// name, within one name (no line break, tab, `"`, `\` or `/` before it, and at most
/// [`MAX_LONG_NAME_BYTES`] on). With no extension (its place kept none), the rest of the name:
/// up to the first of those, a `:` (no Windows name holds one) or the text's end, whatever
/// its place's cut left out. [`Numbering::swap`] falls back to that end when a stem's cut only
/// seemed to keep an extension (a dot in its first characters).
fn long_end(text: &str, stem_end: usize, extension: &str) -> Option<usize> {
    let rest = &text[stem_end..];
    if extension.is_empty() {
        // A Windows file name holds no `:`.
        let end = rest.find(['\n', '\r', '\t', '"', '\\', '/', ':']);
        return Some(stem_end + end.unwrap_or(rest.len()));
    }
    for (at, c) in rest.char_indices() {
        if at > MAX_LONG_NAME_BYTES || matches!(c, '\n' | '\r' | '\t' | '"' | '\\' | '/') {
            return None;
        }
        if let Some(n) = matched(&rest[at..], extension)
            && ends_name(text, stem_end + at + n, extension, false)
        {
            return Some(stem_end + at + n);
        }
    }
    None
}

/// How far past its kept start a long name's extension is looked for, in bytes.
const MAX_LONG_NAME_BYTES: usize = 4096;

/// `c` in lower case (its first character when that is more than one).
fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// How many bytes at the start of `text` are `word` in any case, character by character.
fn matched(text: &str, word: &str) -> Option<usize> {
    let mut chars = text.char_indices();
    for w in word.chars() {
        let (_, c) = chars.next()?;
        if !c.to_lowercase().eq(w.to_lowercase()) {
            return None;
        }
    }
    Some(chars.next().map_or(text.len(), |(at, _)| at))
}

/// Whether a match of `word` that ends at `end` of `text` ends a name: the text's end, or a
/// character that isn't a letter or digit. A word of letters alone right before a `:` and a
/// character that isn't white space is a place's component or a scheme (`file:`,
/// `process:`), not a name, unless a `:` comes right before it (`after_colon`: the subject of
/// `qml:<file>:<line>`).
fn ends_name(text: &str, end: usize, word: &str, after_colon: bool) -> bool {
    let mut after = text[end..].chars();
    match after.next() {
        None => true,
        Some(':') => {
            after_colon
                || !word.bytes().all(|b| b.is_ascii_alphabetic())
                || after.next().is_none_or(char::is_whitespace)
        }
        Some(next) => !next.is_alphanumeric(),
    }
}

/// `.<extension>` of a file name `name` when the extension is one a numbered file keeps
/// ([`Numbering`]); empty otherwise.
fn kept_extension(name: &str) -> String {
    let kept = |e: &str| {
        lil_platform::path_text::KEPT_EXTENSIONS
            .iter()
            .chain(MEDIA_EXTENSIONS)
            .any(|k| k.eq_ignore_ascii_case(e))
    };
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && kept(extension) => format!(".{extension}"),
        _ => String::new(),
    }
}

/// `.<extension>` of a model file's name, whatever it is; empty for none.
fn extension_of(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((stem, extension))
            if !stem.is_empty()
                && !extension.is_empty()
                && extension.chars().all(|c| c.is_ascii_alphanumeric()) =>
        {
            format!(".{extension}")
        }
        _ => String::new(),
    }
}

/// The dotted path of a model file's field in "what changed" (`models.<id>`), before its name.
const MODEL_FIELD: &str = "models.";

/// `f` on each model file's name in the entry `entry` with the SHA-256s it names (bare
/// lowercase hex): `finding.json`'s records' `models` and its "what changed" `models.<id>`
/// fields ([`Numbering::number_models`]).
fn each_model(entry: &str, value: &mut Value, f: &mut dyn FnMut(&mut String, &[String])) {
    fn bare(hash: &str) -> String {
        let hash = hash.trim().to_ascii_lowercase();
        hash.strip_prefix("sha256:").unwrap_or(&hash).to_string()
    }
    fn in_changes(changes: Option<&mut Value>, f: &mut dyn FnMut(&mut String, &[String])) {
        let fields = changes
            .and_then(|c| c.get_mut("fields"))
            .and_then(Value::as_array_mut);
        for field in fields.into_iter().flatten() {
            let hashes: Vec<String> = ["was", "now"]
                .iter()
                .filter_map(|k| field.get(*k).and_then(Value::as_str))
                .flat_map(|v| v.split(','))
                .map(bare)
                .filter(|h| !h.is_empty())
                .collect();
            if let Some(Value::String(path)) = field.get_mut("field")
                && let Some(name) = path.strip_prefix(MODEL_FIELD)
            {
                let mut name = name.to_string();
                f(&mut name, &hashes);
                *path = format!("{MODEL_FIELD}{name}");
            }
        }
    }
    if entry != "finding.json" {
        return;
    }
    in_changes(value.get_mut("what_changed"), f);
    let occurrences = value.get_mut("occurrences").and_then(Value::as_array_mut);
    for occurrence in occurrences.into_iter().flatten() {
        let models = occurrence
            .get_mut("record")
            .and_then(|r| r.get_mut("models"))
            .and_then(Value::as_array_mut);
        for model in models.into_iter().flatten() {
            let hashes: Vec<String> = model
                .get("sha256")
                .and_then(Value::as_str)
                .map(bare)
                .filter(|h| !h.is_empty())
                .into_iter()
                .collect();
            if let Some(Value::String(id)) = model.get_mut("id") {
                f(id, &hashes);
            }
        }
        in_changes(occurrence.get_mut("what_changed"), f);
    }
}

/// What the shareable form shows in place of what a crash said.
const CRASH_LEFT_OUT: &str = "<crash message left out>";

/// Where the crashes of a `core.bug` finding in `finding.json` happened, each made the location
/// a bundle keeps ([`shared_location`]) in the entry; any other goes through the path rule.
fn crash_locations(entries: &mut [(&'static str, Value, bool)]) -> HashSet<String> {
    let mut kept = HashSet::new();
    for (_, value, _) in entries
        .iter_mut()
        .filter(|(name, ..)| *name == "finding.json")
    {
        if value["finding"]["code"] != codes::CORE_BUG.code {
            continue;
        }
        for occurrence in value["occurrences"].as_array_mut().into_iter().flatten() {
            if let Some(Value::String(at)) = occurrence.pointer_mut("/data/location")
                && let Some(shared) = shared_location(at)
            {
                at.clone_from(&shared);
                kept.insert(shared);
            }
        }
    }
    kept
}

/// The log line `line`, when a panic hook wrote it, with its location as a bundle keeps it,
/// and that location; `None` for any other line and any other location.
fn crash_line(line: &str) -> Option<(String, String)> {
    if !line.contains(r#""location":"#) {
        return None;
    }
    let read: Value = serde_json::from_str(line).ok()?;
    let fields = &read["fields"];
    if fields["message"] != "panic" {
        return None;
    }
    let written = fields["location"].as_str()?;
    let shared = shared_location(written)?;
    let key = |at: &str| format!(r#""location":{}"#, Value::from(at));
    Some((line.replacen(&key(written), &key(&shared), 1), shared))
}

/// Where the message of a crash starts in the log line `line`, when the line isn't whole JSON
/// (a write that was cut) and holds one.
fn cut_crash_message(line: &str) -> Option<usize> {
    const BEFORE: [&str; 2] = [r#""panic":""#, "panicked with message "];
    let starts = BEFORE.map(|words| line.find(words).map(|i| i + words.len()));
    let start = starts.into_iter().flatten().min()?;
    let whole = serde_json::from_str::<serde::de::IgnoredAny>(line).is_ok();
    (!whole).then_some(start)
}

/// `text` (JSON, or a log's lines), its replacements `marks`, without what a crash said, which
/// is free text and can quote a prompt or a title: the whole value of a `panic` key (a finding's
/// data, a log line's field), and in any string what a task's end quotes of its panic
/// (`panicked with message "…"`, Tokio's words): there the rest of the string goes, as the path
/// rule may have taken the closing quote. Each is [`CRASH_LEFT_OUT`], marked; a replacement
/// inside it goes with it. In a `log`, a line that isn't whole JSON (a write that was cut)
/// loses everything from where the message starts: its quotes don't say where that ends.
fn without_crash_messages(text: &str, mut marks: Vec<Removed>, log: bool) -> Marked {
    /// Tokio's words before the message, as a JSON string holds them.
    const QUOTED: &str = r#"panicked with message \""#;
    let mut spans: Vec<(usize, usize)> = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\r', '\n']);
        if let Some(start) = log.then(|| cut_crash_message(body)).flatten() {
            spans.push((at + start, at + body.len()));
            at += line.len();
            continue;
        }
        let (mut from, mut is_panic) = (0, None);
        while let Some(open) = line[from..].find('"').map(|i| from + i) {
            let Some(end) = string_end(line, open) else {
                break;
            };
            from = end;
            let (start, close) = (open + 1, end - 1);
            let after = line[end..].trim_start();
            if let Some(rest) = after.strip_prefix(':') {
                is_panic =
                    (&line[start..close] == "panic").then(|| line.len() - rest.trim_start().len());
            } else if is_panic.take() == Some(open) {
                spans.push((at + start, at + close));
            } else if let Some(i) = line[start..close].find(QUOTED) {
                spans.push((at + start + i + QUOTED.len() - 2, at + close));
            }
        }
        at += line.len();
    }
    // Both are in the text's order.
    let mut next = spans.iter().peekable();
    marks.retain(|m| {
        while next.next_if(|(_, end)| *end <= m.start).is_some() {}
        next.peek().is_none_or(|(start, _)| m.start < *start)
    });
    let mut out = String::with_capacity(text.len());
    let mut edits: Vec<Edit> = Vec::new();
    let mut placed: Vec<Removed> = Vec::new();
    let mut copied = 0;
    for (start, end) in spans {
        out.push_str(&text[copied..start]);
        placed.push(Removed {
            kind: kind::CRASH_MESSAGE,
            start: out.len(),
            len: CRASH_LEFT_OUT.len(),
        });
        out.push_str(CRASH_LEFT_OUT);
        edits.push((start, end, CRASH_LEFT_OUT.len()));
        copied = end;
    }
    out.push_str(&text[copied..]);
    move_marks(&mut marks, &edits);
    marks.append(&mut placed);
    marks.sort_by_key(|m| (m.start, m.len));
    Marked { text: out, marks }
}

/// `text` redacted line by line, and then each line's paths left out ([`without_paths`]; a
/// JSON line's strings each on its own, but for where a crash happened, [`crash_line`]), each
/// value replaced marked.
fn redact_lines(redactor: &Compiled, text: &str) -> Marked {
    let mut out = Marked {
        text: String::with_capacity(text.len()),
        marks: Vec::new(),
    };
    for line in text.split_inclusive('\n') {
        let (body, end) = match line.strip_suffix('\n') {
            Some(body) => (body, "\n"),
            None => (line, ""),
        };
        let crash = crash_line(body);
        let body = crash.as_ref().map_or(body, |(line, _)| line);
        let keep = crash.iter().map(|(_, at)| at.clone()).collect();
        let (redacted, marks) = redactor.marked(body, Vec::new());
        let json = serde_json::from_str::<serde::de::IgnoredAny>(&redacted).is_ok();
        // A cut crash message goes through the path rule apart from what is before it, or a path
        // in it could take the words that tell where it starts ([`without_crash_messages`]).
        let split = cut_crash_message(&redacted).unwrap_or(0);
        let (before, after): (Vec<_>, Vec<_>) = marks.into_iter().partition(|m| m.start < split);
        let after = after.into_iter().map(|m| Removed {
            start: m.start - split,
            ..m
        });
        for (part, marks) in [
            (&redacted[..split], before),
            (&redacted[split..], after.collect()),
        ] {
            let cut = without_paths(part, json, &keep, marks);
            let at = out.text.len();
            out.marks.extend(cut.marks.into_iter().map(|m| Removed {
                start: at + m.start,
                ..m
            }));
            out.text.push_str(&cut.text);
        }
        out.text.push_str(end);
    }
    out
}

/// `text` (redacted, its replacements `marks`) with each path left out by the path rule the
/// core and the apps share ([`lil_platform::path_text::without_paths_marked`]; the profile
/// folder is already its placeholder), `marks` moved with it and each path that went marked.
/// In a JSON text (`json`), each string's value goes through the rule on its own and is
/// written back as a JSON string, so the JSON stays whole, but for a string that is one of
/// `keep` (a finding's file place, `file:<name>`, which holds a file's name alone:
/// [`Numbering`]); any other text goes through it line by line.
fn without_paths(
    text: &str,
    json: bool,
    keep: &HashSet<String>,
    mut marks: Vec<Removed>,
) -> Marked {
    use lil_platform::path_text::without_paths_marked as cut;
    let mut out = String::with_capacity(text.len());
    let mut edits: Vec<Edit> = Vec::new();
    let mut placed: Vec<Removed> = Vec::new();
    // A value's cuts as edits of `text` and marks of `out`: `map_in` takes a byte of the
    // value to `text`, `map_out` one of the cut value to `out` after `out_at`.
    fn record(
        (edits, placed): (&mut Vec<Edit>, &mut Vec<Removed>),
        cuts: &lil_platform::path_text::Cuts,
        out_at: usize,
        map_in: &dyn Fn(usize) -> usize,
        map_out: &dyn Fn(usize) -> usize,
    ) {
        let mut shift = 0isize;
        for &(start, end, len) in &cuts.edits {
            let from = start.saturating_add_signed(shift);
            edits.push((
                map_in(start),
                map_in(end),
                map_out(from + len) - map_out(from),
            ));
            shift += len as isize - (end - start) as isize;
        }
        for r in &cuts.placed {
            placed.push(Removed {
                kind: kind::PATH,
                start: out_at + map_out(r.start),
                len: map_out(r.end) - map_out(r.start),
            });
        }
    }
    if json {
        // Where byte `p` of `s` is in `s` written as a JSON string, after its opening quote.
        let escaped = |s: &str, p: usize| serde_json::to_string(&s[..p]).map_or(p, |t| t.len() - 1);
        let mut rest = text;
        while let Some(open) = rest.find('"') {
            out.push_str(&rest[..open]);
            // The string's end: the next `"` no `\` escapes.
            let body = &rest[open + 1..];
            let mut escaped_now = false;
            let close = body.char_indices().find_map(|(k, c)| {
                let end = c == '"' && !escaped_now;
                escaped_now = c == '\\' && !escaped_now;
                end.then_some(k)
            });
            let Some(close) = close else {
                out.push_str(&rest[open..]);
                rest = "";
                break;
            };
            let token = &rest[open..open + close + 2];
            let token_at = text.len() - rest.len() + open;
            match serde_json::from_str::<String>(token) {
                Ok(value) if !keep.contains(&value) => {
                    let (cut_value, cuts) = cut(&value);
                    if cut_value == value {
                        out.push_str(token);
                    } else {
                        let written = serde_json::to_string(&cut_value).unwrap_or_default();
                        let out_at = out.len();
                        if serde_json::to_string(&value).ok().as_deref() == Some(token) {
                            record(
                                (&mut edits, &mut placed),
                                &cuts,
                                out_at,
                                &|p| token_at + escaped(&value, p),
                                &|p| escaped(&cut_value, p),
                            );
                        } else {
                            // Written otherwise than serde writes it: the string is one edit.
                            edits.push((token_at, token_at + token.len(), written.len()));
                            record(
                                (&mut edits, &mut placed),
                                &lil_platform::path_text::Cuts {
                                    edits: Vec::new(),
                                    placed: cuts.placed.clone(),
                                },
                                out_at,
                                &|p| p,
                                &|p| escaped(&cut_value, p),
                            );
                        }
                        out.push_str(&written);
                    }
                }
                _ => out.push_str(token),
            }
            rest = &rest[open + close + 2..];
        }
        out.push_str(rest);
    } else {
        let mut at = 0;
        for line in text.split_inclusive('\n') {
            let body = line.strip_suffix('\n').unwrap_or(line);
            let (cut_line, cuts) = cut(body);
            let out_at = out.len();
            record(
                (&mut edits, &mut placed),
                &cuts,
                out_at,
                &|p| at + p,
                &|p| p,
            );
            out.push_str(&cut_line);
            out.push_str(&line[body.len()..]);
            at += line.len();
        }
    }
    move_marks(&mut marks, &edits);
    marks.append(&mut placed);
    marks.sort_by_key(|m| (m.start, m.len));
    Marked { text: out, marks }
}

/// The process and date of a log's file name `<process>.<YYYY-MM-DD>.log`, when it is one.
pub(super) fn log_name(name: &str) -> Option<(&str, &str)> {
    let (process, date) = name.strip_suffix(".log")?.rsplit_once('.')?;
    let valid = !process.is_empty()
        && process
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && is_date(date);
    valid.then_some((process, date))
}

/// Every log file of `dir` with its process and date.
pub(super) fn log_files(dir: &Path) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_file()) {
            continue;
        }
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if let Some((process, date)) = log_name(&name) {
            found.push((process.to_string(), date.to_string()));
        }
    }
    found
}

/// `logs` as paths in `dir`, the core's own first, then by name and date.
fn in_order(dir: &Path, logs: impl IntoIterator<Item = (String, String)>) -> Vec<PathBuf> {
    let mut logs: Vec<(bool, String, String)> = logs
        .into_iter()
        .map(|(process, date)| (process != "lil-core", process, date))
        .collect();
    logs.sort();
    logs.into_iter()
        .map(|(_, process, date)| dir.join(format!("{process}.{date}.log")))
        .collect()
}

/// The newest `<process>.<YYYY-MM-DD>.log` of each process in `dir`.
fn newest_logs(dir: &Path) -> Vec<PathBuf> {
    let mut newest: BTreeMap<String, String> = BTreeMap::new();
    for (process, date) in log_files(dir) {
        if newest.get(&process).is_none_or(|d| *d < date) {
            newest.insert(process, date);
        }
    }
    in_order(dir, newest)
}

/// Every log file of `dir` whose (UTC) day holds part of the time within [`INCIDENT_MARGIN`]
/// of one of `times` (Unix ms).
pub(super) fn incident_logs(dir: &Path, times: &[i64]) -> Vec<PathBuf> {
    let margin = i64::try_from(INCIDENT_MARGIN.as_millis()).unwrap_or(i64::MAX);
    // The margin is shorter than a day: each time's window covers its two ends' days.
    let days: BTreeSet<String> = times
        .iter()
        .flat_map(|t| [t.saturating_sub(margin), t.saturating_add(margin)])
        .map(|ms| lil_schema::time::date(ms.div_euclid(1000)))
        .collect();
    in_order(
        dir,
        log_files(dir)
            .into_iter()
            .filter(|(_, date)| days.contains(date)),
    )
}

/// The time (Unix ms) of a log line, from its `timestamp` (`tracing`'s JSON lines start with
/// it); `None` for a line without one.
fn line_time(line: &[u8]) -> Option<i64> {
    const KEY: &[u8] = b"\"timestamp\":\"";
    let head = &line[..line.len().min(128)];
    let at = head.windows(KEY.len()).position(|w| w == KEY)? + KEY.len();
    let rest = &head[at..];
    let end = rest.iter().position(|b| *b == b'"')?;
    parse_ts(std::str::from_utf8(&rest[..end]).ok()?)
}

/// The lines of the log at `path` within [`INCIDENT_MARGIN`] of one of `times` (Unix ms,
/// ascending), a line without a time going with the line before it; the newest `max` bytes of
/// them, from a line start.
pub(super) fn read_near(path: &Path, times: &[i64], max: u64) -> std::io::Result<Vec<u8>> {
    let margin = i64::try_from(INCIDENT_MARGIN.as_millis()).unwrap_or(i64::MAX);
    let near = |at: i64| {
        let i = times.partition_point(|t| *t < at.saturating_sub(margin));
        times
            .get(i)
            .is_some_and(|t| *t <= at.saturating_add(margin))
    };
    let mut reader = std::io::BufReader::new(std::fs::File::open(path)?);
    let mut kept = Vec::new();
    let mut line = Vec::new();
    let mut keep = false;
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if let Some(at) = line_time(&line) {
            keep = near(at);
        }
        if keep {
            kept.extend_from_slice(&line);
        }
    }
    let max = usize::try_from(max).unwrap_or(usize::MAX);
    if kept.len() > max {
        let cut = kept.len() - max;
        let start = if kept[cut - 1] == b'\n' {
            cut
        } else {
            kept[cut..]
                .iter()
                .position(|b| *b == b'\n')
                .map_or(kept.len(), |i| cut + i + 1)
        };
        kept.drain(..start);
    }
    Ok(kept)
}

/// `YYYY-MM-DD` with digits.
fn is_date(s: &str) -> bool {
    s.len() == 10
        && s.bytes().enumerate().all(|(i, b)| {
            if i == 4 || i == 7 {
                b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
}

/// The zip entries' time: `unix_secs` in UTC (the zip format has no zone), or the format's
/// earliest time if it can't hold it.
fn zip_time(unix_secs: i64) -> zip::DateTime {
    let rfc = lil_schema::time::rfc3339(unix_secs);
    let num = |range: std::ops::Range<usize>| rfc[range].parse::<u16>().unwrap_or(0);
    zip::DateTime::from_date_and_time(
        num(0..4),
        num(5..7) as u8,
        num(8..10) as u8,
        num(11..13) as u8,
        num(14..16) as u8,
        num(17..19) as u8,
    )
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbering(words: &[(&str, &str)]) -> Numbering {
        Numbering {
            words: words
                .iter()
                .map(|(w, l)| (w.to_ascii_lowercase(), (*l).to_string()))
                .collect(),
            ..Numbering::default()
        }
    }

    /// A numbered name is swapped wherever its exact text stands, in any
    /// case, a place and a sentence's end among them, but within a longer run of
    /// letters and digits; a label that holds another word isn't swapped again.
    #[test] // spec: QA-084
    fn a_numbered_name_is_swapped_wherever_it_stands() {
        let n = numbering(&[
            ("Sample Name.png", "inbox file 1.png"),
            ("2026-12-20_Sample Name_00001_.png", "inbox file 2.png"),
            ("file", "file 2"),
            ("F-0a1b2c", "finding 1"),
            ("Sämple Ä.png", "file 1.png"),
            ("İtem.png", "file 3.png"),
            ("GROSSE.png", "file 4.png"),
        ]);
        let cases = [
            ("file:Sample Name.png", "file:inbox file 1.png"),
            ("\"file:sample name.PNG\"", "\"file:inbox file 1.png\""),
            (
                "gave up on Sample Name.png.",
                "gave up on inbox file 1.png.",
            ),
            (
                "gave up on Sample Name.png: why",
                "gave up on inbox file 1.png: why",
            ),
            (
                "output 2026-12-20_Sample Name_00001_.png: locked",
                "output inbox file 2.png: locked",
            ),
            ("Sample Name.png.bak", "inbox file 1.png.bak"),
            ("my-Sample Name.png", "my-inbox file 1.png"),
            ("xSample Name.png", "xSample Name.png"),
            ("took SÄMPLE ä.PNG", "took file 1.png"),
            ("Sample Name.pngs", "Sample Name.pngs"),
            ("caused by F-0a1b2c", "caused by finding 1"),
            ("files", "files"),
            ("Ünïcode file", "Ünïcode file 2"),
            ("process:file", "process:file 2"),
            ("file: denied", "file 2: denied"),
            ("Sample Name.png:3", "inbox file 1.png:3"),
            // Not the exact text: another name, which stays.
            ("took Sample  Name.png", "took Sample  Name.png"),
            ("took Sample%20Name.png", "took Sample%20Name.png"),
            ("took Sample_Name.png", "took Sample_Name.png"),
            ("took Sample Name (1).png", "took Sample Name (1).png"),
            ("took Sample Name.jpg", "took Sample Name.jpg"),
            // Case folds one character to one: `İ` and `ß` have no such fold to `i` and `SS`.
            ("took item.png", "took item.png"),
            ("took große.png", "took große.png"),
        ];
        for (text, want) in cases {
            assert_eq!(n.text(text).0, want, "{text}");
        }
        assert_eq!(n.text("file and Sample Name.png").1, 2);
        assert_eq!(numbering(&[]).text("file").0, "file");
        // A letters-only file is the subject of `qml:<file>:<line>`, after its
        // `:`, and is swapped there too.
        let q = numbering(&[("Sample", "file 1")]);
        assert_eq!(q.text("qml:Sample:5").0, "qml:file 1:5");
        assert_eq!(q.text("Sample: a warning").0, "file 1: a warning");
        assert_eq!(q.text("Sample:x").0, "Sample:x");
    }

    /// A name its place cut is swapped whole, its kept start then anything
    /// within one name up to its extension, in any case; not across a line, tab, quote or
    /// separator; with no such extension after it, to the end of the name as one with none.
    #[test] // spec: QA-084
    fn a_long_name_is_swapped_whole() {
        let mut n = numbering(&[]);
        n.long.push((
            "sample name".into(),
            ".png".into(),
            "inbox file 1.png".into(),
        ));
        let cases = [
            (
                "took Sample Name and the rest of it.png now",
                "took inbox file 1.png now",
            ),
            (
                "\"file\":\"SAMPLE NAME more.PNG\"",
                "\"file\":\"inbox file 1.png\"",
            ),
            ("Sample Name.png", "inbox file 1.png"),
            // No extension after it: the name ends as one with none.
            ("Sample Name\tmore.png", "inbox file 1.png\tmore.png"),
            ("Sample Name more.pngs", "inbox file 1.png"),
            ("Sample Name more: locked", "inbox file 1.png: locked"),
        ];
        for (text, want) in cases {
            assert_eq!(n.text(text).0, want, "{text}");
        }
        // One its place kept no extension for: its kept start, then the rest of the name.
        let mut n = numbering(&[]);
        n.long
            .push(("sample name".into(), String::new(), "file 1".into()));
        let cases = [
            ("took Sample Name and more.tar-gz", "took file 1"),
            ("\"file\":\"sample name x\",", "\"file\":\"file 1\","),
            ("Sample Name x\nnext", "file 1\nnext"),
            ("Sample Name x/y", "file 1/y"),
            // A Windows name holds no `:`.
            (
                "Could not write Sample Name x: it is locked",
                "Could not write file 1: it is locked",
            ),
        ];
        for (text, want) in cases {
            assert_eq!(n.text(text).0, want, "{text}");
        }
    }

    /// A numbering that knows `models` as model files, numbered from 1 in that order, and
    /// `hub` as hub files' names.
    fn with_models(models: &[&str], hub: &[&str]) -> Numbering {
        let mut n = Numbering::default();
        for (i, name) in models.iter().enumerate() {
            let key = name.to_ascii_lowercase();
            let label = format!("model {}{}", i + 1, extension_of(name));
            n.model_labels.insert(label.to_ascii_lowercase());
            n.model_words.insert(key.clone());
            n.words.insert(key, label);
        }
        n.models = models.len();
        n.hub_names
            .extend(hub.iter().map(|h| h.to_ascii_lowercase()));
        n
    }

    /// A known model name is swapped whole, marks inside it
    /// and all; a model name the bundle doesn't know is numbered after the known ones,
    /// back to the nearest mark, lead-in or line start, a bracketed part or a space before its
    /// extension and all; only a whole hub name or label stays, not a longer name that
    /// ends in one or in a known name.
    #[test] // spec: QA-084
    fn an_unknown_model_name_is_numbered_back_to_a_mark() {
        let fresh = || {
            with_models(
                &[
                    "Sample O'Name.safetensors",
                    "Sample Name (SDXL).safetensors",
                    "Name=v2.safetensors",
                    "Sample Person [Pony].safetensors",
                    "Sample Wedding.safetensors",
                    "base.safetensors",
                ],
                &["lora.safetensors"],
            )
        };
        let cases = [
            // Known names with a mark inside.
            (
                "Requested to load Sample O'Name.safetensors",
                "Requested to load model 1.safetensors",
            ),
            (
                "loading Sample Name (SDXL).safetensors, Name=v2.safetensors",
                "loading model 2.safetensors, model 3.safetensors",
            ),
            (
                "ckpt_name: 'Sample Other.safetensors' not in [\"Sample O'Name.safetensors\", \
                 'Sample Person [Pony].safetensors', 'Sample Wedding.safetensors', \
                 'lora.safetensors']",
                "ckpt_name: 'model 7.safetensors' not in [\"model 1.safetensors\", \
                 'model 4.safetensors', 'model 5.safetensors', 'lora.safetensors']",
            ),
            // A longer name ending in a hub, known or label name is numbered whole; words
            // before a known name with no mark between go with it.
            (
                "Requested to load Sample Name LoRA.safetensors",
                "Requested to load model 7.safetensors",
            ),
            ("Sample_Name_base.safetensors", "model 7.safetensors"),
            ("got Sample base.safetensors", "model 7.safetensors"),
            ("x Sample Name=v2.safetensors", "model 7.safetensors"),
            ("Sample model 1.safetensors", "model 7.safetensors"),
            (
                "loaded Sample Wedding.safetensors and base.safetensors",
                "loaded model 5.safetensors model 7.safetensors",
            ),
            ("lora.safetensors", "lora.safetensors"),
            (
                "Requested to load LoRA.safetensors",
                "Requested to load LoRA.safetensors",
            ),
            // A bracket or a space right before the extension.
            ("Sample Name (1).safetensors", "model 7.safetensors"),
            ("got: Sample [v2].safetensors", "got: model 7.safetensors"),
            ("Sample Name .safetensors", "model 7.safetensors"),
            // A lead-in stays.
            (
                "Requested to load Sample LoRA.safetensors",
                "Requested to load model 7.safetensors",
            ),
            (
                "{\"message\":\"Loading Sample Name.SFT now\"}",
                "{\"message\":\"Loading model 7.SFT now\"}",
            ),
            ("lora=Sample.pt, x", "lora=model 7.pt, x"),
            (
                "loaded A.safetensors, B.gguf",
                "loaded model 7.safetensors, model 8.gguf",
            ),
            ("files (*.safetensors)", "files (*.safetensors)"),
            (
                "model.safetensorsx and x.binary",
                "model.safetensorsx and x.binary",
            ),
            ("one\ntwo Sample.pth", "one\nmodel 7.pth"),
            // A closing bracket no opening bracket opens is part of the name.
            ("Sample Name v2).safetensors", "model 7.safetensors"),
            ("Sample Name:).safetensors", "model 7.safetensors"),
            ("Sample )(Name.safetensors", "model 7.safetensors"),
            ("Sample Name]v2.safetensors", "model 7.safetensors"),
            (
                "lora_name: 'Sample) Name.safetensors'",
                "lora_name: 'model 7.safetensors'",
            ),
            (
                "Sample Name (1.safetensors",
                "Sample Name (model 7.safetensors",
            ),
            (
                "{\"fields\":{\"message\":\"got Sample Name:).safetensors\"}}",
                "{\"fields\":{\"message\":\"model 7.safetensors\"}}",
            ),
            // A lead-in only where it opens a line or a message.
            ("Sample Name loaded v2.safetensors", "model 7.safetensors"),
            ("Loading Sample.safetensors", "Loading model 7.safetensors"),
            (
                "[12:00:01] Requested to load Sample.safetensors",
                "[12:00:01] Requested to load model 7.safetensors",
            ),
            (
                "lora: loaded Sample.safetensors",
                "lora: loaded model 7.safetensors",
            ),
            // A `: ` ends a name: a Windows file name can't hold a `:`.
            (
                "Sample Name: Other.safetensors",
                "Sample Name: model 7.safetensors",
            ),
            // Brackets of another kind leave the opening one unclosed, and the stray
            // closing one makes it part of the name.
            ("Sample (Name].safetensors", "model 7.safetensors"),
            ("Sample <Name> (x].safetensors", "model 7.safetensors"),
            // A closing bracket around the model name before ends the next one.
            (
                "list: (A.safetensors), (B.safetensors)",
                "list: (model 7.safetensors), (model 8.safetensors)",
            ),
            (
                "x (A.safetensors) is bigger than B.safetensors",
                "x (model 7.safetensors) model 8.safetensors",
            ),
            // A backtick is a mark.
            (
                "`Sample (Name` v2.safetensors",
                "`Sample (Name` model 7.safetensors",
            ),
            // An extension the backstop doesn't read: the name stays.
            ("loading Sample Name.onnx", "loading Sample Name.onnx"),
            ("loading Sample Name.pkl", "loading Sample Name.pkl"),
            // Right before the extension, it closes around the name itself.
            (
                "loras (A.safetensors, Sample Name).safetensors",
                "loras (model 7.safetensors, model 8.safetensors",
            ),
        ];
        for (text, want) in cases {
            assert_eq!(fresh().text(text).0, want, "{text}");
        }
        // One number per name in a bundle, in any case.
        assert_eq!(
            fresh()
                .text("Sample A.safetensors, sample a.SAFETENSORS; Sample B.safetensors")
                .0,
            "model 7.safetensors, model 7.SAFETENSORS; model 8.safetensors"
        );
        // A place's name right before a model extension is a model name's stem: the backstop
        // numbers the whole name rather than the place's label splitting it.
        let mut p = with_models(&[], &[]);
        p.words.insert("sample".into(), "file 1".into());
        assert_eq!(
            p.text("Other Name:Sample.safetensors and Sample.png").0,
            "model 1.safetensors and file 1.png"
        );
        // Nor anywhere inside the model name the backstop takes; known names are still
        // swapped first.
        let mut p = with_models(&["Sample Wedding.safetensors"], &[]);
        p.words.insert("sample".into(), "file 1".into());
        let cases = [
            (
                "loading Other Sample Name.safetensors",
                "loading model 2.safetensors",
            ),
            ("Sample.png then Other.safetensors", "model 2.safetensors"),
            (
                "loaded Sample Wedding.safetensors; Sample: done",
                "loaded model 1.safetensors; file 1: done",
            ),
            ("Sample: Other.safetensors", "file 1: model 2.safetensors"),
        ];
        for (text, want) in cases {
            let mut fresh = with_models(&["Sample Wedding.safetensors"], &[]);
            fresh.words = p.words.clone();
            assert_eq!(fresh.text(text).0, want, "{text}");
        }
    }

    /// A numbered file keeps a program, model, data or media extension, and
    /// no other.
    #[test] // spec: QA-084
    fn a_numbered_file_keeps_only_a_listed_extension() {
        assert_eq!(kept_extension("Sample Name.PNG"), ".PNG");
        assert_eq!(kept_extension("take.flac"), ".flac");
        assert_eq!(kept_extension("a.safetensors"), ".safetensors");
        assert_eq!(kept_extension("Sample.Name"), "");
        assert_eq!(kept_extension("Sample"), "");
        assert_eq!(kept_extension(".png"), "");
    }

    /// The suite's own file names a file place can hold are on the one list: the named ones, a
    /// project's settings file, and each name the core's sources give a file place as it stands.
    #[test] // spec: QA-084
    fn the_suites_own_file_names_are_listed() {
        let named = [
            lil_platform::names::WORKSPACE_FILE,
            lil_platform::names::LEGACY_WORKSPACE_FILE,
            super::super::STORE_FILE,
            "project.yaml",
        ];
        for name in named.iter().chain(crate::resources::RESOURCE_KINDS) {
            assert!(SUITE_FILE_NAMES.contains(name), "{name}");
        }
        let mut found = 0;
        let mut folders = vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("src")];
        while let Some(folder) = folders.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                let code = text.split("mod tests {").next().unwrap_or_default();
                for start in [".file(", "PlaceComponent::File,"] {
                    for rest in code.split(start).skip(1) {
                        let Some(rest) = rest.trim_start().strip_prefix('"') else {
                            continue;
                        };
                        let name = rest.split('"').next().unwrap_or_default();
                        let place = Place::new(Component::File, name).to_string();
                        let name = place.trim_start_matches("file:");
                        assert!(
                            SUITE_FILE_NAMES.contains(&name),
                            "{name} in {}",
                            path.display()
                        );
                        found += 1;
                    }
                }
            }
        }
        assert!(found >= 10, "only {found} names were found in the sources");
    }
}
