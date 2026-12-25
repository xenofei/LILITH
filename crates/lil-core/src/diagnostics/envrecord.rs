//! The environment record and runs (QA-110; Appendix M "The environment record and runs").
//!
//! - **A record** ([`EnvRecord`]) is `{suite: {version, commit, committed, fixes}, apps:
//!   [{name, version, commit}], windows_build, driver, comfyui: {version, nodes: [{name,
//!   version}]}, torch: {version, cuda}, git, git_lfs, models: [{id, sha256}], settings:
//!   {"<key>": "<HMAC of the value>"}}`, a field that isn't known `null`. `suite.committed` is
//!   the build's commit time in Unix seconds and `suite.fixes` the finding ids its commits'
//!   `Fixes:` trailers name, each with the number of commits naming it (`F-<id>@<commits>`,
//!   from `LIL_FIX_CLAIMS`, sorted; `null` for a build with no git): claims from commits read
//!   them ([`super::fixes`]). `torch.cuda` is PyTorch's own form of
//!   its CUDA version (`12.8`, `13.0`), read from the build ComfyUI names (`2.11.0+cu130`),
//!   never the wheel tag, so a known issue compares it as a version ([`super::known`]).
//!   ComfyUI's part is the engine capture ([`crate::engines::comfyui::environment::
//!   record_part`]). `models` are the model files the run uses, with the hashes the model
//!   inventory gave them, never read again: a `comfy.prompt` job's are the files its graph
//!   names; every other job kind (`comfy.inventory`, `comfy.install_node`, `test.job`) and a
//!   core start list none. Nodes and models are sorted, so equal environments hash equal.
//! - **No user path, project title or prompt.** No field holds a path: every
//!   text field goes through one rule. A text with no separator (a version: the driver's, git's,
//!   PyTorch's, ComfyUI's, the suite's, a Windows build, a node's version or commit) stays as it
//!   is. A text with one (a model's, a node's, a version that names a folder, an error) keeps
//!   only its last part when that is a file name with an extension on the shared list
//!   ([`lil_platform::path_text::kept_file_name`]: `.safetensors`, `.gguf`, `.exe`, `.json`
//!   and the like); anything else, a folder among them, goes by the shared path rule
//!   ([`lil_platform::path_text::without_paths`]), so `D:\Clients\Sample` is `<path>`. In the
//!   bundle, a custom node's name becomes `custom node <n>` (`super::bundle`). The
//!   settings are `suite.toml`'s values, each by its dotted key with the HMAC-SHA-256 of its
//!   value under this install's key (a random 32 bytes the store keeps in its `meta`, never
//!   bundled and never shown: [`super::Store::env_key`]), and a key part that looks like a path
//!   is kept as `#` and the first 12 hex digits of its HMAC; so a changed setting is named by
//!   its key, its value is never kept, and neither can be found by hashing guesses. Equal
//!   values hash equal on this PC only. No prompt or project is read; a job's arguments are
//!   read only for the model files its graph names.
//! - **Stored once.** A record's hash is the SHA-256 of its JSON (fields in a fixed order, maps
//!   sorted); the store keeps each distinct one once (`env_records`), however many runs and
//!   occurrences name it.
//! - **Runs** (`runs`): a core start (`core_start`, keyed by its span's id) and each run of a job
//!   (`job:<kind>`, keyed by the job's id). A run is opened in its span ([`Diagnostics::
//!   run_opened`]), its record is taken and its row written ([`Diagnostics::run_recorded`]),
//!   and at its end the row is written again with `ended`, `ok` and the ids of the findings
//!   that occurred in it ([`Diagnostics::run_closed`]).
//! - **An occurrence's run** is the run open in the nearest of the span it was reported in and
//!   that span's ancestors; outside every run, the core start's: the core start's run ends
//!   before the core serves, and the rest of the session's occurrences outside a job's run
//!   still belong to it, its row written again (through the writer) the first time each finding
//!   joins it. "Ended without that finding" so covers a core start's whole session. The
//!   occurrence row keeps the run's row id ([`super::store::OccurrenceRow::run`]).
//! - **A part that doesn't answer** is null: the engine's part, Git's versions and telemetry's
//!   first sample (the driver) are waited for together, at most [`PART_LIMIT`]. Git's versions
//!   are read once per core run, in a task of their own that no record's limit ends: those that
//!   come late are in the next record. A read that failed is tried again at a later record
//!   ([`GIT_READ_AGAIN`]), which doesn't wait for it. A Git or Git LFS that isn't installed is
//!   [`NOT_INSTALLED`]; a null one isn't known, which [`diff`] never tells as a change.
//! - **The newest record** is the last one taken, without the model files of the job it was
//!   taken for ([`Diagnostics::run_recorded`]): a core start, a job's run, or the end of an
//!   inventory, which read ComfyUI's version and nodes again.
//! - **An occurrence's record** is the record of its run when it is in a run open in its span
//!   or an ancestor's, else the newest record. One reported in a run's span
//!   before the run's record is taken (early in a core start) is written without one and given
//!   it once it is taken ([`super::store::Row::EnvFill`], always queued after the occurrence's
//!   row). One whose run ended between its report and its row being queued keeps none, and
//!   claims from commits judge it by its time.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};
use tokio::sync::watch;
use tokio::task::JoinHandle;

use super::checks::GitVersions;
use super::store::{EnvFillRow, EnvRecordRow, Row, RunRow, ms};
use super::{Diagnostics, lock};
use crate::engines::comfyui::client::TorchBuild;
use crate::engines::comfyui::{PROMPT_KIND, environment};
use crate::events::span::Span;
use crate::telemetry::format_ts;

/// A core start's run kind.
pub const CORE_START: &str = "core_start";
/// How long a record waits for one of its parts (module docs).
const PART_LIMIT: Duration = Duration::from_secs(5);
/// How long after a failed read of Git's versions a record may start another (Appendix M
/// "Values").
pub const GIT_READ_AGAIN: Duration = Duration::from_secs(5 * 60);
/// `git` or `git_lfs` in a record when it isn't installed; one that isn't known is null.
pub const NOT_INSTALLED: &str = "not installed";
/// This build's commit, as `build.rs` read HEAD (empty with no git).
pub const SUITE_COMMIT: &str = env!("LIL_SUITE_COMMIT");
/// This build's commit time in Unix seconds, as `build.rs` read HEAD (empty with no git).
pub const SUITE_COMMITTED: &str = env!("LIL_SUITE_COMMITTED");

/// The environment record (module docs).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvRecord {
    pub suite: Suite,
    pub apps: Vec<App>,
    pub windows_build: Option<String>,
    pub driver: Option<String>,
    pub comfyui: Comfy,
    pub torch: Torch,
    pub git: Option<String>,
    pub git_lfs: Option<String>,
    pub models: Vec<Model>,
    pub settings: BTreeMap<String, String>,
}

/// The suite build.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Suite {
    pub version: String,
    pub commit: Option<String>,
    /// The commit's committer time, in Unix seconds.
    pub committed: Option<i64>,
    /// The finding ids its commits' `Fixes:` trailers name, each with its number of commits
    /// (`F-<id>@<commits>`), sorted; `None` with no git.
    pub fixes: Option<Vec<String>>,
}

/// An app connected to the core, by its name, with its build's version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct App {
    pub name: String,
    pub version: Option<String>,
    /// Not known yet: an app's `build_id` names no commit.
    pub commit: Option<String>,
}

/// ComfyUI's part (the engine capture).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Comfy {
    /// Its commit, else its `pyproject.toml` version.
    pub version: Option<String>,
    pub nodes: Vec<Node>,
}

/// A `custom_nodes` folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Node {
    pub name: String,
    /// Its `pyproject.toml` version, else its commit.
    pub version: Option<String>,
}

/// ComfyUI's PyTorch build.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Torch {
    /// As PyTorch names itself (`2.11.0+cu130`).
    pub version: Option<String>,
    /// PyTorch's own form (`13.0`); `None` for a build without CUDA.
    pub cuda: Option<String>,
}

/// A model file, as the inventory hashed it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Model {
    pub id: String,
    pub sha256: String,
}

/// What a record is made of ([`EnvRecord::of`]); the core gathers it
/// ([`Diagnostics::environment`]).
#[derive(Debug, Clone, Default)]
pub struct EnvInputs {
    pub suite_version: String,
    pub suite_commit: Option<String>,
    pub suite_committed: Option<i64>,
    /// The finding ids this build's `Fixes:` trailers name, each as `F-<id>@<commits>`;
    /// `None` with no git.
    pub suite_fixes: Option<Vec<String>>,
    /// Each app that said hello, with its `build_id` (`<version>+<build>`).
    pub apps: BTreeMap<String, String>,
    pub windows_build: Option<String>,
    /// The live GPU reading's driver; the capture's when there is none.
    pub driver: Option<String>,
    /// The newest engine capture (`EnvCapture` as JSON).
    pub capture: Option<Value>,
    pub git: Option<String>,
    pub git_lfs: Option<String>,
    /// `(id, sha256)` of the model files the run uses, from the inventory.
    pub models: Vec<(String, String)>,
    /// `suite.toml`'s text.
    pub suite_toml: Option<String>,
    /// This install's key for the settings' HMACs ([`super::Store::env_key`]).
    pub hash_key: [u8; 32],
}

impl EnvInputs {
    /// Inputs with this build's suite version, commit, commit time and fix claims.
    pub fn this_build() -> EnvInputs {
        let version = lil_protocol::BUILD_ID
            .split_once('+')
            .map_or(lil_protocol::BUILD_ID, |(v, _)| v);
        let commit = Some(SUITE_COMMIT.to_string()).filter(|c| !c.is_empty());
        // With no git the build knows neither its commit nor its trailers.
        let fixes = commit.is_some().then(|| {
            super::fixes::build_claims()
                .into_iter()
                .map(|(id, _, n)| format!("{id}@{n}"))
                .collect()
        });
        EnvInputs {
            suite_version: version.to_string(),
            suite_commit: commit,
            suite_committed: SUITE_COMMITTED.parse().ok(),
            suite_fixes: fixes,
            ..EnvInputs::default()
        }
    }
}

/// `text` with no path in it (module docs): trimmed; with a separator in it, only its last part
/// when that is a file name the shared list keeps ([`lil_platform::path_text::kept_file_name`]),
/// else the text by the shared path rule; `None` when nothing is left.
fn plain(text: &str) -> Option<String> {
    use lil_platform::path_text::{Profile, has_separator, kept_file_name, without_paths};
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if !has_separator(text) {
        return Some(text.to_string());
    }
    Some(
        kept_file_name(text)
            .map_or_else(|| without_paths(text, &Profile::default()), str::to_string),
    )
}

/// The HMAC-SHA-256 of `text` under `key` (RFC 2104), lowercase hex.
fn hmac(key: &[u8], text: &[u8]) -> String {
    let mut block = [0u8; 64];
    if key.len() > block.len() {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|b| b ^ 0x36));
    inner.update(text);
    let mut outer = Sha256::new();
    outer.update(block.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    hex(&outer.finalize())
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// A `suite.toml` key part as a setting's key keeps it (module docs).
fn key_part(key: &[u8; 32], part: &str) -> String {
    if part.contains(['\\', '/', ':']) {
        format!("#{}", &hmac(key, part.as_bytes())[..12])
    } else {
        part.to_string()
    }
}

/// `suite.toml`'s values, each by its dotted key (`caps.monthly`, `workspaces[0].path`) with the
/// HMAC-SHA-256 under `key` of its value (a string's text, any other value as TOML writes
/// it); none when it isn't TOML.
pub fn settings_of(suite_toml: &str, key: &[u8; 32]) -> BTreeMap<String, String> {
    fn walk(key: &[u8; 32], prefix: &str, value: &toml::Value, out: &mut BTreeMap<String, String>) {
        match value {
            toml::Value::Table(table) => {
                for (k, v) in table {
                    let name = if prefix.is_empty() {
                        key_part(key, k)
                    } else {
                        format!("{prefix}.{}", key_part(key, k))
                    };
                    walk(key, &name, v, out);
                }
            }
            toml::Value::Array(items) => {
                for (i, v) in items.iter().enumerate() {
                    walk(key, &format!("{prefix}[{i}]"), v, out);
                }
            }
            toml::Value::String(text) => {
                out.insert(prefix.to_string(), hmac(key, text.as_bytes()));
            }
            other => {
                let text = other.to_string();
                out.insert(prefix.to_string(), hmac(key, text.as_bytes()));
            }
        }
    }
    let mut out = BTreeMap::new();
    if let Ok(table) = suite_toml.parse::<toml::Table>() {
        walk(key, "", &toml::Value::Table(table), &mut out);
    }
    out
}

impl EnvRecord {
    /// The record `inputs` make (module docs).
    pub fn of(inputs: &EnvInputs) -> EnvRecord {
        let capture = inputs.capture.as_ref();
        let text = |v: Option<&Value>| v.and_then(Value::as_str).and_then(plain);
        let mut nodes: Vec<Node> = capture
            .and_then(|c| c["nodes"].as_array())
            .into_iter()
            .flatten()
            .filter_map(|n| {
                Some(Node {
                    name: text(n.get("name"))?,
                    version: text(n.get("version")).or_else(|| text(n.get("git_rev"))),
                })
            })
            .collect();
        nodes.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
        nodes.dedup();
        let torch = match capture.map(|c| TorchBuild::of(&c["system_stats"])) {
            Some(TorchBuild::Cuda {
                version,
                major,
                minor,
            }) => Torch {
                version: plain(&version),
                cuda: Some(format!("{major}.{minor}")),
            },
            Some(TorchBuild::Cpu { version } | TorchBuild::NoCuda { version }) => Torch {
                version: plain(&version),
                cuda: None,
            },
            Some(TorchBuild::Missing) | None => Torch::default(),
        };
        let mut models: Vec<Model> = inputs
            .models
            .iter()
            .filter_map(|(id, sha256)| {
                Some(Model {
                    id: plain(id)?,
                    sha256: sha256.clone(),
                })
            })
            .collect();
        models.sort();
        models.dedup();
        EnvRecord {
            suite: Suite {
                version: plain(&inputs.suite_version).unwrap_or_default(),
                commit: inputs.suite_commit.as_deref().and_then(plain),
                committed: inputs.suite_committed,
                fixes: inputs.suite_fixes.as_ref().map(|ids| {
                    let mut ids: Vec<String> = ids.iter().filter_map(|id| plain(id)).collect();
                    ids.sort();
                    ids.dedup();
                    ids
                }),
            },
            apps: inputs
                .apps
                .iter()
                .filter_map(|(name, build_id)| {
                    let version = build_id
                        .split_once('+')
                        .map_or(build_id.as_str(), |(v, _)| v);
                    Some(App {
                        name: plain(name)?,
                        version: plain(version),
                        commit: None,
                    })
                })
                .collect(),
            windows_build: inputs.windows_build.as_deref().and_then(plain),
            driver: inputs
                .driver
                .as_deref()
                .and_then(plain)
                .or_else(|| text(capture.and_then(|c| c.get("driver")))),
            comfyui: Comfy {
                version: text(capture.and_then(|c| c.get("comfyui"))),
                nodes,
            },
            torch,
            git: inputs.git.as_deref().and_then(plain),
            git_lfs: inputs.git_lfs.as_deref().and_then(plain),
            models,
            settings: inputs
                .suite_toml
                .as_deref()
                .map(|toml| settings_of(toml, &inputs.hash_key))
                .unwrap_or_default(),
        }
    }

    /// Whether `other` holds the same kinds of things: both list model files or neither does (a
    /// job's record against a core start's), and so for the connected apps.
    fn same_kinds(&self, other: &EnvRecord) -> bool {
        self.models.is_empty() == other.models.is_empty()
            && self.apps.is_empty() == other.apps.is_empty()
    }

    /// Its JSON, as stored.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Its hash: the SHA-256 of [`EnvRecord::to_json`], lowercase hex.
    pub fn hash(&self) -> String {
        hex(&Sha256::digest(self.to_json().as_bytes()))
    }

    /// Each field as a dotted path with its value as text, a list's entries by their name
    /// ([`changed`]).
    fn fields(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        let mut put = |k: String, v: Option<&str>| {
            out.insert(k, v.unwrap_or("").to_string());
        };
        put("suite.version".into(), Some(&self.suite.version));
        put("suite.commit".into(), self.suite.commit.as_deref());
        put(
            "suite.fixes".into(),
            self.suite.fixes.as_ref().map(|f| f.join(",")).as_deref(),
        );
        for app in &self.apps {
            put(format!("apps.{}.version", app.name), app.version.as_deref());
            put(format!("apps.{}.commit", app.name), app.commit.as_deref());
        }
        put("windows_build".into(), self.windows_build.as_deref());
        put("driver".into(), self.driver.as_deref());
        put("comfyui.version".into(), self.comfyui.version.as_deref());
        for node in &self.comfyui.nodes {
            put(
                format!("comfyui.nodes.{}", node.name),
                node.version.as_deref(),
            );
        }
        put("torch.version".into(), self.torch.version.as_deref());
        put("torch.cuda".into(), self.torch.cuda.as_deref());
        let installed = |v: &&str| *v != NOT_INSTALLED;
        put("git".into(), self.git.as_deref().filter(installed));
        put("git_lfs".into(), self.git_lfs.as_deref().filter(installed));
        let mut models: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for m in &self.models {
            models.entry(&m.id).or_default().push(&m.sha256);
        }
        for (id, hashes) in models {
            put(format!("models.{id}"), Some(&hashes.join(",")));
        }
        for (key, hash) in &self.settings {
            put(format!("settings.{key}"), Some(hash));
        }
        out
    }
}

/// Whether nothing is left to read: Git's version and Git LFS's, or that there is no Git.
fn all_known((git, lfs): &GitVersions) -> bool {
    git.as_deref() == Some(NOT_INSTALLED) || (git.is_some() && lfs.is_some())
}

/// What `part` gives, or `None` when it takes longer than `limit`.
async fn within<T>(limit: Duration, part: impl Future<Output = T>) -> Option<T> {
    tokio::time::timeout(limit, part).await.ok()
}

/// How a field differs ([`FieldChange`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    /// Only the newer record has it, or knows it (a list's entry, a setting, a null field).
    Added,
    /// Only the older record has it, or knows it.
    Removed,
    /// Both have it, with different values.
    Changed,
}

/// A field that differs from one record to another ([`diff`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct FieldChange {
    /// Its dotted path: `driver`, `suite.commit`, `comfyui.nodes.<name>`, `models.<id>`,
    /// `apps.<name>.version`, `settings.<key>`.
    pub field: String,
    pub change: Change,
    /// Its value in the older record, as text; left out where it had none, and for a setting,
    /// whose value is never shown. A model's is its SHA-256.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<String>,
    /// Its value in the newer record, as `was` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub now: Option<String>,
}

/// The fields that differ from `older` to `newer`, sorted by their dotted paths (a list's
/// entries by their name: `comfyui.nodes.<name>`, `models.<id>`, `apps.<name>.version`); a
/// setting by its key (`settings.<key>`) only, never its value or its hash. A field that is
/// null (not known) counts as absent: from null to a value is `added`, the other way
/// `removed`. Git and Git LFS are the exception: one that isn't known on either side differs in
/// nothing, and one that isn't installed is absent.
pub fn diff(older: &EnvRecord, newer: &EnvRecord) -> Vec<FieldChange> {
    let (a, b) = (older.fields(), newer.fields());
    let keys: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    let not_read = |k: &str| match k {
        "git" => older.git.is_none() || newer.git.is_none(),
        "git_lfs" => older.git_lfs.is_none() || newer.git_lfs.is_none(),
        _ => false,
    };
    keys.into_iter()
        .filter(|k| !not_read(k))
        .filter_map(|k| {
            let (was, now) = (
                a.get(k).filter(|v| !v.is_empty()),
                b.get(k).filter(|v| !v.is_empty()),
            );
            if was == now {
                return None;
            }
            let change = match (was, now) {
                (None, _) => Change::Added,
                (_, None) => Change::Removed,
                _ => Change::Changed,
            };
            let shown = |v: Option<&String>| v.filter(|_| !k.starts_with("settings.")).cloned();
            Some(FieldChange {
                field: k.clone(),
                change,
                was: shown(was),
                now: shown(now),
            })
        })
        .collect()
}

/// The dotted paths of the fields that differ from `older` to `newer` ([`diff`]).
pub fn changed(older: &EnvRecord, newer: &EnvRecord) -> Vec<String> {
    diff(older, newer).into_iter().map(|c| c.field).collect()
}

/// Why "what changed" compares against no run ([`WhatChanged`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NoComparison {
    /// The finding's first occurrence happened in no run (before any run, or outside one, its
    /// record the newest taken), or that run's row isn't kept: its kind isn't known.
    FirstRunUnknown,
    /// No earlier run of the same kind ended without the finding.
    NoEarlierGoodRun,
    /// The record of the first occurrence or of the run it compares against isn't kept.
    RecordUnknown,
}

/// The run "what changed" compares against.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Against {
    /// `core_start` or `job:<kind>`.
    pub kind: String,
    /// The core start's span id, or the job's id.
    pub key: String,
    /// When it ended (RFC 3339 UTC).
    pub ended: String,
}

/// A finding's "what changed" (QA-110; [`Diagnostics::what_changed`]): the fields that differ
/// between the record of its first occurrence and the record of the newest earlier run of the same
/// kind that ended without it (`against`); with no such run, `against` is null, `fields` empty and
/// `reason` says why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct WhatChanged {
    #[schemars(required)]
    pub against: Option<Against>,
    pub fields: Vec<FieldChange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<NoComparison>,
}

impl WhatChanged {
    fn none(reason: NoComparison) -> WhatChanged {
        WhatChanged {
            against: None,
            fields: Vec::new(),
            reason: Some(reason),
        }
    }
}

/// A run that is open (module docs).
struct OpenRun {
    kind: String,
    key: String,
    /// The span it runs in.
    span: Option<String>,
    started_ms: i64,
    env_hash: Option<String>,
    /// The findings that occurred in its span.
    findings: BTreeSet<String>,
    /// Its record is being taken: an end waits for it ([`Diagnostics::run_closed`]).
    recording: bool,
    /// When and how it ended, while its record is still being taken.
    ended: Option<(i64, bool)>,
    /// The spans of the occurrences written in it before its record was taken.
    unrecorded: BTreeSet<String>,
}

impl OpenRun {
    /// Its row's id: made from its kind, key and start, so each of its rows replaces the last.
    fn id(&self) -> i64 {
        let id_text = format!("{}\n{}\n{}", self.kind, self.key, self.started_ms);
        let digest = Sha256::digest(id_text.as_bytes());
        let mut id = [0u8; 8];
        id.copy_from_slice(&digest[..8]);
        i64::from_be_bytes(id) & i64::MAX
    }

    fn row(&self, ended: Option<(i64, bool)>) -> RunRow {
        RunRow {
            id: self.id(),
            kind: self.kind.clone(),
            key: self.key.clone(),
            started_ms: self.started_ms,
            ended_ms: ended.map(|(at, _)| at),
            env_hash: self.env_hash.clone(),
            ok: ended.map(|(_, ok)| ok),
            findings: ended.map(|_| {
                serde_json::to_string(&self.findings).unwrap_or_else(|_| "[]".to_string())
            }),
        }
    }
}

/// Where in `open` the run of an occurrence reported in span `span` is: the run open in the
/// nearest of that span and its ancestors.
fn run_of(open: &[OpenRun], span: &Span) -> Option<usize> {
    std::iter::once(span.id())
        .chain(span.ancestors().iter().map(String::as_str))
        .find_map(|id| open.iter().position(|r| r.span.as_deref() == Some(id)))
}

/// The records and runs inside [`Diagnostics`].
#[derive(Default)]
pub(super) struct EnvBook {
    /// The newest record's hash.
    current: Mutex<Option<String>>,
    /// The records written this core run.
    stored: Mutex<HashSet<String>>,
    /// The runs that are open.
    open: Mutex<Vec<OpenRun>>,
    /// This core's start once its run has ended, with its end: the occurrences outside any
    /// job run for the rest of the session belong to it (module docs). Set under `open`'s
    /// lock, so an occurrence always finds the core start, open or ended.
    session: Mutex<Option<OpenRun>>,
    /// Git's and Git LFS's versions as read so far, `None` until the first read has ended (the
    /// `git_floor` check reads its own each time it runs).
    git: watch::Sender<Option<GitVersions>>,
    /// The newest read of them: when it began, by the monotonic clock, and its task.
    git_read: Mutex<Option<(Duration, JoinHandle<()>)>>,
    /// This Windows' build, read once per core run.
    windows_build: OnceLock<Option<String>>,
}

impl Diagnostics {
    /// The environment now (module docs), gathered from this core's sources: the apps that
    /// said hello, the GPU reading, the engine's capture, the model files `graph` names (none
    /// without one) with the inventory's hashes, Git (as the checks read it; none before the
    /// checks are set) and `suite.toml`.
    pub async fn environment(&self, graph: Option<&Value>) -> EnvRecord {
        self.environment_within(PART_LIMIT, graph).await
    }

    /// Git's and Git LFS's versions, `None` until they are read: a task reads them once per core
    /// run, from the first call on, whoever waits for them. When it left one unknown, a call
    /// [`GIT_READ_AGAIN`] after it began starts another; until that ends, the answer is what is
    /// known so far, so nobody waits for it.
    fn read_git(&self) -> watch::Receiver<Option<GitVersions>> {
        let git = self.envs.git.subscribe();
        let mut read = lock(&self.envs.git_read);
        let now = self.clock.monotonic();
        let due = read.as_ref().is_none_or(|(began, task)| {
            task.is_finished()
                && now.saturating_sub(*began) >= GIT_READ_AGAIN
                && !git.borrow().as_ref().is_some_and(all_known)
        });
        if due {
            let versions = self.git_versions();
            let known = self.envs.git.clone();
            let task = tokio::spawn(async move {
                let (git, lfs) = versions.await;
                known.send_modify(|known| {
                    let (old_git, old_lfs) = known.take().unwrap_or_default();
                    *known = Some((git.or(old_git), lfs.or(old_lfs)));
                });
            });
            *read = Some((now, task));
        }
        git
    }

    /// [`Diagnostics::environment`], its parts waited for at most `limit`.
    pub(super) async fn environment_within(
        &self,
        limit: Duration,
        graph: Option<&Value>,
    ) -> EnvRecord {
        let mut inputs = EnvInputs::this_build();
        // The key may wait for the store's writer the first time.
        let store = self.store.clone();
        inputs.hash_key = match tokio::task::spawn_blocking(move || store.env_key()).await {
            Ok(key) => key,
            Err(_) => self.store.env_key(),
        };
        inputs.windows_build = self
            .envs
            .windows_build
            .get_or_init(lil_platform::desktop::windows_build)
            .clone();
        let driver = async {
            let telemetry = self.sources.telemetry.as_ref()?;
            // Early in a core start no sample is in yet.
            let _ = within(limit, telemetry.first_sample()).await;
            telemetry.snapshot().gpu.map(|g| g.driver)
        };
        let engine = async {
            let engines = self.sources.engines.as_ref()?.get().cloned()?;
            let part = |graph| within(limit, environment::record_part(&engines, graph));
            // When its graph's models take too long: ComfyUI's own part, without them.
            let (whole, bare) = tokio::join!(part(graph), part(None));
            whole.or(bare)
        };
        let mut git = self.read_git();
        let git = async { git.wait_for(Option::is_some).await.ok()?.clone() };
        let (driver, engine, git) = tokio::join!(driver, engine, within(limit, git));
        inputs.driver = driver;
        let engine = engine.unwrap_or_default();
        inputs.capture = engine.capture;
        inputs.models = engine.models;
        (inputs.git, inputs.git_lfs) = git.flatten().unwrap_or_default();
        // Read last: an app that starts the core says hello while the rest is read.
        inputs.apps = self.apps();
        inputs.suite_toml = self.env.read_suite_toml().ok();
        EnvRecord::of(&inputs)
    }

    /// Keeps `record` (module docs): written once per hash, and the newest record from now on;
    /// its hash.
    pub fn keep_record(&self, record: &EnvRecord) -> String {
        let hash = self.store_record(record);
        *lock(&self.envs.current) = Some(hash.clone());
        hash
    }

    /// Writes `record` once per hash; its hash.
    fn store_record(&self, record: &EnvRecord) -> String {
        let hash = record.hash();
        if lock(&self.envs.stored).insert(hash.clone()) {
            self.store.write(vec![Row::EnvRecord(EnvRecordRow {
                hash: hash.clone(),
                at_ms: ms(self.clock.utc_now()),
                record: record.to_json(),
            })]);
        }
        hash
    }

    /// The record of hash `hash`, as committed (known issues match on it). It waits for the
    /// store's writer: on the runtime, call it with `spawn_blocking`.
    pub fn env_record(&self, hash: &str) -> Option<Value> {
        if lock(&self.envs.stored).contains(hash) {
            self.store.flush();
        }
        serde_json::from_str(&self.store.env_record(hash)?).ok()
    }

    /// Opens run `key` of `kind` now, in the current span (module docs). A run already open
    /// with that kind and key is left as it is.
    pub fn run_opened(&self, kind: &str, key: &str) {
        let span = crate::events::span::current().map(|s| s.id().to_string());
        let mut open = lock(&self.envs.open);
        if open.iter().any(|r| r.kind == kind && r.key == key) {
            return;
        }
        open.push(OpenRun {
            kind: kind.to_string(),
            key: key.to_string(),
            span,
            started_ms: ms(self.clock.utc_now()),
            env_hash: None,
            findings: BTreeSet::new(),
            recording: false,
            ended: None,
            unrecorded: BTreeSet::new(),
        });
    }

    /// Run `key` of `kind` will have its record taken ([`Diagnostics::run_recorded`]): its end
    /// waits for it. Called before the record is taken in a task of its own, so an end that
    /// comes first can't write the run without its record.
    pub fn run_recording(&self, kind: &str, key: &str) {
        if let Some(run) = lock(&self.envs.open)
            .iter_mut()
            .find(|r| r.kind == kind && r.key == key)
        {
            run.recording = true;
        }
    }

    /// Takes the environment record now for run `key` of `kind` ([`Diagnostics::environment`]
    /// with the graph it runs, [`Diagnostics::keep_record`]) and writes the run's row, ended
    /// when its end came first; the occurrences written in it before get the record; its hash.
    /// With no such run open, the record is only kept. The newest record from then on is the
    /// same without the models the run uses: they are its own, not the rest of the core's.
    pub async fn run_recorded(&self, kind: &str, key: &str, graph: Option<&Value>) -> String {
        self.run_recording(kind, key);
        let mut record = self.environment(graph).await;
        let hash = self.store_record(&record);
        record.models.clear();
        self.keep_record(&record);
        let mut rows = Vec::new();
        {
            let mut open = lock(&self.envs.open);
            if let Some(at) = open.iter().position(|r| r.kind == kind && r.key == key) {
                let run = &mut open[at];
                run.env_hash = Some(hash.clone());
                run.recording = false;
                if !run.unrecorded.is_empty() {
                    rows.push(Row::EnvFill(EnvFillRow {
                        hash: hash.clone(),
                        spans: std::mem::take(&mut run.unrecorded).into_iter().collect(),
                        since_ms: run.started_ms,
                    }));
                }
                match run.ended {
                    Some(ended) => self.write_ended(rows, open.swap_remove(at), ended),
                    None => {
                        rows.push(Row::Run(run.row(None)));
                        self.store.write(rows);
                    }
                }
            }
        }
        hash
    }

    /// Writes `rows`, then the row of `run`, ended `ended`; a core start becomes the session's
    /// run ([`EnvBook::session`]). Called under `open`'s lock, so a finding the session gains
    /// is written after it.
    fn write_ended(&self, mut rows: Vec<Row>, run: OpenRun, ended: (i64, bool)) {
        rows.push(Row::Run(run.row(Some(ended))));
        if run.kind == CORE_START {
            let mut session = lock(&self.envs.session);
            self.store.write(rows);
            *session = Some(OpenRun {
                ended: Some(ended),
                ..run
            });
        } else {
            self.store.write(rows);
        }
    }

    /// Run `key` of `kind` ended now, `ok` or not: its row is written with the findings that
    /// occurred in it, once its record is taken when that is under way. A run that isn't open
    /// is left alone.
    pub fn run_closed(&self, kind: &str, key: &str, ok: bool) {
        let now_ms = ms(self.clock.utc_now());
        let mut open = lock(&self.envs.open);
        let Some(at) = open.iter().position(|r| r.kind == kind && r.key == key) else {
            return;
        };
        if open[at].recording {
            open[at].ended = Some((now_ms, ok));
            return;
        }
        let run = open.swap_remove(at);
        self.write_ended(Vec::new(), run, (now_ms, ok));
    }

    /// The hash of the record an occurrence reported in span `span` happened under, and the id
    /// of the row of the run it happened in (module docs); its finding (`finding` gives its
    /// id) joins that run.
    /// - In the run open in the nearest of its span and its ancestors: that run's record, `None`
    ///   while it isn't taken (the occurrence gets it once it is,
    ///   [`Diagnostics::unrecorded_written`]).
    /// - Else the newest record, and the run is this core's start, open or ended; an ended
    ///   start's row is written again the first time a finding joins it this session. Before
    ///   the core start opens, no run.
    pub(super) fn occurred_in(
        &self,
        span: Option<&Span>,
        finding: impl FnOnce() -> String,
    ) -> (Option<String>, Option<i64>) {
        let mut open = lock(&self.envs.open);
        if let Some(at) = span.and_then(|span| run_of(&open, span)) {
            let run = &mut open[at];
            run.findings.insert(finding());
            return (run.env_hash.clone(), Some(run.id()));
        }
        let record = lock(&self.envs.current).clone();
        if let Some(run) = open.iter_mut().find(|r| r.kind == CORE_START) {
            run.findings.insert(finding());
            return (record, Some(run.id()));
        }
        let mut session = lock(&self.envs.session);
        drop(open);
        let Some(run) = session.as_mut() else {
            return (record, None);
        };
        if run.findings.insert(finding()) {
            self.store.write(vec![Row::Run(run.row(run.ended))]);
        }
        (record, Some(run.id()))
    }

    /// An occurrence reported in span `span` with no record ([`Diagnostics::occurred_in`]) was
    /// queued: when its run has no record yet, the run's record fills it once taken; when the
    /// record was taken since, it fills it now. Called after the row is queued, so the fill
    /// always comes after it. A run that has ended since leaves it without one.
    pub(super) fn unrecorded_written(&self, span: &Span) {
        let fill = {
            let mut open = lock(&self.envs.open);
            let Some(at) = run_of(&open, span) else {
                return;
            };
            let run = &mut open[at];
            match &run.env_hash {
                None => {
                    run.unrecorded.insert(span.id().to_string());
                    return;
                }
                Some(hash) => EnvFillRow {
                    hash: hash.clone(),
                    spans: vec![span.id().to_string()],
                    since_ms: run.started_ms,
                },
            }
        };
        self.store.write(vec![Row::EnvFill(fill)]);
    }

    /// The "what changed" of the finding of key `key` and id `id` ([`WhatChanged`]): the record
    /// of its first occurrence against the record of the newest earlier run of that occurrence's
    /// run's kind that ended without it, so a core start's session is compared with a core
    /// start's. When the occurrence's record doesn't hold the same kinds of things as the one it
    /// is compared with ([`EnvRecord::same_kinds`]), its run's stands in, so no model file reads
    /// as added because one of the two is a job's. Each field, value and name is redacted as an
    /// occurrence's message is. It reads the store as committed: flush first.
    pub(super) fn what_changed(&self, key: &str, id: &str) -> WhatChanged {
        let Some(runs) = self.store.changed_runs(key, id) else {
            return WhatChanged::none(NoComparison::FirstRunUnknown);
        };
        let Some(first) = runs.first else {
            return WhatChanged::none(NoComparison::FirstRunUnknown);
        };
        let Some(base) = runs.base else {
            return WhatChanged::none(NoComparison::NoEarlierGoodRun);
        };
        let record = |hash: Option<&str>| {
            serde_json::from_str::<EnvRecord>(&self.store.env_record(hash?)?).ok()
        };
        let Some(was) = record(base.env_hash.as_deref()) else {
            return WhatChanged::none(NoComparison::RecordUnknown);
        };
        let own = record(runs.record.as_deref());
        let now = match own {
            Some(own) if own.same_kinds(&was) => Some(own),
            own => record(first.env_hash.as_deref()).or(own),
        };
        let Some(now) = now else {
            return WhatChanged::none(NoComparison::RecordUnknown);
        };
        let mut fields = diff(&was, &now);
        if !fields.is_empty() {
            let suite_toml = self.env.read_suite_toml().ok();
            let redactor = crate::redact::redactor_for(&self.env, suite_toml.as_deref());
            let clean = |text: &mut String| *text = redactor.text(text).0;
            for f in &mut fields {
                clean(&mut f.field);
                for value in [&mut f.was, &mut f.now].into_iter().flatten() {
                    clean(value);
                }
            }
        }
        WhatChanged {
            against: Some(Against {
                kind: base.kind,
                key: base.key,
                ended: format_ts(base.ended_ms.unwrap_or(base.started_ms)),
            }),
            fields,
            reason: None,
        }
    }

    /// The graph a job of kind `kind` with `args` runs, whose model files its record lists:
    /// a `comfy.prompt` job's `graph`; none for every other kind (module docs).
    pub fn job_graph<'a>(kind: &str, args: &'a Value) -> Option<&'a Value> {
        (kind == PROMPT_KIND).then(|| args.get("graph")).flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: QA-110
    fn a_path_keeps_only_its_last_part() {
        assert_eq!(
            plain(r"C:\Users\Fake\models\a.safetensors").as_deref(),
            Some("a.safetensors")
        );
        assert_eq!(
            plain("loras/b.safetensors").as_deref(),
            Some("b.safetensors")
        );
        assert_eq!(
            plain("2.47.1.windows.1").as_deref(),
            Some("2.47.1.windows.1")
        );
        // A last part with white space can't be told from the words after it.
        assert_eq!(
            plain(r"models\loras\sample name v2.safetensors failed").as_deref(),
            Some("<path>")
        );
        // A folder, or any name not on the list, is never kept.
        for (text, want) in [
            (r"D:\Clients\Sample", "<path>"),
            (r"E:\Sample", "<path>"),
            (r"D:\Clients\Sample\", "<path>"),
            (r"not found at D:\Clients\Sample", "not found at <path>"),
            (
                r"D:\Clients\Sample\ComfyUI\custom_nodes\sample-nodes",
                "<path>",
            ),
            (r"D:\Clients\Sample\notes.txt", "<path>"),
            ("2.11.0+cu130", "2.11.0+cu130"),
            (
                "0123456789abcdef0123456789abcdef01234567",
                "0123456789abcdef0123456789abcdef01234567",
            ),
        ] {
            assert_eq!(plain(text).as_deref(), Some(want), "{text}");
        }
        assert_eq!(plain("  "), None);
        let key = [7u8; 32];
        assert_eq!(
            key_part(&key, r"C:\Users\Fake"),
            format!("#{}", &hmac(&key, br"C:\Users\Fake")[..12])
        );
        assert_eq!(key_part(&key, "monthly"), "monthly");
    }

    /// RFC 4231's test case 2.
    #[test] // spec: QA-110
    fn hmac_is_rfc_2104() {
        assert_eq!(
            hmac(b"Jefe", b"what do ya want for nothing?"),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
    }

    #[test] // spec: QA-110
    fn torch_cuda_is_pytorchs_own_form() {
        let with = |v: &str| {
            let inputs = EnvInputs {
                capture: Some(serde_json::json!({
                    "system_stats": {"system": {"pytorch_version": v}},
                })),
                ..EnvInputs::default()
            };
            EnvRecord::of(&inputs).torch
        };
        assert_eq!(with("2.11.0+cu130").cuda.as_deref(), Some("13.0"));
        assert_eq!(with("2.7.0+cu128").cuda.as_deref(), Some("12.8"));
        assert_eq!(
            with("2.11.0+cu130").version.as_deref(),
            Some("2.11.0+cu130")
        );
        assert_eq!(with("2.11.0+cpu").cuda, None);
        assert_eq!(with("2.11.0").cuda, None);
    }
}
