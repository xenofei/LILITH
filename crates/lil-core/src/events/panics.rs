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
    library_source(&file).unwrap_or_else(|| file.rsplit('/').next().unwrap_or_default().to_string())
}

/// What of a library's source file `file` (absolute, with `/`) names no folder of this PC: a
/// registry package's path from its folder on, or the standard library's from `library/` on.
fn library_source(file: &str) -> Option<String> {
    let after = |mark: &str| file.split_once(mark).map(|(_, rest)| rest);
    let package = after("/registry/src/")
        .and_then(|rest| rest.split_once('/'))
        .map(|(_, package)| package)
        .filter(|package| is_package(package));
    let std = || {
        after("/rustc/")
            .and_then(|rest| rest.split_once('/'))
            .map(|(_, path)| path)
            .or_else(|| after("/rustlib/src/rust/"))
            .filter(|path| path.starts_with("library/"))
    };
    package.or_else(std).map(str::to_string)
}

/// Whether `path` starts with a registry package's folder, `<name>-<version>`.
fn is_package(path: &str) -> bool {
    path.split_once('/').is_some_and(|(folder, _)| {
        folder.match_indices('-').any(|(i, _)| {
            let version = folder[i + 1..].split('.').collect::<Vec<_>>();
            version.len() >= 3
                && version[..2]
                    .iter()
                    .all(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
                && version[2].starts_with(|c: char| c.is_ascii_digit())
        })
    })
}

/// The panic location `location` (`<source file>:<line>`, a log's with `:<column>` too) as a
/// diagnostics bundle keeps it: the suite's own source by its path in the repository, a
/// library's by its name and the path inside it. `None` for any other: it may name a folder
/// of the person's.
pub(crate) fn shared_location(location: &str) -> Option<String> {
    let mut file = location;
    for _ in 0..2 {
        match file.rsplit_once(':') {
            Some((rest, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => {
                file = rest;
            }
            _ => break,
        }
    }
    let at = &location[file.len()..];
    let path = file.replace('\\', "/");
    let plain = |path: &String| {
        path.ends_with(".rs")
            && path.split('/').all(|part| {
                !part.trim_matches('.').is_empty()
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-+".contains(&b))
            })
    };
    library_source(&path)
        .or_else(|| {
            (path.starts_with("crates/") || path.starts_with("library/") || is_package(&path))
                .then_some(path)
        })
        .filter(plain)
        .map(|path| format!("{path}{at}"))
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
    use super::{shared_location, source};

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

    /// QA-121: a bundle keeps only a location in the suite's source or a library's; anything
    /// that only looks like one is not kept, as it may name a folder of the person's.
    #[test] // spec: QA-121
    fn a_shared_location_is_the_suites_or_a_librarys() {
        for (location, kept) in [
            (
                r"crates\lil-core\src\index\mod.rs:457:9",
                Some("crates/lil-core/src/index/mod.rs:457:9"),
            ),
            (
                r"C:\Users\Fake\.cargo\registry\src\index-01\cxx-qt-0.7.2\src\lib.rs:3",
                Some("cxx-qt-0.7.2/src/lib.rs:3"),
            ),
            (r"C:\Users\Fake\registry\src\Clients\Sample\main.rs:3", None),
            (r"C:\Users\Fake\library\Clients\main.rs:3", None),
            ("crates/Sample Name/src/lib.rs:3", None),
            ("crates/../../Clients/lib.rs:3", None),
            ("main.rs:3", None),
        ] {
            assert_eq!(shared_location(location).as_deref(), kept, "{location}");
        }
    }
}
