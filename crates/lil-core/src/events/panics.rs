//! What a panic said and where, for the `core.bug` report of the task or thread it ended
//! (QA-113). A hook ([`install`]) notes each panic's message and source location as it happens;
//! the site that reports it takes exactly its own, never the newest one:
//! - a panic a site caught itself ([`catch`]) is the one noted on that thread meanwhile;
//! - a task that ended ([`joined`]) is found by its task id, which the hook reads in the task.
//!
//! The location is the suite's own source path (`crates/lil-core/src/index/mod.rs:457`), or for
//! a dependency its path from its package's folder on, so it names no folder of this PC. No
//! backtrace is taken.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, PanicHookInfo};
use std::sync::{Mutex, Once, PoisonError};

use serde_json::Value;
use tokio::task::{Id, JoinError};

/// How many tasks' panics wait for their report; most (a tool call's) never get one.
const KEPT_TASKS: usize = 64;
/// The longest message kept, in characters.
const MESSAGE_CHARS: usize = 2_000;

/// One panic: what it said, and its source file and line.
#[derive(Debug, Clone)]
pub struct Panic {
    message: String,
    location: String,
}

thread_local! {
    /// This thread's newest panic, while [`catch`] waits for one.
    static CAUGHT: RefCell<Option<Panic>> = const { RefCell::new(None) };
}

/// The newest panics in tasks, each with its task's id, oldest first.
static TASKS: Mutex<VecDeque<(Id, Panic)>> = Mutex::new(VecDeque::new());

/// Installs the hook, once per process; the one before it still runs.
pub fn install() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            note(info);
            previous(info);
        }));
    });
}

fn note(info: &PanicHookInfo<'_>) {
    let message = info.payload_as_str().unwrap_or("(no message)");
    let panic = Panic {
        message: message.chars().take(MESSAGE_CHARS).collect(),
        location: info
            .location()
            .map(|l| format!("{}:{}", source(l.file()), l.line()))
            .unwrap_or_default(),
    };
    if let Some(id) = tokio::task::try_id() {
        let mut tasks = TASKS.lock().unwrap_or_else(PoisonError::into_inner);
        if tasks.len() == KEPT_TASKS {
            tasks.pop_front();
        }
        tasks.push_back((id, panic.clone()));
    }
    // A thread that is ending has no slot left, and nothing to catch it.
    let _ = CAUGHT.try_with(|c| *c.borrow_mut() = Some(panic));
}

/// The source file `file` as the compiler names it, with `/`: a relative one (the suite's) as it
/// is; an absolute one from its package's folder on (a registry's), from `library/` on (the
/// standard library's), else its name alone.
fn source(file: &str) -> String {
    let file = file.replace('\\', "/");
    if !file.starts_with('/') && !file.contains(':') {
        return file;
    }
    let after = |mark: &str| file.split_once(mark).map(|(_, rest)| rest);
    let kept = after("/registry/src/")
        .and_then(|rest| rest.split_once('/'))
        .map(|(_, package)| package.to_string())
        .or_else(|| after("/library/").map(|rest| format!("library/{rest}")));
    kept.unwrap_or_else(|| file.rsplit('/').next().unwrap_or_default().to_string())
}

/// Runs `f`, and gives the panic that ended it: `Err(None)` when the hook isn't installed.
///
/// # Errors
/// The panic, when `f` panicked.
pub fn catch<T>(f: impl FnOnce() -> T) -> Result<T, Option<Panic>> {
    CAUGHT.take();
    std::panic::catch_unwind(AssertUnwindSafe(f)).map_err(|_| CAUGHT.take())
}

/// `data` (an object or null) with the panic that ended the task of `e`, when one did.
pub fn joined(e: &JoinError, data: Value) -> Value {
    let mut tasks = TASKS.lock().unwrap_or_else(PoisonError::into_inner);
    let at = tasks.iter().rposition(|(id, _)| *id == e.id());
    let panic = at.and_then(|at| tasks.remove(at)).map(|(_, panic)| panic);
    drop(tasks);
    with(panic, data)
}

/// `data` (an object or null) with `panic`'s message (`panic`, whose paths the store cuts) and
/// `location`.
pub fn with(panic: Option<Panic>, data: Value) -> Value {
    let Some(panic) = panic else {
        return data;
    };
    let mut map = match data {
        Value::Object(map) => map,
        _ => serde_json::Map::new(),
    };
    map.insert("panic".into(), panic.message.into());
    map.insert("location".into(), panic.location.into());
    Value::Object(map)
}

#[cfg(test)]
mod tests {
    use super::source;

    #[test]
    fn a_location_names_no_folder_of_this_pc() {
        for (file, kept) in [
            (
                r"crates\lil-core\src\index\mod.rs",
                "crates/lil-core/src/index/mod.rs",
            ),
            (
                r"C:\Users\Fake\.cargo\registry\src\index.crates.io-0123\tokio-1.0.0\src\lib.rs",
                "tokio-1.0.0/src/lib.rs",
            ),
            (
                "/rustc/0123abcd/library/core/src/option.rs",
                "library/core/src/option.rs",
            ),
            (r"D:\Clients\Sample\src\main.rs", "main.rs"),
        ] {
            assert_eq!(source(file), kept);
        }
    }
}
