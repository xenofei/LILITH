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
//!   left_out?}`, the finding as `diagnostics.finding` shows it with its newest 100 occurrence
//!   rows, oldest first, each with its environment record (`record`), its "what changed"
//!   (the fields of its record that differ from the record of the run the finding's
//!   `what_changed` compares against) and the known issue its record matches. Each "what
//!   changed" names its run as `against: {kind, run, ended}`, `run` being the first 12 hex
//!   digits of the SHA-256 of the run's key (a job's id, a core start's span id), never the key;
//! - with a job, `job.json`: `{job: {kind, status, code, created, updated, started?,
//!   finished?}}`, never its arguments, and, in the full form only, `job_full.json`:
//!   `{job, tool, arguments, untrusted: true}` (the `JobSummary` and the tool call's arguments);
//! - `logs/<file>`: without a finding, the newest [`LOG_TAIL_BYTES`] of each process's newest
//!   `<process>.<YYYY-MM-DD>.log`; from a finding, every process's lines within
//!   [`INCIDENT_MARGIN`] of one of the occurrences shown, from every day file that time
//!   covers (the newest [`LOG_TAIL_BYTES`] of each); cut at a line start and redacted line by
//!   line, at most [`LOGS_TOTAL_BYTES`] in all (`lil-core`'s first, then by name and date).
//!
//! **Two forms** (QA-084): the **shareable** bundle, the default, holds every entry but
//! `job_full.json`; the **full** bundle holds that too, and is made only by name, from a
//! preview made for it or saved as it ([`Diagnostics::bundle_save`] with [`Form::Full`]); a
//! preview made for it carries [`FULL_WARNING`]. Neither holds a confirmation or the event
//! log: the bundle reads neither `state.db` nor the store's `events` table.
//!
//! **One funnel.** Every entry, every name and string in it, passes through the redaction
//! ([`crate::redact`]) once, the logs line by line; `redactions` counts the replacements. No
//! entry strips a path of its own. Never a workspace file.
//!
//! **The preview** ([`Diagnostics::bundle_preview`]) builds the bundle, both forms' entries,
//! into `<diagnostics folder>\previews\<bp_…>\files\` (with an `index.json` beside it) and
//! answers each file's name, size and redactions. Nothing is written outside the diagnostics
//! folder until [`Diagnostics::bundle_save`] writes the zip of one form from those files, as
//! they were shown, to the folder or to a path you pick (never replacing a file there);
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

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io::{BufRead as _, Cursor, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lil_platform::Env;
use lil_protocol::{BUILD_ID, ErrorBody, PROTOCOL, codes, schema_hash};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use sha2::{Digest as _, Sha256};

use super::envrecord::{EnvRecord, NoComparison, WhatChanged, diff};
use super::{
    Component, Diagnostics, MAX_MESSAGE_CHARS, MAX_RECENT, Place, STORE_PROCESS, cut_message,
    known, lock,
};
use crate::engines::comfyui::environment;
use crate::events::{CORE_PROCESS, DiagnosticsSink, Op, PlaceComponent};
use crate::jobs::{JobId, JobSummary};
use crate::redact::{Compiled, redactor_for};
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
    /// Every file either form holds, in the bundle's order.
    pub files: Vec<PreviewFile>,
}

/// One file of a [`Preview`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct PreviewFile {
    pub name: String,
    pub bytes: u64,
    /// How many values were replaced, by kind; until the marked pass counts them by kind, all
    /// under `all`. Empty for none.
    pub redactions: BTreeMap<String, u32>,
    /// The replaced spans in the file's text; empty until the marked pass marks them.
    pub marks: Vec<Mark>,
    /// Only the full form holds it (`job_full.json`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub full_only: bool,
}

/// A replaced span of a preview's file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Mark {
    pub kind: String,
    pub start: u64,
    pub len: u64,
}

/// One file of a bundle, redacted.
struct Entry {
    name: String,
    text: String,
    redactions: u32,
    /// Only the full form holds it.
    full_only: bool,
}

/// What the bundle holds besides the files it reads itself.
struct Parts {
    unix_secs: i64,
    /// Each entry with whether only the full form holds it.
    entries: Vec<(&'static str, Value, bool)>,
    /// From a finding: its occurrences' times (Unix ms, ascending); the logs are of the time
    /// around them.
    incident: Option<Vec<i64>>,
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
    #[serde(default)]
    full_only: bool,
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
            let shareable: Vec<&Entry> = entries.iter().filter(|e| !e.full_only).collect();
            let bytes = zip_entries(&shareable, unix_secs)?;
            let path = diagnostics.place_in_diagnostics(&bytes, unix_secs)?;
            Ok::<_, std::io::Error>(result(&path, &bytes, &shareable))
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

    /// Builds the bundle (module docs), both forms' files, into a new preview folder under the
    /// diagnostics folder for `form`, and answers its files, with [`FULL_WARNING`] for the
    /// full form. Nothing is written anywhere else.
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
                .map(|e| PreviewFile {
                    name: e.name.clone(),
                    bytes: e.text.len() as u64,
                    redactions: (e.redactions > 0)
                        .then(|| ("all".to_string(), e.redactions))
                        .into_iter()
                        .collect(),
                    marks: Vec::new(),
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
        let no_folder = |to: &str| invalid(format!("the folder of {to:?} doesn't exist"));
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
            let chosen: Vec<&Entry> = entries
                .iter()
                .filter(|e| form == Form::Full || !e.full_only)
                .collect();
            let bytes = zip_entries(&chosen, unix_secs).map_err(Failed::Write)?;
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
            Ok::<_, Failed>(result(&path, &bytes, &chosen))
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
            (Some(None), Some(id)) => {
                return Err(ErrorBody::new(
                    &codes::DIAGNOSTICS_FINDING_UNKNOWN,
                    format!("Diagnostics holds no finding {id}"),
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
        Ok(Parts {
            unix_secs,
            entries,
            incident: times,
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
fn result(path: &Path, bytes: &[u8], entries: &[&Entry]) -> BundleResult {
    BundleResult {
        path: path.display().to_string(),
        bytes: bytes.len() as u64,
        files: entries.iter().map(|e| e.name.clone()).collect(),
        redactions: entries.iter().map(|e| e.redactions).sum(),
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
fn gather(diagnostics: &Diagnostics, parts: Parts) -> std::io::Result<Gathered> {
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
    let mut entries: Vec<Entry> = Vec::new();
    for (name, mut value, full_only) in parts.entries {
        let mut redactions = 0u32;
        if name == "errors.json" {
            // Each message redacted whole, then cut: a cut first could leave a fragment no
            // rule knows.
            for group in value["errors"].as_array_mut().into_iter().flatten() {
                if let Some(message) = group["last_message"].as_str() {
                    let (message, n) = redactor.text(message);
                    redactions += n;
                    group["last_message"] = json!(cut_message(&message, MAX_MESSAGE_CHARS));
                }
            }
        }
        let text = serde_json::to_string_pretty(&value).map_err(std::io::Error::other)?;
        let (text, n) = redactor.text(&text);
        entries.push(Entry {
            name: name.to_string(),
            text,
            redactions: redactions + n,
            full_only,
        });
        if name == "manifest.json"
            && let Some(doc) = &suite_toml
        {
            let (text, n) = redactor.toml(doc);
            entries.push(Entry {
                name: "suite.toml".to_string(),
                text,
                redactions: n,
                full_only: false,
            });
        }
    }
    let dir = env.logs_dir();
    let times = parts.incident.filter(|t| !t.is_empty());
    let logs = match &times {
        Some(times) => incident_logs(&dir, times),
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
        let (text, mut n) = redact_lines(&redactor, &String::from_utf8_lossy(&bytes));
        // The file name too (a process name can hold the account name).
        let (shown, m) = redactor.text(&file);
        let name = if shown == file {
            format!("logs/{file}")
        } else {
            n += m;
            renamed += 1;
            let date = log_name(&file).map_or("unknown", |(_, date)| date);
            format!("logs/redacted-{renamed}.{date}.log")
        };
        entries.push(Entry {
            name,
            text,
            redactions: n,
            full_only: false,
        });
    }
    Ok(Gathered {
        entries,
        left_out,
        read: tested,
    })
}

/// The zip of `entries`, each dated `unix_secs`.
fn zip_entries(entries: &[&Entry], unix_secs: i64) -> std::io::Result<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(zip_time(unix_secs));
    for e in entries {
        zip.start_file(e.name.as_str(), options)
            .map_err(std::io::Error::other)?;
        zip.write_all(e.text.as_bytes())?;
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

/// Writes preview `id` of `entries`, made at `unix_secs` for `form` (module docs); its `files`
/// folder. A preview made more than [`PREVIEW_KEEP`] before `unix_secs` is removed first; a
/// preview half written is removed again.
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
    let files = dir.join("files");
    let written = (|| {
        let none = FailPoints::none();
        for e in entries {
            fsops::write_new_file(
                &under(&files, &e.name),
                ".preview.tmp",
                e.text.as_bytes(),
                &none,
            )?;
        }
        let index = Index {
            created: unix_secs,
            form,
            files: entries
                .iter()
                .map(|e| IndexFile {
                    name: e.name.clone(),
                    redactions: e.redactions,
                    full_only: e.full_only,
                })
                .collect(),
        };
        let index = serde_json::to_vec_pretty(&index).map_err(std::io::Error::other)?;
        fsops::write_new_file(&dir.join(PREVIEW_INDEX), ".index.tmp", &index, &none)
    })();
    if let Err(e) = written {
        let _ = fsops::remove_dir_all(&dir);
        return Err(e);
    }
    Ok(files)
}

/// The preview in `dir`: its bundle's time, the form it was made for and its files, as they
/// are now.
fn read_preview(dir: &Path) -> std::io::Result<(i64, Form, Vec<Entry>)> {
    let index: Index = serde_json::from_slice(&std::fs::read(dir.join(PREVIEW_INDEX))?)
        .map_err(std::io::Error::other)?;
    let files = dir.join("files");
    let mut entries = Vec::with_capacity(index.files.len());
    for f in index.files {
        if !safe_name(&f.name) {
            return Err(std::io::Error::other(format!(
                "the preview names a file {:?} it can't hold",
                f.name
            )));
        }
        let text = std::fs::read_to_string(under(&files, &f.name))?;
        entries.push(Entry {
            name: f.name,
            text,
            redactions: f.redactions,
            full_only: f.full_only,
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

/// `text` redacted line by line.
fn redact_lines(redactor: &Compiled, text: &str) -> (String, u32) {
    let mut out = String::with_capacity(text.len());
    let mut n = 0;
    for line in text.split_inclusive('\n') {
        let (body, end) = match line.strip_suffix('\n') {
            Some(body) => (body, "\n"),
            None => (line, ""),
        };
        let (redacted, m) = redactor.text(body);
        n += m;
        out.push_str(&redacted);
        out.push_str(end);
    }
    (out, n)
}

/// The process and date of a log's file name `<process>.<YYYY-MM-DD>.log`, when it is one.
fn log_name(name: &str) -> Option<(&str, &str)> {
    let (process, date) = name.strip_suffix(".log")?.rsplit_once('.')?;
    let valid = !process.is_empty()
        && process
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        && is_date(date);
    valid.then_some((process, date))
}

/// Every log file of `dir` with its process and date.
fn log_files(dir: &Path) -> Vec<(String, String)> {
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
fn incident_logs(dir: &Path, times: &[i64]) -> Vec<PathBuf> {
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
fn read_near(path: &Path, times: &[i64], max: u64) -> std::io::Result<Vec<u8>> {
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
