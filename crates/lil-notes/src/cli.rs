//! `lil dev notes` (ARCH-016; QA-095, QA-096, QA-097; Appendix K, "`lil note` and `lil dev
//! notes`"): `work`, `list`, `mark` and `land`. lil-cli's `dev` arm calls [`run`].
//!
//! `work` and `land` run only on development channels (`dev` and `test-<id>`); `list` and
//! `mark` on every channel. `land` here prints the commands that land an approved small note,
//! for the orchestrator to run; it runs none of them.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use clap::Subcommand;
use lil_platform::{Channel, Env};
use serde_json::Value;

use crate::runner::{
    Git, Landing, REBASE_IN_PROGRESS, Runner, RunnerPaths, accept_checkout_git as accept_git_files,
    accept_claude_help, bash, begin_landing, check_for_land, check_git_files_for_land, end_landing,
    is_suite_name, landing, now_utc, pinned_git_line, printed_pins, proposed_commit_for_land,
    record_worktree_head,
};
use crate::{NoteError, NoteId, Size, State, Store, move_allowed};

/// The runner worktree's folder name, beside the checkout (P4e-R6).
pub const RUNNER_WORKTREE: &str = "lilith-notes-runner";

/// How often an idle `work` looks for a note to run.
const IDLE_POLL: Duration = Duration::from_secs(2);

/// `lil dev notes ...`.
#[derive(Debug, Subcommand)]
pub enum NotesCommand {
    /// Run the queued small notes, one at a time, in the runner worktree beside the checkout
    /// (development channels only). One worker per channel: a second one stops at once with
    /// notes.busy. It never pushes.
    Work {
        /// Exit with code 0 after this many seconds with nothing to run; a small note waiting for
        /// the plan limit's reset counts as something to run.
        #[arg(long, value_name = "SECONDS")]
        exit_when_idle: Option<u64>,
    },
    /// Print one JSON object per line, one per note: id, app, kind, size (the size now), state
    /// and created_utc.
    List {
        /// Only notes of this size now: big or small.
        #[arg(long, value_parser = parse_size)]
        size: Option<Size>,
        /// Only notes in this state.
        #[arg(long, value_parser = parse_state)]
        state: Option<State>,
    },
    /// Make one of the orchestrator's moves: those of the big table but draft → queued, and an
    /// approved small note's move to landed, escalated or rejected. Any other is refused.
    Mark {
        /// The note's id (dn_ and 12 hex characters).
        #[arg(value_parser = parse_id)]
        id: NoteId,
        /// The state it moves to.
        #[arg(value_parser = parse_state)]
        state: State,
        /// A reason or detail in words, kept in state.json.
        #[arg(long)]
        detail: Option<String>,
    },
    /// Print the commands that land an approved small note onto a branch, never main
    /// (development channels only). It runs none of them and never pushes. While the note is
    /// being landed the worker starts no note, until `land --done <id>`.
    Land {
        /// The note's id (dn_ and 12 hex characters).
        #[arg(value_parser = parse_id)]
        id: NoteId,
        /// The plan branch to land onto (plan-<name>); by default the note's plan branch, else
        /// `notes`.
        #[arg(long, conflicts_with = "done")]
        onto: Option<String>,
        /// End the note's landing, after the push or after giving up: the worker goes on.
        #[arg(long)]
        done: bool,
    },
    /// The owner's release of notes.checkout_changed for the checkout's git files: print what
    /// changed (credentials masked), then take the files as they are (development channels
    /// only). Refused while a note runs or is being landed. The worker never runs it.
    AcceptCheckoutGit,
    /// The owner's record of the `--restricted` paragraph of `claude --help`, after the canary
    /// (docs/dev/notes-runner-first-run.md): prints it and records it; the runner starts only
    /// while the help says the same (development channels only). The worker never runs it.
    AcceptClaudeHelp,
}

fn parse_id(s: &str) -> Result<NoteId, String> {
    NoteId::parse(s).map_err(|e| e.to_string())
}

fn parse_size(s: &str) -> Result<Size, String> {
    serde_json::from_value(Value::from(s)).map_err(|_| format!("{s:?} is not a size: big or small"))
}

fn parse_state(s: &str) -> Result<State, String> {
    serde_json::from_value(Value::from(s)).map_err(|_| format!("{s:?} is not a note state"))
}

/// Runs `lil dev notes <cmd>` on this process's channel and returns the exit code: 0 done, 1
/// refused or failed, 2 when it couldn't run.
pub fn run(cmd: NotesCommand) -> i32 {
    let env = match Env::from_process() {
        Ok(env) => env,
        Err(e) => {
            eprintln!("lil dev notes: {e}");
            return 2;
        }
    };
    let store = Store::open(env.dev_notes_dir());
    let dev_only = |what: &str| {
        let stable = *env.channel() == Channel::Stable;
        if stable {
            eprintln!(
                "lil dev notes {what} runs only on a development channel (dev or test-<id>), \
                 never on stable"
            );
        }
        stable
    };
    match cmd {
        NotesCommand::Work { exit_when_idle } => {
            if dev_only("work") {
                return 2;
            }
            work(store, exit_when_idle.map(Duration::from_secs))
        }
        NotesCommand::List { size, state } => {
            // On stderr, so stdout stays one JSON object per line.
            if let Some(line) = landing_line(&store) {
                eprintln!("{line}");
            }
            for note in store.list() {
                if size.is_some_and(|s| s != note.size) || state.is_some_and(|s| s != note.state) {
                    continue;
                }
                match serde_json::to_string(&note) {
                    Ok(line) => println!("{line}"),
                    Err(e) => {
                        eprintln!("lil dev notes list: {e}");
                        return 2;
                    }
                }
            }
            0
        }
        NotesCommand::Mark { id, state, detail } => mark(&store, &id, state, detail.as_deref()),
        NotesCommand::Land { id, onto, done } => {
            if dev_only("land") {
                return 2;
            }
            if done {
                let (checkout, worktree) = match checkout_and_worktree() {
                    Ok(both) => both,
                    Err(e) => {
                        eprintln!("{e}");
                        return 2;
                    }
                };
                return match land_done(&store, &id, &checkout, &worktree) {
                    Ok(()) => {
                        println!("landing {id} done: the worker goes on");
                        0
                    }
                    Err(e) => {
                        eprintln!("lil dev notes land --done: {e}");
                        1
                    }
                };
            }
            land(&store, &id, onto.as_deref())
        }
        NotesCommand::AcceptClaudeHelp => {
            if dev_only("accept-claude-help") {
                return 2;
            }
            accept_help(&store)
        }
        NotesCommand::AcceptCheckoutGit => {
            if dev_only("accept-checkout-git") {
                return 2;
            }
            let (checkout, worktree) = match checkout_and_worktree() {
                Ok(both) => both,
                Err(e) => {
                    eprintln!("{e}");
                    return 2;
                }
            };
            match accept_checkout_git(&store, &checkout, &worktree) {
                Ok(diff) => {
                    print!("{diff}");
                    println!(
                        "The checkout's git files, as they are, are now the runner's copies: \
                         runs go on."
                    );
                    0
                }
                Err(e) => {
                    eprintln!("lil dev notes accept-checkout-git: {e}");
                    1
                }
            }
        }
    }
}

/// `lil dev notes accept-claude-help`: prints the `--restricted` paragraph of the `claude` on
/// PATH and records it as the one the runner starts with.
fn accept_help(store: &Store) -> i32 {
    let Some(claude) = lil_platform::process::find_on_path("claude.exe") else {
        eprintln!(
            "lil dev notes accept-claude-help: {}",
            NoteError::ClaudeUnsupported("Claude Code (claude.exe) isn't on PATH".into())
        );
        return 1;
    };
    match accept_claude_help(store, &claude, &[]) {
        Ok(paragraph) => {
            println!("{paragraph}");
            println!(
                "Recorded. Run the canary note (docs/dev/notes-runner-first-run.md) before any \
                 other note."
            );
            0
        }
        Err(e) => {
            eprintln!("lil dev notes accept-claude-help: {e}");
            1
        }
    }
}

/// `lil dev notes accept-checkout-git`: the masked diff of the checkout's git files against the
/// runner's copies, which then become the files as they are; refused while a note runs or is
/// being landed. The owner's only: nothing else calls it.
pub fn accept_checkout_git(
    store: &Store,
    checkout: &Path,
    worktree: &Path,
) -> Result<String, String> {
    accept_git_files(store, checkout, worktree)
}

/// The checkout this `lil` belongs to and the runner worktree beside it.
fn checkout_and_worktree() -> Result<(PathBuf, PathBuf), String> {
    let checkout = checkout()?;
    let worktree = checkout.parent().map_or_else(
        || PathBuf::from(RUNNER_WORKTREE),
        |p| p.join(RUNNER_WORKTREE),
    );
    Ok((checkout, worktree))
}

/// The checkout this `lil` belongs to: the main working tree of the repository that holds its
/// folder, else of the current folder.
fn checkout() -> Result<PathBuf, String> {
    let git = Git::new(Vec::new());
    let starts = [
        std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf)),
        std::env::current_dir().ok(),
    ];
    for start in starts.into_iter().flatten() {
        let args = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
        if let Ok(out) = git.run(&start, &args) {
            let common = PathBuf::from(out.trim());
            if let Some(root) = common.parent() {
                return Ok(root.to_path_buf());
            }
        }
    }
    Err("lil dev notes: this lil isn't in a LILITH checkout, so there is no runner worktree".into())
}

/// Whether an idle `work` exits now: when it has had nothing to run for `exit_when_idle` since
/// `idle_since`. A small note waiting for the plan limit's reset starts the idle time again, so
/// the worker stays up to run it at the reset, with nothing else to start it.
pub fn idle_exit(
    store: &Store,
    idle_since: &mut Instant,
    exit_when_idle: Option<Duration>,
) -> bool {
    let waiting = store
        .list()
        .iter()
        .any(|n| n.size == Size::Small && n.state == State::WaitingQuota);
    if waiting {
        *idle_since = Instant::now();
    }
    exit_when_idle.is_some_and(|idle| idle_since.elapsed() >= idle)
}

fn work(store: Store, exit_when_idle: Option<Duration>) -> i32 {
    let Some(claude) = lil_platform::process::find_on_path("claude.exe") else {
        eprintln!(
            "lil dev notes work: {}",
            NoteError::ClaudeUnsupported("Claude Code (claude.exe) isn't on PATH".into())
        );
        return 1;
    };
    let checkout = match checkout() {
        Ok(path) => path,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let Some(parent) = checkout.parent() else {
        eprintln!("lil dev notes work: the checkout has no parent folder for the runner worktree");
        return 2;
    };
    let worktree = parent.join(RUNNER_WORKTREE);
    let mut runner = match Runner::new(store, checkout, worktree, claude) {
        Ok(runner) => runner,
        Err(e) => {
            eprintln!("lil dev notes work: {e}");
            return 1;
        }
    };
    let mut idle_since = Instant::now();
    loop {
        match runner.run_next() {
            Ok(Some(id)) => {
                let state = runner
                    .store()
                    .get(&id)
                    .map_or_else(|e| e.to_string(), |(_, r)| r.state.to_string());
                println!("{id}: {state}");
                idle_since = Instant::now();
            }
            Ok(None) => {
                if idle_exit(runner.store(), &mut idle_since, exit_when_idle) {
                    return 0;
                }
                std::thread::sleep(IDLE_POLL);
            }
            Err(e) => {
                eprintln!("lil dev notes work: {e}");
                return 1;
            }
        }
    }
}

/// Whether the orchestrator may move a note whose size now is `size` from `from` to `to`
/// (Appendix K, "Who makes each move"): the big table's moves but `draft → queued`, and
/// `approved` to `landed`, `escalated` or `rejected`.
pub fn orchestrator_may(size: Size, from: State, to: State) -> bool {
    let approved = from == State::Approved
        && matches!(to, State::Landed | State::Escalated | State::Rejected)
        && move_allowed(size, from, to);
    let big = size == Size::Big && from != State::Draft && move_allowed(Size::Big, from, to);
    approved || big
}

/// `mark`'s move: the orchestrator's rule ([`orchestrator_may`]) is checked and the move made
/// under one hold of the note's lock, so no other move can come in between.
pub fn mark_move(store: &Store, id: &NoteId, to: State, detail: Option<&str>) -> crate::Result<()> {
    store.set_state_checked(id, to, "orchestrator", detail, |record| {
        if orchestrator_may(record.size, record.state, to) {
            Ok(())
        } else {
            Err(NoteError::Run(format!(
                "the orchestrator can't move the {} note {id} from `{}` to `{to}`; nothing was \
                 changed",
                record.size, record.state
            )))
        }
    })
}

fn mark(store: &Store, id: &NoteId, to: State, detail: Option<&str>) -> i32 {
    match mark_move(store, id, to, detail) {
        Ok(()) => {
            println!("{id}: {to}");
            0
        }
        Err(e) => {
            eprintln!("lil dev notes mark: {e}");
            1
        }
    }
}

/// The branch `land` lands onto when neither `--onto` nor the note names one.
const DEFAULT_ONTO: &str = "notes";

/// Whether `name` is a plan branch `land` may land onto: `^plan-[a-z0-9][a-z0-9-]*$`, exactly
/// and case-sensitively, so no spelling of `main` or of a ref path gets through.
pub fn is_plan_branch(name: &str) -> bool {
    name.strip_prefix("plan-").is_some_and(|rest| {
        let mut bytes = rest.bytes();
        bytes
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    })
}

/// What `land` reads from a note: its state and size now, its plan branch and the suites its
/// run named.
#[derive(Debug, Clone)]
pub struct LandInput {
    pub id: NoteId,
    pub state: State,
    pub size: Size,
    pub plan_branch: Option<String>,
    pub suites: Vec<String>,
    /// The commit the run proposed (`commit.json`), which land rebases: never the branch.
    pub commit: String,
}

/// Where `land`'s printed commands run: the checkout, the runner worktree and its git dir, the
/// runner's empty hooks folder and its build folder.
#[derive(Debug, Clone, Default)]
pub struct LandPaths {
    pub checkout: PathBuf,
    pub worktree: PathBuf,
    pub git_dir: PathBuf,
    pub hooks: PathBuf,
    pub build: PathBuf,
}

/// The commands that land `note` onto `onto` (else its plan branch, else `notes`), for the
/// orchestrator to run in Git Bash:
/// - rebase `note/<id>` in the runner worktree with `TZ=UTC` and `--reset-author-date`, with git
///   pinned as the runner pins it (`GIT_DIR`, `GIT_WORK_TREE`, the runner's empty hooks folder,
///   no fsmonitor);
/// - build the runner's build folder and rerun the suites there, through the checkout's
///   `tools/dev-shell.ps1`;
/// - fast-forward the local branch in the checkout, push it and mark the note `landed`;
/// - end the landing (`land --done`), so the worker goes on.
///
/// A named branch that isn't a plan branch ([`is_plan_branch`]) is refused before anything
/// else, `main` among them; so is a note that isn't an approved small one.
pub fn land_commands(
    note: &LandInput,
    onto: Option<&str>,
    paths: &LandPaths,
) -> Result<Vec<String>, String> {
    let named = onto
        .map(str::to_string)
        .or_else(|| note.plan_branch.clone());
    if let Some(name) = &named
        && !is_plan_branch(name)
    {
        return Err(format!(
            "lil dev notes land lands only onto a plan branch (plan-<name>: lowercase letters, \
             digits and -), never {name:?}, and never main"
        ));
    }
    let onto = named.unwrap_or_else(|| DEFAULT_ONTO.to_string());
    if note.state != State::Approved || note.size != Size::Small {
        return Err(format!(
            "note {} is a {} note in `{}`; land takes an approved small note, and only the \
             owner approves one, with \"Approve\" in the Point and note panel",
            note.id, note.size, note.state
        ));
    }
    if let Some(bad) = note.suites.iter().find(|s| !is_suite_name(s)) {
        return Err(format!(
            "the run's report names {bad:?}, which isn't a QML suite"
        ));
    }
    let id = &note.id;
    let git = pinned_git_line(&paths.git_dir, &paths.worktree, &paths.hooks);
    let shell = format!(
        "pwsh -NoProfile -File {}",
        bash(&paths.checkout.join("tools").join("dev-shell.ps1"))
    );
    let build = bash(&paths.build);
    let mut lines = vec![format!("cd {}", bash(&paths.worktree))];
    if onto == DEFAULT_ONTO {
        lines.push(format!(
            "{git} show-ref --verify --quiet refs/heads/notes || {git} branch notes origin/main"
        ));
    }
    let commit = &note.commit;
    lines.push(format!(
        "TZ=UTC {git} rebase --reset-author-date {onto} {commit}"
    ));
    if !note.suites.is_empty() {
        lines.push(format!("{shell} cmake --build {build} --target all deploy"));
    }
    for suite in &note.suites {
        lines.push(format!(
            "QT_QPA_PLATFORM=offscreen QT_QPA_FONTDIR=\"$WINDIR/Fonts\" {shell} ctest --test-dir \
             {build} -L '^qml$' -R '^{suite}$' --output-on-failure"
        ));
    }
    // The rebased commit, by id: no branch name is read after the check.
    lines.push(format!("landed=$({git} rev-parse --verify HEAD)"));
    lines.push(format!("cd {}", bash(&paths.checkout)));
    // In the checkout, the same pins, but its own hooks: they guard its pushes.
    let pins = printed_pins();
    lines.push(format!("git {pins} fetch . \"$landed:{onto}\""));
    lines.push(format!("git {pins} push origin {onto}"));
    lines.push(format!("lil dev notes mark {id} landed"));
    lines.push(format!("lil dev notes land --done {id}"));
    Ok(lines)
}

/// What `lil dev notes land <id> [--onto <branch>]` prints, or why it refuses: it reads the
/// note and its run's suites, checks the runner `worktree` first ([`check_for_land`]), and only
/// then gives [`land_commands`].
pub fn land_lines(
    store: &Store,
    id: &NoteId,
    onto: Option<&str>,
    checkout: &Path,
    worktree: &Path,
) -> Result<Vec<String>, String> {
    let (note, record) = store.get(id).map_err(|e| e.to_string())?;
    let report = store.note_dir(id).join("run").join("report.json");
    let suites = std::fs::read(&report)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|v| serde_json::from_value::<Vec<String>>(v["suites"].clone()).ok())
        .unwrap_or_default();
    let input = LandInput {
        id: id.clone(),
        state: record.state,
        size: record.size,
        plan_branch: note.build.plan_branch,
        suites,
        commit: String::new(),
    };
    // A branch that isn't a plan branch is refused before anything else.
    if let Some(name) = onto
        .map(str::to_string)
        .or_else(|| input.plan_branch.clone())
        && !is_plan_branch(&name)
    {
        return land_commands(&input, Some(&name), &LandPaths::default());
    }
    // The checkout's git files are checked as a run checks them, before the marker or a line.
    check_git_files_for_land(store, checkout, worktree)?;
    let input = LandInput {
        commit: proposed_commit_for_land(store, checkout, id)?,
        ..input
    };
    // The worker starts no note from here on, until `land --done`.
    let created = begin_landing(store, id, &now_utc())?;
    let printed = check_for_land(store, checkout, worktree)
        .map_err(|why| {
            // A rebase is finished or dropped by hand; anything else, the worker restores.
            if why.starts_with(REBASE_IN_PROGRESS) {
                return why;
            }
            format!(
                "{why}; land prints nothing until the worktree is clean (lil dev notes work \
                 restores it on its next note)"
            )
        })
        .and_then(|git_dir| {
            let own = RunnerPaths::of(store.dir());
            let paths = LandPaths {
                checkout: checkout.to_path_buf(),
                worktree: worktree.to_path_buf(),
                git_dir,
                hooks: own.hooks,
                build: own.build,
            };
            land_commands(&input, onto, &paths)
        })
        // The printed commands build the landed commit in the runner's build folder.
        .and_then(|lines| {
            store
                .clear_build()
                .map(|()| lines)
                .map_err(|e| e.to_string())
        });
    if printed.is_err() && created {
        // Refused: the landing never started.
        let _ = end_landing(store, id);
    }
    printed
}

/// Ends the landing of `id` (`land --done`): the worker goes on, and the runner worktree's
/// `HEAD`, which the printed rebase moved, is the runner's copy of it from here on.
pub fn land_done(
    store: &Store,
    id: &NoteId,
    checkout: &Path,
    worktree: &Path,
) -> Result<(), String> {
    end_landing(store, id)?;
    record_worktree_head(store, checkout, worktree)
}

/// What `list` shows while a note is being landed: `landing <id>: the worker waits`, and how
/// old the marker is (it never expires); for a marker that can't be read, that it is unreadable.
pub fn landing_line(store: &Store) -> Option<String> {
    let path = RunnerPaths::of(store.dir()).landing;
    let age = std::fs::metadata(&path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|at| at.elapsed().ok())
        .map_or_else(
            || "of unknown age".to_string(),
            |d| format!("{} old", age(d)),
        );
    Some(match landing(store)? {
        Landing::Note(id) => format!("landing {id}: the worker waits (the marker is {age})"),
        Landing::Unreadable => format!(
            "landing marker {} is unreadable: the worker waits until `lil dev notes land --done \
             <id>` removes it (the marker is {age})",
            path.display()
        ),
    })
}

/// A duration in words: `42 s`, `7 min`, `3 h 5 min` or `2 d 4 h`.
fn age(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min", s / 60),
        3600..86400 => format!("{} h {} min", s / 3600, s % 3600 / 60),
        _ => format!("{} d {} h", s / 86400, s % 86400 / 3600),
    }
}

fn land(store: &Store, id: &NoteId, onto: Option<&str>) -> i32 {
    let checkout = match checkout() {
        Ok(path) => path,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let worktree = checkout.parent().map_or_else(
        || PathBuf::from(RUNNER_WORKTREE),
        |p| p.join(RUNNER_WORKTREE),
    );
    match land_lines(store, id, onto, &checkout, &worktree) {
        Ok(lines) => {
            println!("# Run these in Git Bash to land {id}; land itself runs none of them.");
            for line in lines {
                println!("{line}");
            }
            0
        }
        Err(e) => {
            eprintln!("lil dev notes land: {e}");
            1
        }
    }
}
