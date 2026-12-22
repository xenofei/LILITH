//! `git_lock` (ARCH-083): a stale `index.lock`. For each open workspace, the `index.lock` of its
//! git folder ([`GitGate`]) is read at the run: last written more than [`STALE_LOCK_AGE`] ago,
//! while no git process runs and no process holds it open, it is a fault at
//! `workspace:<workspace id>`, keyed by the workspace id and the lock, naming the lock and its
//! age: `.git\index.lock`, or for a git folder outside the workspace no part of its path at all
//! ([`GitGate::lock_name`]), so the finding's message, data and key hold no folder name. "No git
//! runs" is what this PC shows: no `git.exe` in its process list, read whole
//! ([`super::git_running`]). No lock, or one written within the 60 s, is healthy. A lock while
//! git runs or a process holds it, or one that can't be read, is unread: git may be working, and
//! the next run looks again. The lock is only read: whether it is held is told by an open with no
//! sharing, closed at once, and only for a lock past the 60 s while no git runs. The detector never
//! removes it; the fix "Remove the stale lock" does, after you confirm, through the same look
//! ([`look`]).

use std::time::{Duration, SystemTime};

use serde_json::json;

use super::{Component, DetectorFuture, Diagnostics, Observed, Seen};
use crate::store::GitGate;
use crate::store::git_gate::{OUTSIDE_LOCK_NAME, STALE_LOCK_AGE};
use lil_protocol::words::elapsed_text;

pub(super) fn run(d: &Diagnostics) -> DetectorFuture<'_> {
    Box::pin(async move {
        let Some(sources) = d.detector_sources() else {
            return Vec::new();
        };
        let (locks, running) = (sources.git_locks.clone(), sources.git_running.clone());
        tokio::task::spawn_blocking(move || {
            let now = SystemTime::now();
            locks()
                .into_iter()
                .map(|ws| Seen {
                    component: Component::Workspace,
                    // No path outside the workspace (module docs), and one for each
                    // workspace.
                    key: format!("{}:{}", ws.id, ws.gate.lock_name()),
                    observed: observed(&ws.gate, look(&ws.gate, &*running, now)),
                    subject: ws.id,
                })
                .collect()
        })
        .await
        .unwrap_or_default()
    })
}

/// What one look at a workspace's `index.lock` found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::diagnostics) enum Look {
    /// There is none.
    Gone,
    /// It was last written this long ago, within [`STALE_LOCK_AGE`].
    Young(Duration),
    /// A git process runs.
    GitRuns,
    /// A process holds it open.
    Held,
    /// It is stale: last written this long ago, at `written` (one read), unheld, while no git
    /// runs.
    Stale { age: Duration, written: SystemTime },
    /// The programs running on this PC can't be read: why.
    NoProcessList(String),
    /// It can't be read: why.
    Unreadable(String),
}

/// Why the programs running on this PC couldn't be read, as a fix that won't go on says it.
pub(in crate::diagnostics) fn no_process_list(why: &str) -> String {
    format!("the programs running on this PC couldn't be read ({why})")
}

impl Look {
    /// Why it isn't stale now, for a fix that won't remove it; `None` when it is. The lock's
    /// path `name` comes last, after `: ` (Appendix M "App reports").
    pub(in crate::diagnostics) fn not_stale(&self, name: &str) -> Option<String> {
        match self {
            Look::Stale { .. } => None,
            Look::Gone => Some(format!("Git's lock file is gone already: {name}")),
            Look::Young(age) => Some(format!(
                "Git's lock file was written {} s ago, within {} s, so git may be working: \
                 {name}",
                age.as_secs(),
                STALE_LOCK_AGE.as_secs()
            )),
            Look::GitRuns => Some("a git process runs now".to_string()),
            Look::Held => Some(format!("a process holds Git's lock file open: {name}")),
            Look::NoProcessList(why) => Some(no_process_list(why)),
            Look::Unreadable(why) => Some(format!("Git's lock file can't be read ({why}): {name}")),
        }
    }
}

/// Looks at `gate`'s `index.lock` at `now`: its age first, then whether git runs (`running`),
/// then, for a lock past the 60 s while no git runs, whether a process holds it.
pub(in crate::diagnostics) fn look(
    gate: &GitGate,
    running: &dyn Fn() -> Result<bool, String>,
    now: SystemTime,
) -> Look {
    let written = match gate.lock_written() {
        Ok(None) => return Look::Gone,
        Ok(Some(written)) => written,
        Err(e) => return Look::Unreadable(e.to_string()),
    };
    // The age and the last write a fix carries come from this one read.
    let age = now.duration_since(written).unwrap_or_default();
    if age <= STALE_LOCK_AGE {
        return Look::Young(age);
    }
    match running() {
        Ok(false) => {}
        Ok(true) => return Look::GitRuns,
        Err(why) => return Look::NoProcessList(why),
    }
    match gate.lock_held() {
        Ok(Some(false)) => Look::Stale { age, written },
        Ok(Some(true)) => Look::Held,
        Ok(None) => Look::Gone,
        Err(e) => Look::Unreadable(e.to_string()),
    }
}

/// What a run makes of `look` at `gate`'s lock (module docs).
fn observed(gate: &GitGate, look: Look) -> Observed {
    match look {
        Look::Gone | Look::Young(_) => Observed::Healthy,
        Look::GitRuns | Look::Held | Look::NoProcessList(_) | Look::Unreadable(_) => {
            Observed::Unread
        }
        Look::Stale { age, .. } => {
            // In whole minutes: "12 min", "1 h 5 min".
            let minutes = i64::try_from(age.as_secs() / 60).unwrap_or(i64::MAX / 60);
            // The lock is named first and its path given last, after ": ", so the store's
            // path cut (Appendix M "App reports") leaves the words before it.
            let (lock, end) = if gate.lock_name() == OUTSIDE_LOCK_NAME {
                (
                    "A Git lock file in a Git folder outside this workspace",
                    ".".to_string(),
                )
            } else {
                (
                    "Git's lock file in this workspace",
                    format!(": {}", gate.lock_name()),
                )
            };
            Observed::Fault {
                message: format!(
                    "{lock} hasn't changed for {}. No program has it open and no Git program is \
                     running on this PC, so the suite can't save changes until it's removed{end}",
                    elapsed_text(minutes * 60)
                ),
                data: json!({"lock": gate.lock_name(), "age_s": age.as_secs()}),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use lil_testkit::TestEnv;
    use lil_testkit::files::write_file;

    use super::*;

    /// ARCH-083: a stale lock in a git folder outside the workspace (on a home share, under a
    /// project's folder) is a fault whose message and data hold no part of its path; one in the
    /// workspace's `.git` names `.git\index.lock`. Both say its age in whole minutes.
    #[test] // spec: ARCH-083
    fn a_finding_holds_no_folder_name_of_a_lock_outside_the_workspace() {
        let env = TestEnv::new();
        let root = env.make_workspace("named");
        let stale = || Look::Stale {
            age: Duration::from_secs(12 * 60 + 5),
            written: SystemTime::now(),
        };
        let fault = |gate: &GitGate| match observed(gate, stale()) {
            Observed::Fault { message, data } => (message, data.to_string()),
            other => panic!("{other:?}"),
        };
        let (inside, _) = fault(&GitGate::new(&root));
        assert_eq!(
            inside,
            "Git's lock file in this workspace hasn't changed for 12 min. No program has it \
             open and no Git program is running on this PC, so the suite can't save changes \
             until it's removed: .git\\index.lock"
        );
        for (git_dir, private) in [
            (
                r"\\srv\home$\someone\repo.git",
                ["srv", "home$", "someone", "repo.git"],
            ),
            (
                r"D:\Projects\Secret.git",
                ["D:", "Projects", "Secret", "Secret.git"],
            ),
        ] {
            write_file(
                &root.join(".git"),
                format!("gitdir: {git_dir}\n").as_bytes(),
            );
            let gate = GitGate::new(&root);
            assert_eq!(gate.lock_path(), Path::new(git_dir).join("index.lock"));
            let (message, data) = fault(&gate);
            assert_eq!(
                message,
                "A Git lock file in a Git folder outside this workspace hasn't changed for 12 \
                 min. No program has it open and no Git program is running on this PC, so the \
                 suite can't save changes until it's removed."
            );
            for name in private {
                assert!(!message.contains(name), "{name} in {message}");
                assert!(!data.contains(name), "{name} in {data}");
            }
        }
    }
}
