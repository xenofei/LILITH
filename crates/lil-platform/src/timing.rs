//! How long the slow steps of a workspace check took: lines at debug level under the target
//! [`TARGET`], through the process's normal log.
//!
//! What is timed: each check of a doctor pass and the whole pass, each `git` run (with the parts
//! of a hidden run, [`crate::process`]), and what a pass or a store write waited for, when it
//! waited. A step that isn't a wait has a line when it starts too, so a start without its end is
//! where a stuck pass is.
//!
//! A line holds a fixed word, an id (a check's, or a git subcommand and config key from a fixed
//! list) and numbers: never a path, a file name or a value. In a core's own log it also carries
//! what every line there does, the spans around it: a tool call's registered tool name, or a
//! job's id, each with its trace id. The core makes the job's id. A trace id is at most 64
//! letters, digits, `_` and `-`, made by the core unless the caller sent one: it can't be a
//! path, and it is whatever word that caller chose.
//!
//! The suite's logs keep info and up, so on the stable and dev channels these lines are
//! written nowhere; [`crate::logs::init`] keeps them on a test channel. A core that runs inside
//! a test's own process has no log: its threads keep the lines in memory
//! ([`keep_on_this_thread`]). `lil_testkit`'s `TestEnv` prints both when its test fails.

use std::future::Future;
use std::io;
use std::sync::{Mutex, OnceLock, PoisonError};
use std::task::Poll;
use std::time::{Duration, Instant};

use tracing::Dispatch;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::filter::Targets;
use tracing_subscriber::layer::SubscriberExt as _;

/// The target of every timing line.
pub const TARGET: &str = "lil_timing";

/// `d` in whole milliseconds, as the lines give it.
pub fn ms(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// A step being timed; dropped before its end (its task was stopped), it says so.
struct Step<'a> {
    what: &'static str,
    id: &'a str,
    start: Instant,
    ended: bool,
}

impl Drop for Step<'_> {
    fn drop(&mut self) {
        let (what, id, ms) = (self.what, self.id, ms(self.start.elapsed()));
        if self.ended {
            tracing::debug!(target: TARGET, id, ms, "{what}");
        } else {
            tracing::debug!(target: TARGET, id, ms, unfinished = true, "{what}");
        }
    }
}

/// Runs `step` and logs that it started and how long it took, as `what` (`check`, `git`) and
/// `id` (module docs).
pub async fn timed<F: Future>(what: &'static str, id: &str, step: F) -> F::Output {
    tracing::debug!(target: TARGET, id, started = true, "{what}");
    until_end(what, id, step).await
}

/// Runs `step` and logs how long it took.
async fn until_end<F: Future>(what: &'static str, id: &str, step: F) -> F::Output {
    let mut line = Step {
        what,
        id,
        start: Instant::now(),
        ended: false,
    };
    let done = step.await;
    line.ended = true;
    done
}

/// Waits for `ready` and logs how long that took as a `wait` for `id`; nothing when it was
/// ready at once.
pub async fn waited<F: Future>(id: &str, ready: F) -> F::Output {
    let mut ready = std::pin::pin!(ready);
    let first = std::future::poll_fn(|cx| Poll::Ready(ready.as_mut().poll(cx))).await;
    match first {
        Poll::Ready(done) => done,
        Poll::Pending => until_end("wait", id, ready).await,
    }
}

/// The lines [`keep_on_this_thread`]'s threads logged.
static KEPT: Mutex<Vec<u8>> = Mutex::new(Vec::new());

struct Keep;

impl io::Write for Keep {
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
        kept.extend_from_slice(line);
        Ok(line.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Keeps this thread's timing lines, and no others, in memory for [`take_kept`]: for the
/// threads of a core inside a test's process, which has no log. Does nothing where the process
/// has a log subscriber of its own.
pub fn keep_on_this_thread() {
    static KEEPER: OnceLock<Dispatch> = OnceLock::new();
    let none = tracing::dispatcher::get_default(|d| d.is::<tracing::subscriber::NoSubscriber>());
    if none {
        let keeper = KEEPER.get_or_init(|| {
            Dispatch::new(
                tracing_subscriber::fmt()
                    .json()
                    .with_ansi(false)
                    .with_max_level(LevelFilter::DEBUG)
                    .with_writer(|| Keep)
                    .finish()
                    .with(Targets::new().with_target(TARGET, LevelFilter::DEBUG)),
            )
        });
        // For as long as the thread lives.
        std::mem::forget(tracing::dispatcher::set_default(keeper));
    }
}

/// Takes the lines kept so far.
pub fn take_kept() -> String {
    let kept = std::mem::take(&mut *KEPT.lock().unwrap_or_else(PoisonError::into_inner));
    String::from_utf8_lossy(&kept).into_owned()
}
