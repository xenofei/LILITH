//! Fixes and the fix lifecycle (QA-003, QA-112, QA-114; PDF-R11, PDF-R12; Appendix M "Fixes",
//! "Claims from commits").
//!
//! - **The registry** ([`Fixes`]): one [`Fix`] `{id, label, asks, undo, run}` for each
//!   [`FixId`], in Appendix M's order. A code's diagnostics metadata (`codes_meta`) lists its
//!   fixes, the first being the default button, and a finding's own are those its place allows
//!   ([`fixes_at`]: a late heartbeat at an app's place has none); `diagnostics.fix {finding,
//!   fix}` runs one of the finding's own. What a fix does is its [`FixWork`]. A fix whose work a
//!   later task builds is registered with [`NotBuilt`]: it refuses with `diagnostics.fix_failed`,
//!   saying so, before anything is asked or changed; every fix of Appendix M is built now.
//! - **The stale git lock** (ARCH-083): `remove_stale_lock` acts on the `index.lock` of the
//!   finding's workspace (its place is `workspace:<id>`), through the git locks the detectors
//!   read. It deletes the file rather than moving it to the trash: the lock is git's, not the
//!   workspace's content, and the trash waits at the git gate the lock holds shut. So it can't
//!   be undone, and it asks first (QA-112), only while the lock is stale. Its `will` names the
//!   workspace by its name and folder, the lock (its whole path when it is outside the workspace
//!   folder, which the confirmation's record holds but no finding's message, data or key does,
//!   and no diagnostics bundle includes) and its age, says what was checked (no Git program on
//!   this PC, no program holding the lock open) and that Git working elsewhere (another PC
//!   through a shared folder, a Linux environment on this PC) can't be seen. On your approval
//!   it looks again (still stale: past the 60 s, no git running, no process holding it) and then
//!   removes that one file through a handle opened with no sharing, after checking once more
//!   through that handle that no git started and that the lock's last write is still the one
//!   you were shown (`GitGate::remove_lock_if`). Anything else fails the run, removing nothing;
//!   a removed lock claims the finding, and `git_lock`'s next run verifies it. The open
//!   workspaces are listed, and the lock read, on a blocking thread.
//! - **The orphans** (CORE-038, PDF-R19; Appendix M "Orphans"): `orphan_put_back` and
//!   `orphan_trash` act on the orphans the finding's workspace lists now, through
//!   `tools::OrphanWork`, the same functions `orphan.put_back` and `orphan.trash` run. Put-back
//!   moves only the orphans whose every file matches an open run, and its run names the ones it
//!   left; the trash asks once, its `will` naming the workspace by its name and folder and the
//!   orphans it will move (the first 50, then how many more), and moves only those. A tool call
//!   is a fix run of the workspace's `store.orphan` finding on its one orphan (opened when there
//!   is none: `tools::OrphanFixRuns`), and so is what recovery put back at a workspace's open
//!   ([`Diagnostics::put_back_at_recovery`]). A `done` run claims the finding; when orphans
//!   are still listed after it, `store.orphan` is reported again with them, so the finding
//!   comes back (`came_back_after` the run's fix) instead of waiting in `verifying`.
//! - **Asking** (QA-112): a fix that deletes, can't be undone, installs something or touches
//!   the agents' rules has `asks`. `diagnostics.fix` then creates a confirmation through the
//!   existing flow (`confirm`; `ConfirmWindow.qml`), as `core/drain` does: a suite-scope
//!   confirmation of the tool `diagnostics.fix` whose arguments name the finding, the fix and
//!   what it will do (`will`: the fix's label, its cost (`restart_core` names what it
//!   interrupts) and what it acts on, in plain words: no code name, no place and no id; a
//!   workspace by its name and folder, the default one for `workspace.doctor`'s offers), and
//!   answers `{pending_confirmation}`. The fix runs on your approval itself, not on a retry;
//!   a deny, an expiry or a cancel runs nothing. One confirmation per finding and fix is
//!   pending at a time, with the text of its first ask (`will` is left out of its hash). A
//!   non-interactive caller, or a core no one can answer, gets `confirm.unavailable`, checked
//!   before who may run an offer. An agent's call of one of `workspace.doctor`'s four offers is
//!   `caller.not_allowed`, as `workspace.doctor` refuses an agent's offers
//!   ([`offers_allowed`]).
//! - **A fix run** ([`FixRun`]) `{id, finding, fix, at, result, undo?}` is kept in the store's
//!   `fix_runs` and published once as `fix_ran` (a failed one's with `error` {code, message},
//!   why: a fix you approved has no call to fail), and again when undone. One you approved that
//!   couldn't run any more (its finding closed meanwhile, or the same fix was running) is a
//!   failed run too, which says so. A fix that changed
//!   something and is `done` claims its finding by the button (`{by: "button", fix, fix_run,
//!   at}`),
//!   which makes it `verifying` ([`super::findings`]); one that changes nothing
//!   (`run_check_again`, `show_job`: [`Undo::Nothing`]) claims nothing. A fix whose own check
//!   passed after it (an offer) then verifies the finding, so a later occurrence still says it
//!   came back after that fix. A run that failed is `diagnostics.fix_failed` for its call.
//!   While a fix runs for a finding, the same fix for it again is `params.invalid`.
//! - **Undo** (`diagnostics.undo {fix_run}`): only a `done` run of an [`Undo::Undoable`] fix,
//!   while its finding is kept; the run becomes `undone`, and the claim it made is taken back,
//!   whatever the finding's state now (a claim another run or you made stays). A second undo
//!   of a run while one is in flight is `params.invalid`.
//! - **Claims from commits:** `build.rs` records the `Fixes: F-<id>` ids of the build's
//!   commits, each with its newest commit's time and the number of commits naming it, as
//!   `LIL_FIX_CLAIMS` ([`build_claims`]); at start the server hands them to
//!   [`Diagnostics::claim_from_build`], which claims a finding unless it happened again under
//!   a build that already held the fix: an occurrence counts against the claim when the
//!   environment record it happened under holds the finding's id among its build's fix claims
//!   (`suite.fixes`, `F-<id>@<commits>`) with at least the claiming build's number of commits.
//!   A rebased or cherry-picked copy of a fix keeps its number, so it is still the same fix;
//!   a new fix commit for the id raises it, so a fix that failed doesn't block the next one.
//!   A record without that set (a build with no git) counts by its commit time
//!   (`suite.committed` at or after the commit's), and an occurrence with no record, or a
//!   record with neither, when it happened at or after the commit.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::SystemTime;

use futures_util::future::BoxFuture;
use lil_platform::IdSource;
use lil_protocol::codes_meta::{self, FixId};
use lil_protocol::commit_trailers::is_finding_id;
use lil_protocol::{
    CallerKind, CodeSpec, Cover, ErrorBody, NO_WORKSPACE, PendingConfirmation, args_hash, codes,
};
use lil_schema::workspace_yaml::read_workspace_yaml;
use schemars::JsonSchema;
use serde::Serialize;
use serde_json::{Value, json};

use super::detectors::git_lock::{Look, look, no_process_list};
use super::detectors::{GitRunning, WorkspaceGit};
use super::findings::finding_key;
use super::place::Component;
use super::store::{FixRunRow, Row, ms, undone_put_backs};
use super::{CheckState, DIAGNOSTICS_TOPIC, Diagnostics, Finding, Place, Refused, lock};
use crate::confirm::{ConfState, Confirm, ConfirmRequest};
use crate::session::Session;
use crate::store::git_gate::STALE_LOCK_AGE;
use crate::store::{GitGate, PutBack};
use crate::telemetry::{format_ts, parse_ts};
use crate::tools::{
    DoctorOffer, OrphanFix, OrphanFixRuns, OrphanRun, OrphanWork, claude_rules_will,
    offers_allowed, put_backs_of, recovery_undo,
};
use lil_protocol::words::{counted, elapsed_text, is_are};

/// The fixes of a finding of `code` at `place`: its code's (`codes_meta`), except that a late
/// heartbeat (`diagnostics.heartbeat_missed`) at an app's place (`process:lil-<app>`) has none.
/// Restarting the core can't restart an app's detector and ends the core's work, and no fix
/// restarts an app, so its page's steps say what to do (Appendix M "The finding").
pub fn fixes_at(code: &str, place: &str) -> &'static [FixId] {
    let core = Place::new(Component::Process, super::STORE_PROCESS);
    if code == codes::DIAGNOSTICS_HEARTBEAT_MISSED.code && place != core.as_str() {
        return &[];
    }
    codes_meta::meta(code).map_or(&[][..], |m| m.fixes)
}

/// The finding ids this build's commits claim, as `build.rs` records them (`LIL_FIX_CLAIMS`:
/// `F-<id>@<unix seconds>@<commits>`, the committer time of the newest commit naming it and the
/// number of commits naming it, comma-separated; empty with no git).
pub const LIL_FIX_CLAIMS: &str = env!("LIL_FIX_CLAIMS");

/// The claims of [`LIL_FIX_CLAIMS`].
pub fn build_claims() -> Vec<(String, i64, u32)> {
    claims_of(LIL_FIX_CLAIMS)
}

/// The claims of a list shaped as [`LIL_FIX_CLAIMS`]: each finding id with its newest commit's
/// time in Unix ms and its number of commits; an entry that isn't
/// `F-<id>@<seconds>@<commits>` is skipped.
pub fn claims_of(list: &str) -> Vec<(String, i64, u32)> {
    list.split(',')
        .filter_map(|entry| {
            let mut parts = entry.trim().split('@');
            let (id, secs, n) = (parts.next()?, parts.next()?, parts.next()?);
            let secs: i64 = secs.parse().ok()?;
            let n: u32 = n.parse().ok().filter(|n| *n > 0)?;
            (parts.next().is_none() && is_finding_id(id))
                .then(|| (id.to_string(), secs.saturating_mul(1000), n))
        })
        .collect()
}

/// Whether a fix's run can be undone (Appendix M's "Undo" column), as a finding's offered fix
/// names it ([`FixOffer`]): `none`, `nothing` or `undoable`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Undo {
    /// It can't be undone, so it asks first (QA-112).
    None,
    /// It changes nothing: there is nothing to undo, and it claims nothing.
    Nothing,
    /// `diagnostics.undo` undoes its run.
    Undoable,
}

/// What a fix's work gives when it is done.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ran {
    /// What its undo needs (an [`Undo::Undoable`] fix's).
    pub undo: Option<Value>,
    /// Its own check passed after it: the finding is verified fixed.
    pub verified: bool,
}

/// What a fix acts on and the sentence its confirmation's `will` adds ([`FixWork::scope`]).
pub type Scope = (Vec<String>, String);

/// What a fix does (module docs).
pub trait FixWork: Send + Sync {
    /// The plan task that builds it, while it is not built yet: `diagnostics.fix` then refuses
    /// it, saying so, and nothing is asked or changed.
    fn not_built(&self) -> Option<&'static str> {
        None
    }

    /// What running it costs, which its confirmation names after its label.
    fn cost(&self) -> Option<String> {
        None
    }

    /// Does it for `finding`, as `caller`'s; `Err` says why it failed.
    fn run<'a>(
        &'a self,
        d: &'a Diagnostics,
        finding: &'a Finding,
        caller: &'a CallerKind,
    ) -> BoxFuture<'a, Result<Ran, String>>;

    /// What it will act on, read when it is asked for (the orphans the finding's workspace
    /// lists), with the sentence its confirmation's `will` adds; `None` for a fix that acts on
    /// no list. `Err` says why it can't run: nothing is asked or changed.
    fn scope<'a>(
        &'a self,
        _d: &'a Diagnostics,
        _finding: &'a Finding,
    ) -> BoxFuture<'a, Result<Option<Scope>, String>> {
        Box::pin(async { Ok(None) })
    }

    /// Does it for `finding` on `scope` only (what [`FixWork::scope`] gave when it asked, or the
    /// one item a tool names); `None` is [`FixWork::run`]. `listed` is what this same call
    /// already listed (the orphans a tool checked its item against), so the work doesn't list
    /// again; `None` and the work lists once itself.
    fn run_on<'a>(
        &'a self,
        d: &'a Diagnostics,
        finding: &'a Finding,
        caller: &'a CallerKind,
        _scope: Option<&'a [String]>,
        _listed: Option<&'a [String]>,
    ) -> BoxFuture<'a, Result<Ran, String>> {
        self.run(d, finding, caller)
    }

    /// Undoes a run that gave `undo`; only an [`Undo::Undoable`] fix's is asked.
    fn undo<'a>(
        &'a self,
        _d: &'a Diagnostics,
        _undo: Option<&'a Value>,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async { Err("it can't be undone".to_string()) })
    }
}

/// One fix of the registry (Appendix M "Fixes").
#[derive(Clone)]
pub struct Fix {
    pub id: FixId,
    /// Its button's label.
    pub label: &'static str,
    /// It asks you first (QA-112).
    pub asks: bool,
    pub undo: Undo,
    pub run: Arc<dyn FixWork>,
}

impl std::fmt::Debug for Fix {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Fix")
            .field("id", &self.id)
            .field("label", &self.label)
            .field("asks", &self.asks)
            .field("undo", &self.undo)
            .finish_non_exhaustive()
    }
}

/// Restarting the core (`restart_core`), which the server provides.
pub trait CoreRestart: Send + Sync {
    /// What a restart now would interrupt, in plain words (QA-009, APP-034).
    fn interrupts(&self) -> String;
    /// Restarts the core: it drains and stops, and the next app connection starts a new one.
    fn restart(&self);
}

/// A fix another plan task builds (module docs).
#[derive(Debug, Clone, Copy)]
pub struct NotBuilt(pub &'static str);

impl FixWork for NotBuilt {
    fn not_built(&self) -> Option<&'static str> {
        Some(self.0)
    }

    fn run<'a>(
        &'a self,
        _d: &'a Diagnostics,
        _finding: &'a Finding,
        _caller: &'a CallerKind,
    ) -> BoxFuture<'a, Result<Ran, String>> {
        Box::pin(async move { Err(format!("it is not built yet ({})", self.0)) })
    }
}

/// `restart_core`: it names its cost first, then drains the core.
struct RestartCore(Arc<dyn CoreRestart>);

impl FixWork for RestartCore {
    fn cost(&self) -> Option<String> {
        Some(format!(
            "What the core is running is interrupted and not run again: {}. Open documents \
             keep working and keep autosaving; AI and workspace actions wait until the core is \
             back.",
            self.0.interrupts()
        ))
    }

    fn run<'a>(
        &'a self,
        _d: &'a Diagnostics,
        _finding: &'a Finding,
        _caller: &'a CallerKind,
    ) -> BoxFuture<'a, Result<Ran, String>> {
        Box::pin(async move {
            self.0.restart();
            Ok(Ran::default())
        })
    }
}

/// `run_check_again`: the finding's check (`check:<id>`) runs now; its result opens or
/// verifies the finding as any run does.
struct RunCheckAgain;

impl FixWork for RunCheckAgain {
    fn run<'a>(
        &'a self,
        d: &'a Diagnostics,
        finding: &'a Finding,
        _caller: &'a CallerKind,
    ) -> BoxFuture<'a, Result<Ran, String>> {
        Box::pin(async move {
            let id = finding
                .place
                .strip_prefix("check:")
                .ok_or("this is no diagnostics check's finding")?;
            d.run_check(id)
                .await
                .ok_or_else(|| format!("Diagnostics has no check {id}"))?;
            Ok(Ran::default())
        })
    }
}

/// `show_job`: the app shows the job its finding names; the core does nothing.
struct ShowJob;

impl FixWork for ShowJob {
    fn run<'a>(
        &'a self,
        _d: &'a Diagnostics,
        _finding: &'a Finding,
        _caller: &'a CallerKind,
    ) -> BoxFuture<'a, Result<Ran, String>> {
        Box::pin(async { Ok(Ran::default()) })
    }
}

/// One of `workspace.doctor`'s offers, in the default workspace: done when the check it fixes
/// is then `ok` or `fixed`. Its confirmation names the default workspace.
struct Offer(DoctorOffer);

impl FixWork for Offer {
    fn scope<'a>(
        &'a self,
        d: &'a Diagnostics,
        _finding: &'a Finding,
    ) -> BoxFuture<'a, Result<Option<Scope>, String>> {
        Box::pin(async move {
            let named = named_workspace(d, None).await;
            Ok(Some((
                Vec::new(),
                format!(
                    "It does this in {}.",
                    workspace_words("the default workspace", named.as_ref())
                ),
            )))
        })
    }

    fn run<'a>(
        &'a self,
        d: &'a Diagnostics,
        _finding: &'a Finding,
        caller: &'a CallerKind,
    ) -> BoxFuture<'a, Result<Ran, String>> {
        Box::pin(async move {
            let doctor = d
                .doctor()
                .ok_or("this core runs no workspace checks")?
                .clone();
            let check = doctor.offer(self.0, caller).await;
            match check.state.as_str() {
                "ok" | "fixed" => Ok(Ran {
                    undo: None,
                    verified: true,
                }),
                _ => Err(check.detail),
            }
        })
    }
}

/// The workspace of a `store.orphan` finding (its place is `workspace:<id>`), and the orphans'
/// work there.
fn orphans_of<'a>(d: &Diagnostics, finding: &'a Finding) -> Result<(&'a str, OrphanWork), String> {
    let ws = finding
        .place
        .strip_prefix("workspace:")
        .ok_or("this finding is at no workspace")?;
    let doctor = d.doctor().ok_or("this core runs no workspace checks")?;
    Ok((ws, doctor.orphans()))
}

/// `orphan_put_back` (module docs): every listed orphan whose every file matches an open run
/// goes back; the others stay listed, named in the run's `left`.
struct OrphanPutBack;

impl FixWork for OrphanPutBack {
    fn run<'a>(
        &'a self,
        d: &'a Diagnostics,
        finding: &'a Finding,
        caller: &'a CallerKind,
    ) -> BoxFuture<'a, Result<Ran, String>> {
        self.run_on(d, finding, caller, None, None)
    }

    fn run_on<'a>(
        &'a self,
        d: &'a Diagnostics,
        finding: &'a Finding,
        _caller: &'a CallerKind,
        scope: Option<&'a [String]>,
        listed: Option<&'a [String]>,
    ) -> BoxFuture<'a, Result<Ran, String>> {
        Box::pin(async move {
            let (ws, work) = orphans_of(d, finding)?;
            // One listing for the call: the tool's, or this one.
            let now = match listed {
                Some(listed) => listed.to_vec(),
                None => work.listed(ws).await?,
            };
            let chosen = scope.map_or_else(|| now.clone(), <[String]>::to_vec);
            if chosen.is_empty() {
                return Err("the workspace lists no orphan now; nothing was moved".to_string());
            }
            let undo = work.put_back(ws, &chosen, &now).await?;
            Ok(Ran {
                undo: Some(undo),
                verified: false,
            })
        })
    }

    fn undo<'a>(
        &'a self,
        d: &'a Diagnostics,
        undo: Option<&'a Value>,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(orphan_undo(d, undo))
    }
}

/// `orphan_trash` (module docs): it asks once, naming the listed orphans it will move to the
/// trash; a sealed version folder and a leftover in the legacy workspace data folder stay
/// listed (`OrphanWork::refuses_trash`).
struct OrphanTrash;

impl FixWork for OrphanTrash {
    fn run<'a>(
        &'a self,
        d: &'a Diagnostics,
        finding: &'a Finding,
        caller: &'a CallerKind,
    ) -> BoxFuture<'a, Result<Ran, String>> {
        self.run_on(d, finding, caller, None, None)
    }

    fn scope<'a>(
        &'a self,
        d: &'a Diagnostics,
        finding: &'a Finding,
    ) -> BoxFuture<'a, Result<Option<Scope>, String>> {
        Box::pin(async move {
            let (ws, work) = orphans_of(d, finding)?;
            let (will, left) = trash_scope(work.listed(ws).await?);
            if will.is_empty() {
                let whys: Vec<String> = left.iter().map(|(_, why)| why.clone()).collect();
                return Err(if whys.is_empty() {
                    "the workspace lists no orphan now".to_string()
                } else {
                    // Each why on its own line, its path last (Appendix M "App reports").
                    format!(
                        "no listed orphan can be moved to the trash:\n{}",
                        whys.join("\n")
                    )
                });
            }
            let ws_named = named_workspace(d, Some(ws.to_string())).await;
            let mut text = format!(
                "It moves {} of {} to the workspace trash, from where {} can be restored: {}.",
                counted(will.len(), "orphan", "orphans"),
                workspace_words("the workspace", ws_named.as_ref()),
                if will.len() == 1 { "it" } else { "each" },
                named(will.iter().map(String::as_str))
            );
            if !left.is_empty() {
                let names = named(left.iter().map(|(o, _)| o.as_str()));
                text = format!("{text} These stay listed: {names}.");
            }
            Ok(Some((will, text)))
        })
    }

    fn run_on<'a>(
        &'a self,
        d: &'a Diagnostics,
        finding: &'a Finding,
        _caller: &'a CallerKind,
        scope: Option<&'a [String]>,
        listed: Option<&'a [String]>,
    ) -> BoxFuture<'a, Result<Ran, String>> {
        Box::pin(async move {
            let (ws, work) = orphans_of(d, finding)?;
            // One listing for the call: the tool's, or this one.
            let now = match listed {
                Some(listed) => listed.to_vec(),
                None => work.listed(ws).await?,
            };
            let list = scope.map_or_else(|| trash_scope(now.clone()).0, <[String]>::to_vec);
            if list.is_empty() {
                return Err("the workspace lists no orphan now; nothing was moved".to_string());
            }
            let undo = work.trash(ws, &list, &now).await?;
            Ok(Ran {
                undo: Some(undo),
                verified: false,
            })
        })
    }

    fn undo<'a>(
        &'a self,
        d: &'a Diagnostics,
        undo: Option<&'a Value>,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(orphan_undo(d, undo))
    }
}

/// The most orphans a confirmation names; the rest are counted.
const NAMED: usize = 50;

/// `names` joined with commas, at most [`NAMED`] of them, then "and n more".
fn named<'a>(names: impl ExactSizeIterator<Item = &'a str>) -> String {
    let more = names.len().saturating_sub(NAMED);
    let shown: Vec<&str> = names.take(NAMED).collect();
    if more == 0 {
        shown.join(", ")
    } else {
        format!("{} and {more} more", shown.join(", "))
    }
}

/// The orphans of `listed` the trash takes, and the ones it leaves listed with why.
fn trash_scope(listed: Vec<String>) -> (Vec<String>, Vec<(String, String)>) {
    let mut will = Vec::new();
    let mut left = Vec::new();
    for orphan in listed {
        match OrphanWork::refuses_trash(&orphan) {
            Some(why) => left.push((orphan, why)),
            None => will.push(orphan),
        }
    }
    (will, left)
}

/// Undoes an orphan fix's run (`OrphanWork::undo`).
async fn orphan_undo(d: &Diagnostics, undo: Option<&Value>) -> Result<(), String> {
    let undo = undo.ok_or("the run records nothing to undo")?;
    let doctor = d.doctor().ok_or("this core runs no workspace checks")?;
    doctor.orphans().undo(undo).await
}

/// The git lock of a `git.lock_stale` finding's workspace (its place is `workspace:<id>`), and
/// how the fix tells whether git runs. It lists the open workspaces: call it on a blocking
/// thread, as the detector does.
fn stale_lock_of(
    sources: &super::detectors::DetectorSources,
    finding: &Finding,
) -> Result<(WorkspaceGit, GitRunning), String> {
    let ws = finding
        .place
        .strip_prefix("workspace:")
        .ok_or("this finding is at no workspace")?;
    let git = (sources.git_locks)()
        .into_iter()
        .find(|w| w.id == ws)
        .ok_or_else(|| format!("workspace {ws} is not open, so its git lock isn't read"))?;
    Ok((git, sources.git_running.clone()))
}

/// Runs `work` on the git lock of `finding`'s workspace on a blocking thread (module docs).
async fn on_stale_lock<T: Send + 'static>(
    d: &Diagnostics,
    finding: &Finding,
    work: impl FnOnce(WorkspaceGit, GitRunning) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let sources = d
        .detector_sources()
        .ok_or("this core reads no git locks")?
        .clone();
    let finding = finding.clone();
    tokio::task::spawn_blocking(move || {
        let (git, running) = stale_lock_of(&sources, &finding)?;
        work(git, running)
    })
    .await
    .map_err(|e| format!("the git lock's work stopped: {e}"))?
}

/// The workspace's name, as its `lilith.yaml` gives it, else its folder's name.
fn workspace_name(root: &Path) -> String {
    std::fs::read_to_string(lil_platform::fs::long_path(&root.join("lilith.yaml")))
        .ok()
        .and_then(|text| read_workspace_yaml(&text).ok())
        .and_then(|yaml| yaml.name)
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| {
            root.file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
        })
}

/// A workspace's name ([`workspace_name`]) and folder, as a confirmation names it.
type Named = (String, PathBuf);

/// The name and folder of workspace `id`, open now or the default one (the default one for
/// `None`), read on a blocking thread: listing the workspaces and reading `lilith.yaml` block.
async fn named_workspace(d: &Diagnostics, id: Option<String>) -> Option<Named> {
    let doctor = d.doctor()?.clone();
    tokio::task::spawn_blocking(move || {
        let id = id.or_else(|| doctor.default_id())?;
        let folder = doctor.folder_of(&id)?;
        Some((workspace_name(&folder), folder))
    })
    .await
    .ok()
    .flatten()
}

/// A workspace as a confirmation names it, after `what` (`the workspace`, `the default
/// workspace`): `<what> "<name>" in the folder <folder>`, or `<what>` alone when it isn't known.
fn workspace_words(what: &str, named: Option<&Named>) -> String {
    named.map_or_else(
        || what.to_string(),
        |(_, folder)| {
            format!(
                "{} in the folder {}",
                workspace_name_words(what, named),
                folder.display()
            )
        },
    )
}

/// A workspace by its name alone, after `what`: `<what> "<name>"`, or `<what>` when it isn't
/// known; for a confirmation that names its folder another way (the settings file's path).
fn workspace_name_words(what: &str, named: Option<&Named>) -> String {
    named.map_or_else(
        || what.to_string(),
        |(name, _)| format!("{what} \"{name}\""),
    )
}

/// The lock as the fix's confirmation, read on this PC, names it: relative to the workspace
/// folder when it is inside it, else its whole path, which QA-112 needs and no finding holds
/// ([`GitGate::lock_name`]).
fn shown_lock(gate: &GitGate, root: &Path) -> String {
    let lock = gate.lock_path();
    lock.strip_prefix(root)
        .unwrap_or(lock)
        .display()
        .to_string()
}

/// A last write as the scope carries it: nanoseconds since 1970.
fn written_text(at: SystemTime) -> String {
    at.duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .to_string()
}

/// `remove_stale_lock` (module docs): it asks once, naming the workspace, the lock, its age and
/// what was checked, and removes that file alone, after looking again.
struct RemoveStaleLock;

impl FixWork for RemoveStaleLock {
    fn run<'a>(
        &'a self,
        d: &'a Diagnostics,
        finding: &'a Finding,
        caller: &'a CallerKind,
    ) -> BoxFuture<'a, Result<Ran, String>> {
        self.run_on(d, finding, caller, None, None)
    }

    fn scope<'a>(
        &'a self,
        d: &'a Diagnostics,
        finding: &'a Finding,
    ) -> BoxFuture<'a, Result<Option<Scope>, String>> {
        Box::pin(on_stale_lock(d, finding, |git, running| {
            let gate = &git.gate;
            let name = gate.lock_name();
            // The age shown and the last write carried come from one read.
            let (age, written) = match look(gate, &*running, SystemTime::now()) {
                Look::Stale { age, written } => (age, written),
                not => return Err(not.not_stale(name).unwrap_or_default()),
            };
            Ok(Some((
                vec![
                    gate.lock_path().to_string_lossy().into_owned(),
                    written_text(written),
                ],
                format!(
                    "It deletes the Git lock file {} of {}, and nothing else. The lock hasn't \
                     changed for {}. On this PC, no Git program is running and no program has \
                     the lock open. Git working elsewhere can't be seen from here: on another PC \
                     through a shared folder, or in a Linux environment on this PC. Remove the \
                     lock only if you know no Git is working on this repository. A deleted lock \
                     can't be put back. The suite checks this PC again just before it deletes.",
                    shown_lock(gate, &git.root),
                    workspace_words(
                        "the workspace",
                        Some(&(workspace_name(&git.root), git.root.clone()))
                    ),
                    // In whole minutes, as the finding says it.
                    elapsed_text(i64::try_from(age.as_secs() / 60).unwrap_or(i64::MAX / 60) * 60)
                ),
            )))
        }))
    }

    fn run_on<'a>(
        &'a self,
        d: &'a Diagnostics,
        finding: &'a Finding,
        _caller: &'a CallerKind,
        scope: Option<&'a [String]>,
        _listed: Option<&'a [String]>,
    ) -> BoxFuture<'a, Result<Ran, String>> {
        let asked = scope.map(<[String]>::to_vec);
        Box::pin(on_stale_lock(d, finding, move |git, running| {
            let gate = &git.gate;
            // The lock you were asked about, and no other: the same path, and the same last
            // write.
            let mut written = None;
            if let Some(asked) = asked {
                if asked.first() != Some(&gate.lock_path().to_string_lossy().into_owned()) {
                    return Err(format!(
                        "the workspace's git folder changed since you were asked, so {} was \
                         left as it was",
                        gate.lock_name()
                    ));
                }
                written = asked.get(1).cloned();
            }
            remove_stale(gate, &*running, written.as_deref())
        }))
    }
}

/// Removes `gate`'s `index.lock` when it is stale now, and through its handle still: no git
/// runs, it wasn't written meanwhile, and, when you were asked about it, its last write is the
/// one you were shown (`asked`, [`written_text`]) (module docs).
fn remove_stale(
    gate: &GitGate,
    running: &dyn Fn() -> Result<bool, String>,
    asked: Option<&str>,
) -> Result<Ran, String> {
    let name = gate.lock_name();
    if let Some(why) = look(gate, running, SystemTime::now()).not_stale(name) {
        return Err(format!("nothing was removed, since {why}"));
    }
    let why_not = std::cell::RefCell::new(None);
    let still = |file: &std::fs::File| -> std::io::Result<bool> {
        let written = file.metadata()?.modified()?;
        let age = SystemTime::now()
            .duration_since(written)
            .unwrap_or_default();
        let not = if age <= STALE_LOCK_AGE {
            Some("Git's lock file was written meanwhile".to_string())
        } else if asked.is_some_and(|asked| asked != written_text(written)) {
            Some("Git's lock file was written again since you were asked".to_string())
        } else {
            match running() {
                Ok(false) => None,
                Ok(true) => Some("a git process started meanwhile".to_string()),
                Err(why) => Some(no_process_list(&why)),
            }
        };
        let remove = not.is_none();
        *why_not.borrow_mut() = not;
        Ok(remove)
    };
    match gate.remove_lock_if(&still) {
        Ok(true) => {
            tracing::info!(
                lock = name,
                "the stale git lock was removed (fix remove_stale_lock)"
            );
            Ok(Ran::default())
        }
        // The words first, the lock's path last after `: ` (Appendix M "App reports").
        Ok(false) => Err(format!(
            "{}, so it was left as it was: {name}",
            why_not.into_inner().unwrap_or_default()
        )),
        Err(e) => Err(match e.raw_os_error() {
            Some(2 | 3) => format!("Git's lock file is gone already: {name}"),
            Some(32) => format!(
                "a process opened Git's lock file meanwhile, so it was left as it was: {name}"
            ),
            _ => format!("Git's lock file can't be removed ({e}): {name}"),
        }),
    }
}

/// Whether `id` is one of `workspace.doctor`'s offers.
const fn is_offer(id: FixId) -> bool {
    matches!(
        id,
        FixId::LfsBaseline | FixId::PreCommit | FixId::LegacyNames | FixId::ClaudeRules
    )
}

/// Every fix (Appendix M "Fixes"), in [`FixId::ALL`]'s order, restarting the core through
/// `restart`. A later task that builds a fix changes its row here.
pub fn registry(restart: Arc<dyn CoreRestart>) -> Vec<Fix> {
    FixId::ALL
        .iter()
        .map(|&id| {
            let (label, asks, undo, run): (_, _, _, Arc<dyn FixWork>) = match id {
                FixId::RemoveStaleLock => (
                    "Remove the stale lock",
                    true,
                    Undo::None,
                    Arc::new(RemoveStaleLock),
                ),
                FixId::OrphanPutBack => (
                    "Put the orphan back",
                    false,
                    Undo::Undoable,
                    Arc::new(OrphanPutBack),
                ),
                FixId::OrphanTrash => (
                    "Move the orphan to the trash",
                    true,
                    Undo::Undoable,
                    Arc::new(OrphanTrash),
                ),
                FixId::RestartCore => (
                    "Restart the core",
                    true,
                    Undo::None,
                    Arc::new(RestartCore(restart.clone())),
                ),
                FixId::RunCheckAgain => (
                    "Run the check again",
                    false,
                    Undo::Nothing,
                    Arc::new(RunCheckAgain),
                ),
                FixId::ShowJob => ("Show the job", false, Undo::Nothing, Arc::new(ShowJob)),
                FixId::LfsBaseline => (
                    "Add the LFS baseline",
                    true,
                    Undo::None,
                    Arc::new(Offer(DoctorOffer::LfsBaseline)),
                ),
                FixId::PreCommit => (
                    "Install the pre-commit size guard",
                    true,
                    Undo::None,
                    Arc::new(Offer(DoctorOffer::PreCommit)),
                ),
                FixId::LegacyNames => (
                    "Rename the names from before the rename",
                    true,
                    Undo::None,
                    Arc::new(Offer(DoctorOffer::LegacyNames)),
                ),
                FixId::ClaudeRules => (
                    "Add the Claude Code rules",
                    true,
                    Undo::None,
                    Arc::new(Offer(DoctorOffer::ClaudeRules)),
                ),
            };
            Fix {
                id,
                label,
                asks,
                undo,
                run,
            }
        })
        .collect()
}

/// The fixes a [`Diagnostics`] runs, and what they ask through (module docs).
pub struct Fixes {
    list: Vec<Fix>,
    confirm: Weak<Confirm>,
    ids: Arc<dyn IdSource>,
}

impl Fixes {
    /// The [`registry`], asking through `confirm` (held weakly: the confirmations outlive no
    /// core), naming its runs with `ids` (`fr_<16 hex>`).
    pub fn new(
        confirm: &Arc<Confirm>,
        ids: Arc<dyn IdSource>,
        restart: Arc<dyn CoreRestart>,
    ) -> Fixes {
        Fixes {
            list: registry(restart),
            confirm: Arc::downgrade(confirm),
            ids,
        }
    }

    /// The same, with fix `id` doing `work`.
    #[must_use]
    pub fn with_work(mut self, id: FixId, work: Arc<dyn FixWork>) -> Fixes {
        for fix in self.list.iter_mut().filter(|f| f.id == id) {
            fix.run = work.clone();
        }
        self
    }

    /// Every fix, in Appendix M's order.
    pub fn list(&self) -> &[Fix] {
        &self.list
    }

    /// The fix whose id is `id`.
    pub fn get(&self, id: &str) -> Option<&Fix> {
        self.list.iter().find(|f| f.id.id() == id)
    }
}

/// A fix run's result.
// A new word needs a higher `USER_VERSION` of the store, or an older build would set the file
// aside as damaged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FixResult {
    Done,
    Failed,
    Undone,
}

impl FixResult {
    pub const fn as_str(self) -> &'static str {
        match self {
            FixResult::Done => "done",
            FixResult::Failed => "failed",
            FixResult::Undone => "undone",
        }
    }

    fn parse(s: &str) -> FixResult {
        match s {
            "done" => FixResult::Done,
            "undone" => FixResult::Undone,
            _ => FixResult::Failed,
        }
    }
}

/// A fix run (Appendix M "Fixes"), times RFC 3339 UTC.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct FixRun {
    /// `fr_<16 hex>`.
    pub id: String,
    /// Its finding's id.
    pub finding: String,
    /// The fix's id.
    pub fix: String,
    pub at: String,
    pub result: FixResult,
    /// What its undo needs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo: Option<Value>,
}

/// `diagnostics.fix`'s answer: the fix run, or the confirmation a fix that asks waits for.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum FixAnswer {
    Ran(FixRun),
    Asked {
        pending_confirmation: PendingConfirmation,
    },
}

/// A fix run with its finding's store key.
#[derive(Debug, Clone)]
struct Recorded {
    key: String,
    run: FixRun,
}

impl Recorded {
    fn load(row: FixRunRow) -> Recorded {
        Recorded {
            run: FixRun {
                id: row.id,
                finding: format!("F-{}", row.finding.get(..6).unwrap_or_default()),
                fix: row.fix,
                at: format_ts(row.at_ms),
                result: FixResult::parse(&row.result),
                undo: row.undo.and_then(|u| serde_json::from_str(&u).ok()),
            },
            key: row.finding,
        }
    }

    fn row(&self) -> Row {
        Row::FixRun(FixRunRow {
            id: self.run.id.clone(),
            finding: self.key.clone(),
            fix: self.run.fix.clone(),
            at_ms: parse_ts(&self.run.at).unwrap_or(0),
            result: self.run.result.as_str().to_string(),
            undo: self.run.undo.as_ref().map(Value::to_string),
        })
    }
}

/// The fixes of a [`Diagnostics`]: set once by the server, the runs kept, the work in flight
/// and the confirmations a fix waits on.
pub(super) struct FixBook {
    set: OnceLock<Fixes>,
    runs: Mutex<Runs>,
    waiting: Mutex<HashSet<String>>,
    /// Why the last approved run of a check's suggested offer didn't work, by check, until
    /// it is approved again (`Suggestion::failed`).
    suggestions_failed: Mutex<HashMap<String, FixFailure>>,
}

/// The fix runs kept, and the work in flight: `fix:<finding key>|<fix>` while a fix runs,
/// `undo:<run id>` while a run is undone. Under one lock, so checking a run and marking it in
/// flight are one step.
struct Runs {
    list: Vec<Recorded>,
    in_flight: HashSet<String>,
}

impl FixBook {
    /// The runs `rows` keep.
    pub(super) fn new(rows: Vec<FixRunRow>) -> FixBook {
        FixBook {
            set: OnceLock::new(),
            runs: Mutex::new(Runs {
                list: rows.into_iter().map(Recorded::load).collect(),
                in_flight: HashSet::new(),
            }),
            waiting: Mutex::new(HashSet::new()),
            suggestions_failed: Mutex::new(HashMap::new()),
        }
    }
}

/// Work in flight, marked in [`Runs::in_flight`] until it is dropped.
struct InFlight<'a> {
    book: &'a FixBook,
    key: String,
}

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        lock(&self.book.runs).in_flight.remove(&self.key);
    }
}

impl FixBook {
    /// The runs of the findings of `keys` go, but those the store keeps
    /// ([`undone_put_backs`]): the store pruned them.
    pub(super) fn forget(&self, keys: &[String]) {
        let list = &mut lock(&self.runs).list;
        for key in keys {
            let runs = list.iter().filter(|r| r.key == *key);
            let kept = undone_put_backs(runs.map(|r| {
                let undone = r.run.result == FixResult::Undone;
                (r.run.id.as_str(), undone, r.run.undo.clone())
            }));
            list.retain(|r| r.key != *key || kept.contains(&r.run.id));
        }
    }

    /// Marks `key` in flight; `None` when it is already.
    fn begin(&self, key: String) -> Option<InFlight<'_>> {
        lock(&self.runs)
            .in_flight
            .insert(key.clone())
            .then_some(InFlight { book: self, key })
    }
}

/// One fix a finding offers, as `diagnostics.finding` answers it (`fixes`): its id, its
/// button's label, whether it asks you first and whether its run can be undone. The app makes
/// its buttons from these alone, so they are always the running core's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct FixOffer {
    pub id: &'static str,
    pub label: &'static str,
    pub asks: bool,
    pub undo: Undo,
}

/// What a setup check suggests (owner decision 2026-12-20; Appendix M "Tools",
/// `diagnostics.checks`): while its last result is `info`, what is missing in plain words and
/// the offer that adds it, which asks first. It opens no finding; `diagnostics.fix {check, fix}`
/// runs it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Suggestion {
    /// What is missing, in plain words.
    pub text: &'static str,
    /// The offer that adds it.
    pub fix: FixOffer,
    /// Why its last approved run didn't work, while the check still suggests it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failed: Option<FixFailure>,
}

/// Why a fix you approved didn't work, as Diagnostics shows it beside its code's page
/// (QA-111): the code (`diagnostics.fix_failed`) and what went wrong.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct FixFailure {
    pub code: String,
    pub message: String,
}

impl FixFailure {
    fn new(message: impl Into<String>) -> FixFailure {
        FixFailure {
            code: codes::DIAGNOSTICS_FIX_FAILED.code.to_string(),
            message: message.into(),
        }
    }
}

/// The setup checks a suggestion completes while their last result is `info`: the check, the
/// offer and what is missing.
const SUGGESTED: [(&str, FixId, &str); 1] = [(
    "claude.rules",
    FixId::ClaudeRules,
    "Claude Code is missing permission rules for the suite's tools in this workspace, so it \
     asks you before it uses them.",
)];

/// The doctor's offer that fix `id` runs, for one of `workspace.doctor`'s offers.
const fn offer_of(id: FixId) -> Option<DoctorOffer> {
    match id {
        FixId::LfsBaseline => Some(DoctorOffer::LfsBaseline),
        FixId::PreCommit => Some(DoctorOffer::PreCommit),
        FixId::LegacyNames => Some(DoctorOffer::LegacyNames),
        FixId::ClaudeRules => Some(DoctorOffer::ClaudeRules),
        _ => None,
    }
}

impl Diagnostics {
    /// Sets the fixes it runs (the server's [`Fixes::new`]), once; a second call is ignored.
    pub fn set_fixes(&self, fixes: Fixes) {
        let set = self.fixes.set.set(fixes).is_ok();
        debug_assert!(set, "Diagnostics::set_fixes called twice");
    }

    /// What check `id` suggests while its last result is `state` ([`Suggestion`]); none while
    /// it isn't `info`, for a check no suggestion completes, or while this core runs no fixes.
    pub(super) fn suggestion(&self, id: &str, state: Option<CheckState>) -> Option<Suggestion> {
        if state != Some(CheckState::Info) {
            return None;
        }
        let (_, fix_id, text) = SUGGESTED.iter().find(|(check, ..)| *check == id)?;
        let fix = self.fixes.set.get()?.get(fix_id.id())?;
        Some(Suggestion {
            text,
            fix: FixOffer {
                id: fix.id.id(),
                label: fix.label,
                asks: fix.asks,
                undo: fix.undo,
            },
            failed: lock(&self.fixes.suggestions_failed).get(id).cloned(),
        })
    }

    /// `diagnostics.fix {check, fix}`: asks you to run check `check`'s suggested offer `fix`
    /// ([`Suggestion`]), naming exactly what it adds, and runs it on your approval, then runs
    /// the check again; nothing is opened, claimed or recorded as a fix run, and a deny, an
    /// expiry or a cancel changes nothing.
    ///
    /// # Errors
    /// `diagnostics.finding_unknown` for a check Diagnostics doesn't hold; `params.invalid` when
    /// the check suggests no such fix now (its last result isn't `info`); `confirm.unavailable`
    /// when no one can be asked; `caller.not_allowed` for an agent; `diagnostics.fix_failed`
    /// when what it would add can't be read.
    pub async fn suggested_fix(
        self: &Arc<Self>,
        check: &str,
        fix: &str,
        session: &Session,
        trace_id: &str,
    ) -> Result<PendingConfirmation, ErrorBody> {
        let error = |code: &CodeSpec, message: String| ErrorBody::new(code, message, trace_id);
        let state = self.check_state(check).ok_or_else(|| {
            error(
                &codes::DIAGNOSTICS_FINDING_UNKNOWN,
                format!("Diagnostics has no check {check}; diagnostics.checks lists them"),
            )
        })?;
        let suggested = self
            .suggestion(check, state)
            .filter(|s| s.fix.id == fix)
            .ok_or_else(|| {
                error(
                    &codes::PARAMS_INVALID,
                    format!(
                        "check {check} suggests no fix {fix} now: only a check whose last \
                         result is info suggests its offer (diagnostics.checks shows it)"
                    ),
                )
            })?;
        let fixes = self.fixes.set.get().ok_or_else(|| {
            error(
                &codes::DIAGNOSTICS_FIX_FAILED,
                "This core runs no fixes; nothing was changed.".to_string(),
            )
        })?;
        let chosen = fixes
            .get(suggested.fix.id)
            .expect("a suggestion's fix is registered");
        if session.non_interactive {
            return Err(unavailable(chosen, trace_id));
        }
        if !offers_allowed(session) {
            return Err(error(
                &codes::CALLER_NOT_ALLOWED,
                format!(
                    "\"{}\" runs only for you, from the app or lil in a terminal, as \
                     workspace.doctor's offers do; this session can't run it. Nothing was changed.",
                    chosen.label
                ),
            ));
        }
        let (doctor, offer) = match (self.doctor(), offer_of(chosen.id)) {
            (Some(doctor), Some(offer)) => (doctor.clone(), offer),
            _ => {
                return Err(error(
                    &codes::DIAGNOSTICS_FIX_FAILED,
                    "This core runs no workspace checks; nothing was asked or changed.".to_string(),
                ));
            }
        };
        let will = match offer {
            DoctorOffer::ClaudeRules => {
                let (folder, allow, ask) = doctor.claude_rules_missing().await.map_err(|why| {
                    error(
                        &codes::DIAGNOSTICS_FIX_FAILED,
                        format!(
                            "\"{}\" can't run, so nothing was asked or changed: {why}",
                            chosen.label
                        ),
                    )
                })?;
                let named = named_workspace(self, None).await;
                let workspace = workspace_name_words("the default workspace", named.as_ref());
                claude_rules_will(chosen.label, &workspace, &folder, &allow, &ask)
            }
            _ => format!("{}.", chosen.label),
        };
        let unavailable = || unavailable(chosen, trace_id);
        let confirm = fixes.confirm.upgrade().ok_or_else(unavailable)?;
        if !confirm.answerable().await {
            return Err(unavailable());
        }
        // Only `will` is shown: it names what the offer adds in plain words. The hash names the
        // check and the offer, so the same suggestion gives the same confirmation while it waits.
        let hashed = json!({"check": check, "fix": chosen.id.id()});
        let request = ConfirmRequest {
            scope: format!("{}|{NO_WORKSPACE}", session.caller),
            idem_key: format!("diagnostics.fix|check|{check}|{}", chosen.id.id()),
            tool: "diagnostics.fix".to_string(),
            args_hash: args_hash(&hashed),
            arguments: json!({ "will": will }),
            caller_kind: session.caller.to_string(),
            session_id: session.id.clone(),
            project: None,
            covers: vec![Cover::Confirm],
            cap: None,
            files: None,
            facts: None,
            facts_sha256: None,
        };
        let pending = confirm.request(request).await.map_err(|e| {
            ErrorBody::new(
                &codes::STATE_UNAVAILABLE,
                format!(
                    "The core's state database is not available, so the fix can't be confirmed; \
                     try again ({e})."
                ),
                trace_id,
            )
        })?;
        let id = pending.confirmation_id.clone();
        if lock(&self.fixes.waiting).insert(id.clone()) {
            let weak = Arc::downgrade(self);
            let (check, caller) = (check.to_string(), session.caller.clone());
            tokio::spawn(async move {
                let answer = confirm.wait_end(&id).await;
                let Some(d) = weak.upgrade() else {
                    return;
                };
                lock(&d.fixes.waiting).remove(&id);
                if answer != Some(ConfState::Approved) {
                    return;
                }
                let Some(_running) = d.fixes.begin(format!("suggested:{check}")) else {
                    // The run under way answers for both: it sets the suggestion's `failed`.
                    tracing::info!(confirmation = %id, "an approved suggestion is already running");
                    return;
                };
                lock(&d.fixes.suggestions_failed).remove(&check);
                let done = doctor.offer(offer, &caller).await;
                tracing::info!(confirmation = %id, state = %done.state, "a suggested fix ran");
                // A run that didn't work says why on the suggestion while the check still
                // suggests it (the check's own run below reads again what is missing).
                if !matches!(done.state.as_str(), "ok" | "fixed") {
                    lock(&d.fixes.suggestions_failed)
                        .insert(check.clone(), FixFailure::new(done.detail));
                }
                d.run_check(&check).await;
            });
        }
        Ok(pending)
    }

    /// The fixes a finding of `code` at `place` offers: [`fixes_at`]'s, in order, each as this
    /// core's registry has it; none while it runs no fixes, as `diagnostics.fix` then runs none.
    pub fn fix_offers(&self, code: &str, place: &str) -> Vec<FixOffer> {
        let Some(fixes) = self.fixes.set.get() else {
            return Vec::new();
        };
        fixes_at(code, place)
            .iter()
            .filter_map(|id| fixes.get(id.id()))
            .map(|fix| FixOffer {
                id: fix.id.id(),
                label: fix.label,
                asks: fix.asks,
                undo: fix.undo,
            })
            .collect()
    }

    /// `diagnostics.fix`: runs fix `fix` of the finding `finding` for `session` (module docs).
    ///
    /// # Errors
    /// `diagnostics.finding_unknown`; `params.invalid` for a fix that isn't the finding's, a
    /// finding not checked any more or a closed one; `caller.not_allowed` for an agent's offer;
    /// `diagnostics.fix_failed` for a fix not built yet or one that ran and failed;
    /// `confirm.unavailable` and `state.unavailable` for a fix that asks.
    pub async fn fix(
        self: &Arc<Self>,
        finding: &str,
        fix: &str,
        session: &Session,
        trace_id: &str,
    ) -> Result<FixAnswer, ErrorBody> {
        let error = |code: &CodeSpec, message: String| ErrorBody::new(code, message, trace_id);
        let (found, key) = self
            .change(|f, _, _| f.get(finding))
            .ok_or_else(|| unknown(trace_id))?;
        let fixes = self.fixes.set.get().ok_or_else(|| {
            error(
                &codes::DIAGNOSTICS_FIX_FAILED,
                "This core runs no fixes; nothing was changed.".to_string(),
            )
        })?;
        // A fix acts on what the core looks at.
        let its = if found.not_checked {
            &[]
        } else {
            fixes_at(&found.code, &found.place)
        };
        let Some(chosen) = fixes.get(fix).filter(|f| its.contains(&f.id)) else {
            let names: Vec<&str> = its.iter().map(|f| f.id()).collect();
            return Err(error(
                &codes::PARAMS_INVALID,
                format!(
                    "{fix} is no fix of this finding ({}); its fixes: {}",
                    found.code,
                    if names.is_empty() {
                        "none".to_string()
                    } else {
                        names.join(", ")
                    }
                ),
            ));
        };
        if let Some(task) = chosen.run.not_built() {
            return Err(error(
                &codes::DIAGNOSTICS_FIX_FAILED,
                format!(
                    "\"{}\" is not built yet ({task}); nothing was asked or changed. Follow the \
                     steps on the finding's page instead.",
                    chosen.label
                ),
            ));
        }
        if !found.state.is_open() {
            return Err(error(
                &codes::PARAMS_INVALID,
                "this finding is closed (verified fixed or dismissed); only an open one is fixed"
                    .to_string(),
            ));
        }
        if chosen.asks && session.non_interactive {
            return Err(unavailable(chosen, trace_id));
        }
        if is_offer(chosen.id) && !offers_allowed(session) {
            return Err(error(
                &codes::CALLER_NOT_ALLOWED,
                format!(
                    "\"{}\" runs only for you, from the app or lil in a terminal, as \
                     workspace.doctor's offers do; this session can't run it. Nothing was changed.",
                    chosen.label
                ),
            ));
        }
        if !chosen.asks {
            let Some(_running) = self.fixes.begin(running(&key, chosen)) else {
                return Err(error(
                    &codes::PARAMS_INVALID,
                    format!(
                        "\"{}\" is already running for this finding; wait for it to end",
                        chosen.label
                    ),
                ));
            };
            return match self
                .run_fix(chosen, &key, &found, &session.caller, None, None)
                .await
            {
                Ok(run) => Ok(FixAnswer::Ran(run)),
                Err((run, why)) => Err(failed(chosen, &run, &why, trace_id)),
            };
        }
        self.ask(fixes, chosen, &key, &found, session, trace_id)
            .await
            .map(|pending_confirmation| FixAnswer::Asked {
                pending_confirmation,
            })
    }

    /// The confirmation fix `fix` of `finding` (store key `key`) waits for, and a waiter that
    /// runs it on your approval (module docs).
    async fn ask(
        self: &Arc<Self>,
        fixes: &Fixes,
        fix: &Fix,
        key: &str,
        finding: &Finding,
        session: &Session,
        trace_id: &str,
    ) -> Result<PendingConfirmation, ErrorBody> {
        let unavailable = || unavailable(fix, trace_id);
        let confirm = fixes.confirm.upgrade().ok_or_else(unavailable)?;
        if session.non_interactive || !confirm.answerable().await {
            return Err(unavailable());
        }
        // Plain words only: no code name, no place and no id (Appendix M "Asking"); the fix's
        // own text names what it acts on.
        let mut will = format!("{}.", fix.label);
        if let Some(cost) = fix.run.cost() {
            will = format!("{will} {cost}");
        }
        // A fix that acts on a list names it, and runs on that list alone when approved.
        let scope = match fix.run.scope(self, finding).await {
            Ok(Some((scope, text))) => {
                will = format!("{will} {text}");
                Some(scope)
            }
            Ok(None) => None,
            Err(why) => {
                return Err(ErrorBody::new(
                    &codes::DIAGNOSTICS_FIX_FAILED,
                    format!(
                        "\"{}\" can't run, so nothing was asked or changed: {why}",
                        fix.label
                    ),
                    trace_id,
                ));
            }
        };
        // The hash leaves `will` out: its cost is read live (what a restart interrupts), and
        // the same finding and fix give the same confirmation while it waits, its first text.
        let hashed = json!({"finding": finding.id, "fix": fix.id.id()});
        let arguments = json!({"finding": finding.id, "fix": fix.id.id(), "will": will});
        let request = ConfirmRequest {
            scope: format!("{}|{NO_WORKSPACE}", session.caller),
            idem_key: format!("diagnostics.fix|{key}|{}", fix.id.id()),
            tool: "diagnostics.fix".to_string(),
            args_hash: args_hash(&hashed),
            arguments,
            caller_kind: session.caller.to_string(),
            session_id: session.id.clone(),
            project: None,
            covers: vec![Cover::Confirm],
            cap: None,
            files: None,
            facts: None,
            facts_sha256: None,
        };
        let pending = confirm.request(request).await.map_err(|e| {
            ErrorBody::new(
                &codes::STATE_UNAVAILABLE,
                format!(
                    "The core's state database is not available, so the fix can't be confirmed; \
                     try again ({e})."
                ),
                trace_id,
            )
        })?;
        let id = pending.confirmation_id.clone();
        if lock(&self.fixes.waiting).insert(id.clone()) {
            let (weak, key, fix_id) = (Arc::downgrade(self), key.to_string(), fix.id);
            let caller = session.caller.clone();
            tokio::spawn(async move {
                let answer = confirm.wait_end(&id).await;
                let Some(d) = weak.upgrade() else {
                    return;
                };
                lock(&d.fixes.waiting).remove(&id);
                if answer != Some(ConfState::Approved) {
                    return;
                }
                let fix = d.fixes.set.get().and_then(|f| f.get(fix_id.id())).cloned();
                let (Some(fix), Some(finding)) = (fix, d.change(|f, _, _| f.by_key(&key))) else {
                    tracing::info!(confirmation = %id, "an approved fix's finding is gone");
                    return;
                };
                // An approval that runs nothing says so, as a run that failed.
                let why = if finding.state.is_open() {
                    if let Some(_running) = d.fixes.begin(running(&key, &fix)) {
                        let _ = d
                            .run_fix(&fix, &key, &finding, &caller, scope.as_deref(), None)
                            .await;
                        return;
                    }
                    "it was already running when you approved it, so it didn't run twice"
                } else {
                    "the problem was over when you approved it, so nothing was changed"
                };
                tracing::info!(confirmation = %id, why, "an approved fix didn't run");
                let _ = d.record_ran(&fix, &key, &finding, Err(why.to_string()));
            });
        }
        Ok(pending)
    }

    /// Runs `fix` for `finding` (store key `key`) and records the run; a `done` run of a fix
    /// that changes something claims the finding, and verifies it when its own check passed.
    /// `Err` holds the failed run and why. The caller holds its [`running`] mark. `scope` is
    /// [`FixWork::run_on`]'s, and so is `listed`. A `done` orphan fix that leaves orphans
    /// listed reports `store.orphan` again with them, after the claim, so the finding comes
    /// back: one listing after the work.
    async fn run_fix(
        &self,
        fix: &Fix,
        key: &str,
        finding: &Finding,
        caller: &CallerKind,
        scope: Option<&[String]>,
        listed: Option<&[String]>,
    ) -> Result<FixRun, (FixRun, String)> {
        let outcome = fix.run.run_on(self, finding, caller, scope, listed).await;
        let ran = self.record_ran(fix, key, finding, outcome);
        if ran.is_ok() && matches!(fix.id, FixId::OrphanPutBack | FixId::OrphanTrash) {
            self.orphans_remain(finding).await;
        }
        ran
    }

    /// Reports `store.orphan` at `finding`'s workspace with the orphans it lists now, when it
    /// lists any (module docs).
    async fn orphans_remain(&self, finding: &Finding) {
        let listed = match orphans_of(self, finding) {
            Ok((ws, work)) => work.listed(ws).await.map(|l| (ws, l)),
            Err(why) => Err(why),
        };
        match listed {
            Ok((_, listed)) if listed.is_empty() => {}
            Ok((ws, listed)) => self.report(
                &codes::STORE_ORPHAN,
                Place::new(Component::Workspace, ws),
                &format!(
                    "{} {} still listed for review",
                    counted(listed.len(), "orphan", "orphans"),
                    is_are(listed.len())
                ),
                json!({ "orphans": listed }),
            ),
            Err(why) => {
                tracing::info!(finding = %finding.id, %why, "the orphans left after a fix can't be listed");
            }
        }
    }

    /// Records the run of `fix` for `finding` (store key `key`) that gave `outcome`, as
    /// [`Diagnostics::run_fix`] says.
    fn record_ran(
        &self,
        fix: &Fix,
        key: &str,
        finding: &Finding,
        outcome: Result<Ran, String>,
    ) -> Result<FixRun, (FixRun, String)> {
        let at_ms = ms(self.clock.utc_now());
        let id = match self.fixes.set.get() {
            Some(fixes) => fixes.ids.id("fr"),
            None => format!("fr_{at_ms:016x}"),
        };
        let mut run = FixRun {
            id,
            finding: finding.id.clone(),
            fix: fix.id.id().to_string(),
            at: format_ts(at_ms),
            result: FixResult::Failed,
            undo: None,
        };
        let ran = match outcome {
            Ok(ran) => ran,
            Err(why) => {
                self.keep_run(key, &run, Some(&why));
                return Err((run, why));
            }
        };
        run.result = FixResult::Done;
        run.undo = ran.undo;
        self.keep_run(key, &run, None);
        if fix.undo != Undo::Nothing {
            let claim =
                json!({"by": "button", "fix": fix.id.id(), "fix_run": run.id, "at": run.at});
            self.change(|f, now_ms, fx| {
                f.claim_key(key, &claim, fx);
                if ran.verified {
                    f.pass_key(key, now_ms, fx);
                }
            });
        }
        Ok(run)
    }

    /// Keeps `run` of the finding of store key `key` (a new one, or an undo of a kept one) and
    /// publishes its `fix_ran`, with `error` saying why when it failed (`why`).
    fn keep_run(&self, key: &str, run: &FixRun, why: Option<&str>) {
        let recorded = Recorded {
            key: key.to_string(),
            run: run.clone(),
        };
        {
            let mut runs = lock(&self.fixes.runs);
            match runs.list.iter_mut().find(|r| r.run.id == run.id) {
                Some(kept) => *kept = recorded.clone(),
                None => runs.list.push(recorded.clone()),
            }
        }
        self.store.write(vec![recorded.row()]);
        let mut data = json!({
            "kind": "fix_ran",
            "fix_run": run.id,
            "finding": run.finding,
            "fix": run.fix,
            "result": run.result.as_str(),
        });
        if let Some(why) = why {
            data["error"] = json!(FixFailure::new(why));
        }
        self.events.publish(DIAGNOSTICS_TOPIC, data);
    }

    /// `diagnostics.undo`: undoes fix run `id` (module docs).
    ///
    /// # Errors
    /// `diagnostics.finding_unknown` for a run, or its finding, that Diagnostics doesn't hold;
    /// `params.invalid` for a run that isn't `done` or a fix that can't be undone;
    /// `diagnostics.fix_failed` when the undo failed.
    pub async fn undo(&self, id: &str, trace_id: &str) -> Result<FixRun, ErrorBody> {
        let error = |code: &CodeSpec, message: String| ErrorBody::new(code, message, trace_id);
        let recorded = lock(&self.fixes.runs)
            .list
            .iter()
            .find(|r| r.run.id == id)
            .cloned()
            .ok_or_else(|| {
                error(
                    &codes::DIAGNOSTICS_FINDING_UNKNOWN,
                    format!("Diagnostics holds no fix run {id}"),
                )
            })?;
        let fix = self
            .fixes
            .set
            .get()
            .and_then(|f| f.get(&recorded.run.fix))
            .cloned()
            .ok_or_else(|| {
                error(
                    &codes::DIAGNOSTICS_FIX_FAILED,
                    format!(
                        "This core runs no fix {}; nothing was changed.",
                        recorded.run.fix
                    ),
                )
            })?;
        match fix.undo {
            Undo::None => {
                return Err(error(
                    &codes::PARAMS_INVALID,
                    format!("\"{}\" can't be undone", fix.label),
                ));
            }
            Undo::Nothing => {
                return Err(error(
                    &codes::PARAMS_INVALID,
                    format!(
                        "\"{}\" changed nothing: there is nothing to undo",
                        fix.label
                    ),
                ));
            }
            Undo::Undoable => {}
        }
        // One step under the runs' lock: the run is still done, and no undo of it is in flight.
        let _undoing = {
            let mut runs = lock(&self.fixes.runs);
            let now = runs
                .list
                .iter()
                .find(|r| r.run.id == id)
                .map_or(FixResult::Failed, |r| r.run.result);
            if now != FixResult::Done {
                return Err(error(
                    &codes::PARAMS_INVALID,
                    format!(
                        "fix run {id} is {}; only a done one can be undone",
                        now.as_str()
                    ),
                ));
            }
            let mark = format!("undo:{id}");
            if !runs.in_flight.insert(mark.clone()) {
                return Err(error(
                    &codes::PARAMS_INVALID,
                    format!("fix run {id} is being undone already; wait for it to end"),
                ));
            }
            InFlight {
                book: &self.fixes,
                key: mark,
            }
        };
        if self.change(|f, _, _| f.by_key(&recorded.key)).is_none() {
            return Err(error(
                &codes::DIAGNOSTICS_FINDING_UNKNOWN,
                "Diagnostics no longer holds the finding this fix was for".to_string(),
            ));
        }
        fix.run
            .undo(self, recorded.run.undo.as_ref())
            .await
            .map_err(|why| {
                error(
                    &codes::DIAGNOSTICS_FIX_FAILED,
                    format!("Undoing fix run {id} (\"{}\") failed: {why}", fix.label),
                )
            })?;
        let mut run = recorded.run;
        run.result = FixResult::Undone;
        self.keep_run(&recorded.key, &run, None);
        self.change(|f, _, fx| f.withdraw(&recorded.key, &run.id, fx));
        // Kept before it is answered: a core killed now would forget it, and recovery would make
        // a put-back you undid again.
        let store = self.store.clone();
        let _ = tokio::task::spawn_blocking(move || store.flush()).await;
        Ok(run)
    }

    /// `diagnostics.mark_fixed`: you claim the fix of finding `id` ("Mark as fixed"); it is
    /// `verifying`. Refused when it is no finding's id or the finding is closed.
    pub fn mark_fixed(&self, id: &str) -> Result<Vec<Finding>, Refused> {
        self.change(|f, now_ms, fx| {
            let claim = json!({"by": "you", "at": format_ts(now_ms)});
            f.claim(&[id.to_string()], &claim, fx)
        })
    }

    /// This core's build holds the fixes `claims` names (as [`build_claims`]): a good run counts
    /// toward a build's claim only then. The server says so before it installs the reporting
    /// route, so the passes made while the core starts count too.
    pub fn holds_fixes(&self, claims: &[(String, i64, u32)]) {
        self.change(|f, _, _| f.fixed_here = claims.iter().map(|(id, ..)| id.clone()).collect());
    }

    /// The claims of build `build` (Appendix M "Claims from commits"): `claims` gives finding
    /// ids with their newest commit's time (Unix ms) and their number of fix commits in this
    /// build; each open, unclaimed finding they name is claimed by the build unless one of its
    /// occurrences came back under a build that held the fix (module docs;
    /// [`super::findings::Findings::claim_build`]). The server calls it at start with
    /// [`build_claims`]. It waits for the store's writer: on the runtime, call it with
    /// `spawn_blocking`.
    pub fn claim_from_build(&self, claims: &[(String, i64, u32)], build: &str) -> Vec<Finding> {
        let times: Vec<(String, i64)> = claims
            .iter()
            .map(|(id, commit_ms, _)| (id.clone(), *commit_ms))
            .collect();
        self.holds_fixes(claims);
        let candidates = self.change(|f, _, _| f.claimable(&times));
        if candidates.is_empty() {
            return Vec::new();
        }
        self.store.flush();
        // Each finding's answer, with the newest occurrence time it was read for.
        let decided: std::collections::HashMap<String, (i64, bool)> = candidates
            .into_iter()
            .map(|(key, id, last_at_ms, commit_ms)| {
                let fixes = claims
                    .iter()
                    .filter(|(claimed, _, _)| *claimed == id)
                    .map(|(_, _, n)| *n)
                    .max()
                    .unwrap_or(1);
                let back = self.came_back_under(&key, &id, last_at_ms, commit_ms, fixes);
                (key, (last_at_ms, back))
            })
            .collect();
        self.change(|f, now_ms, fx| {
            // One that occurred again while this was read is judged by time alone.
            let came_back = |key: &str, last_at_ms: i64, commit_ms: i64| match decided.get(key) {
                Some((read_at, back)) if *read_at == last_at_ms => *back,
                _ => last_at_ms >= commit_ms,
            };
            f.claim_build(&times, came_back, build, now_ms, fx)
        })
    }

    /// Whether finding `id` (store key `key`, its newest occurrence at `last_at_ms`) came back
    /// under a build that held its fix, the claiming build's `fixes`-th fix commit for it,
    /// committed at `commit_ms` (module docs): by the records of its occurrence rows, their
    /// builds' fix claims first (holding at least `fixes` commits for the id), then their
    /// commit times; by time for the rows with no record (the newest of them counting the
    /// finding's newest occurrence, which may be a repeat on it).
    fn came_back_under(
        &self,
        key: &str,
        id: &str,
        last_at_ms: i64,
        commit_ms: i64,
        fixes: u32,
    ) -> bool {
        let groups = self.store.occurrences_by_record(key);
        let newest = groups.iter().map(|(_, at)| *at).max();
        if groups.is_empty() {
            return last_at_ms >= commit_ms;
        }
        groups.iter().any(|(hash, at)| {
            let record = hash
                .as_deref()
                .and_then(|h| self.store.env_record(h))
                .and_then(|r| serde_json::from_str::<Value>(&r).ok());
            let suite = record.as_ref().map(|r| &r["suite"]);
            if let Some(held) = suite.and_then(|s| s["fixes"].as_array()) {
                return held
                    .iter()
                    .filter_map(Value::as_str)
                    .filter_map(|f| f.strip_prefix(id)?.strip_prefix('@')?.parse::<u32>().ok())
                    .any(|n| n >= fixes);
            }
            match suite.and_then(|s| s["committed"].as_i64()) {
                Some(secs) => secs.saturating_mul(1000) >= commit_ms,
                None if Some(*at) == newest => (*at).max(last_at_ms) >= commit_ms,
                None => *at >= commit_ms,
            }
        })
    }

    /// Operation `op`, which reports `code` at `component`:`subject`, ran without failing: a
    /// good run of a claimed finding there no detector or check can test whose claim holds
    /// `op`'s key; it is verified once each key its claim holds has [`super::GOOD_RUNS`]
    /// (QA-114). `None` when it has no open claimed finding there, or its claim doesn't hold
    /// that key.
    pub fn good_run(
        &self,
        code: &CodeSpec,
        component: crate::events::PlaceComponent,
        subject: &str,
        op: crate::events::Op<'_>,
    ) -> Option<Finding> {
        let place = super::route_place(code, component, subject, op);
        self.change(|f, now_ms, fx| {
            f.good_run(code.code, &place, &op.key(subject), false, now_ms, fx)
        })
    }

    /// Records what recovery put back at the open of workspace `ws_id` (PDF-R19) as a `done`
    /// `orphan_put_back` run of its `store.orphan` finding, opened when it has none, which you
    /// can undo; the finding is then `verifying`, and `workspace.orphans` passing verifies it.
    /// Opened (or brought back) and claimed at once, it never needed you: it doesn't notify.
    pub fn put_back_at_recovery(&self, ws_id: &str, put_back: &[PutBack]) {
        if put_back.is_empty() {
            return;
        }
        let Some(fix) = self
            .fixes
            .set
            .get()
            .and_then(|f| f.get(FixId::OrphanPutBack.id()))
            .cloned()
        else {
            tracing::info!(
                workspace = ws_id,
                "orphans were put back before the fixes were set; no fix run records them"
            );
            return;
        };
        let names: Vec<&str> = put_back.iter().map(|p| p.orphan.as_str()).collect();
        let (finding, key) = self.orphan_finding(
            ws_id,
            &format!(
                "{} put back at the workspace's open",
                counted(names.len(), "orphan was", "orphans were")
            ),
            json!({ "put_back": names }),
            true,
        );
        let ran = Ran {
            undo: Some(recovery_undo(ws_id, put_back)),
            verified: false,
        };
        let _ = self.record_ran(&fix, &key, &finding, Ok(ran));
    }

    /// The put-backs of workspace `ws_id`, recovery's or a fix's, whose last run you undid:
    /// recovery doesn't make them again (Appendix M "Orphans"). `None` when the store is in
    /// memory only: it knows none of the earlier ones, and would lose the next.
    pub fn undone_put_backs(&self, ws_id: &str) -> Option<Vec<PutBack>> {
        if self.store.is_memory_only() {
            return None;
        }
        let mut undone: Vec<PutBack> = Vec::new();
        for recorded in &lock(&self.fixes.runs).list {
            let undo = recorded.run.undo.as_ref().unwrap_or(&Value::Null);
            for put_back in put_backs_of(ws_id, undo) {
                undone.retain(|u| !u.same_orphan(&put_back));
                if recorded.run.result == FixResult::Undone {
                    undone.push(put_back);
                }
            }
        }
        Some(undone)
    }

    /// The `store.orphan` finding of workspace `ws_id` and its store key, reported with
    /// `message` and `data` first when there is no open one; `claimed_at_once`: the caller
    /// claims it at once, so that report doesn't notify.
    fn orphan_finding(
        &self,
        ws_id: &str,
        message: &str,
        data: Value,
        claimed_at_once: bool,
    ) -> (Finding, String) {
        let place = Place::new(Component::Workspace, ws_id);
        let open = self
            .change(|f, _, _| f.of(codes::STORE_ORPHAN.code, &place))
            .filter(|f| f.state.is_open());
        let finding = match open {
            Some(finding) => finding,
            None => {
                if claimed_at_once {
                    self.report_claimed_at_once(&codes::STORE_ORPHAN, place.clone(), message, data);
                } else {
                    self.report(&codes::STORE_ORPHAN, place.clone(), message, data);
                }
                self.change(|f, _, _| f.of(codes::STORE_ORPHAN.code, &place))
                    .expect("the finding was just reported")
            }
        };
        (finding, finding_key(codes::STORE_ORPHAN.code, &place))
    }

    /// The fix runs of the finding of store key `key`, oldest first.
    pub(super) fn fix_runs_of(&self, key: &str) -> Vec<FixRun> {
        lock(&self.fixes.runs)
            .list
            .iter()
            .filter(|r| r.key == key)
            .map(|r| r.run.clone())
            .collect()
    }
}

impl OrphanFixRuns for Diagnostics {
    fn run<'a>(
        &'a self,
        ws_id: &'a str,
        fix: OrphanFix,
        orphan: &'a str,
        listed: &'a [String],
        caller: &'a CallerKind,
        trace_id: &'a str,
    ) -> BoxFuture<'a, Result<OrphanRun, ErrorBody>> {
        Box::pin(async move {
            let id = match fix {
                OrphanFix::PutBack => FixId::OrphanPutBack,
                OrphanFix::Trash => FixId::OrphanTrash,
            };
            let chosen = self
                .fixes
                .set
                .get()
                .and_then(|f| f.get(id.id()))
                .cloned()
                .ok_or_else(|| {
                    ErrorBody::new(
                        &codes::DIAGNOSTICS_FIX_FAILED,
                        "This core runs no fixes; nothing was changed.",
                        trace_id,
                    )
                })?;
            let (finding, key) = self.orphan_finding(
                ws_id,
                &format!("Listed for review: {orphan}"),
                json!({ "orphans": [orphan] }),
                false,
            );
            let Some(_running) = self.fixes.begin(running(&key, &chosen)) else {
                return Err(ErrorBody::new(
                    &codes::PARAMS_INVALID,
                    format!(
                        "\"{}\" is already running; wait for it to end",
                        chosen.label
                    ),
                    trace_id,
                ));
            };
            let scope = [orphan.to_string()];
            match self
                .run_fix(&chosen, &key, &finding, caller, Some(&scope), Some(listed))
                .await
            {
                Ok(run) => Ok(OrphanRun {
                    id: run.id,
                    finding: run.finding,
                    fix: run.fix,
                    at: run.at,
                    result: run.result.as_str().to_string(),
                    undo: run.undo,
                }),
                Err((run, why)) => Err(failed(&chosen, &run, &why, trace_id)),
            }
        })
    }
}

/// `diagnostics.finding_unknown` for a finding that isn't held.
fn unknown(trace_id: &str) -> ErrorBody {
    ErrorBody::new(
        &codes::DIAGNOSTICS_FINDING_UNKNOWN,
        "Diagnostics holds no finding with that id",
        trace_id,
    )
}

/// The mark of fix `fix` running for the finding of store key `key`.
fn running(key: &str, fix: &Fix) -> String {
    format!("fix:{key}|{}", fix.id.id())
}

/// `confirm.unavailable` for `fix`, which asks, when no one can be asked.
fn unavailable(fix: &Fix, trace_id: &str) -> ErrorBody {
    ErrorBody::new(
        &codes::CONFIRM_UNAVAILABLE,
        format!(
            "\"{}\" needs your confirmation, and this session has no way to ask you. Run it \
             from the LILITH app. Nothing was changed.",
            fix.label
        ),
        trace_id,
    )
}

/// `diagnostics.fix_failed` for `run` of `fix`, which failed because of `why`.
fn failed(fix: &Fix, run: &FixRun, why: &str, trace_id: &str) -> ErrorBody {
    ErrorBody::new(
        &codes::DIAGNOSTICS_FIX_FAILED,
        format!(
            "\"{}\" failed (fix run {}). It changed nothing more; follow the steps on the \
             finding's page. Why: {why}",
            fix.label, run.id
        ),
        trace_id,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoRestart;
    impl CoreRestart for NoRestart {
        fn interrupts(&self) -> String {
            String::new()
        }
        fn restart(&self) {}
    }

    /// QA-112: every fix that can't be undone, or deletes, asks first; a fix that changes
    /// nothing never asks; the registry holds every fix id once, in Appendix M's order.
    #[test] // spec: QA-112
    fn the_registry_holds_every_fix_and_what_cant_be_undone_asks() {
        let list = registry(Arc::new(NoRestart));
        let ids: Vec<FixId> = list.iter().map(|f| f.id).collect();
        assert_eq!(ids, FixId::ALL);
        for fix in &list {
            if fix.undo == Undo::None
                || matches!(fix.id, FixId::RemoveStaleLock | FixId::OrphanTrash)
            {
                assert!(fix.asks, "{fix:?} asks first");
            }
            if fix.undo == Undo::Nothing {
                assert!(!fix.asks, "{fix:?} changes nothing");
            }
        }
    }

    #[test] // spec: QA-114
    fn a_claims_list_keeps_finding_ids_only() {
        assert_eq!(
            claims_of(
                "F-0a1b2c@5@1,nope, F-ABCDEF@1@1,F-123456@2@3,F-654321,F-111111@2,F-222222@2@0"
            ),
            [
                ("F-0a1b2c".to_string(), 5_000, 1),
                ("F-123456".to_string(), 2_000, 3)
            ]
        );
        assert!(claims_of("").is_empty());
    }
}
