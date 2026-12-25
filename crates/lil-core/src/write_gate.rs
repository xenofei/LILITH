//! The core's write gate (ARCH-084, OPS-074): one gate for the whole core, through which the
//! suite's writes pass, so a backup (and later Sync) can pause them for seconds. Infrastructure,
//! not a CORE-014 module; it names no other module of the crate.
//!
//! **Writers.** Each outermost store write or append runs inside [`writing`]: it takes a shared
//! permit from [`gate`] for as long as it runs. A write that starts inside another one (the
//! store's `commit` calling its own file writes, a `Store` write appending its log) passes
//! through without a second permit: the task carries a marker while it holds one, so a task
//! never waits for its own pause. Reads never take a permit. The state databases are not gated
//! here: a pause parks their actors (`state::Parked`), so their jobs wait in their queues.
//!
//! **A pause** ([`WriteGate::pause`]) stops admitting permits (new writers wait; they don't
//! fail) and waits for the permits already out to end, for at most the time it is given. Once
//! they have, it returns [`Paused`]; dropping that resumes the writes and wakes every waiting
//! writer. A pause whose writers are still out at its deadline resumes the writes at once and
//! returns [`Busy`]. One pause at a time: a second waits for the first to end.
//!
//! The gate is one per process ([`gate`]), as the core is: the store's writers reach it from
//! anywhere without being handed it.

use std::future::Future;
use std::sync::LazyLock;
use std::time::Duration;

use tokio::sync::{Mutex, MutexGuard, watch};

/// How long a pause waits for the writes already running (a store write can wait up to 60 s
/// for git, ARCH-083, before it even starts).
pub const DRAIN_WITHIN: Duration = Duration::from_secs(90);

tokio::task_local! {
    /// Set while the task holds a permit: a nested write passes through.
    static INSIDE: ();
}

#[derive(Debug, Clone, Copy, Default)]
struct GateState {
    paused: bool,
    /// Permits out.
    in_flight: usize,
}

/// See the module docs.
#[derive(Debug)]
pub struct WriteGate {
    state: watch::Sender<GateState>,
    /// Held by the one pause in progress.
    pauses: Mutex<()>,
}

/// The writes running when a pause's deadline came didn't end in time; the writes have resumed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Busy;

/// A pause in progress: no write runs until it is dropped.
#[derive(Debug)]
pub struct Paused<'a> {
    gate: &'a WriteGate,
    _one: MutexGuard<'a, ()>,
}

impl Drop for Paused<'_> {
    fn drop(&mut self) {
        self.gate.state.send_modify(|s| s.paused = false);
    }
}

/// One permit out; ends when dropped (a cancelled write too).
struct Permit<'a>(&'a WriteGate);

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        self.0.state.send_modify(|s| s.in_flight -= 1);
    }
}

impl Default for WriteGate {
    fn default() -> WriteGate {
        WriteGate::new()
    }
}

impl WriteGate {
    /// An open gate with no permit out.
    pub fn new() -> WriteGate {
        WriteGate {
            state: watch::Sender::new(GateState::default()),
            pauses: Mutex::new(()),
        }
    }

    /// Runs `write` under a permit: waits while a pause is on, then holds the permit until
    /// `write` ends. Inside another permit's write it just runs `write`.
    pub async fn write<F: Future>(&self, write: F) -> F::Output {
        if INSIDE.try_with(|()| ()).is_ok() {
            return write.await;
        }
        let _permit = self.permit().await;
        INSIDE.scope((), write).await
    }

    async fn permit(&self) -> Permit<'_> {
        let mut seen = self.state.subscribe();
        loop {
            // The sender lives in `self`, so the wait can't fail.
            let _ = seen.wait_for(|s| !s.paused).await;
            let taken = self.state.send_if_modified(|s| {
                if s.paused {
                    false
                } else {
                    s.in_flight += 1;
                    true
                }
            });
            if taken {
                return Permit(self);
            }
        }
    }

    /// Pauses the writes: no new permit from now on, then waits for the permits out to end,
    /// for at most `within`.
    ///
    /// # Errors
    /// [`Busy`] when permits are still out after `within`; the writes have then resumed.
    pub async fn pause(&self, within: Duration) -> Result<Paused<'_>, Busy> {
        let one = self.pauses.lock().await;
        self.state.send_modify(|s| s.paused = true);
        let paused = Paused {
            gate: self,
            _one: one,
        };
        let mut seen = self.state.subscribe();
        match tokio::time::timeout(within, seen.wait_for(|s| s.in_flight == 0)).await {
            Ok(_) => Ok(paused),
            // Dropping `paused` resumes the writes.
            Err(_) => Err(Busy),
        }
    }

    /// Whether a pause is on (waiting for writes to end, or holding them).
    pub fn is_paused(&self) -> bool {
        self.state.borrow().paused
    }

    /// The permits out now.
    pub fn in_flight(&self) -> usize {
        self.state.borrow().in_flight
    }

    /// How many wait on the gate now: writers held by a pause, and a pause waiting for the
    /// writes out to end. A test's barrier (QA-031): a writer it counts here is held.
    pub fn waiting(&self) -> usize {
        self.state.receiver_count()
    }
}

/// The core's one gate.
pub fn gate() -> &'static WriteGate {
    static GATE: LazyLock<WriteGate> = LazyLock::new(WriteGate::new);
    &GATE
}

/// Runs `write` under a permit of the core's gate ([`WriteGate::write`]). `write` is boxed
/// as soon as it is given: [`WriteGate::write`] holds the future it runs in more than one of
/// its states, which would put a large write on its caller's stack about twice over.
pub fn writing<F: Future>(write: F) -> impl Future<Output = F::Output> {
    gate().write(Box::pin(write))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    /// A failure deadline only, never a measurement (QA-031).
    const DEADLINE: Duration = Duration::from_secs(30);

    async fn until(what: &str, f: impl Fn() -> bool) {
        tokio::time::timeout(DEADLINE, async {
            while !f() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_writer_that_starts_during_a_pause_waits_and_completes_after() {
        let gate = Arc::new(WriteGate::new());
        let paused = gate.pause(DEADLINE).await.unwrap();
        let done = Arc::new(AtomicBool::new(false));
        let writer = tokio::spawn({
            let (gate, done) = (gate.clone(), done.clone());
            async move {
                gate.write(async { done.store(true, Ordering::SeqCst) })
                    .await
            }
        });
        // Seen waiting at the gate, not timed (QA-031).
        until("the writer waits at the gate", || gate.waiting() == 1).await;
        assert!(
            !done.load(Ordering::SeqCst),
            "the write ran during the pause"
        );
        assert_eq!(gate.in_flight(), 0);
        drop(paused);
        tokio::time::timeout(DEADLINE, writer)
            .await
            .unwrap()
            .unwrap();
        assert!(done.load(Ordering::SeqCst));
        assert!(!gate.is_paused());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_pause_waits_for_the_writes_running_and_holds_new_ones() {
        let gate = Arc::new(WriteGate::new());
        let (release, held) = tokio::sync::oneshot::channel::<()>();
        let running = tokio::spawn({
            let gate = gate.clone();
            async move { gate.write(async { held.await.unwrap() }).await }
        });
        until("the running write's permit", || gate.in_flight() == 1).await;
        let pausing = tokio::spawn({
            let gate = gate.clone();
            async move { gate.pause(DEADLINE).await.map(|_| ()) }
        });
        until("the pause to start", || gate.is_paused()).await;
        assert!(
            !pausing.is_finished(),
            "the pause didn't wait for the write"
        );
        release.send(()).unwrap();
        tokio::time::timeout(DEADLINE, running)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            tokio::time::timeout(DEADLINE, pausing)
                .await
                .unwrap()
                .unwrap(),
            Ok(())
        );
        assert!(!gate.is_paused(), "the dropped pause resumed the writes");
    }

    /// A write inside a write takes no second permit, so a pause waiting for the outer one
    /// can't deadlock it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_nested_write_passes_through_a_pending_pause() {
        let gate = Arc::new(WriteGate::new());
        let (go, wait) = tokio::sync::oneshot::channel::<()>();
        let outer = tokio::spawn({
            let gate = gate.clone();
            async move {
                gate.write(async {
                    wait.await.unwrap();
                    gate.write(async { 7 }).await
                })
                .await
            }
        });
        until("the outer permit", || gate.in_flight() == 1).await;
        let pausing = tokio::spawn({
            let gate = gate.clone();
            async move { gate.pause(DEADLINE).await.map(|_| ()) }
        });
        until("the pause to start", || gate.is_paused()).await;
        go.send(()).unwrap();
        assert_eq!(
            tokio::time::timeout(DEADLINE, outer)
                .await
                .unwrap()
                .unwrap(),
            7
        );
        assert_eq!(
            tokio::time::timeout(DEADLINE, pausing)
                .await
                .unwrap()
                .unwrap(),
            Ok(())
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_write_that_outlasts_the_deadline_makes_the_pause_busy_and_writes_resume() {
        let gate = Arc::new(WriteGate::new());
        let (release, held) = tokio::sync::oneshot::channel::<()>();
        let running = tokio::spawn({
            let gate = gate.clone();
            async move { gate.write(async { held.await.unwrap() }).await }
        });
        until("the running write's permit", || gate.in_flight() == 1).await;
        assert_eq!(
            gate.pause(Duration::from_millis(50)).await.map(|_| ()),
            Err(Busy)
        );
        assert!(!gate.is_paused());
        // A new writer isn't held.
        tokio::time::timeout(DEADLINE, gate.write(async {}))
            .await
            .expect("a write after a busy pause runs at once");
        release.send(()).unwrap();
        tokio::time::timeout(DEADLINE, running)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(gate.in_flight(), 0);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_cancelled_write_gives_its_permit_back() {
        let gate = Arc::new(WriteGate::new());
        let task = tokio::spawn({
            let gate = gate.clone();
            async move { gate.write(std::future::pending::<()>()).await }
        });
        until("the permit", || gate.in_flight() == 1).await;
        task.abort();
        let _ = task.await;
        assert_eq!(gate.in_flight(), 0);
        let _paused = gate.pause(DEADLINE).await.unwrap();
    }
}
