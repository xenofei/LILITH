//! The doctor's workspace checks (ARCH-016, ARCH-085, CORE-026, CORE-038, CORE-040, QA-060),
//! module `workspace`: `lil doctor` calls `workspace.doctor {fix: true}` over a connection whose
//! hello names the default workspace and prints one line per check.
//!
//! | Tool | Effect | Arguments | `structured` result |
//! |---|---|---|---|
//! | `workspace.doctor` | write | `{fix, offers?}` | `{checks: [{id, state: "ok"\|"fixed"\|"problem"\|"warning"\|"info"\|"skipped", detail}]}` |
//!
//! The checks, in this order:
//! - `git.repository`: whether the workspace root holds `.git`. Without it the three git checks
//!   below are `ok`, "not a git repository; skipped". A `problem` when git answers that it can't
//!   read the repository's config: then no git command works in it, and the other git checks are
//!   `skipped`. They are `skipped` too, each saying which it was, when git isn't on `PATH`,
//!   can't be started, or doesn't answer within [`GIT_RUN_LIMIT`]: the repository isn't at fault,
//!   and the diagnostics check `git_floor` alone reports the first two.
//! - `git.core_longpaths` and `git.lfs_setlockablereadonly` (CORE-040, ARCH-085): `ok` when the
//!   repository's own config (`git config --local`) already says `true` and `false`; otherwise
//!   `fix` sets them there (`fixed`), and without `fix` they are a `problem`.
//! - `git.core_autocrlf`: report only. When the effective `core.autocrlf` is `true` or `input`
//!   it is a `problem`; this tool never changes it, whatever `fix` says and whoever calls it (an
//!   agent-callable tool doesn't change persistent git config without the person's
//!   confirmation; `lil doctor` asks, then sets it itself).
//! - `gitignore.entries` and `gitattributes.entries`: the five `.gitignore` entries and
//!   `projects/** -text`, appended through the store when missing (CORE-040 clarification).
//! - `lfs.baseline` (ARCH-086): `ok` when `.gitattributes` has the LFS baseline block (its begin
//!   line, then its end line; the lines inside aren't compared). Without either marker line it
//!   is a `problem` whose check names the offer `lfs_baseline`; only that offer appends the block
//!   (as [`Writer::Doctor`]'s write), which `lil doctor` lists after you answer y. One marker
//!   without the other, or the two out of order, is a `problem` to repair by hand.
//! - `git.pre_commit` (ARCH-086; P4b-R31): `ok` when `.git\hooks\pre-commit` is the suite's
//!   hook (line 2 is `# lilith-pre-commit v1`); `info` "another hook is installed" when another
//!   hook is there or `core.hooksPath` is set (read with git's normal scopes); `info` with no
//!   offer when `.git` is a file (a linked worktree, whose hooks live in the main repository);
//!   otherwise a `problem` naming the offer `pre_commit`, the only way the hook is written
//!   (create-new, through `fsops::write_git_hook_new`). `skipped` without a repository.
//! - `git.plain_binaries` (`info`; ARCH-086): the tracked files of the baseline's classes whose
//!   blob isn't a git-lfs pointer (`git ls-files` with the rows as pathspecs, case-insensitive
//!   when the repository's `core.ignorecase` is true, one
//!   `git cat-file --batch-check` for the sizes, the blobs under 1 KiB read for the pointer
//!   test), at most 200 named, with `git lfs migrate import --include="<patterns>" --everything`
//!   for the classes found. It never runs it, and never fetches (`GIT_NO_LAZY_FETCH=1`): in a
//!   partial clone the files whose content isn't here are counted as unchecked. Replace refs
//!   are ignored (`GIT_NO_REPLACE_OBJECTS=1`). `skipped` without a repository or `git` on
//!   `PATH`.
//! - `sealed.readonly` (CORE-026): a sealed file (a `hashes` entry of a `v<semver>/` folder that
//!   holds `manifest.snapshot.json`) without the read-only attribute gets it back with `fix`
//!   when its SHA-256 matches the manifest (a clone or checkout drops the attribute); one that
//!   doesn't match is a human edit, listed and left as it is. A git-lfs pointer whose `oid` is
//!   the recorded hash is not fetched yet, not edited (ARCH-085): named and left writable. A
//!   cloud-only placeholder is never read (that would download it): named as cloud-only.
//! - `workspace.volume`: a network or cloud volume, or one without stable file IDs; `skipped`
//!   when neither can be told.
//! - `workspace.watcher`: a workspace served without a folder watch (Task 11).
//! - `workspace.orphans`, `workspace.needs_repair`, `workspace.missing` (CORE-038): listed,
//!   never fixed automatically. An orphan in a sealed version folder or a workspace data folder,
//!   where nothing is moved, is listed apart.
//! - `legacy.names` (owner question 1): a workspace from before the rename that still uses the
//!   legacy workspace file (`LEGACY_WORKSPACE_FILE`), the legacy hint
//!   (`LEGACY_WORKSPACE_DIR`'s `state.json`) or legacy refs (`LEGACY_SCHEME`) in its asset
//!   manifests is a `problem`. Only the offer `legacy_names` renames them ([`rename_legacy`]):
//!   `lil doctor` lists it after the person typed `y`, and the core refuses it from an agent or a
//!   non-interactive session (`caller.not_allowed`). `fix` alone never renames anything.
//! - `legacy.sealed_refs`: sealed, read-only `manifest.snapshot.json` files that hold legacy
//!   refs are never rewritten (`info`; `skipped` right after a rename), and those refs still
//!   read. `legacy.unreadable` (`info`): manifests that can't be read now (cloud-only) and
//!   folders that can't be listed, not checked and never edited; the rest of the rename goes on.
//!   `legacy.stray_file` (`info`):
//!   both workspace files are there; the legacy one is never touched. Only the ref fields
//!   (`inputs[].ref`, `pinned_inputs[].ref`) are rewritten, never other text.
//! - `claude.rules` (AI-110, AI-114): whether the workspace's `.claude/settings.json` has a
//!   Claude Code permission rule for every tool the core registers, in both of Claude
//!   Code's names for it (`mcp__plugin_worldwright_lil__<tool>` in your sessions,
//!   `mcp__lil__<tool>` in Engine A; `<tool>` lowered, `.` as `_`), plus `lil-mcp`'s own
//!   `lil_status`: `allow` for `read` and `write` tools, `ask` for `destructive` and `exec`
//!   ones. A rule you placed yourself, in `allow`, `ask` or `deny`, counts as there and is never
//!   moved. Missing rules are `info`; only the offer `claude_rules` adds them, keeping
//!   everything else in the file, and `lil doctor` lists it after you answer y. A file that is
//!   not a JSON object is a `problem` and is left as it is.
//! - `instruction.files` (`info`; CORE-040), only when there are any: every path Claude Code
//!   loads as instructions or settings (a file, link or empty folder under a component named
//!   `CLAUDE*.md`, `AGENTS.md`, `.claude` or `.mcp.json`; `.trash/` included, since a file there
//!   can still be read), except AI-114's own `.claude/settings.json` at the root and anything in
//!   a `.git` folder. Links are listed, never followed. At most 200 paths are named, then "and
//!   N more". Nothing is changed.
//! - `instruction.workspace_folder` (`problem`; CORE-040), only when it applies: the workspace
//!   folder itself has such a component (registered before the workspace tools refused one),
//!   so every write the core makes in it lands in a folder Claude Code reads. The detail names
//!   the folder and says to move the workspace out of it. Nothing is changed.
//! - The backup checks (OPS-103; Appendix L "`lil doctor`'s backup checks"), last, in a core
//!   that serves backups ([`Backups::doctor_checks`]): `backup.restic`, the tool against its
//!   pin; `backup.destinations` (`warning`) when there is no backup drive; one
//!   `backup.drive.<destination id>` per drive; and `backup.age`, the workspace's newest backup. A
//!   `warning` is worth a look, and nothing fails.
//!
//! **A check that couldn't look at everything**, and found no problem in the rest, is `skipped`
//! and names what it couldn't look at: a file, a folder, the index, a cloud-only manifest. It is
//! no pass, so it closes no finding of the check, and no problem, so it opens none (Appendix M
//! "Diagnostics checks"). While the workspace folder itself can't be listed, that is every
//! check of the workspace ([`folder_gone`]); the backup checks still run, as they look at the
//! drives.
//!
//! Git runs go through [`Store::git`](crate::store::Store::git) with the core's git
//! environment, `GIT_OPTIONAL_LOCKS=0` and `--no-optional-locks`, so a check never takes a git
//! lock (QA-108). Every config value a pass looks at comes from one run at its start
//! ([`Store::repo_config`](crate::store::Store::repo_config)), so a pass that only reports makes
//! at most four. A second run changes nothing (QA-060).
//!
//! **Named checks** (QA-108; Appendix M "Diagnostics checks"): each id above is a check of its
//! own ([`CHECK_IDS`]). [`DoctorChecks::run`] runs one in the default workspace as
//! `workspace.doctor {fix: false}` does, so it changes nothing; Diagnostics' checks registry
//! runs them by themselves and for `diagnostics.check_run`. A check that `workspace.doctor`
//! leaves out when it doesn't apply (`legacy.unreadable`, `legacy.stray_file`,
//! `legacy.sealed_refs`, `instruction.*`) is `ok` there, saying so. The backup checks are named
//! checks too ([`BACKUP_CHECK_IDS`]; [`DoctorChecks::backup`]): one runs alone, so asking for the
//! tool opens no drive, and none needs the workspace's folder.

use std::collections::HashSet;
use std::ffi::OsString;
use std::future::Future;
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use lil_platform::fs::Probe;
use lil_platform::names::{
    LEGACY_WORKSPACE_DIR, LEGACY_WORKSPACE_FILE, WORKSPACE_DIR, WORKSPACE_FILE,
};
use lil_platform::timing;
use lil_protocol::lowering::mcp_name;
use lil_protocol::words::{counted, is_are};
use lil_protocol::{CallerKind, EffectClass, ErrorBody, ToolDescriptor, codes};
use lil_schema::{AssetRef, LEGACY_SCHEME, Manifest, SCHEME, Version, bare_sha256};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::backup_tools::{Backups, DRIVE_CHECK, DoctorLine};
use super::registry::{CallCtx, Registry, typed_tool};
use super::workspace_tools::{
    GITATTRIBUTES_ENTRY, GITIGNORE_ENTRIES, HookState, LFS_BEGIN, LFS_CLASSES, LFS_END, LfsBlock,
    WORKSPACE_MODULE, hook_state, lfs_block, with_lfs_block, with_lines, write_hook,
};
use crate::events::{Op, PlacedSink};
use crate::index::FileState;
use crate::projects::active::STATE_JSON;
use crate::session::Session;
use crate::store::git_config::{
    GIT_FLOOR, GIT_RUN_LIMIT, GitFailure, GitRunError, RepoConfig, timed_pass,
};
use crate::store::versions::SNAPSHOT;
use crate::store::write::Expect;
use crate::store::{
    DOCTOR_EXEMPT_PATH, OrphanWalk, Store, StoreError, Writer, WsPath, fsops,
    instruction_component, names_instruction, path_key,
};
use crate::workspace::{OpenWorkspace, WorkspaceHub, synced, volume_warnings};

const DOCTOR_DESCRIPTION: &str = "Check the session's workspace and repair what is safe to \
    repair: the git repository's core.longpaths=true and lfs.setlockablereadonly=false (in the \
    repository's own config), the .gitignore and .gitattributes entries, and the read-only \
    attribute of sealed files whose bytes still match their manifest. It also reports, without \
    changing anything, a missing LFS baseline block in .gitattributes or pre-commit size guard \
    (added only through the lfs_baseline and pre_commit offers), binaries committed outside \
    Git LFS, an inherited core.autocrlf, sealed files edited outside the suite, a \
    network, cloud or ID-less volume, a missing folder watch, orphans, manifests that need \
    repair, missing files and missing Claude Code permission rules for the suite's tools in \
    .claude/settings.json. Last come the backup checks: restic against its pin, each backup \
    drive and its backups, and the newest backup's age. With fix false nothing is changed, \
    except that opening a drive's backups may write restic's cache and, on a backup drive, \
    restic's lock files. Running it twice changes nothing the second time.";

/// The `ok` state.
const OK: &str = "ok";
/// The `fixed` state.
const FIXED: &str = "fixed";
/// The `problem` state.
pub(crate) const PROBLEM: &str = "problem";
/// The `info` state: worth knowing, nothing to do.
const INFO: &str = "info";
/// The `skipped` state: left as it is on purpose.
const SKIPPED: &str = "skipped";

/// Every doctor check's id, in the order `workspace.doctor` reports them (module docs): the
/// workspace checks of the diagnostics checks registry (QA-108).
pub const CHECK_IDS: [&str; 22] = [
    "git.repository",
    "git.core_longpaths",
    "git.lfs_setlockablereadonly",
    "git.core_autocrlf",
    "gitignore.entries",
    "gitattributes.entries",
    "lfs.baseline",
    "git.pre_commit",
    "git.plain_binaries",
    "sealed.readonly",
    "workspace.volume",
    "workspace.watcher",
    "workspace.orphans",
    "workspace.needs_repair",
    "workspace.missing",
    "legacy.names",
    "legacy.unreadable",
    "legacy.stray_file",
    "legacy.sealed_refs",
    "claude.rules",
    "instruction.workspace_folder",
    "instruction.files",
];

/// The backup checks' ids in the registry, in `workspace.doctor`'s order after [`CHECK_IDS`]:
/// `backup.drive` is every drive's, `backup.drive.<destination id>` each.
pub const BACKUP_CHECK_IDS: [&str; 4] = [
    "backup.restic",
    "backup.destinations",
    "backup.drive",
    "backup.age",
];

/// Git's global option that skips the operations that take optional locks (QA-108).
const NO_OPTIONAL_LOCKS: &str = "--no-optional-locks";

/// `workspace.doctor`'s arguments.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DoctorArgs {
    /// Repair what is safe to repair (git config, ignore and attribute entries, the read-only
    /// attribute of unchanged sealed files). False only reports.
    pub fix: bool,
    /// Repairs that run only when listed here, which `lil doctor` does after the person answers
    /// y. Refused from an agent or a non-interactive session.
    #[serde(default)]
    pub offers: Vec<DoctorOffer>,
}

/// A repair `workspace.doctor` runs only when the call lists it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DoctorOffer {
    /// Rename the workspace's names from before the rename ([`rename_legacy`]).
    LegacyNames,
    /// Add the missing Claude Code permission rules to `.claude/settings.json`
    /// ([`claude_rules_check`]).
    ClaudeRules,
    /// Append the LFS baseline block to `.gitattributes` ([`lfs_check`]).
    LfsBaseline,
    /// Install the pre-commit size guard in `.git\hooks` ([`pre_commit_check`]).
    PreCommit,
}

/// One check's outcome.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DoctorCheck {
    /// The check, for example `git.core_longpaths`.
    pub id: String,
    /// One of six states: `ok` (nothing to do), `fixed` (repaired by this run), `problem`
    /// (needs you; the detail says what to do), `warning` (worth a look; nothing fails), `info`
    /// (worth knowing, nothing to do) or `skipped` (left as it is on purpose).
    pub state: String,
    /// What was found or done, in plain words; a `problem` says ` — <what to do>`. A path, a
    /// list of paths or an error that may name one comes last on its line, after `: `, so the
    /// path cut of the diagnostics store, which runs to the end of a line, keeps the advice
    /// (Appendix M "App reports").
    pub detail: String,
    /// The offer that fixes it (`lfs_baseline`, `pre_commit`), which `lil doctor` lists after
    /// you answer y; absent when no offer does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offer: Option<String>,
}

impl DoctorCheck {
    fn new(id: &str, state: &str, detail: impl Into<String>) -> DoctorCheck {
        DoctorCheck {
            id: id.to_string(),
            state: state.to_string(),
            detail: detail.into(),
            offer: None,
        }
    }

    /// [`DoctorCheck::new`], fixed by `offer`.
    fn offering(id: &str, state: &str, detail: impl Into<String>, offer: &str) -> DoctorCheck {
        DoctorCheck {
            offer: Some(offer.to_string()),
            ..DoctorCheck::new(id, state, detail)
        }
    }
}

#[derive(Debug, Serialize, JsonSchema)]
struct DoctorResult {
    checks: Vec<DoctorCheck>,
}

/// Where `workspace.doctor`'s results go (QA-108, QA-114): Diagnostics, which verifies the
/// finding of each check that passes. `tools` defines it so that it names no `diagnostics`
/// type; `server` fills the slot ([`super::AssetServices::doctor_results`]).
pub trait DoctorResults: Send + Sync {
    /// One `workspace.doctor` pass in the workspace `workspace_id` reported `checks`.
    fn reported(&self, workspace_id: &str, checks: &[DoctorCheck]);
}

/// The late-bound [`DoctorResults`] slot.
pub type DoctorResultsSlot = Arc<OnceLock<Arc<dyn DoctorResults>>>;

/// What the tool keeps: the core's probe and git environment (with `GIT_OPTIONAL_LOCKS=0`), how
/// long one git run may take, every registered tool's descriptor (set once every tool is
/// registered), where its results go, and the backup services (set when the backup tools are
/// registered; empty in a core that serves none).
struct Doctor {
    probe: Arc<dyn Probe>,
    git_env: Arc<Vec<(OsString, OsString)>>,
    git_limit: Duration,
    tools: Arc<OnceLock<Vec<ToolDescriptor>>>,
    results: DoctorResultsSlot,
    backups: Arc<OnceLock<Arc<Backups>>>,
}

impl Doctor {
    fn new(
        probe: Arc<dyn Probe>,
        git_env: &[(OsString, OsString)],
        tools: Arc<OnceLock<Vec<ToolDescriptor>>>,
        results: DoctorResultsSlot,
        backups: Arc<OnceLock<Arc<Backups>>>,
    ) -> Doctor {
        let mut env = git_env.to_vec();
        env.push(("GIT_OPTIONAL_LOCKS".into(), "0".into()));
        Doctor {
            probe,
            git_env: Arc::new(env),
            git_limit: GIT_RUN_LIMIT,
            tools,
            results,
            backups,
        }
    }
}

/// What one `workspace.doctor` pass does beside reporting: `fix`, and the offers it runs.
struct Pass {
    fix: bool,
    rename: bool,
    rules: bool,
    lfs: bool,
    hook: bool,
    who: Writer,
}

impl Pass {
    /// `workspace.doctor {fix: false}`: it changes nothing.
    const REPORT_ONLY: Pass = Pass {
        fix: false,
        rename: false,
        rules: false,
        lfs: false,
        hook: false,
        who: Writer::Other,
    };
}

/// The doctor's named checks (module docs), for Diagnostics' checks registry: run one at a
/// time in the default workspace, changing nothing.
#[derive(Clone)]
pub struct DoctorChecks {
    doctor: Arc<Doctor>,
    hub: Arc<WorkspaceHub>,
}

impl std::fmt::Debug for DoctorChecks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DoctorChecks").finish_non_exhaustive()
    }
}

impl DoctorChecks {
    /// The named checks over `hub`'s default workspace, with the core's probe, its git
    /// environment and the registered tools (as [`register_doctor_tools`] keeps them).
    pub fn new(
        hub: Arc<WorkspaceHub>,
        probe: Arc<dyn Probe>,
        git_env: &[(OsString, OsString)],
        tools: Arc<OnceLock<Vec<ToolDescriptor>>>,
    ) -> DoctorChecks {
        DoctorChecks {
            doctor: Arc::new(Doctor::new(
                probe,
                git_env,
                tools,
                DoctorResultsSlot::default(),
                Arc::default(),
            )),
            hub,
        }
    }

    /// These checks with `limit` for each git run, in place of [`GIT_RUN_LIMIT`].
    #[must_use]
    pub fn with_git_limit(self, limit: Duration) -> DoctorChecks {
        self.with(|d| d.git_limit = limit)
    }

    /// These checks with the backup services' slot ([`Registry::backups`]), for the backup
    /// checks.
    #[must_use]
    pub fn with_backups(self, backups: Arc<OnceLock<Arc<Backups>>>) -> DoctorChecks {
        self.with(|d| d.backups = backups)
    }

    fn with(mut self, set: impl FnOnce(&mut Doctor)) -> DoctorChecks {
        let mut doctor = Doctor {
            probe: self.doctor.probe.clone(),
            git_env: self.doctor.git_env.clone(),
            git_limit: self.doctor.git_limit,
            tools: self.doctor.tools.clone(),
            results: self.doctor.results.clone(),
            backups: self.doctor.backups.clone(),
        };
        set(&mut doctor);
        self.doctor = Arc::new(doctor);
        self
    }

    /// Runs the backup check `id` alone (module docs): the drives are looked at, not the
    /// workspace's folder. The default workspace's id comes with `backup.age`'s result, which is
    /// about it.
    ///
    /// # Errors
    /// The check couldn't start, `skipped`: the core serves no backups, or `backup.age` has no
    /// default workspace.
    pub async fn backup(&self, id: &str) -> Result<(Option<String>, DoctorCheck), DoctorCheck> {
        let cant_start = |why| Err(DoctorCheck::new(id, SKIPPED, why));
        let Some(backups) = self.doctor.backups.get() else {
            return cant_start("this core serves no backups; skipped");
        };
        let about = if id == "backup.age" {
            let Some(workspace) = self.hub.default_id() else {
                return cant_start("no default workspace; skipped");
            };
            Some(workspace)
        } else {
            None
        };
        let line = backups.doctor_check(id, about.as_deref()).await;
        Ok((
            about,
            DoctorCheck::new(&line.id, line.taken_as, line.detail),
        ))
    }

    /// The ids of the drives' checks now (`backup.drive.<destination id>`); `None` when they can't
    /// be told: the list of drives can't be read, or the core serves no backups (yet).
    pub fn backup_drives(&self) -> Option<Vec<String>> {
        let drives = self.doctor.backups.get()?.doctor_drives()?;
        Some(drives.iter().map(|d| format!("{DRIVE_CHECK}{d}")).collect())
    }

    /// Runs check `id` ([`CHECK_IDS`]) in the default workspace as `workspace.doctor {fix:
    /// false}` does: it changes nothing. `shared` is what the pass's earlier checks read, a new
    /// one for a check on its own. The workspace's id comes with the result.
    ///
    /// # Errors
    /// The check couldn't start, `skipped`: there is no default workspace, it can't be opened, or
    /// its folder can't be listed.
    pub async fn run(
        &self,
        id: &str,
        shared: &mut SharedReads,
    ) -> Result<(String, DoctorCheck), DoctorCheck> {
        let open = self.default_open(id).await?;
        if shared.workspace != open.ws.id {
            *shared = SharedReads {
                workspace: open.ws.id.clone(),
                after: shared.after,
                ..SharedReads::default()
            };
        }
        let check = timed_pass(id, Box::pin(named_check(&self.doctor, &open, id, shared)))
            .await
            .unwrap_or_else(|| DoctorCheck::new(id, SKIPPED, "no such doctor check; skipped"));
        Ok((open.ws.id.clone(), check))
    }

    /// The tools whose Claude Code rules the `claude_rules` offer would add to the default
    /// workspace's settings now, by their suite names (`asset.get`; `lil_status` as it is):
    /// the default workspace's folder, then those to allow and those to ask about, sorted; a
    /// tool counts when either of its two rules is missing. `Err` says why the settings can't
    /// be read.
    pub async fn claude_rules_missing(
        &self,
    ) -> Result<(std::path::PathBuf, Vec<String>, Vec<String>), String> {
        let open = self
            .default_open("claude.rules")
            .await
            .map_err(|skipped| skipped.detail)?;
        let rel = WsPath::parse(CLAUDE_SETTINGS).expect("the doctor's file names are valid");
        let text = match open.store.read(&rel).await {
            Ok(Some(bytes)) => String::from_utf8(bytes).map_err(|_| {
                format!("The Claude Code settings file is not UTF-8 text: {CLAUDE_SETTINGS}")
            })?,
            Ok(None) => String::new(),
            Err(e) => {
                return Err(format!(
                    "The Claude Code settings file can't be read ({e}): {CLAUDE_SETTINGS}"
                ));
            }
        };
        let placed = placed_rules(&text).ok_or_else(|| {
            format!(
                "The Claude Code settings file is not a JSON object with permissions lists: \
                 {CLAUDE_SETTINGS}"
            )
        })?;
        let tools = self.doctor.tools.get().map_or(&[][..], Vec::as_slice);
        let (allow, ask) = claude_rules(tools);
        let suite_name = |lowered: &str| {
            tools
                .iter()
                .find(|t| mcp_name(&t.name) == lowered)
                .map_or_else(|| lowered.to_string(), |t| t.name.clone())
        };
        let names = |rules: Vec<String>| {
            let mut names: Vec<String> = rules
                .into_iter()
                .filter(|rule| !placed.contains(rule))
                .filter_map(|rule| {
                    CLAUDE_TOOL_PREFIXES
                        .iter()
                        .find_map(|p| rule.strip_prefix(p).map(suite_name))
                })
                .collect();
            names.sort();
            names.dedup();
            names
        };
        Ok((open.ws.path.clone(), names(allow), names(ask)))
    }

    /// Runs `offer` in the default workspace, written as `caller`'s, as `workspace.doctor {fix:
    /// false, offers: [offer]}` does (a Diagnostics fix, QA-112): the result of the check it
    /// fixes ([`DoctorOffer::check`]). `skipped` when there is no default workspace or it can't
    /// be opened. Who may run an offer is the caller's to check ([`offers_allowed`]).
    pub async fn offer(&self, offer: DoctorOffer, caller: &CallerKind) -> DoctorCheck {
        let id = offer.check();
        let open = match self.default_open(id).await {
            Ok(open) => open,
            Err(skipped) => return skipped,
        };
        let (d, store) = (&self.doctor, &open.store);
        match offer {
            DoctorOffer::LfsBaseline => lfs_check(store, true).await,
            DoctorOffer::PreCommit => {
                pre_commit_check(store, &read_config(d, store).await, true).await
            }
            DoctorOffer::ClaudeRules => {
                let tools = d.tools.get().map_or(&[][..], Vec::as_slice);
                claude_rules_check(store, tools, true).await
            }
            DoctorOffer::LegacyNames => match legacy_group(&open, true, Writer::of(caller)).await {
                Err(names) => names,
                Ok(checks) => checks
                    .into_iter()
                    .find(|c| c.id == id)
                    .unwrap_or_else(|| DoctorCheck::new(id, OK, "nothing to rename")),
            },
        }
    }

    /// The orphans' work over the same workspaces (CORE-038; `orphan_put_back` and
    /// `orphan_trash`, Diagnostics' fixes of `store.orphan`).
    pub fn orphans(&self) -> super::OrphanWork {
        super::OrphanWork::new(self.hub.clone())
    }

    /// The default workspace's id, the subject of its `workspace:` place.
    pub fn default_id(&self) -> Option<String> {
        self.hub.default_id()
    }

    /// The folder of workspace `id`, open now or the default one, as a fix's confirmation
    /// names it; `None` when it is neither.
    pub fn folder_of(&self, id: &str) -> Option<std::path::PathBuf> {
        self.hub
            .opened()
            .into_iter()
            .map(|w| w.ws.clone())
            .chain(self.hub.default_ref())
            .find(|w| w.id == id)
            .map(|w| w.path)
    }

    /// The default workspace, open and its folder there; else check `id`'s `skipped` result
    /// saying why.
    async fn default_open(&self, id: &str) -> Result<Arc<OpenWorkspace>, DoctorCheck> {
        let Some(ws) = self.hub.default_ref() else {
            return Err(DoctorCheck::new(
                id,
                SKIPPED,
                "no default workspace; skipped",
            ));
        };
        let open = self.hub.open(&ws).await.map_err(|e| {
            DoctorCheck::new(
                id,
                SKIPPED,
                format!(
                    "the default workspace can't be opened: {}; skipped",
                    e.message
                ),
            )
        })?;
        match folder_gone(&open).await {
            Some(why) => Err(DoctorCheck::new(id, SKIPPED, why)),
            None => Ok(open),
        }
    }
}

/// Why no check of `open` can look at anything: its folder can't be listed (its drive is
/// unplugged, or it was moved or removed while the core keeps it open). `None` when it can.
async fn folder_gone(open: &OpenWorkspace) -> Option<String> {
    let root = lil_platform::fs::long_path(&open.ws.path);
    let listed = tokio::task::spawn_blocking(move || std::fs::read_dir(root).map(drop))
        .await
        .unwrap_or_else(|e| Err(std::io::Error::other(e)));
    let e = listed.err()?;
    Some(format!(
        "this wasn't checked: the workspace folder can't be read — connect its drive or put the \
         folder back, then run lil doctor again; skipped: {e}"
    ))
}

impl DoctorOffer {
    /// The check the offer fixes.
    pub const fn check(self) -> &'static str {
        match self {
            DoctorOffer::LegacyNames => "legacy.names",
            DoctorOffer::ClaudeRules => "claude.rules",
            DoctorOffer::LfsBaseline => "lfs.baseline",
            DoctorOffer::PreCommit => "git.pre_commit",
        }
    }
}

/// What the checks of one pass share, so that a pass reads each once: the repository's config,
/// and the results of checks computed together, each taken once.
#[derive(Default)]
pub struct SharedReads {
    /// The workspace they are of.
    workspace: String,
    /// How many check runs and `workspace.doctor` reports there had been when they were made:
    /// one since then may have read anew, so they are dropped (`Diagnostics::run_one`).
    pub(crate) after: u64,
    config: Option<ConfigRead>,
    computed: Vec<DoctorCheck>,
}

/// Check `id` alone, as a report-only pass gives it (module docs): the checks it is computed
/// with run too, and `shared` keeps their results for the rest of the pass. `None` for an id
/// that is no doctor check.
async fn named_check(
    d: &Doctor,
    open: &OpenWorkspace,
    id: &str,
    shared: &mut SharedReads,
) -> Option<DoctorCheck> {
    let pass = &Pass::REPORT_ONLY;
    let store = &open.store;
    if let Some(at) = shared.computed.iter().position(|c| c.id == id) {
        return Some(shared.computed.swap_remove(at));
    }
    if id.starts_with("git.") && shared.config.is_none() {
        shared.config = Some(read_config(d, store).await);
    }
    let config = shared.config.as_ref().unwrap_or(&None);
    let together = match id {
        "git.repository"
        | "git.core_longpaths"
        | "git.lfs_setlockablereadonly"
        | "git.core_autocrlf" => git_checks(d, store, config, false).await,
        "workspace.needs_repair" | "workspace.missing" => index_checks(open).await,
        "legacy.names" | "legacy.unreadable" | "legacy.stray_file" | "legacy.sealed_refs" => {
            let found = legacy_group(open, false, pass.who).await;
            let unchecked = found.is_err();
            let mut checks = found.unwrap_or_else(|names| vec![names]);
            for id in [
                "legacy.unreadable",
                "legacy.stray_file",
                "legacy.sealed_refs",
            ] {
                if unchecked {
                    let why = "the names from before the rename can't be checked; skipped";
                    checks.push(DoctorCheck::new(id, SKIPPED, why));
                } else if !checks.iter().any(|c| c.id == id) {
                    checks.push(not_there(id));
                }
            }
            checks
        }
        "gitignore.entries" | "gitattributes.entries" => {
            vec![file_entries(store, id, pass).await]
        }
        "lfs.baseline" => vec![lfs_check(store, false).await],
        "git.pre_commit" => vec![pre_commit_check(store, config, false).await],
        "git.plain_binaries" => vec![plain_binaries_check(d, store, config).await],
        "sealed.readonly" => vec![sealed_check(d, open, false).await],
        "workspace.volume" => vec![volume_check(d, &open.ws.path)],
        "workspace.watcher" => vec![watcher_check(open)],
        "workspace.orphans" => vec![orphans_check(open).await],
        "claude.rules" => {
            let tools = d.tools.get().map_or(&[][..], Vec::as_slice);
            vec![claude_rules_check(store, tools, false).await]
        }
        "instruction.workspace_folder" => {
            vec![instruction_folder_check(open).unwrap_or_else(|| not_there(id))]
        }
        "instruction.files" => {
            vec![
                instruction_check(open)
                    .await
                    .unwrap_or_else(|| not_there(id)),
            ]
        }
        _ => return None,
    };
    shared.computed.extend(together);
    let at = shared.computed.iter().position(|c| c.id == id)?;
    Some(shared.computed.swap_remove(at))
}

/// `ok` for a check that `workspace.doctor` leaves out when it doesn't apply (module docs).
fn not_there(id: &str) -> DoctorCheck {
    let detail = match id {
        "legacy.unreadable" => "every manifest could be read for names from before the rename",
        "legacy.stray_file" => "the workspace has no workspace file from before the rename",
        "legacy.sealed_refs" => "no sealed snapshot keeps refs from before the rename",
        "instruction.workspace_folder" => {
            "the workspace folder isn't in a folder Claude Code reads as instructions or settings"
        }
        _ => "no path Claude Code loads as instructions or settings",
    };
    DoctorCheck::new(id, OK, detail)
}

/// Registers `workspace.doctor` on `reg`. `git_env` is added to every `git` it runs; its
/// results go to `results` once that is filled.
pub fn register_doctor_tools(
    reg: &mut Registry,
    probe: Arc<dyn Probe>,
    git_env: Arc<Vec<(OsString, OsString)>>,
    results: DoctorResultsSlot,
) {
    let doctor = Arc::new(Doctor::new(
        probe,
        &git_env,
        reg.all_tools(),
        results,
        reg.backups(),
    ));
    reg.register(typed_tool(
        "workspace.doctor",
        DOCTOR_DESCRIPTION,
        EffectClass::Write,
        WORKSPACE_MODULE,
        move |ctx, args: DoctorArgs| {
            let d = doctor.clone();
            Box::pin(async move { run(&d, ctx, args).await })
        },
    ));
}

async fn run(
    d: &Doctor,
    ctx: &CallCtx,
    args: DoctorArgs,
) -> Result<(DoctorResult, String), ErrorBody> {
    let open = ctx.workspace()?.clone();
    let pass = Pass {
        fix: args.fix,
        rename: args.offers.contains(&DoctorOffer::LegacyNames),
        rules: args.offers.contains(&DoctorOffer::ClaudeRules),
        lfs: args.offers.contains(&DoctorOffer::LfsBaseline),
        hook: args.offers.contains(&DoctorOffer::PreCommit),
        who: Writer::of(&ctx.session.caller),
    };
    if !args.offers.is_empty() {
        refuse_offers(ctx)?;
    }
    let (mut checks, backups) = timed_pass(
        "workspace.doctor",
        Box::pin(async {
            let checks = match folder_gone(&open).await {
                Some(why) => CHECK_IDS
                    .iter()
                    .map(|id| DoctorCheck::new(id, SKIPPED, why.as_str()))
                    .collect(),
                None => every_check(d, &open, &pass).await,
            };
            // Last, and also without the workspace's folder: they look at the drives.
            let backups = step("backup.restic", backup_checks(d, &open)).await;
            (checks, backups)
        }),
    )
    .await;
    if let Some(results) = d.results.get() {
        let mut told = checks.clone();
        for line in &backups {
            told.push(DoctorCheck::new(&line.id, line.taken_as, &*line.detail));
        }
        let ran = |id: &str| backups.iter().any(|line| line.id == id);
        // Left out when there is a drive: the list was read, which is this check's pass.
        if ran("backup.age") && !ran("backup.destinations") {
            told.push(DoctorCheck::new("backup.destinations", OK, ""));
        }
        results.reported(&open.ws.id, &told);
    }
    let printed = |line: DoctorLine| DoctorCheck::new(&line.id, line.state, line.detail);
    checks.extend(backups.into_iter().map(printed));
    let count = |state: &str| checks.iter().filter(|c| c.state == state).count();
    let summary = format!(
        "{} ok, {} fixed, {} problem(s), {} skipped",
        count(OK),
        count(FIXED),
        count(PROBLEM),
        count(SKIPPED)
    );
    Ok((DoctorResult { checks }, summary))
}

/// Every check of one `workspace.doctor` pass, in order (module docs).
async fn every_check(d: &Doctor, open: &OpenWorkspace, pass: &Pass) -> Vec<DoctorCheck> {
    let store = &open.store;
    let config = step("git.repository", read_config(d, store)).await;
    let mut checks = git_checks(d, store, &config, pass.fix).await;
    for id in ["gitignore.entries", "gitattributes.entries"] {
        checks.push(step(id, file_entries(store, id, pass)).await);
    }
    checks.push(step("lfs.baseline", lfs_check(store, pass.lfs)).await);
    checks.push(
        step(
            "git.pre_commit",
            pre_commit_check(store, &config, pass.hook),
        )
        .await,
    );
    checks.push(
        step(
            "git.plain_binaries",
            plain_binaries_check(d, store, &config),
        )
        .await,
    );
    checks.push(step("sealed.readonly", sealed_check(d, open, pass.fix)).await);
    checks.push(step("workspace.volume", async { volume_check(d, &open.ws.path) }).await);
    checks.push(watcher_check(open));
    checks.push(step("workspace.orphans", orphans_check(open)).await);
    // The two from the index, computed together, and the legacy ones.
    checks.extend(step("workspace.needs_repair", index_checks(open)).await);
    checks.extend(step("legacy.names", legacy_checks(open, pass.rename, pass.who)).await);
    let tools = d.tools.get().map_or(&[][..], Vec::as_slice);
    checks.push(step("claude.rules", claude_rules_check(store, tools, pass.rules)).await);
    checks.extend(instruction_folder_check(open));
    checks.extend(step("instruction.files", instruction_check(open)).await);
    checks
}

/// The backup checks ([`Backups::doctor_checks`]), last in a pass (module docs); none in a core
/// that serves no backups.
async fn backup_checks(d: &Doctor, open: &OpenWorkspace) -> Vec<DoctorLine> {
    match d.backups.get() {
        Some(backups) => backups.doctor_checks(&open.ws.id).await,
        None => Vec::new(),
    }
}

/// Runs the pass's check `id` and logs how long it took ([`timing`]).
async fn step<T>(id: &str, check: impl Future<Output = T>) -> T {
    timing::timed("check", id, check).await
}

/// `gitignore.entries` or `gitattributes.entries` ([`lines_check`]).
async fn file_entries(store: &Store, id: &str, pass: &Pass) -> DoctorCheck {
    let (file, lines): (&str, &[&str]) = if id == "gitignore.entries" {
        (".gitignore", &GITIGNORE_ENTRIES)
    } else {
        (".gitattributes", &[GITATTRIBUTES_ENTRY])
    };
    lines_check(store, file, id, lines, pass.fix, pass.who).await
}

/// Whether `session` may run an offer: only the person's, from `lil` (whose `lil doctor` asks
/// first) or the app, in an interactive session; never an agent's (`mcp`, `assistant`). A
/// Diagnostics fix that is an offer follows the same rule (QA-112).
pub fn offers_allowed(session: &Session) -> bool {
    let person = matches!(session.caller, CallerKind::Cli | CallerKind::Ui(_));
    person && !session.non_interactive
}

/// An offer runs only for the person ([`offers_allowed`]). An agent's call or a
/// non-interactive session is `caller.not_allowed`, and nothing runs.
fn refuse_offers(ctx: &CallCtx) -> Result<(), ErrorBody> {
    if offers_allowed(&ctx.session) {
        return Ok(());
    }
    Err(ErrorBody::new(
        &codes::CALLER_NOT_ALLOWED,
        "workspace.doctor's offers run only from lil doctor in a terminal (or the app), after \
         you answer y; this session can't run them. Nothing was changed.",
        ctx.trace_id.clone(),
    ))
}

// ---------------------------------------------------------------------------------------------
// Git.
// ---------------------------------------------------------------------------------------------

/// What a pass's one read of the repository's config gave ([`Store::repo_config`]); `None`
/// when the workspace isn't a git repository.
type ConfigRead = Option<Result<RepoConfig, GitFailure>>;

async fn read_config(d: &Doctor, store: &Store) -> ConfigRead {
    // One that can't be looked at is git's to judge.
    if matches!(store.root().join(".git").try_exists(), Ok(false)) {
        return None;
    }
    Some(store.repo_config(&d.git_env, d.git_limit).await)
}

/// Check `id` when git gave no answer: it wasn't looked at, so it is `skipped` (module docs).
fn git_silent(id: &str, e: &GitRunError) -> DoctorCheck {
    let detail = match e {
        GitRunError::Missing => "this wasn't checked: git isn't on PATH — install Git for \
             Windows, then run lil doctor again; skipped"
            .to_string(),
        GitRunError::Start(e) => format!(
            "this wasn't checked: git couldn't be started — repair or reinstall Git for \
             Windows, then run lil doctor again; skipped: {e}"
        ),
        GitRunError::TimedOut => "this wasn't checked: git didn't answer in time, which happens \
             on a busy PC, and nothing is known to be wrong; skipped"
            .to_string(),
    };
    DoctorCheck::new(id, SKIPPED, detail)
}

/// Check `id` when the config couldn't be read: `git.repository` says what git said.
fn config_unread(id: &str, e: &GitFailure) -> DoctorCheck {
    match e {
        GitFailure::Run(e) => git_silent(id, e),
        GitFailure::Said(_) => DoctorCheck::new(
            id,
            SKIPPED,
            "this wasn't checked: git can't read this repository, as the check git.repository \
             says; skipped",
        ),
    }
}

/// `git.repository`, `git.core_longpaths`, `git.lfs_setlockablereadonly`, `git.core_autocrlf`.
async fn git_checks(d: &Doctor, store: &Store, config: &ConfigRead, fix: bool) -> Vec<DoctorCheck> {
    const LONG_PATHS: &str = "git.core_longpaths";
    const LOCKABLE: &str = "git.lfs_setlockablereadonly";
    const AUTOCRLF: &str = "git.core_autocrlf";
    const GIT_IDS: [&str; 3] = [LONG_PATHS, LOCKABLE, AUTOCRLF];
    let Some(config) = config else {
        let mut checks = vec![DoctorCheck::new(
            "git.repository",
            OK,
            "not a git repository; git checks skipped",
        )];
        checks.extend(
            GIT_IDS
                .iter()
                .map(|id| DoctorCheck::new(id, OK, "not a git repository; skipped")),
        );
        return checks;
    };
    let repository = match config {
        Err(GitFailure::Run(e)) => git_silent("git.repository", e),
        Err(GitFailure::Said(said)) => DoctorCheck::new(
            "git.repository",
            PROBLEM,
            format!(
                "git can't read this repository, so nothing of it was checked — repair what git \
                 names, then run lil doctor again (Git {}.{} or later is needed): {said}",
                GIT_FLOOR.0, GIT_FLOOR.1
            ),
        ),
        Ok(_) => DoctorCheck::new("git.repository", OK, "the workspace is a git repository"),
    };
    let config = match config {
        Ok(config) => config,
        Err(e) => {
            let unread = GIT_IDS.iter().map(|id| config_unread(id, e));
            return std::iter::once(repository).chain(unread).collect();
        }
    };
    let (long, lockable) = (config.own_longpaths, config.own_lockable);
    vec![
        repository,
        step(
            LONG_PATHS,
            git_setting(d, store, LONG_PATHS, "core.longpaths", long, true, fix),
        )
        .await,
        step(
            LOCKABLE,
            git_setting(
                d,
                store,
                LOCKABLE,
                "lfs.setlockablereadonly",
                lockable,
                false,
                fix,
            ),
        )
        .await,
        autocrlf_check(AUTOCRLF, config.autocrlf.as_deref()),
    ]
}

/// One boolean of the repository's own config (`git config --local`), `current` now: `ok` when
/// it already says `want`, else set with `fix` (`fixed`) or a `problem`.
async fn git_setting(
    d: &Doctor,
    store: &Store,
    id: &str,
    key: &str,
    current: Option<bool>,
    want: bool,
    fix: bool,
) -> DoctorCheck {
    if current == Some(want) {
        return DoctorCheck::new(
            id,
            OK,
            format!("{key} is {want} in this repository's config"),
        );
    }
    if !fix {
        return DoctorCheck::new(
            id,
            PROBLEM,
            format!("{key} isn't {want} in this repository's config — run lil doctor to set it"),
        );
    }
    let value = want.to_string();
    let args = [NO_OPTIONAL_LOCKS, "config", "--local", key, &value];
    match store.git(&args, &d.git_env, d.git_limit).await {
        Ok(out) if out.code == Some(0) => DoctorCheck::new(
            id,
            FIXED,
            format!("{key} set to {want} in this repository's config"),
        ),
        Ok(out) => DoctorCheck::new(
            id,
            PROBLEM,
            format!(
                "`git config --local {key} {want}` failed — check the repository's config file: \
                 .git\\config: {}",
                out.stderr.trim()
            ),
        ),
        // The setting was read, and is wrong.
        Err(_) => DoctorCheck::new(
            id,
            PROBLEM,
            format!(
                "{key} isn't {want} in this repository's config, and git didn't answer when it \
                 was set — run lil doctor again"
            ),
        ),
    }
}

/// `git.core_autocrlf`: the effective `value` (every config the core's git reads), report only.
fn autocrlf_check(id: &str, value: Option<&str>) -> DoctorCheck {
    let Some(value) = value.map(str::to_ascii_lowercase) else {
        return DoctorCheck::new(id, OK, "core.autocrlf is not set");
    };
    let effect = match value.as_str() {
        "true" => "git gives text files outside projects/ CRLF line endings on checkout",
        "input" => "git turns CRLF into LF in text files outside projects/ when they are committed",
        _ => return DoctorCheck::new(id, OK, format!("core.autocrlf is {value}")),
    };
    DoctorCheck::new(
        id,
        PROBLEM,
        format!(
            "core.autocrlf is {value}, so {effect} (projects/ itself is kept as is by \
             `projects/** -text`) — run lil doctor in a terminal; it asks before it sets \
             core.autocrlf=false for this repository only"
        ),
    )
}

// ---------------------------------------------------------------------------------------------
// Files.
// ---------------------------------------------------------------------------------------------

/// The entries of a line file (`.gitignore`, `.gitattributes`), appended through the store.
async fn lines_check(
    store: &Store,
    file: &str,
    id: &str,
    lines: &[&str],
    fix: bool,
    who: Writer,
) -> DoctorCheck {
    let rel = WsPath::parse(file).expect("the doctor's file names are valid");
    let text = match store.read(&rel).await {
        Ok(Some(bytes)) => match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(_) => {
                return DoctorCheck::new(
                    id,
                    PROBLEM,
                    format!("{file} is not UTF-8 text — save it as UTF-8, then run lil doctor"),
                );
            }
        },
        Ok(None) => String::new(),
        Err(e) => {
            return DoctorCheck::new(id, SKIPPED, format!("{file} can't be read; skipped: {e}"));
        }
    };
    let have: Vec<&str> = text.lines().map(str::trim_end).collect();
    let missing: Vec<&str> = lines
        .iter()
        .copied()
        .filter(|l| !have.contains(l))
        .collect();
    if missing.is_empty() {
        return DoctorCheck::new(id, OK, format!("{file} has its LILITH entries"));
    }
    let listed = missing.join(", ");
    if !fix {
        return DoctorCheck::new(
            id,
            PROBLEM,
            format!("{file} lacks LILITH's entries — run lil doctor to add them: {listed}"),
        );
    }
    let entries: Vec<String> = lines.iter().map(|l| (*l).to_string()).collect();
    let edit = move |current: &str| -> Result<String, StoreError> {
        let wanted: Vec<&str> = entries.iter().map(String::as_str).collect();
        Ok(with_lines(current, &wanted))
    };
    match store.edit_text(&rel, &edit, who).await {
        Ok(_) => DoctorCheck::new(id, FIXED, format!("added to {file}: {listed}")),
        Err(e) => DoctorCheck::new(
            id,
            PROBLEM,
            format!("{file} can't be written ({e}) — add its LILITH entries yourself: {listed}"),
        ),
    }
}

// ---------------------------------------------------------------------------------------------
// The LFS baseline and the size guard (ARCH-086; P4b-R31).
// ---------------------------------------------------------------------------------------------

/// The offer that adds the LFS baseline block, as `lfs.baseline` names it.
const LFS_OFFER: &str = "lfs_baseline";
/// The offer that installs the pre-commit hook, as `git.pre_commit` names it.
const HOOK_OFFER: &str = "pre_commit";

/// `lfs.baseline`: `ok` with the block, a `problem` offering [`LFS_OFFER`] without either
/// marker line (added, as [`Writer::Doctor`]'s write, only when `offered`), a `problem` to repair
/// by hand with only one marker line or the two out of order.
async fn lfs_check(store: &Store, offered: bool) -> DoctorCheck {
    const ID: &str = "lfs.baseline";
    let rel = WsPath::parse(".gitattributes").expect("the doctor's file names are valid");
    let text = match store.read(&rel).await {
        Ok(Some(bytes)) => match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(_) => {
                return DoctorCheck::new(
                    ID,
                    PROBLEM,
                    ".gitattributes is not UTF-8 text — save it as UTF-8, then run lil doctor",
                );
            }
        },
        Ok(None) => String::new(),
        Err(e) => {
            let why = format!(".gitattributes can't be read; skipped: {e}");
            return DoctorCheck::new(ID, SKIPPED, why);
        }
    };
    match lfs_block(&text) {
        LfsBlock::Present => {
            return DoctorCheck::new(ID, OK, ".gitattributes has the LILITH LFS baseline block");
        }
        LfsBlock::Broken => {
            return DoctorCheck::new(
                ID,
                PROBLEM,
                format!(
                    ".gitattributes has only one of the LILITH LFS baseline block's marker \
                     lines, or the two out of order, so lil doctor leaves it as it is — repair \
                     the block by hand: it starts with `{LFS_BEGIN}` and ends with `{LFS_END}`"
                ),
            );
        }
        LfsBlock::Missing => {}
    }
    if !offered {
        return DoctorCheck::offering(
            ID,
            PROBLEM,
            ".gitattributes lacks the LILITH LFS baseline block, the Git LFS rows for images, \
             document chunks, thumbnails, 3D, audio, video, fonts and archives under projects/ \
             — run lil doctor in a terminal and answer y to add it",
            LFS_OFFER,
        );
    }
    match store
        .edit_text(&rel, &|current| Ok(with_lfs_block(current)), Writer::Doctor)
        .await
    {
        Ok(_) => DoctorCheck::new(
            ID,
            FIXED,
            "added the LILITH LFS baseline block to .gitattributes",
        ),
        Err(e) => DoctorCheck::new(
            ID,
            PROBLEM,
            format!(".gitattributes can't be written — run lil doctor again: {e}"),
        ),
    }
}

/// `git.pre_commit`: `ok` with the suite's hook, `info` with another hook, a set
/// `core.hooksPath` or a linked worktree (no offer), a `problem` offering [`HOOK_OFFER`] with
/// none of these (installed, create-new, only when `offered`), `skipped` without a repository
/// or when the config or the hook can't be read.
async fn pre_commit_check(store: &Store, config: &ConfigRead, offered: bool) -> DoctorCheck {
    const ID: &str = "git.pre_commit";
    let config = match config {
        None => return DoctorCheck::new(ID, SKIPPED, "not a git repository; skipped"),
        Some(Err(e)) => return config_unread(ID, e),
        Some(Ok(config)) => config,
    };
    let state = match hook_state(store, config.hooks_path.as_deref()).await {
        Ok(state) => state,
        Err(why) => return DoctorCheck::new(ID, SKIPPED, format!("{why}; skipped")),
    };
    match state {
        HookState::Ours => DoctorCheck::new(
            ID,
            OK,
            "LILITH's pre-commit size guard is installed in .git\\hooks\\pre-commit",
        ),
        HookState::Other => DoctorCheck::new(
            ID,
            INFO,
            "another hook is installed: .git\\hooks\\pre-commit isn't LILITH's, so LILITH's \
             pre-commit size guard isn't installed; the hook is left as it is",
        ),
        HookState::HooksPath(path) => DoctorCheck::new(
            ID,
            INFO,
            format!(
                "another hook is installed: core.hooksPath is set ({path}), so git runs the \
                 hooks there, not in .git\\hooks, and LILITH's pre-commit size guard isn't \
                 installed"
            ),
        ),
        HookState::LinkedWorktree => DoctorCheck::new(
            ID,
            INFO,
            "the workspace is a linked git worktree (.git is a file), so its hooks live in the \
             main repository's git folder: install a pre-commit hook there; lil doctor installs \
             none here",
        ),
        HookState::Missing if !offered => DoctorCheck::offering(
            ID,
            PROBLEM,
            "the repository has no pre-commit hook, so nothing stops a commit of a large file \
             that isn't in Git LFS — run lil doctor in a terminal and answer y to install \
             LILITH's size guard",
            HOOK_OFFER,
        ),
        HookState::Missing => match write_hook(store.root().to_path_buf()).await {
            Ok(()) => DoctorCheck::new(
                ID,
                FIXED,
                "installed LILITH's pre-commit size guard in .git\\hooks\\pre-commit",
            ),
            Err(e) => DoctorCheck::new(
                ID,
                PROBLEM,
                format!(
                    "the pre-commit hook can't be written ({e}) — run lil doctor again: \
                     .git\\hooks\\pre-commit"
                ),
            ),
        },
    }
}

/// How many paths `git.plain_binaries` names; the rest are counted.
const PLAIN_LISTED: usize = 200;
/// A git-lfs pointer is under 1 KiB ...
const POINTER_MAX: u64 = 1024;
/// ... and starts with this line.
const POINTER_START: &[u8] = b"version https://git-lfs.github.com/spec/v1";

/// The rows of LFS baseline class `class` ([`LFS_CLASSES`]), as `.gitattributes` patterns.
fn class_patterns(class: usize) -> Vec<String> {
    let (name, exts) = LFS_CLASSES[class];
    if exts.is_empty() {
        return vec![format!("projects/**/{name}/**")];
    }
    exts.iter()
        .flat_map(|e| [e.to_string(), e.to_uppercase()])
        .map(|e| format!("projects/**/*.{e}"))
        .collect()
}

/// The first LFS baseline class whose rows match the tracked path `path` (`/`-separated, from
/// the repository root). With `icase` (the repository's `core.ignorecase`, as git then matches
/// `.gitattributes`), letter case doesn't count; without it, a row matches its own case only,
/// so `x.Png` matches neither `*.png` nor `*.PNG`.
fn lfs_class(path: &str, icase: bool) -> Option<usize> {
    let same = |a: &str, b: &str| {
        if icase {
            a.eq_ignore_ascii_case(b)
        } else {
            a == b
        }
    };
    let (top, rest) = path.split_once('/')?;
    if !same(top, "projects") {
        return None;
    }
    let parts: Vec<&str> = rest.split('/').collect();
    let (name, folders) = parts.split_last()?;
    LFS_CLASSES.iter().position(|(class, exts)| {
        if exts.is_empty() {
            folders.iter().any(|f| same(f, class))
        } else {
            name.rsplit_once('.').is_some_and(|(_, ext)| {
                exts.iter()
                    .any(|e| same(ext, e) || same(ext, &e.to_uppercase()))
            })
        }
    })
}

/// `git.plain_binaries` (`info`; ARCH-086): the tracked files of the baseline's classes whose
/// blob isn't a git-lfs pointer, with the command that migrates them, which it never runs.
/// `skipped` without a repository or an answering git.
async fn plain_binaries_check(d: &Doctor, store: &Store, config: &ConfigRead) -> DoctorCheck {
    const ID: &str = "git.plain_binaries";
    let config = match config {
        None => return DoctorCheck::new(ID, SKIPPED, "not a git repository; skipped"),
        Some(Err(e)) => return config_unread(ID, e),
        Some(Ok(config)) => config,
    };
    let (plain, unchecked) = match plain_binaries(d, store, config.ignorecase).await {
        Ok(found) => found,
        Err(GitFailure::Run(e)) => return git_silent(ID, &e),
        Err(GitFailure::Said(why)) => {
            return DoctorCheck::new(ID, SKIPPED, format!("{why}; skipped"));
        }
    };
    let unchecked = if unchecked > 0 {
        format!(
            "{unchecked} tracked file(s) of these classes couldn't be checked: this clone \
             doesn't have their content (a partial clone), and lil doctor never fetches it"
        )
    } else {
        String::new()
    };
    if plain.is_empty() {
        if unchecked.is_empty() {
            return DoctorCheck::new(
                ID,
                OK,
                "no tracked file of the LFS baseline's classes is in plain git",
            );
        }
        return DoctorCheck::new(
            ID,
            INFO,
            format!(
                "no tracked file of the LFS baseline's classes that this clone has is in plain \
                 git; {unchecked}"
            ),
        );
    }
    let mut classes: Vec<usize> = plain.iter().map(|(_, class)| *class).collect();
    classes.sort_unstable();
    classes.dedup();
    let patterns: Vec<String> = classes.into_iter().flat_map(class_patterns).collect();
    let named: Vec<&str> = plain
        .iter()
        .take(PLAIN_LISTED)
        .map(|(path, _)| path.as_str())
        .collect();
    let which = if plain.len() > PLAIN_LISTED {
        format!("the first {PLAIN_LISTED} of them")
    } else {
        "the files".to_string()
    };
    let unchecked = if unchecked.is_empty() {
        unchecked
    } else {
        format!(". {unchecked}")
    };
    // The files last, on their own line: the store's path cut runs to the end of a line
    // (Appendix M "App reports").
    DoctorCheck::new(
        ID,
        INFO,
        format!(
            "{} tracked file(s) of the LFS baseline's classes are in plain git, not in Git LFS: \
             to move them and their history into LFS, run `git lfs migrate import \
             --include=\"{}\" --everything` (it rewrites the history); lil doctor never runs \
             it{unchecked}\n{which}: {}",
            plain.len(),
            patterns.join(","),
            named.join(", ")
        ),
    )
}

/// The tracked files of the baseline's classes (`git ls-files -z -s` with the classes' rows as
/// `:(glob)` pathspecs, `:(glob,icase)` with `icase`, the repository's `core.ignorecase`, since
/// git then matches `.gitattributes` without letter case) whose blob isn't a git-lfs pointer,
/// by path, with their class, and how many such files couldn't be checked. The sizes come from
/// one `git cat-file --batch-check`; only the blobs under 1 KiB are read (`git cat-file
/// --batch`) for the pointer test. Every git here runs with `GIT_NO_LAZY_FETCH=1`, so a blob
/// the repository lacks (a partial clone) is never fetched: it is left out and counted as
/// unchecked; and with `GIT_NO_REPLACE_OBJECTS=1`, so a replace ref doesn't hide the size of
/// the object actually stored (plan 4b audit, 2026-11-29).
async fn plain_binaries(
    d: &Doctor,
    store: &Store,
    icase: bool,
) -> Result<(Vec<(String, usize)>, usize), GitFailure> {
    let mut env = d.git_env.as_ref().clone();
    env.extend(
        [("GIT_NO_LAZY_FETCH", "1"), ("GIT_NO_REPLACE_OBJECTS", "1")]
            .map(|(k, v)| (OsString::from(k), OsString::from(v))),
    );
    let env = env.as_slice();
    let magic = if icase { ":(glob,icase)" } else { ":(glob)" };
    let specs: Vec<String> = (0..LFS_CLASSES.len())
        .flat_map(class_patterns)
        .map(|p| format!("{magic}{p}"))
        .collect();
    let mut args = vec![NO_OPTIONAL_LOCKS, "ls-files", "-z", "-s", "--"];
    args.extend(specs.iter().map(String::as_str));
    let listed = store.git(&args, env, d.git_limit).await?;
    if listed.code != Some(0) {
        let why = format!("`git ls-files` failed: {}", listed.stderr.trim());
        return Err(GitFailure::Said(why));
    }
    // `<mode> <oid> <stage>\t<path>`; regular files only (no links, no submodules), each path
    // once (a conflicted path has an entry per stage).
    let mut tracked: Vec<(String, String, usize)> = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    for entry in listed.stdout.split('\0') {
        let Some((meta, path)) = entry.split_once('\t') else {
            continue;
        };
        let mut meta = meta.split(' ');
        let (Some(mode), Some(oid)) = (meta.next(), meta.next()) else {
            continue;
        };
        if !matches!(mode, "100644" | "100755") || !seen.insert(path) {
            continue;
        }
        if let Some(class) = lfs_class(path, icase) {
            tracked.push((path.to_string(), oid.to_string(), class));
        }
    }
    if tracked.is_empty() {
        return Ok((Vec::new(), 0));
    }
    let mut oids: Vec<&str> = tracked.iter().map(|t| t.1.as_str()).collect();
    oids.sort_unstable();
    oids.dedup();
    let input: Vec<u8> = oids
        .iter()
        .flat_map(|o| format!("{o}\n").into_bytes())
        .collect();
    let checked = store
        .git_with_input(
            &[
                NO_OPTIONAL_LOCKS,
                "cat-file",
                "--batch-check=%(objectname) %(objectsize)",
            ],
            input,
            env,
            d.git_limit,
        )
        .await?;
    if checked.code != Some(0) {
        return Err(GitFailure::Said(format!(
            "`git cat-file --batch-check` failed: {}",
            String::from_utf8_lossy(&checked.stderr).trim()
        )));
    }
    let sizes: std::collections::HashMap<String, u64> = String::from_utf8_lossy(&checked.stdout)
        .lines()
        .filter_map(|l| {
            let (oid, size) = l.split_once(' ')?;
            Some((oid.to_string(), size.parse().ok()?))
        })
        .collect();
    let small: Vec<&str> = oids
        .iter()
        .copied()
        .filter(|o| sizes.get(*o).is_some_and(|s| *s < POINTER_MAX))
        .collect();
    let pointers = pointer_oids(store, &small, env, d.git_limit).await?;
    // `<oid> missing` (no size): the clone doesn't have it.
    let unchecked = tracked
        .iter()
        .filter(|(_, oid, _)| !sizes.contains_key(oid))
        .count();
    let plain = tracked
        .into_iter()
        .filter(|(_, oid, _)| sizes.contains_key(oid) && !pointers.contains(oid))
        .map(|(path, _, class)| (path, class))
        .collect();
    Ok((plain, unchecked))
}

/// Which of the blobs `oids` (each under 1 KiB) are git-lfs pointers: read with one
/// `git cat-file --batch` (`<oid> <type> <size>\n<content>\n` each).
async fn pointer_oids(
    store: &Store,
    oids: &[&str],
    env: &[(OsString, OsString)],
    limit: Duration,
) -> Result<HashSet<String>, GitFailure> {
    let mut pointers = HashSet::new();
    if oids.is_empty() {
        return Ok(pointers);
    }
    let input: Vec<u8> = oids
        .iter()
        .flat_map(|o| format!("{o}\n").into_bytes())
        .collect();
    let read = store
        .git_with_input(
            &[NO_OPTIONAL_LOCKS, "cat-file", "--batch"],
            input,
            env,
            limit,
        )
        .await?;
    if read.code != Some(0) {
        return Err(GitFailure::Said(format!(
            "`git cat-file --batch` failed: {}",
            String::from_utf8_lossy(&read.stderr).trim()
        )));
    }
    let mut rest = read.stdout.as_slice();
    while let Some(nl) = rest.iter().position(|b| *b == b'\n') {
        let header = String::from_utf8_lossy(&rest[..nl]).into_owned();
        rest = &rest[nl + 1..];
        let mut parts = header.split(' ');
        let (Some(oid), Some(_kind), Some(size)) = (parts.next(), parts.next(), parts.next())
        else {
            continue; // `<oid> missing`
        };
        let Ok(size) = size.parse::<usize>() else {
            continue;
        };
        let Some(content) = rest.get(..size) else {
            break;
        };
        if content.starts_with(POINTER_START) {
            pointers.insert(oid.to_string());
        }
        rest = rest.get(size + 1..).unwrap_or_default();
    }
    Ok(pointers)
}

/// `FILE_ATTRIBUTE_READONLY`.
const READONLY: u32 = 0x1;

/// `sealed.readonly` (CORE-026).
async fn sealed_check(d: &Doctor, open: &OpenWorkspace, fix: bool) -> DoctorCheck {
    const ID: &str = "sealed.readonly";
    let store = &open.store;
    let mut restored = Vec::new();
    let mut writable = Vec::new();
    let mut edited = Vec::new();
    let mut failed = Vec::new();
    let mut not_fetched = Vec::new();
    let mut cloud_only = Vec::new();
    let (sealed, mut unread) = sealed_files(open).await;
    for (rel, recorded) in sealed {
        let abs = rel.abs(store.root());
        let identity = match d.probe.identity(&abs) {
            Ok(identity) => identity,
            // Gone: `workspace.missing` reports it.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                unread.push(format!("{rel} ({e})"));
                continue;
            }
        };
        if identity.attributes & READONLY != 0 {
            continue;
        }
        if identity.is_cloud_placeholder() {
            // Reading it would download it (ARCH-074): it is left as it is, unread.
            cloud_only.push(rel.as_str().to_string());
            continue;
        }
        match store.hash_and_oid(&rel).await {
            // A git-lfs pointer to the recorded bytes isn't fetched yet, not edited (ARCH-085):
            // git writes the real file over it, so it stays writable.
            Ok(Some((_, Some(oid)))) if oid == recorded => {
                not_fetched.push(rel.as_str().to_string());
            }
            Ok(Some((found, None))) if found == recorded => {
                if !fix {
                    writable.push(rel.as_str().to_string());
                    continue;
                }
                let set = tokio::task::spawn_blocking(move || fsops::set_readonly(&abs, true))
                    .await
                    .unwrap_or_else(|e| Err(std::io::Error::other(e.to_string())));
                match set {
                    Ok(()) => restored.push(rel.as_str().to_string()),
                    Err(e) => failed.push(format!("{rel} ({e})")),
                }
            }
            Ok(Some(_)) => edited.push(rel.as_str().to_string()),
            Ok(None) => {}
            Err(e) => unread.push(format!("{rel} ({e})")),
        }
    }
    // A sealed file nobody looked at may be the edited one: then this is no pass.
    let all_read = unread.is_empty() && cloud_only.is_empty();
    let mut notes = Vec::new();
    if !not_fetched.is_empty() {
        notes.push(format!(
            "{} sealed file(s) are git-lfs pointers not fetched yet, left writable: {}",
            not_fetched.len(),
            not_fetched.join(", ")
        ));
    }
    if !cloud_only.is_empty() {
        notes.push(format!(
            "{} sealed file(s) are cloud-only and weren't read: {}",
            cloud_only.len(),
            cloud_only.join(", ")
        ));
    }
    if !unread.is_empty() {
        notes.push(format!(
            "{} couldn't be read, so the sealed files {} weren't checked: {}",
            counted(unread.len(), "place", "places"),
            if unread.len() == 1 {
                "it holds or names"
            } else {
                "they hold or name"
            },
            unread.join(", ")
        ));
    }
    let mut problems = Vec::new();
    if !edited.is_empty() {
        problems.push(format!(
            "{} sealed file(s) differ from the hash their manifest records and are left as they \
             are — they were edited outside LILITH; compare them with the version's manifest: {}",
            edited.len(),
            edited.join(", ")
        ));
    }
    if !writable.is_empty() {
        problems.push(format!(
            "{} sealed file(s) lost their read-only attribute — run lil doctor to set it again: {}",
            writable.len(),
            writable.join(", ")
        ));
    }
    if !failed.is_empty() {
        problems.push(format!(
            "the read-only attribute can't be set on {} sealed file(s) — check those files: {}",
            failed.len(),
            failed.join(", ")
        ));
    }
    let fixed = (!restored.is_empty()).then(|| {
        format!(
            "read-only set again on {} sealed file(s) whose bytes match their manifest: {}",
            restored.len(),
            restored.join(", ")
        )
    });
    let (state, mut parts) = match (problems.is_empty(), fixed) {
        (true, fixed) if !all_read => {
            let rest = "no problem was found in the sealed files that could be checked; skipped";
            (
                SKIPPED,
                fixed.into_iter().chain([rest.to_string()]).collect(),
            )
        }
        (true, None) if notes.is_empty() => {
            (OK, vec!["every sealed file is read-only".to_string()])
        }
        (true, None) => (OK, vec!["the other sealed files are read-only".to_string()]),
        (true, Some(fixed)) => (FIXED, vec![fixed]),
        (false, fixed) => (PROBLEM, fixed.into_iter().collect()),
    };
    // Each on its own line, its paths last after its ` — <what to do>`: the store's path cut
    // runs to the end of a line (Appendix M "App reports").
    parts.extend(notes);
    parts.extend(problems);
    DoctorCheck::new(ID, state, parts.join("\n"))
}

/// Every sealed file the manifests record, with its recorded SHA-256 (bare hex): the `hashes`
/// entries under a `v<semver>/` folder that holds `manifest.snapshot.json` (a legacy version
/// folder isn't sealed). Then what couldn't be read, whose sealed files aren't among them: the
/// index, a project, an asset's manifest (a broken or cloud-only one).
async fn sealed_files(open: &OpenWorkspace) -> (Vec<(WsPath, String)>, Vec<String>) {
    let (mut found, mut unread) = (Vec::new(), Vec::new());
    if let Err(e) = open.index.ready_result().await {
        return (found, vec![format!("the workspace's index ({e})")]);
    }
    let projects = match projects(&open.ws.path) {
        Ok(projects) => projects,
        Err(e) => return (found, vec![format!("projects ({e})")]),
    };
    for project in projects {
        let assets = match open.index.assets_of(&project).await {
            Ok(assets) => assets,
            Err(e) => {
                unread.push(format!("projects/{project} ({e})"));
                continue;
            }
        };
        for asset in &assets {
            let bytes = match open.store.read(&asset.manifest).await {
                Ok(Some(bytes)) if !asset.needs_repair => bytes,
                _ => {
                    unread.push(asset.manifest.as_str().to_string());
                    continue;
                }
            };
            let Some((manifest, _)) = std::str::from_utf8(&bytes)
                .ok()
                .and_then(|t| Manifest::parse(t).ok())
            else {
                unread.push(asset.manifest.as_str().to_string());
                continue;
            };
            let Some(hashes) = manifest.get("hashes").and_then(|h| h.as_object()) else {
                continue;
            };
            let asset_dir = format!("projects/{}/assets/{}", asset.project, asset.asset_id);
            for (key, value) in hashes {
                let Some(sha) = value.as_str().and_then(bare_sha256) else {
                    continue;
                };
                let Some((folder, _)) = key.split_once('/') else {
                    continue;
                };
                let sealed_folder = folder
                    .strip_prefix('v')
                    .is_some_and(|v| v.parse::<Version>().is_ok());
                if !sealed_folder {
                    continue;
                }
                let Ok(snapshot) = WsPath::parse(&format!("{asset_dir}/{folder}/{SNAPSHOT}"))
                else {
                    continue;
                };
                match present(open.store.root(), &snapshot) {
                    Ok(true) => {}
                    Ok(false) => continue,
                    Err(e) => {
                        unread.push(format!("{snapshot} ({e})"));
                        continue;
                    }
                }
                if let Ok(rel) = WsPath::parse(&format!("{asset_dir}/{key}")) {
                    found.push((rel, sha.to_string()));
                }
            }
        }
    }
    found.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
    (found, unread)
}

/// The project folders under `<root>\projects`, by name; none without that folder.
///
/// # Errors
/// Why the folder can't be listed.
fn projects(root: &Path) -> std::io::Result<Vec<String>> {
    let entries = match std::fs::read_dir(root.join("projects")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry?;
        if entry.file_type().is_ok_and(|t| t.is_dir())
            && let Some(name) = entry.file_name().to_str()
            && lil_schema::is_slug(name)
        {
            names.push(name.to_string());
        }
    }
    names.sort();
    Ok(names)
}

// ---------------------------------------------------------------------------------------------
// The workspace.
// ---------------------------------------------------------------------------------------------

/// `workspace.volume`.
fn volume_check(d: &Doctor, root: &Path) -> DoctorCheck {
    const ID: &str = "workspace.volume";
    let probe = d.probe.as_ref();
    let synced = synced(probe, root);
    // An unread volume counts as one without file IDs where the workspace is served; here it is
    // one nobody could look at.
    let warnings = if synced == Some(true) || probe.volume_info(root).is_ok() {
        volume_warnings(probe, root)
    } else {
        Vec::new()
    };
    if warnings.is_empty() && synced.is_none() {
        return DoctorCheck::new(
            ID,
            SKIPPED,
            "what kind of drive the workspace is on can't be read; skipped",
        );
    }
    if warnings.is_empty() {
        return DoctorCheck::new(
            ID,
            OK,
            "the workspace is on a local volume with stable file IDs",
        );
    }
    DoctorCheck::new(
        ID,
        PROBLEM,
        format!(
            "{} — a workspace is safest on a local NTFS or ReFS disk outside synced folders",
            warnings.join(" ")
        ),
    )
}

/// `workspace.watcher`.
fn watcher_check(open: &OpenWorkspace) -> DoctorCheck {
    const ID: &str = "workspace.watcher";
    if open.watch.as_ref().is_some_and(|w| w.watching()) {
        open.store
            .diagnostics()
            .passed(&codes::WATCH_LOST, Op::of("watch.serve"));
        return DoctorCheck::new(ID, OK, "the workspace folder is watched for outside edits");
    }
    DoctorCheck::new(
        ID,
        PROBLEM,
        "the workspace folder isn't watched, so outside edits are found only by `lil notify` and \
         at open — after changing files with another program, run `lil notify <path>`",
    )
}

/// `workspace.orphans` (CORE-038): listed, never fixed.
async fn orphans_check(open: &OpenWorkspace) -> DoctorCheck {
    const ID: &str = "workspace.orphans";
    let OrphanWalk { orphans, skipped } = match open.store.orphan_walk().await {
        Ok(walk) => walk,
        Err(e) => {
            return DoctorCheck::new(
                ID,
                SKIPPED,
                format!("the orphans can't be listed; skipped: {e}"),
            );
        }
    };
    // None is left, as far as the finding goes, only when everything was looked at.
    if orphans.is_empty() && skipped.is_empty() {
        open.store
            .diagnostics()
            .passed(&codes::STORE_ORPHAN, Op::of("doctor.list_orphans"));
    }
    // Each orphan is listed in the workspace's `store.orphan` finding, whose fixes put it back
    // or move it to the trash (CORE-038; Appendix M "Orphans").
    if !orphans.is_empty() {
        let paths: Vec<&str> = orphans.iter().map(WsPath::as_str).collect();
        open.store.diagnostics().report(
            &codes::STORE_ORPHAN,
            Op::of("doctor.list_orphans"),
            &format!(
                "{} {} listed for review",
                counted(orphans.len(), "orphan", "orphans"),
                is_are(orphans.len())
            ),
            json!({ "orphans": paths }),
        );
    }
    let text = |paths: Vec<WsPath>| -> Vec<String> {
        paths.iter().map(|p| p.as_str().to_string()).collect()
    };
    // Both fixes refuse these.
    let (stay, movable): (Vec<WsPath>, Vec<WsPath>) = orphans
        .into_iter()
        .partition(|o| super::OrphanWork::refuses_trash(o.as_str()).is_some());
    let mut check = listed(
        ID,
        "no orphans",
        ("orphan, never deleted", "orphans, never deleted"),
        text(movable),
        "put them back or move them to the trash from Diagnostics",
        &text(skipped),
    );
    if !stay.is_empty() {
        let stay = text(stay);
        let line = format!(
            "{} as {}, in a sealed version folder or a workspace data folder, where LILITH moves \
             nothing — look at {} yourself: {}",
            counted(stay.len(), "orphan stays", "orphans stay"),
            if stay.len() == 1 { "it is" } else { "they are" },
            if stay.len() == 1 { "it" } else { "them" },
            stay.join(", ")
        );
        check.detail = if check.state == OK {
            line
        } else {
            format!("{line}\n{}", check.detail)
        };
        check.state = PROBLEM.to_string();
    }
    check
}

/// `workspace.needs_repair` and `workspace.missing` (CORE-038), from one read of the index:
/// listed, never fixed.
async fn index_checks(open: &OpenWorkspace) -> Vec<DoctorCheck> {
    let mut needs_repair = Vec::new();
    let mut missing = Vec::new();
    let mut unread = Vec::new();
    let found = match open.index.ready_result().await {
        Err(e) => Err(format!("the workspace's index ({e})")),
        Ok(()) => projects(&open.ws.path).map_err(|e| format!("projects ({e})")),
    };
    let mut projects = found.unwrap_or_else(|why| {
        unread.push(why);
        Vec::new()
    });
    // A project whose folder is gone is still in the index, with the files expected in it.
    if unread.is_empty() {
        match open.index.asset_counts().await {
            Ok(counts) => projects.extend(counts.into_keys().filter(|p| lil_schema::is_slug(p))),
            Err(e) => unread.push(format!("the index's projects ({e})")),
        }
    }
    projects.sort();
    projects.dedup();
    for project in projects {
        match open.index.assets_of(&project).await {
            Ok(assets) => needs_repair.extend(
                assets
                    .iter()
                    .filter(|a| a.needs_repair)
                    .map(|a| a.manifest.as_str().to_string()),
            ),
            Err(e) => unread.push(format!("projects/{project} ({e})")),
        }
        match open
            .index
            .files_in_states(&project, &[FileState::NeedsRepair, FileState::Missing])
            .await
        {
            Ok(files) => {
                for file in files {
                    let path = file.path.as_str().to_string();
                    if file.state == FileState::Missing {
                        missing.push(path);
                    } else {
                        needs_repair.push(path);
                    }
                }
            }
            Err(e) => unread.push(format!("the files of projects/{project} ({e})")),
        }
        // `project.yaml` and the redirects, as `project.status` lists them. A `project.yaml`
        // that can't be read at all is listed too: one project's file doesn't blank the lists
        // of the others.
        let file = crate::projects::read_project(&open.store, &project)
            .await
            .unwrap_or_else(|e| crate::projects::ProjectFile::Unreadable(e.to_string()));
        needs_repair
            .extend(crate::projects::needs_repair_beside_the_index(open, &project, &file).await);
    }
    needs_repair.sort();
    needs_repair.dedup();
    missing.sort();
    vec![
        listed(
            "workspace.needs_repair",
            "no manifest or file needs repair",
            (
                "manifest or file needs repair",
                "manifests or files need repair",
            ),
            needs_repair,
            "fix them by hand; LILITH never rewrites them",
            &unread,
        ),
        listed(
            "workspace.missing",
            "no expected file is missing",
            ("expected file is missing", "expected files are missing"),
            missing,
            "put them back (the same bytes are recognised) or record their removal",
            &unread,
        ),
    ]
}

/// `ok` with `none` when `paths` is empty, else a `problem` listing them, last.
/// `what` is the noun phrase for one and for several: `("orphan, never deleted", "orphans,
/// never deleted")`. What couldn't be looked at (`unread`) is named too, and without any path
/// the check is `skipped`: there may be one there.
fn listed(
    id: &str,
    none: &str,
    what: (&str, &str),
    paths: Vec<String>,
    todo: &str,
    unread: &[String],
) -> DoctorCheck {
    let unread = (!unread.is_empty()).then(|| {
        format!(
            "{} couldn't be looked at: {}",
            counted(unread.len(), "place", "places"),
            unread.join(", ")
        )
    });
    if paths.is_empty() {
        return match unread {
            None => DoctorCheck::new(id, OK, none),
            Some(unread) => {
                DoctorCheck::new(id, SKIPPED, format!("{none} elsewhere, but {unread}"))
            }
        };
    }
    let mut detail = format!(
        "{} — {todo}: {}",
        counted(paths.len(), what.0, what.1),
        paths.join(", ")
    );
    if let Some(unread) = unread {
        detail.push('\n');
        detail.push_str(&unread);
    }
    DoctorCheck::new(id, PROBLEM, detail)
}

// ---------------------------------------------------------------------------------------------
// Legacy names (owner question 1).
// ---------------------------------------------------------------------------------------------

/// The names from before the rename that a workspace still uses.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LegacyNames {
    /// Its workspace file is the legacy one (`LEGACY_WORKSPACE_FILE`): there is no
    /// [`WORKSPACE_FILE`].
    pub workspace_file: bool,
    /// Its active-project hint is the legacy folder's `state.json` (`LEGACY_WORKSPACE_DIR`):
    /// [`STATE_JSON`] is missing.
    pub state_json: bool,
    /// The unsealed asset manifests that hold a legacy ref (`LEGACY_SCHEME`) in a ref field
    /// (`inputs[].ref`, `pinned_inputs[].ref`), workspace-relative, sorted.
    pub legacy_refs: Vec<String>,
    /// Manifests that can't be read now (cloud-only, or a read error), and folders that can't be
    /// listed: not checked, never edited, and listed as skipped; the rest of the rename goes on
    /// without them.
    pub unreadable: Vec<String>,
    /// Manifests that aren't JSON: not checked either. `workspace.needs_repair` reports them.
    pub broken: Vec<String>,
    /// Both workspace files are there: [`WORKSPACE_FILE`] is the one read, and the legacy one
    /// (`LEGACY_WORKSPACE_FILE`) is left as it is.
    pub stray_file: bool,
}

impl LegacyNames {
    fn is_empty(&self) -> bool {
        !self.workspace_file && !self.state_json && self.legacy_refs.is_empty()
    }

    /// The names, in plain words.
    fn describe(&self) -> String {
        let mut parts = Vec::new();
        if self.workspace_file {
            parts.push(format!(
                "the workspace file {LEGACY_WORKSPACE_FILE} (becomes {WORKSPACE_FILE})"
            ));
        }
        // Each on its own line, its path last: the store's path cut runs to the end of a line
        // (Appendix M "App reports").
        if self.state_json {
            parts.push(format!(
                "the active-project hint, copied to {WORKSPACE_DIR} (the old folder stays): \
                 {LEGACY_WORKSPACE_DIR}\\state.json"
            ));
        }
        if !self.legacy_refs.is_empty() {
            parts.push(format!(
                "refs in the old scheme, rewritten to the new one, in {} manifest(s): {}",
                self.legacy_refs.len(),
                self.legacy_refs.join(", ")
            ));
        }
        parts.join("\n")
    }
}

/// The legacy hint, in the legacy workspace data folder.
fn legacy_state_json() -> WsPath {
    WsPath::from_disk(format!("{LEGACY_WORKSPACE_DIR}/state.json"))
}

/// Whether there is something at `rel` (attributes only; a cloud-only file counts).
///
/// # Errors
/// Why that can't be told.
fn present(root: &Path, rel: &WsPath) -> std::io::Result<bool> {
    match std::fs::symlink_metadata(lil_platform::fs::long_path(&rel.abs(root))) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// What [`manifests_and_snapshots`] finds, workspace-relative.
#[derive(Default)]
struct AssetFiles {
    manifests: Vec<WsPath>,
    snapshots: Vec<WsPath>,
    /// The folders and files that couldn't be looked at: either kind may be there.
    unread: Vec<String>,
}

/// The asset manifests and the sealed snapshots of the workspace:
/// `projects/<p>/assets/<a>/<a>.manifest.json` and `.../v<semver>/manifest.snapshot.json`.
/// Folders are listed without following links.
///
/// # Errors
/// Why the projects can't be listed.
fn manifests_and_snapshots(root: &Path) -> std::io::Result<AssetFiles> {
    /// The folders in `dir`, by name; none when it isn't there, and `unread` names it when it
    /// can't be listed whole.
    fn folders(root: &Path, dir: &str, unread: &mut Vec<String>) -> Vec<String> {
        let path = WsPath::from_disk(dir.to_string()).abs(root);
        let entries = std::fs::read_dir(lil_platform::fs::long_path(&path))
            .and_then(Iterator::collect::<std::io::Result<Vec<_>>>);
        let entries = match entries {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => {
                tracing::info!(folder = dir, error = %e, "a folder can't be listed for legacy refs");
                unread.push(dir.to_string());
                Vec::new()
            }
        };
        let mut names: Vec<String> = entries
            .into_iter()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir() && !t.is_symlink()))
            .filter_map(|e| e.file_name().to_str().map(str::to_string))
            .collect();
        names.sort();
        names
    }
    /// Adds the file at `path` to `found`, or to `unread` when it can't be told whether it is
    /// there.
    fn add(root: &Path, path: String, found: &mut Vec<WsPath>, unread: &mut Vec<String>) {
        let rel = WsPath::from_disk(path);
        match present(root, &rel) {
            Ok(true) => found.push(rel),
            Ok(false) => {}
            Err(_) => unread.push(rel.as_str().to_string()),
        }
    }
    let mut files = AssetFiles::default();
    for project in projects(root)? {
        let assets = format!("projects/{project}/assets");
        for asset in folders(root, &assets, &mut files.unread) {
            let dir = format!("{assets}/{asset}");
            let manifest = format!("{dir}/{asset}.manifest.json");
            add(root, manifest, &mut files.manifests, &mut files.unread);
            for version in folders(root, &dir, &mut files.unread) {
                let sealed = version
                    .strip_prefix('v')
                    .is_some_and(|v| v.parse::<Version>().is_ok());
                if sealed {
                    let snapshot = format!("{dir}/{version}/{SNAPSHOT}");
                    add(root, snapshot, &mut files.snapshots, &mut files.unread);
                }
            }
        }
    }
    Ok(files)
}

/// The manifest fields that hold refs (I6): `inputs[].ref` and `pinned_inputs[].ref`. Only
/// these are rewritten; any other string, a note equal to a ref among them, stays as written.
const REF_LISTS: [&str; 2] = ["inputs", "pinned_inputs"];

/// Whether `s` is a legacy ref (`LEGACY_SCHEME`) that reads as an [`AssetRef`].
fn is_legacy_ref(s: &str) -> bool {
    s.starts_with(LEGACY_SCHEME) && s.parse::<AssetRef>().is_ok()
}

/// The legacy refs in the ref fields of the manifest `value` ([`REF_LISTS`]).
fn find_legacy_refs(value: &Value, out: &mut Vec<String>) {
    for list in REF_LISTS {
        for item in value
            .get(list)
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(r) = item.get("ref").and_then(Value::as_str)
                && is_legacy_ref(r)
            {
                out.push(r.to_string());
            }
        }
    }
}

/// The legacy refs in the ref fields of the manifest `bytes`; `None` when it isn't JSON, so
/// nothing can be said of its refs.
fn legacy_refs_in(bytes: &[u8]) -> Option<Vec<String>> {
    let mut refs = Vec::new();
    find_legacy_refs(&json_of(std::str::from_utf8(bytes).ok()?)?, &mut refs);
    Some(refs)
}

/// The JSON of `text` (a leading byte-order mark is skipped), or `None`.
fn json_of(text: &str) -> Option<Value> {
    serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(text)).ok()
}

/// The manifest `value` with the legacy refs of its ref fields ([`REF_LISTS`]) written with
/// [`SCHEME`] instead, and nothing else changed.
fn with_new_scheme(value: &Value) -> Value {
    let mut out = value.clone();
    for list in REF_LISTS {
        let items = out.get_mut(list).and_then(Value::as_array_mut);
        for item in items.into_iter().flatten() {
            if let Some(slot) = item.get_mut("ref")
                && let Some(r) = slot.as_str()
                && is_legacy_ref(r)
            {
                *slot = Value::String(format!("{SCHEME}{}", &r[LEGACY_SCHEME.len()..]));
            }
        }
    }
    out
}

/// `text` with each `"ref": <old>` (any whitespace around the colon) written as
/// `"ref": <new>`; `old` and `new` are JSON-encoded strings. The same string after any other
/// key is left alone.
fn replace_ref_values(text: &str, old: &str, new: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(old) {
        let (before, after) = rest.split_at(at);
        let lead = before.trim_end_matches([' ', '\t', '\r', '\n']);
        let is_ref = lead.strip_suffix(':').is_some_and(|key| {
            key.trim_end_matches([' ', '\t', '\r', '\n'])
                .ends_with("\"ref\"")
        });
        out.push_str(before);
        out.push_str(if is_ref { new } else { old });
        rest = &after[old.len()..];
    }
    out.push_str(rest);
    out
}

/// `text` (a manifest) with the legacy refs of its ref fields rewritten by targeted edits:
/// each `"ref": "<legacy ref>"` value is replaced where it stands, so every other byte
/// (spacing, line endings, key order, free text that mentions or equals a legacy ref) stays as
/// it is. The result must read as the same JSON with only those ref fields changed; otherwise
/// nothing is written.
fn rewrite_legacy_refs(rel: &WsPath, text: &str) -> Result<String, StoreError> {
    let refuse = |why: &str| StoreError::Io {
        path: rel.as_str().to_string(),
        why: why.to_string(),
    };
    let Some(before) = json_of(text) else {
        return Err(refuse(
            "it isn't valid JSON, so its refs can't be rewritten",
        ));
    };
    let mut refs = Vec::new();
    find_legacy_refs(&before, &mut refs);
    refs.sort();
    refs.dedup();
    let mut out = text.to_string();
    for old in &refs {
        let new = format!("{SCHEME}{}", &old[LEGACY_SCHEME.len()..]);
        let (old, new) = (Value::String(old.clone()), Value::String(new));
        out = replace_ref_values(&out, &old.to_string(), &new.to_string());
    }
    if json_of(&out).as_ref() != Some(&with_new_scheme(&before)) {
        return Err(refuse(
            "a legacy ref in it is written another way (escaped, or under a `ref` key outside \
             inputs and pinned_inputs), so it can't be rewritten with targeted edits; rewrite \
             it by hand",
        ));
    }
    Ok(out)
}

/// The names from before the rename that `open`'s workspace still uses (owner question 1).
///
/// A manifest that can't be read (cloud-only, or a read error), or a folder that can't be
/// listed, is listed in [`LegacyNames::unreadable`], and one that isn't JSON in
/// [`LegacyNames::broken`], never an error, so it doesn't hold up the rest.
///
/// # Errors
/// `store.io` when the projects can't be listed, or it can't be told which workspace files are
/// there.
pub async fn legacy_names(open: &OpenWorkspace) -> Result<LegacyNames, ErrorBody> {
    let store = &open.store;
    let root = store.root();
    let file = |name: &str| WsPath::from_disk(name.to_string());
    let unlooked = |path: &str, e: &std::io::Error| {
        let (path, why) = (path.to_string(), e.to_string());
        StoreError::Io { path, why }.to_error("")
    };
    let there = |rel: &WsPath| present(root, rel).map_err(|e| unlooked(rel.as_str(), &e));
    let (legacy_file, new_file) = (
        there(&file(LEGACY_WORKSPACE_FILE))?,
        there(&file(WORKSPACE_FILE))?,
    );
    let new_hint = WsPath::parse(STATE_JSON).expect("the state.json path is valid");
    let state_json = there(&legacy_state_json())? && !there(&new_hint)?;
    let (mut legacy_refs, mut broken) = (Vec::new(), Vec::new());
    let AssetFiles {
        manifests,
        unread: mut unreadable,
        ..
    } = manifests_and_snapshots(root).map_err(|e| unlooked("projects", &e))?;
    for manifest in manifests {
        let bytes = match store.read(&manifest).await {
            Ok(Some(bytes)) => bytes,
            Ok(None) => continue,
            Err(e) => {
                tracing::info!(manifest = %manifest, error = %e, "a manifest can't be checked for legacy refs");
                unreadable.push(manifest.as_str().to_string());
                continue;
            }
        };
        match legacy_refs_in(&bytes) {
            Some(refs) if refs.is_empty() => {}
            Some(_) => legacy_refs.push(manifest.as_str().to_string()),
            None => broken.push(manifest.as_str().to_string()),
        }
    }
    Ok(LegacyNames {
        workspace_file: legacy_file && !new_file,
        state_json,
        legacy_refs,
        unreadable,
        broken,
        stray_file: legacy_file && new_file,
    })
}

/// The sealed snapshots that hold a legacy ref, workspace-relative: never rewritten. Then those
/// that can't be read now, with the folders that can't be listed.
async fn sealed_legacy_refs(open: &OpenWorkspace) -> (Vec<String>, Vec<String>) {
    let mut found = Vec::new();
    let AssetFiles {
        snapshots,
        mut unread,
        ..
    } = match manifests_and_snapshots(open.store.root()) {
        Ok(files) => files,
        Err(e) => return (found, vec![format!("projects ({e})")]),
    };
    for snapshot in snapshots {
        let bytes = match open.store.read(&snapshot).await {
            Ok(Some(bytes)) => bytes,
            Ok(None) => continue,
            Err(_) => {
                unread.push(snapshot.as_str().to_string());
                continue;
            }
        };
        match legacy_refs_in(&bytes) {
            Some(refs) if refs.is_empty() => {}
            Some(_) => found.push(snapshot.as_str().to_string()),
            None => unread.push(snapshot.as_str().to_string()),
        }
    }
    (found, unread)
}

/// Renames what [`legacy_names`] finds, through the store, in this order: the hint (the legacy
/// `state.json`'s bytes are written to [`STATE_JSON`], a new file; the legacy folder is left as
/// it is), the refs (each unsealed manifest by targeted, hash-checked edits), and last the
/// workspace file (moved to [`WORKSPACE_FILE`], never over a file). Nothing is deleted. A
/// sealed snapshot is never touched: it is returned as skipped. A manifest that can't be read
/// (cloud-only) is skipped too, in [`LegacyNames::unreadable`], and the rest goes on.
///
/// Each step is one store write, and until the last one the workspace still reads as it did
/// (its file is the legacy one, a missing new hint falls back to the legacy one, and legacy refs
/// still parse), so an interruption leaves a workspace the core serves; the next call finds
/// what is left and finishes it.
///
/// # Errors
/// The first store error; the steps before it stay done.
pub async fn rename_legacy(
    open: &OpenWorkspace,
    who: Writer,
) -> Result<(LegacyNames, Vec<String>), ErrorBody> {
    let found = legacy_names(open).await?;
    let store = &open.store;
    let mut renamed = LegacyNames::default();
    if found.state_json {
        let legacy = legacy_state_json();
        if let Some(bytes) = store.read(&legacy).await.map_err(|e| e.to_error(""))? {
            let new_hint = WsPath::parse(STATE_JSON).expect("the state.json path is valid");
            store
                .write(&new_hint, bytes, Expect::New, who)
                .await
                .map_err(|e| e.to_error(""))?;
            renamed.state_json = true;
        }
    }
    renamed.unreadable.clone_from(&found.unreadable);
    for manifest in &found.legacy_refs {
        let rel = WsPath::parse(manifest).map_err(|e| e.to_error(""))?;
        let edit_rel = rel.clone();
        let edit = move |current: &str| rewrite_legacy_refs(&edit_rel, current);
        match store.edit_text(&rel, &edit, who).await {
            Ok(_) => renamed.legacy_refs.push(manifest.clone()),
            // It went cloud-only since it was read: skipped like the others.
            Err(StoreError::HashConflict {
                cloud_only: true, ..
            }) => renamed.unreadable.push(manifest.clone()),
            Err(e) => return Err(e.to_error("")),
        }
    }
    if found.workspace_file {
        let (from, to) = (
            WsPath::from_disk(LEGACY_WORKSPACE_FILE.to_string()),
            WsPath::from_disk(WORKSPACE_FILE.to_string()),
        );
        store
            .rename_new(&from, &to, who)
            .await
            .map_err(|e| e.to_error(""))?;
        renamed.workspace_file = true;
    }
    tracing::info!(workspace = %open.ws.path.display(), ?renamed, "legacy names renamed");
    Ok((renamed, sealed_legacy_refs(open).await.0))
}

/// `legacy.names` and, when sealed snapshots hold legacy refs, `legacy.sealed_refs`.
async fn legacy_checks(open: &OpenWorkspace, rename: bool, who: Writer) -> Vec<DoctorCheck> {
    legacy_group(open, rename, who)
        .await
        .unwrap_or_else(|names| vec![names])
}

/// [`legacy_checks`]; `Err` with `legacy.names` `skipped` when the names can't be checked.
async fn legacy_group(
    open: &OpenWorkspace,
    rename: bool,
    who: Writer,
) -> Result<Vec<DoctorCheck>, DoctorCheck> {
    const ID: &str = "legacy.names";
    let found = match legacy_names(open).await {
        Ok(found) => found,
        Err(e) => {
            return Err(DoctorCheck::new(
                ID,
                SKIPPED,
                format!(
                    "the names from before the rename can't be checked; skipped: {}",
                    e.message
                ),
            ));
        }
    };
    let mut unreadable = found.unreadable.clone();
    let unchecked = [unreadable.as_slice(), &found.broken].concat();
    // A manifest that isn't JSON is named beside what was found: no other legacy check does.
    let broken = if found.broken.is_empty() {
        String::new()
    } else {
        format!(
            "\n{} JSON, so not checked for refs in the old scheme: {}",
            counted(found.broken.len(), "manifest isn't", "manifests aren't"),
            found.broken.join(", ")
        )
    };
    let names = if found.is_empty() && !unchecked.is_empty() {
        DoctorCheck::new(
            ID,
            SKIPPED,
            format!(
                "the workspace uses LILITH's names, as far as it can be read, but {} can't be \
                 read now; skipped: {}",
                counted(
                    unchecked.len(),
                    "manifest or folder",
                    "manifests or folders"
                ),
                unchecked.join(", ")
            ),
        )
    } else if found.is_empty() {
        DoctorCheck::new(ID, OK, "the workspace uses LILITH's names")
    } else if !rename {
        DoctorCheck::new(
            ID,
            PROBLEM,
            format!(
                "legacy names from before the rename (run lil doctor in a terminal; it asks \
                 before it renames them):\n{}{broken}",
                found.describe()
            ),
        )
    } else {
        match rename_legacy(open, who).await {
            Ok((renamed, _)) => {
                unreadable.clone_from(&renamed.unreadable);
                DoctorCheck::new(
                    ID,
                    FIXED,
                    format!("legacy names renamed:\n{}{broken}", renamed.describe()),
                )
            }
            Err(e) => DoctorCheck::new(
                ID,
                PROBLEM,
                format!(
                    "legacy names from before the rename (the rename stopped; run lil doctor \
                     again, it finishes what is left): {}\n{}{broken}",
                    e.message,
                    found.describe()
                ),
            ),
        }
    };
    let mut checks = vec![names];
    if !unreadable.is_empty() {
        checks.push(DoctorCheck::new(
            "legacy.unreadable",
            INFO,
            format!(
                "{} manifest(s) or folder(s) can't be read now (cloud-only, or a read error), so \
                 they weren't checked for refs in the old scheme and are left as they are — make \
                 them available offline, then run lil doctor again: {}",
                unreadable.len(),
                unreadable.join(", ")
            ),
        ));
    }
    if found.stray_file {
        checks.push(DoctorCheck::new(
            "legacy.stray_file",
            INFO,
            format!(
                "both {WORKSPACE_FILE} and {LEGACY_WORKSPACE_FILE} are in the workspace: LILITH \
                 reads {WORKSPACE_FILE} and leaves {LEGACY_WORKSPACE_FILE} as it is; remove it \
                 yourself once you don't need it"
            ),
        ));
    }
    let (sealed, unread) = sealed_legacy_refs(open).await;
    let unread = (!unread.is_empty()).then(|| {
        format!(
            "{} can't be read now, so refs in the old scheme may be there: {}",
            counted(
                unread.len(),
                "sealed snapshot or folder",
                "sealed snapshots or folders"
            ),
            unread.join(", ")
        )
    });
    if sealed.is_empty()
        && let Some(unread) = &unread
    {
        checks.push(DoctorCheck::new("legacy.sealed_refs", SKIPPED, unread));
    }
    if !sealed.is_empty() {
        let state = if rename && !found.is_empty() {
            SKIPPED
        } else {
            INFO
        };
        let mut detail = format!(
            "{} sealed snapshot(s) keep their refs in the old scheme and are left as they are \
             (a sealed version is never rewritten, and those refs still read): {}",
            sealed.len(),
            sealed.join(", ")
        );
        if let Some(unread) = unread {
            detail.push('\n');
            detail.push_str(&unread);
        }
        checks.push(DoctorCheck::new("legacy.sealed_refs", state, detail));
    }
    Ok(checks)
}

// ---------------------------------------------------------------------------------------------
// Claude Code permission rules (AI-110, AI-114).
// ---------------------------------------------------------------------------------------------

/// The workspace's Claude Code project settings.
const CLAUDE_SETTINGS: &str = crate::store::DOCTOR_EXEMPT_PATH;

/// Claude Code's two names for the plugin's `lil` server's tools: in your sessions, and in
/// Engine A (AI-110).
const CLAUDE_TOOL_PREFIXES: [&str; 2] = ["mcp__plugin_worldwright_lil__", "mcp__lil__"];

/// `lil-mcp`'s own tool, which the core doesn't register (Appendix F).
const LIL_STATUS: &str = "lil_status";

/// The `allow` rules (for `read` and `write` tools and `lil_status`) and the `ask` rules (for
/// `destructive` and `exec` tools), each in both of Claude Code's names, sorted.
pub fn claude_rules(tools: &[ToolDescriptor]) -> (Vec<String>, Vec<String>) {
    let mut allow = Vec::new();
    let mut ask = Vec::new();
    let add = |list: &mut Vec<String>, tool: &str| {
        for prefix in CLAUDE_TOOL_PREFIXES {
            list.push(format!("{prefix}{tool}"));
        }
    };
    add(&mut allow, LIL_STATUS);
    for t in tools {
        let name = mcp_name(&t.name);
        if matches!(t.effect, EffectClass::Destructive | EffectClass::Exec) {
            add(&mut ask, &name);
        } else {
            add(&mut allow, &name);
        }
    }
    allow.sort();
    ask.sort();
    (allow, ask)
}

/// The rules `settings` already holds in its `permissions.allow`, `ask` and `deny` lists. Empty
/// text holds none. `None` when `settings` is not a JSON object, or its `permissions` or one of
/// those lists has another type (as [`with_rules`] reads it).
fn placed_rules(settings: &str) -> Option<Vec<String>> {
    if settings.trim().is_empty() {
        return Some(Vec::new());
    }
    let root: Value = serde_json::from_str(settings).ok()?;
    let Some(permissions) = root.as_object()?.get("permissions") else {
        return Some(Vec::new());
    };
    let permissions = permissions.as_object()?;
    let mut placed = Vec::new();
    for list in ["allow", "ask", "deny"] {
        match permissions.get(list) {
            None => {}
            Some(Value::Array(rules)) => {
                placed.extend(rules.iter().filter_map(Value::as_str).map(str::to_string));
            }
            Some(_) => return None,
        }
    }
    Some(placed)
}

/// What the `claude_rules` offer's confirmation says it will add (QA-112): the tools Claude Code
/// may then use without asking (`allow`) and those it asks you about each time (`ask`), by the
/// suite's tool names, grouped in words by the part before their first dot ("asset (get, trash)"),
/// a tool without a dot by what it does, the default workspace as `workspace` words it ("the
/// default workspace \"Sketchbook\""), the settings file by its one native path in `folder`, and
/// that your own rules, the rest of the file and your user-level settings are kept. The two
/// lists and the folder are what [`DoctorChecks::claude_rules_missing`] gives.
pub fn claude_rules_will(
    label: &str,
    workspace: &str,
    folder: &Path,
    allow: &[String],
    ask: &[String],
) -> String {
    let words = |part: &str| part.replace(['_', '.'], " ");
    // The suite's tools whose names have no dot, by what they do.
    let alone_words = |name: &str| match name {
        LIL_STATUS => "the suite's status".to_string(),
        "open_in" => "opening things in another app".to_string(),
        other => format!("the {} tool", words(other)),
    };
    let list = |names: &[String]| {
        if names.is_empty() {
            return "no tools".to_string();
        }
        let mut groups: Vec<(String, Vec<String>)> = Vec::new();
        let mut alone = Vec::new();
        for name in names {
            let Some((group, rest)) = name.split_once('.') else {
                alone.push(alone_words(name));
                continue;
            };
            match groups.iter_mut().find(|(g, _)| g == group) {
                Some((_, items)) => items.push(words(rest)),
                None => groups.push((group.to_string(), vec![words(rest)])),
            }
        }
        let mut parts: Vec<String> = groups
            .into_iter()
            .map(|(group, items)| format!("{} ({})", words(&group), items.join(", ")))
            .collect();
        parts.extend(alone);
        let n = names.len();
        format!(
            "{n} {}: {}",
            if n == 1 { "tool" } else { "tools" },
            parts.join("; ")
        )
    };
    // One native path: the file's parts joined in the folder, not `/` after a `\\`.
    let settings = CLAUDE_SETTINGS
        .split('/')
        .fold(folder.to_path_buf(), |path, part| path.join(part));
    format!(
        "{label}. It adds permission rules for the suite's tools to the Claude Code settings of \
         {workspace}, in the file {}. Claude Code may use without asking {}. It asks you each \
         time before using {}. Each rule is added under both names Claude Code gives the suite's \
         tools. Your own rules and everything else in the file are kept, and your user-level \
         Claude Code settings are not touched. Nothing changes unless you approve.",
        settings.display(),
        list(allow),
        list(ask)
    )
}

/// `settings` with every rule of `allow` and `ask` that none of its `permissions.allow`, `ask`
/// or `deny` lists holds appended to its list, everything else kept, and how many were missing
/// from each list. Empty text is an empty object. `None` when `settings` is not a JSON object,
/// or its `permissions` or one of those lists has another type.
fn with_rules(settings: &str, allow: &[String], ask: &[String]) -> Option<(String, usize, usize)> {
    let mut root: Value = if settings.trim().is_empty() {
        Value::Object(serde_json::Map::new())
    } else {
        serde_json::from_str(settings).ok()?
    };
    let permissions = root
        .as_object_mut()?
        .entry("permissions")
        .or_insert_with(|| Value::Object(serde_json::Map::new()))
        .as_object_mut()?;
    let mut placed: Vec<String> = Vec::new();
    for list in ["allow", "ask", "deny"] {
        match permissions.get(list) {
            None => {}
            Some(Value::Array(rules)) => {
                placed.extend(rules.iter().filter_map(Value::as_str).map(str::to_string));
            }
            Some(_) => return None,
        }
    }
    let mut counts = [0usize; 2];
    for (count, (list, wanted)) in counts.iter_mut().zip([("allow", allow), ("ask", ask)]) {
        let missing: Vec<Value> = wanted
            .iter()
            .filter(|r| !placed.contains(r))
            .map(|r| Value::from(r.as_str()))
            .collect();
        *count = missing.len();
        if missing.is_empty() {
            continue;
        }
        permissions
            .entry(list)
            .or_insert_with(|| Value::Array(Vec::new()))
            .as_array_mut()?
            .extend(missing);
    }
    let mut text = serde_json::to_string_pretty(&root).ok()?;
    text.push('\n');
    Some((text, counts[0], counts[1]))
}

/// `claude.rules`: reports the missing rules, and adds them when `write` (the offer).
async fn claude_rules_check(store: &Store, tools: &[ToolDescriptor], write: bool) -> DoctorCheck {
    const ID: &str = "claude.rules";
    let rel = WsPath::parse(CLAUDE_SETTINGS).expect("the doctor's file names are valid");
    let text = match store.read(&rel).await {
        Ok(Some(bytes)) => match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(_) => {
                return DoctorCheck::new(
                    ID,
                    PROBLEM,
                    format!(
                        "the Claude Code settings file is not UTF-8 text — save it as UTF-8, \
                         then run lil doctor: {CLAUDE_SETTINGS}"
                    ),
                );
            }
        },
        Ok(None) => String::new(),
        Err(e) => {
            return DoctorCheck::new(
                ID,
                SKIPPED,
                format!("the Claude Code settings file can't be read; skipped: {e}"),
            );
        }
    };
    let (allow, ask) = claude_rules(tools);
    let Some((_, missing_allow, missing_ask)) = with_rules(&text, &allow, &ask) else {
        return DoctorCheck::new(
            ID,
            PROBLEM,
            format!(
                "the Claude Code settings file is not a JSON object with permissions lists, so \
                 its rules for the suite's tools can't be checked — fix the file, then run lil \
                 doctor again: {CLAUDE_SETTINGS}"
            ),
        );
    };
    if missing_allow + missing_ask == 0 {
        return DoctorCheck::new(
            ID,
            OK,
            format!("{CLAUDE_SETTINGS} has the Claude Code rules for the suite's tools"),
        );
    }
    let counted = format!(
        "{missing_allow} allow rule(s) for the suite's reading and writing tools and \
         {missing_ask} ask rule(s) for its destructive and exec tools"
    );
    if !write {
        return DoctorCheck::new(
            ID,
            INFO,
            format!(
                "the Claude Code settings file lacks {counted}; lil doctor in a terminal adds \
                 them after you answer y: {CLAUDE_SETTINGS}"
            ),
        );
    }
    let edit = move |current: &str| -> Result<String, StoreError> {
        with_rules(current, &allow, &ask)
            .map(|(text, _, _)| text)
            .ok_or_else(|| StoreError::Io {
                path: CLAUDE_SETTINGS.to_string(),
                why: "it is not a JSON object with permissions lists".to_string(),
            })
    };
    // AI-114's file: the one path the doctor writes as you (CORE-040; P4b-R29).
    match store.edit_text(&rel, &edit, Writer::Doctor).await {
        Ok(_) => DoctorCheck::new(ID, FIXED, format!("added to {CLAUDE_SETTINGS}: {counted}")),
        Err(e) => DoctorCheck::new(
            ID,
            PROBLEM,
            format!("the Claude Code settings file can't be written — run lil doctor again: {e}"),
        ),
    }
}

// ---------------------------------------------------------------------------------------------
// Instruction files (CORE-040).
// ---------------------------------------------------------------------------------------------

/// The most paths `instruction.files` names; the rest are counted.
const INSTRUCTION_LIST_MAX: usize = 200;

/// `instruction.workspace_folder` (module docs): `None` unless the workspace folder has an
/// instruction-named component.
fn instruction_folder_check(open: &OpenWorkspace) -> Option<DoctorCheck> {
    let root = open.store.root();
    instruction_component(root).map(|component| {
        DoctorCheck::new(
            "instruction.workspace_folder",
            PROBLEM,
            format!(
                "the workspace folder is in \"{component}\", which Claude Code reads as \
                 instructions or settings, so every file the suite writes in the workspace \
                 lands there — move the workspace out of that folder (and register it again \
                 with lil workspace use): {}",
                root.display()
            ),
        )
    })
}

/// `instruction.files` (module docs): `None` when the workspace has none.
async fn instruction_check(open: &OpenWorkspace) -> Option<DoctorCheck> {
    const ID: &str = "instruction.files";
    let root = open.store.root().to_path_buf();
    let diagnostics = open.store.diagnostics().clone();
    let found = tokio::task::spawn_blocking(move || instruction_paths(&root, &diagnostics))
        .await
        .unwrap_or_else(|e| Err(std::io::Error::other(e)));
    match found {
        Ok((paths, unread)) => {
            let unread = (!unread.is_empty()).then(|| {
                format!(
                    "{} can't be read, so files Claude Code loads as instructions may be there: {}",
                    counted(unread.len(), "folder", "folders"),
                    unread.join(", ")
                )
            });
            match (instruction_detail(&paths), unread) {
                (None, None) => None,
                (None, Some(unread)) => Some(DoctorCheck::new(ID, SKIPPED, unread)),
                (Some(found), None) => Some(DoctorCheck::new(ID, INFO, found)),
                (Some(found), Some(unread)) => {
                    Some(DoctorCheck::new(ID, INFO, format!("{found}\n{unread}")))
                }
            }
        }
        Err(e) => Some(DoctorCheck::new(
            ID,
            SKIPPED,
            format!("the files Claude Code loads as instructions couldn't be listed: {e}"),
        )),
    }
}

/// Every workspace-relative path under `root` with an instruction-named component, or the
/// store's own name for one ([`names_instruction`]): files, links (never followed) and empty
/// folders, sorted, except
/// [`DOCTOR_EXEMPT_PATH`] and anything in a `.git` folder. A folder below the root that can't
/// be read is left out, reported to `diagnostics` and named beside the paths; the root itself
/// is an error.
fn instruction_paths(
    root: &Path,
    diagnostics: &PlacedSink,
) -> std::io::Result<(Vec<String>, Vec<String>)> {
    const READ_FOLDER: &str = "doctor.read_instruction_folder";
    let (mut found, mut unread) = (Vec::new(), Vec::new());
    let mut folders = vec![(String::new(), root.to_path_buf(), false)];
    while let Some((prefix, folder, inside)) = folders.pop() {
        let listed = std::fs::read_dir(lil_platform::fs::long_path(&folder))
            .and_then(Iterator::collect::<std::io::Result<Vec<_>>>);
        let entries = match listed {
            Ok(entries) => {
                // Each folder is its own subject: a good run of reading that one (QA-114).
                if !prefix.is_empty() {
                    diagnostics
                        .file(&prefix)
                        .passed(&codes::STORE_FILE_UNUSABLE, Op::of(READ_FOLDER));
                }
                entries
            }
            Err(e) if prefix.is_empty() => return Err(e),
            Err(e) => {
                tracing::warn!(folder = %prefix, error = %e, "a folder can't be read for instruction files");
                let diagnostics = diagnostics.file(&prefix);
                diagnostics.report(
                    &codes::STORE_FILE_UNUSABLE,
                    Op::of(READ_FOLDER),
                    &format!("A folder of the workspace can't be read, so it isn't checked for files Claude Code reads as instructions: {e}"),
                    json!({"folder": prefix}),
                );
                unread.push(prefix.trim_end_matches('/').to_string());
                continue;
            }
        };
        let mut empty = true;
        for entry in entries {
            empty = false;
            let own = entry.file_name().to_string_lossy().into_owned();
            if own.eq_ignore_ascii_case(".git") {
                continue;
            }
            let rel = format!("{prefix}{own}");
            let here = inside || names_instruction(&own);
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => {
                    folders.push((format!("{rel}/"), folder.join(entry.file_name()), here));
                }
                _ if here && path_key(&rel) != path_key(DOCTOR_EXEMPT_PATH) => found.push(rel),
                _ => {}
            }
        }
        if empty && inside {
            found.push(prefix.trim_end_matches('/').to_string());
        }
    }
    found.sort();
    Ok((found, unread))
}

/// `instruction.files`'s detail for `paths`: `None` for none; at most
/// [`INSTRUCTION_LIST_MAX`] named, last (the store's path cut runs to the end of a line).
fn instruction_detail(paths: &[String]) -> Option<String> {
    if paths.is_empty() {
        return None;
    }
    let shown = paths.len().min(INSTRUCTION_LIST_MAX);
    let named = if paths.len() > shown {
        format!(", the first {shown} named")
    } else {
        String::new()
    };
    Some(format!(
        "{} path(s) Claude Code loads as instructions or settings{named}: {}",
        paths.len(),
        paths[..shown].join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::workspace_tools::LFS_BASELINE_V1;

    /// A setting that was read and is wrong stays a problem when git doesn't answer the run that
    /// sets it.
    #[tokio::test] // spec: QA-108, CORE-040
    async fn a_wrong_setting_git_does_not_set_in_time_is_a_problem() {
        let env = lil_testkit::TestEnv::new();
        let ws = env.make_workspace("slow git");
        env.git_init(&ws);
        let fatal = Arc::new(|what: &str| panic!("unexpected fatal report: {what}"));
        let state = crate::state::StateDb::open(
            &env.root().join("local").join("state.db"),
            crate::state::StateScope::Workspace,
            fatal,
        )
        .unwrap();
        let probe: Arc<dyn Probe> = Arc::new(lil_platform::fs::SystemProbe);
        let store = Store::new(
            ws,
            Arc::new(state),
            crate::store::FailPoints::none(),
            lil_testkit::FakeClock::new(),
            Arc::new(lil_testkit::SeqIds::new()),
            probe.clone(),
        );
        let mut d = Doctor::new(
            probe,
            &env.git_env(),
            Arc::default(),
            Arc::default(),
            Arc::default(),
        );
        d.git_limit = Duration::ZERO;
        let key = "core.longpaths";
        let set = git_setting(&d, &store, "git.core_longpaths", key, None, true, true).await;
        assert_eq!(set.state, PROBLEM, "{}", set.detail);
    }

    /// The block's text is its classes' rows, in order, between its marker lines; each row's
    /// class is found again from a path it matches.
    #[test] // spec: ARCH-086
    fn the_block_is_the_classes_rows_and_paths_map_back_to_their_class() {
        let mut rows = vec![LFS_BEGIN.to_string()];
        for class in 0..LFS_CLASSES.len() {
            rows.extend(
                class_patterns(class)
                    .into_iter()
                    .map(|p| format!("{p} filter=lfs diff=lfs merge=lfs -text")),
            );
        }
        rows.push(LFS_END.to_string());
        assert_eq!(LFS_BASELINE_V1, format!("{}\n", rows.join("\n")));
        assert!(!LFS_BASELINE_V1.contains('\r'));
        for (path, class) in [
            ("projects/a.png", Some(0)),
            ("projects/p/assets/a/v1.0.0/x.TGA", Some(0)),
            ("projects/p/assets/a/v1.0.0/x.Png", None),
            ("projects/p/work/doc/chunks/c1.bin", Some(1)),
            ("projects/chunks/c1.bin", Some(1)),
            ("projects/p/chunks", None),
            ("projects/p/thumbs/t.webp", Some(0)),
            ("projects/p/thumbs/t.dat", Some(2)),
            ("projects/p/m.usdz", Some(3)),
            ("projects/p/s.AIFF", Some(4)),
            ("projects/p/v.webm", Some(5)),
            ("projects/p/f.woff2", Some(6)),
            ("projects/p/k.7Z", Some(7)),
            ("projects/p/a.manifest.json", None),
            ("assets/x.png", None),
        ] {
            assert_eq!(lfs_class(path, false), class, "{path}");
        }
        // With `core.ignorecase`, as git then matches the rows: letter case doesn't count.
        for (path, class) in [
            ("projects/p/assets/a/v1.0.0/x.Png", Some(0)),
            ("projects/p/Chunks/c1.bin", Some(1)),
            ("projects/p/THUMBS/t.dat", Some(2)),
            ("projects/p/k.Zip", Some(7)),
            ("projects/p/a.manifest.JSON", None),
            ("Projects/p/x.png", Some(0)),
            ("assets/x.PNG", None),
        ] {
            assert_eq!(lfs_class(path, true), class, "{path}");
        }
    }

    #[test] // spec: ARCH-086
    fn the_block_is_added_once_and_a_broken_one_is_left_alone() {
        assert_eq!(lfs_block(""), LfsBlock::Missing);
        assert_eq!(with_lfs_block(""), LFS_BASELINE_V1);
        let crlf = with_lfs_block("a -text\r\nb");
        assert_eq!(
            crlf,
            format!("a -text\r\nb\r\n{}", LFS_BASELINE_V1.replace('\n', "\r\n"))
        );
        assert_eq!(lfs_block(&crlf), LfsBlock::Present);
        assert_eq!(with_lfs_block(&crlf), crlf);
        for broken in [
            format!("{LFS_BEGIN}\n"),
            format!("{LFS_END}\n"),
            format!("{LFS_END}\n{LFS_BEGIN}\n"),
        ] {
            assert_eq!(lfs_block(&broken), LfsBlock::Broken, "{broken:?}");
            assert_eq!(with_lfs_block(&broken), broken);
        }
        // Edited rows inside the block don't count.
        let edited = format!("{LFS_BEGIN}\n# mine\n{LFS_END}  \n");
        assert_eq!(lfs_block(&edited), LfsBlock::Present);
    }

    #[test] // spec: CORE-040
    fn instruction_detail_names_at_most_200() {
        assert_eq!(instruction_detail(&[]), None);
        let two = ["CLAUDE.md".to_string(), "notes/.mcp.json".to_string()];
        assert_eq!(
            instruction_detail(&two).as_deref(),
            Some(
                "2 path(s) Claude Code loads as instructions or settings: CLAUDE.md, notes/.mcp.json"
            )
        );
        let many: Vec<String> = (0..203).map(|i| format!("p{i:03}/CLAUDE.md")).collect();
        let detail = instruction_detail(&many).unwrap();
        assert!(detail.starts_with("203 path(s) "), "{detail}");
        assert!(
            detail.starts_with(
                "203 path(s) Claude Code loads as instructions or settings, the \
                 first 200 named: p000/CLAUDE.md, "
            ),
            "{detail}"
        );
        assert!(detail.ends_with("p199/CLAUDE.md"), "{detail}");
        assert!(!detail.contains("p200/"), "{detail}");
    }
}
