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
//!
//! [`INCIDENT_MARGIN`]: super::log_files::INCIDENT_MARGIN
//! [`shared_location`]: crate::events::panics::shared_location
//! [`CRASH_LEFT_OUT`]: names::CRASH_LEFT_OUT

mod names;

use std::collections::{BTreeMap, HashSet};
use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lil_platform::Env;
use lil_protocol::{BUILD_ID, ErrorBody, PROTOCOL, codes, schema_hash};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use sha2::{Digest as _, Sha256};

use self::names::{
    NameFields, Numbering, crash_locations, number_nodes, redact_lines, registry_models,
    without_crash_messages, without_paths,
};
use super::envrecord::{EnvRecord, NoComparison, WhatChanged, diff};
use super::kept_logs::{incident_files, lines_kept};
use super::log_files::{log_files, log_name, newest_logs, read_near};
use super::{
    Component, Diagnostics, MAX_MESSAGE_CHARS, MAX_RECENT, Place, STORE_PROCESS, cut_message,
    known, lock,
};
use crate::engines::comfyui::environment;
use crate::events::{CORE_PROCESS, DiagnosticsSink, Op, PlaceComponent};
use crate::jobs::{JobId, JobSummary};
use crate::redact::{Compiled, Removed, kind, redactor_for};
use crate::store::write::free_temp_name;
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
    "generate.json",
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
    /// files as they are: to the new file `to` when given (never replacing one, and after
    /// [`fsops::sweep_dead_temps`] of its folder), else into the diagnostics folder. The preview
    /// is kept until it is discarded.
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
        let fp = self
            .sources
            .failpoints
            .clone()
            .unwrap_or_else(FailPoints::none);
        let id = preview.to_string();
        let written = blocking(trace_id, move || {
            let (unix_secs, made_for, entries) = read_preview(&dir).map_err(Failed::Preview)?;
            let form = form.unwrap_or(made_for);
            let chosen: Vec<&Entry> = entries.iter().filter(|e| e.in_form(form)).collect();
            let bytes = zip_entries(&chosen, form, unix_secs).map_err(Failed::Write)?;
            let path = match to {
                Some(to) => {
                    let folder = to.parent().unwrap_or(&to);
                    let name = to.file_name().unwrap_or_default().to_string_lossy();
                    fsops::sweep_dead_temps(folder);
                    let (_running, temp) = free_temp_name(folder, &name).map_err(Failed::Write)?;
                    fsops::write_new_file(&to, &temp, &bytes, &fp).map_err(Failed::To)?;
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
    use super::names::{extension_of, kept_extension};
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
