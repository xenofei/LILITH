//! The app's reports (QA-106, QA-118): their link to the newest runtime with a session, the
//! task that sends the offline queue, the passes and the heartbeat. "Module docs" below are
//! [`super`]'s, "App reports".

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, TryLockError, Weak};

use lil_client::ClientError;
use lil_client::session::{Session, SessionState};
use lil_protocol::Outcome;
use lil_protocol::app::{DIAGNOSTICS_CAPABILITY, DIAGNOSTICS_REPORT, FROZEN_INTERFACE_HEARTBEAT};
use lil_protocol::codes::UI_FROZEN;
use serde_json::{Value, json};

use super::{Shared, lock};

/// The runtime an app's reports go out on (module docs, "App reports"): its handle, and its
/// shared state held weakly, so a report never keeps the session alive.
struct ReportLink {
    handle: tokio::runtime::Handle,
    shared: Weak<Shared>,
}

/// The newest runtime with a session; `None` before one starts and after it is dropped.
static REPORT_LINK: Mutex<Option<ReportLink>> = Mutex::new(None);
/// A task sends the offline queue ([`flush_reports`]): at most one at a time.
static FLUSHING: AtomicBool = AtomicBool::new(false);

/// Makes the runtime of `handle` and `shared` the one reports go out on, and the reporting
/// path's link; the reports that waited for one go once its connection is ready.
pub(super) fn link_reports(handle: tokio::runtime::Handle, shared: &Arc<Shared>) {
    *lock(&REPORT_LINK) = Some(ReportLink {
        handle,
        shared: Arc::downgrade(shared),
    });
    crate::diagnostics::install(crate::diagnostics::Link {
        wake: kick_reports,
        pass: send_pass,
    });
    kick_reports();
}

/// The linked runtime's handle and shared state, without waiting for the link's lock: `None`
/// when there is no link (or it is being linked or unlinked just then).
pub(super) fn report_link() -> Option<(tokio::runtime::Handle, Weak<Shared>)> {
    match REPORT_LINK.try_lock() {
        Ok(link) => link.as_ref().map(|l| (l.handle.clone(), l.shared.clone())),
        Err(TryLockError::Poisoned(link)) => link
            .into_inner()
            .as_ref()
            .map(|l| (l.handle.clone(), l.shared.clone())),
        Err(TryLockError::WouldBlock) => None,
    }
}

/// The session of `shared` when its connection is ready and shares `diagnostics.v1`: one that
/// takes app reports.
pub(super) fn reporting_session(shared: &Shared) -> Option<&Session> {
    let session = shared.session().ok()?;
    let takes = matches!(
        &*session.state().borrow(),
        SessionState::Ready(hello) if hello.capabilities.iter().any(|c| c == DIAGNOSTICS_CAPABILITY)
    );
    takes.then_some(session)
}

/// Starts the task that sends the offline queue on the linked runtime, unless one runs (it
/// takes what was just queued) or there is no link (the reports wait for one). Returns at once,
/// from any thread.
pub(super) fn kick_reports() {
    let Some((handle, shared)) = report_link() else {
        return;
    };
    if FLUSHING.swap(true, Ordering::AcqRel) {
        return;
    }
    // A runtime that has shut down drops the task unrun, and the flag with it.
    let flushing = Flushing;
    handle.spawn(flush_reports(shared, flushing));
}

/// Holds [`FLUSHING`] while a flush task lives, even if it is dropped unrun.
struct Flushing;

impl Drop for Flushing {
    fn drop(&mut self) {
        FLUSHING.store(false, Ordering::Release);
    }
}

/// Sends the offline queue, in order, while the connection takes reports. When it stops, a
/// report queued or a connection made ready meanwhile (whose own kick found this task still
/// running) is taken on here, so none is left waiting. A lost connection ends it: the next
/// ready connection kicks it again ([`watch_state`](super::watch_state)).
async fn flush_reports(shared: Weak<Shared>, flushing: Flushing) {
    let mut flushing = Some(flushing);
    loop {
        let Some(strong) = shared.upgrade() else {
            return;
        };
        let lost = flush_once(&strong).await;
        drop(flushing.take());
        if lost {
            return;
        }
        let more = (crate::diagnostics::waiting() || crate::diagnostics::passes_kept())
            && reporting_session(&strong).is_some();
        if !more || FLUSHING.swap(true, Ordering::AcqRel) {
            return;
        }
        flushing = Some(Flushing);
    }
}

/// Sends the queue's reports one at a time until it is empty or the connection doesn't take
/// them, then the passes kept while there was no ready link. A report or pass the lost or
/// closed connection didn't take goes back first, and it returns `true`. A report whose call
/// failed otherwise (it timed out, or the answer wasn't the protocol) may or may not have
/// reached the core: it isn't sent twice, and it is counted with the reports dropped.
async fn flush_once(shared: &Shared) -> bool {
    loop {
        let Some(session) = reporting_session(shared) else {
            return false;
        };
        let Some(params) = crate::diagnostics::next() else {
            break;
        };
        let what = params.get("code").cloned().unwrap_or_default();
        match session.app_call(DIAGNOSTICS_REPORT, params.clone()).await {
            Ok(Outcome::Ok(_)) => crate::diagnostics::sent(),
            Ok(Outcome::Error { error }) => {
                crate::diagnostics::sent();
                tracing::info!(
                    report = %what,
                    refused = %error.code,
                    "the core refused an app report: {}",
                    error.message
                );
            }
            Ok(Outcome::PendingConfirmation(_)) => {
                crate::diagnostics::sent();
                tracing::info!(
                    report = %what,
                    "the core asked to confirm an app report, which nothing answers"
                );
            }
            Err(ClientError::NotConnected | ClientError::Closed) => {
                crate::diagnostics::put_back(params);
                return true;
            }
            Err(e) => {
                crate::diagnostics::lost();
                tracing::info!(
                    report = %what,
                    "an app report may not have reached the core, and is counted as dropped: {e}"
                );
            }
        }
    }
    let mut passes = crate::diagnostics::kept_passes().into_iter();
    while let Some(params) = passes.next() {
        let Some(session) = reporting_session(shared) else {
            keep_passes(params, passes);
            return false;
        };
        if send_one_pass(session, params.clone()).await {
            keep_passes(params, passes);
            return true;
        }
    }
    false
}

/// `first` and `rest` are kept again for the next ready link, in order.
fn keep_passes(first: Value, rest: impl Iterator<Item = Value>) {
    for params in std::iter::once(first).chain(rest) {
        crate::diagnostics::keep_pass(params);
    }
}

/// Sends one pass on `session`; `true` when the connection was lost or closed before it was
/// taken (the caller keeps it). A refusal is logged.
async fn send_one_pass(session: &Session, params: Value) -> bool {
    match session.app_call(DIAGNOSTICS_REPORT, params).await {
        Ok(Outcome::Ok(_)) => false,
        Ok(Outcome::Error { error }) => {
            tracing::info!(
                refused = %error.code,
                "the core refused an app's pass: {}",
                error.message
            );
            false
        }
        Err(ClientError::NotConnected | ClientError::Closed) => true,
        Ok(Outcome::PendingConfirmation(_)) | Err(_) => false,
    }
}

/// Sends an app's pass (`{pass, place, op, settled?}`) on the linked runtime when its
/// connection takes reports; else it is kept for the next ready link
/// ([`crate::diagnostics::keep_pass`]), which sends it after the queued reports. Returns at
/// once.
fn send_pass(params: Value) {
    let Some((handle, shared)) = report_link() else {
        crate::diagnostics::keep_pass(params);
        return;
    };
    handle.spawn(async move {
        let Some(shared) = shared.upgrade() else {
            crate::diagnostics::keep_pass(params);
            return;
        };
        let Some(session) = reporting_session(&shared) else {
            crate::diagnostics::keep_pass(params);
            // Made ready just now: its own kick may have found nothing kept yet.
            kick_reports();
            return;
        };
        if send_one_pass(session, params.clone()).await {
            crate::diagnostics::keep_pass(params);
        }
    });
}

/// Reports no longer go out on `shared`'s runtime, if they did.
/// The app's log is told how many reports were dropped, when there were any (Appendix M "App
/// reports": "counted in the app"): at the end of the runtime reports went out on, which is the
/// app's shutdown.
pub(super) fn unlink_reports(shared: &Arc<Shared>) {
    let mut link = lock(&REPORT_LINK);
    if link
        .as_ref()
        .is_some_and(|l| std::ptr::eq(l.shared.as_ptr(), Arc::as_ptr(shared)))
    {
        *link = None;
        let dropped = app_reports_dropped();
        if dropped > 0 {
            tracing::info!(
                dropped,
                "app reports dropped for want of a connection that takes them"
            );
        }
    }
}

/// The frozen interface's report (Appendix M "App reports"): `ui.frozen` at the app's process,
/// `process:lil-image`, the GUI thread having not answered for `stalled_ms` ms. Its message
/// names no path, so there is nothing in it for the app to redact.
pub fn frozen_report(stalled_ms: u64) -> Value {
    json!({
        "code": UI_FROZEN.code,
        "place": format!("process:{}", crate::QT_ARGV0),
        "message": format!("The interface didn't answer for {} s.", stalled_ms / 1000),
        "data": {"ms": stalled_ms},
    })
}

/// The frozen-interface detector's heartbeat (Appendix M "App reports"):
/// `{heartbeat: "frozen_interface"}`, with no code.
pub fn frozen_heartbeat() -> Value {
    json!({"heartbeat": FROZEN_INTERFACE_HEARTBEAT})
}

/// Queues `params`, an `app/diagnostics.report`, and returns at once, from any thread (module
/// docs, "App reports"): `true` once it is queued. A report joins the reporting path's offline
/// queue ([`crate::diagnostics::enqueue`]), always. A heartbeat is queued on the newest runtime
/// with a session; `false` when there is no such runtime (or it is being linked or unlinked
/// just then): the heartbeat is dropped and counted. It takes no lock it would wait on and never
/// touches the session itself.
pub fn queue_report(params: Value) -> bool {
    if params.get("heartbeat").is_none() {
        crate::diagnostics::enqueue(params);
        return true;
    }
    let Some((handle, shared)) = report_link() else {
        crate::diagnostics::count_dropped();
        return false;
    };
    // A runtime that has shut down drops the task unrun.
    handle.spawn(send_heartbeat(shared, params));
    true
}

/// How many app reports and heartbeats were dropped for want of a connection that takes them.
pub fn app_reports_dropped() -> u64 {
    crate::diagnostics::dropped()
}

/// A heartbeat waits for the session to be ready ([`heartbeat_when_ready`]): at most one at a
/// time.
pub(super) static HEARTBEAT_WAITING: AtomicBool = AtomicBool::new(false);

/// Holds [`HEARTBEAT_WAITING`] while a heartbeat waits, even if its task is dropped.
struct HeartbeatWaiting;

impl Drop for HeartbeatWaiting {
    fn drop(&mut self) {
        HEARTBEAT_WAITING.store(false, Ordering::Release);
    }
}

/// Whether a heartbeat goes on now: at once when the session is ready, or once it is when it
/// isn't yet (the watcher's first pass comes before the connection is), so the core hears the
/// detector from its connection on rather than ten minutes later. `false` when another
/// heartbeat already waits, which this one would only repeat. Waits on the session's own
/// state, on this runtime, holding no lock and nothing of the GUI's.
async fn heartbeat_when_ready(shared: &Weak<Shared>) -> bool {
    let state = shared
        .upgrade()
        .and_then(|s| s.session().ok().map(Session::state));
    let Some(mut state) = state else {
        // No session: the report is dropped and counted as any other.
        return true;
    };
    if matches!(*state.borrow(), SessionState::Ready(_)) {
        return true;
    }
    if HEARTBEAT_WAITING.swap(true, Ordering::AcqRel) {
        return false;
    }
    let _waiting = HeartbeatWaiting;
    // A session that ends first leaves the heartbeat to be dropped and counted.
    let _ = state
        .wait_for(|s| matches!(s, SessionState::Ready(_)))
        .await;
    true
}

/// Sends a queued heartbeat: only on a ready connection whose core shares `diagnostics.v1`,
/// never again after a failure; with no such connection it is dropped and counted. One queued
/// before the connection is ready waits for it ([`heartbeat_when_ready`]).
async fn send_heartbeat(shared: Weak<Shared>, params: Value) {
    if !heartbeat_when_ready(&shared).await {
        return;
    }
    let what = params.get("heartbeat").cloned().unwrap_or_default();
    let dropped = |why: &str| {
        crate::diagnostics::count_dropped();
        tracing::info!(heartbeat = %what, "an app heartbeat was dropped: {why}");
    };
    let Some(shared) = shared.upgrade() else {
        return dropped("the app's core session has ended");
    };
    let Some(session) = reporting_session(&shared) else {
        return dropped("no connection to a core that takes app reports");
    };
    match session.app_call(DIAGNOSTICS_REPORT, params.clone()).await {
        Ok(Outcome::Ok(_)) => {}
        Ok(Outcome::Error { error }) => tracing::info!(
            heartbeat = %what,
            refused = %error.code,
            "the core refused an app heartbeat: {}",
            error.message
        ),
        Ok(Outcome::PendingConfirmation(_)) => tracing::info!(
            heartbeat = %what,
            "the core asked to confirm an app heartbeat, which nothing answers"
        ),
        Err(ClientError::NotConnected) => dropped("the connection was lost"),
        Err(e) => tracing::info!(
            heartbeat = %what,
            "an app heartbeat may not have reached the core: {e}"
        ),
    }
}
