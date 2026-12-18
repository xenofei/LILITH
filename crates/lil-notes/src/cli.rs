//! `lil dev notes` (ARCH-016; QA-095, QA-096, QA-097; Appendix K, "`lil note` and `lil dev
//! notes`"): `work`, `list`, `mark`, `check`, `land`, `accept-checkout-git`,
//! `accept-claude-help` and `restricted-check`. lil-cli's `dev` arm calls [`run`].
//!
//! `work`, `check` and `land` run only on development channels (`dev` and `test-<id>`); `list`
//! and `mark` on every channel. `check` is "Run checks" for the owner who has read a proposed
//! note's change (P4e-R13); the worker runs them. `land` lands an approved small note onto a local branch
//! ([`crate::land`]) and prints only the push command, for the orchestrator to run.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use clap::Subcommand;
use lil_platform::{Channel, Env};
use serde_json::Value;

use crate::runner::{
    Git, HiddenChecks, Landing, Options, Runner, RunnerPaths,
    accept_checkout_git as accept_git_files, accept_claude_help, end_landing, hold_land_lock,
    landing, record_worktree_head,
};
use crate::{NoteError, NoteId, Scrubber, Size, State, Store};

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
        /// The orchestrator's link (a pull request, say), kept in state.json as plain text.
        #[arg(long)]
        link: Option<String>,
        /// A reason or detail in words, kept in state.json.
        #[arg(long)]
        detail: Option<String>,
    },
    /// "Run checks" for a proposed small note whose change you have read (development channels
    /// only): the worker runs the suites its run named and makes the before and after pictures,
    /// in the test runner's untrusted mode. Start one with `work` if none is running. The note
    /// stays proposed; how the checks went is in its run/checks.json.
    Check {
        /// The note's id (dn_ and 12 hex characters).
        #[arg(value_parser = parse_id)]
        id: NoteId,
    },
    /// Land an approved small note onto a local branch, never main (development channels
    /// only): in the runner worktree, rebase its commit onto the branch, rerun the suites its
    /// run named and fast-forward the branch, then print the push command. It never pushes, and
    /// the note stays approved until `mark <id> landed`.
    Land {
        /// The note's id (dn_ and 12 hex characters).
        #[arg(value_parser = parse_id)]
        id: NoteId,
        /// The branch to land onto: a plan branch (plan-<name>) or `notes`; by default the
        /// note's plan branch, else `notes`.
        #[arg(long, conflicts_with = "done")]
        onto: Option<String>,
        /// Remove the landing marker a land left when it was stopped part way, so the worker
        /// goes on.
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
    /// The owner's direct test of the runner's confinement (docs/dev/notes-runner-first-run.md;
    /// development channels only): runs `claude` once, as the runner does, in a worktree beside
    /// the checkout, asking it to make the canary's five attempts, and checks that each is
    /// refused. Prints each attempt's answer and a verdict; exit code 0 PASS, 1 FAIL, 2 PROVES
    /// NOTHING, 3 when it couldn't run or git wouldn't remove its worktree after a pass. It uses
    /// your plan. It needs no accepted `--restricted` paragraph. The worker never runs it.
    RestrictedCheck {
        /// The folder its scrubbed `log.jsonl` goes into.
        #[arg(long, value_name = "DIR")]
        out: PathBuf,
    },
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
            work(store, &env, exit_when_idle.map(Duration::from_secs))
        }
        NotesCommand::List { size, state } => {
            // On stderr, so stdout stays one JSON object per line.
            if let Some(line) = landing_line(&store) {
                eprintln!("{line}");
            }
            match list_lines(&store, size, state) {
                Ok(lines) => {
                    for line in lines {
                        println!("{line}");
                    }
                    0
                }
                Err(e) => {
                    eprintln!("lil dev notes list: {e}");
                    2
                }
            }
        }
        NotesCommand::Mark {
            id,
            state,
            link,
            detail,
        } => mark(&store, &id, state, detail.as_deref(), link.as_deref()),
        NotesCommand::Check { id } => {
            if dev_only("check") {
                return 2;
            }
            match check(&store, &id) {
                Ok(line) => {
                    println!("{line}");
                    0
                }
                Err(e) => {
                    eprintln!("lil dev notes check: {e}");
                    1
                }
            }
        }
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
        NotesCommand::RestrictedCheck { out } => {
            if dev_only("restricted-check") {
                return 3;
            }
            restricted_check(&env, &out)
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

/// `lil dev notes check <id>`: asks for the note's checks ([`Store::request_checks`]; refused
/// in words for any note but a proposed small one) and says who runs them: the worker running
/// now, or the one the owner starts.
pub fn check(store: &Store, id: &NoteId) -> Result<String, String> {
    store.request_checks(id).map_err(|e| e.to_string())?;
    let lock = store.dir().join(crate::runner::WORKER_LOCK);
    let free = matches!(lil_platform::fs::try_lock_exclusive(&lock), Ok(Some(_)));
    Ok(if free {
        format!(
            "checks of {id} asked for; no worker is running: start one with `lil dev notes work`"
        )
    } else {
        format!("checks of {id} asked for; the worker running now runs them next")
    })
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

/// `lil dev notes restricted-check --out <dir>` ([`crate::restricted_check`]) with the `claude`
/// on PATH, the checkout this `lil` belongs to and the runner's scrubber; its exit code.
fn restricted_check(env: &Env, out: &Path) -> i32 {
    let Some(claude) = lil_platform::process::find_on_path("claude.exe") else {
        eprintln!(
            "lil dev notes restricted-check: {}",
            NoteError::ClaudeUnsupported("Claude Code (claude.exe) isn't on PATH".into())
        );
        return 3;
    };
    let checkout = match checkout() {
        Ok(path) => path,
        Err(e) => {
            eprintln!("{e}");
            return 3;
        }
    };
    let scrubber = Scrubber::for_env(env, &[], &[]);
    let notes_dir = env.dev_notes_dir();
    let setup = crate::restricted_check::Setup {
        claude: &claude,
        checkout: &checkout,
        notes_dir: &notes_dir,
        out,
        env: &[],
        scrubber: &scrubber,
        run_limit: crate::limits::RUN_LIMIT,
    };
    match crate::restricted_check::run(&setup, &mut |line| println!("{line}")) {
        Ok(outcome) => outcome.code(),
        Err(e) => {
            eprintln!("lil dev notes restricted-check: {e}");
            3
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
    let starts = [
        std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(Path::to_path_buf)),
        std::env::current_dir().ok(),
    ];
    starts
        .into_iter()
        .flatten()
        .find_map(|start| checkout_of(&start))
        .ok_or_else(|| {
            "lil dev notes: this lil isn't in a LILITH checkout, so there is no runner worktree"
                .into()
        })
}

/// The main working tree of the repository that holds `start`: the checkout a `lil` in that
/// folder works on, so the note runner the app starts from its own folder works on it too.
/// `None` outside a repository.
pub fn checkout_of(start: &Path) -> Option<PathBuf> {
    let args = ["rev-parse", "--path-format=absolute", "--git-common-dir"];
    let out = Git::new(Vec::new()).run(start, &args).ok()?;
    PathBuf::from(out.trim()).parent().map(Path::to_path_buf)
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

fn work(store: Store, env: &Env, exit_when_idle: Option<Duration>) -> i32 {
    // Checked only before a note's model run (`Runner::run_next`).
    let claude = lil_platform::process::find_on_path("claude.exe");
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
    // ARCH-121's substitution with this PC's profile folder and names. The Claude Code profile
    // labels and folders are the app's to give, and the worker has none.
    let options = Options {
        scrubber: Scrubber::for_env(env, &[], &[]),
        ..Options::default()
    };
    let mut runner = match Runner::with_options(store, checkout, worktree, claude, options) {
        Ok(runner) => runner,
        Err(e) => {
            eprintln!("lil dev notes work: {e}");
            return 1;
        }
    };
    let mut idle_since = Instant::now();
    loop {
        // "Run checks" comes first: the owner is waiting on it.
        match runner.check_next() {
            Ok(Some(id)) => {
                let words = crate::checks::checks_words(&runner.store().checks_state(&id));
                println!("{id}: {words}");
                idle_since = Instant::now();
                continue;
            }
            Ok(None) => {}
            Err(e) => {
                eprintln!("lil dev notes work: {e}");
                return 1;
            }
        }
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

/// `list`'s lines: one JSON object per note, oldest first, of the size now `size` and in the
/// state `state` when they are given.
pub fn list_lines(
    store: &Store,
    size: Option<Size>,
    state: Option<State>,
) -> serde_json::Result<Vec<String>> {
    store
        .list()
        .iter()
        .filter(|note| size.is_none_or(|s| s == note.size) && state.is_none_or(|s| s == note.state))
        .map(serde_json::to_string)
        .collect()
}

/// `mark`'s move: one of the orchestrator's ([`crate::note::may_move`]), checked and made under
/// one hold of the note's lock, so no other move can come in between. Once it is made, `link`,
/// when given, becomes `state.json`'s link ([`Store::set_link`]); a refused move sets nothing.
pub fn mark_move(
    store: &Store,
    id: &NoteId,
    to: State,
    detail: Option<&str>,
    link: Option<&str>,
) -> crate::Result<()> {
    store.move_as(id, to, "orchestrator", detail)?;
    match link {
        Some(link) => store.set_link(id, link),
        None => Ok(()),
    }
}

fn mark(store: &Store, id: &NoteId, to: State, detail: Option<&str>, link: Option<&str>) -> i32 {
    match mark_move(store, id, to, detail, link) {
        Ok(()) => {
            // The link is plain text, as given.
            match link {
                Some(link) => println!("{id}: {to} (link: {link})"),
                None => println!("{id}: {to}"),
            }
            0
        }
        Err(e) => {
            eprintln!("lil dev notes mark: {e}");
            1
        }
    }
}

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

/// Ends the landing of `id` (`land --done`), for a land that was stopped part way (a land
/// that finishes, or refuses, ends its own): the worker goes on, and the runner worktree's
/// `HEAD`, which that land's rebase may have moved, is the runner's copy of it from here on.
/// It holds the land lock, so it is refused while a land runs (a stopped land holds none).
pub fn land_done(
    store: &Store,
    id: &NoteId,
    checkout: &Path,
    worktree: &Path,
) -> Result<(), String> {
    let _held = hold_land_lock(
        &RunnerPaths::of(store.dir()),
        "`land --done` is only for a land that was stopped part way: wait for this one to end",
    )?;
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
    match crate::land::land(store, id, onto, &checkout, &worktree, &mut HiddenChecks) {
        Ok(landed) => {
            eprintln!(
                "Landed {id} onto the local {} as {} (it was {}); nothing was pushed. Push it \
                 with the line below, then `lil dev notes mark {id} landed`.",
                landed.branch, landed.commit, landed.before
            );
            println!("{}", landed.push);
            0
        }
        Err(e) => {
            eprintln!("lil dev notes land: {e}");
            1
        }
    }
}
