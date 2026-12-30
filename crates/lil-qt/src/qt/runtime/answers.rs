//! Whether the core answers (APP-034): the calls in flight, the pings and the probe that tell,
//! and the report once it answers again. "Module docs" below are [`super`]'s, "Not answering".

use std::sync::{Arc, MutexGuard};
use std::time::{Duration, Instant};

use lil_client::ClientError;
use lil_client::session::SessionState;
use lil_protocol::PROBE_TOOL;
use lil_protocol::app::CAPS_CAPABILITY;
use lil_protocol::codes::CORE_NOT_ANSWERING;
use serde_json::{Map, Value, json};

use super::reports::{queue_report, reporting_session};
use super::{Shared, lock, push_state};
use crate::answering::{Answering, By, Change, Unanswered};
use crate::session_run;

/// A silence that ended with no answer from the core: the app's log has it, no report.
pub(super) fn log_unanswered(u: Unanswered, why: &'static str) {
    tracing::info!(
        ms = u64::try_from(u.silent.as_millis()).unwrap_or(u64::MAX),
        by = u.by.as_str(),
        "{why}"
    );
}

/// One of QML's calls on its way to the core (module docs, "Not answering"), from when it is
/// sent until [`Waiting::ended`]; one dropped first (the call cancelled) had no answer.
pub(super) struct Waiting<'a> {
    shared: &'a Shared,
    id: Option<u64>,
}

impl<'a> Waiting<'a> {
    /// `long`: a call of one of [`LONG_CALLS`](crate::answering::LONG_CALLS).
    pub(super) fn start(shared: &'a Shared, long: bool) -> Waiting<'a> {
        let id = {
            let (mut answers, now) = answers_now(shared);
            answers.call_started(now, long)
        };
        shared.answers.wake.notify_one();
        Waiting {
            shared,
            id: Some(id),
        }
    }

    /// The call ended with `outcome`: answered when the core sent a response, an error outcome
    /// or a protocol fault among them; not when nothing was sent or the connection ended.
    pub(super) fn ended<T>(mut self, outcome: &Result<T, ClientError>) {
        let Some(id) = self.id.take() else { return };
        let answered = matches!(
            outcome,
            Ok(_) | Err(ClientError::Refused(_) | ClientError::Protocol(_))
        );
        let change = {
            let (mut answers, now) = answers_now(self.shared);
            if answered {
                session_run::run().core_answered();
                answers.call_answered(id, now)
            } else {
                answers.call_dropped(id);
                None
            }
        };
        answers_changed(self.shared, change);
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            lock(&self.shared.answers.state).call_dropped(id);
        }
    }
}

/// What the app knows of the core's answers, and the time now: a gap in which the app itself
/// didn't run is found first ([`Answering::ran`]).
fn answers_now(shared: &Shared) -> (MutexGuard<'_, Answering>, Instant) {
    let mut answers = lock(&shared.answers.state);
    let now = Instant::now();
    answers.ran(now);
    (answers, now)
}

/// Watches the calls in flight and pings the core while one waits (module docs, "Not
/// answering"), as often as [`Answering::next_look`] says. Ends with the runtime.
pub(super) async fn watch_answers(shared: Arc<Shared>) {
    loop {
        let next = lock(&shared.answers.state).next_look(Instant::now());
        let woken = shared.answers.wake.notified();
        match next {
            Some(at) => {
                tokio::select! {
                    () = tokio::time::sleep_until(tokio::time::Instant::from_std(at)) => {}
                    () = woken => {}
                }
            }
            None => woken.await,
        }
        let pings = reporting_session(&shared).is_some();
        let mut unanswered = None;
        let (change, ping, probe) = {
            let (mut answers, now) = answers_now(&shared);
            let change = answers.tick(now);
            let ping = if !answers.ping_due(now) {
                None
            } else if pings {
                Some(answers.ping_sent(now))
            } else {
                // A core without `diagnostics.v1` isn't pinged: its oldest call's age tells.
                unanswered = answers.ping_skipped(now);
                None
            };
            let probe = answers.probe_due(now);
            if probe {
                answers.probe_sent(now);
            }
            (change, ping, probe)
        };
        if let Some(u) = unanswered {
            log_unanswered(u, "the core isn't pinged and no call waits; not reported");
            if let Some(session) = &shared.session {
                let st = session.state().borrow().clone();
                push_state(&shared, &st);
            }
        }
        answers_changed(&shared, change);
        if let Some(epoch) = ping {
            tokio::spawn(ping_once(shared.clone(), epoch));
        }
        if probe {
            tokio::spawn(probe_once(shared.clone()));
        }
    }
}

/// One probe (module docs, "Not answering"; PDF-R22): a cheap read, counted as a call that isn't
/// long. `caps.get` through the dispatcher on a core that shares `caps.v1`, else `tools/list`,
/// which every core answers in the connection's request task, outside the dispatcher.
async fn probe_once(shared: Arc<Shared>) {
    let Ok(session) = shared.session() else {
        return;
    };
    let caps = matches!(
        &*session.state().borrow(),
        SessionState::Ready(hello) if hello.capabilities.iter().any(|c| c == CAPS_CAPABILITY)
    );
    let waiting = Waiting::start(&shared, false);
    if caps {
        let outcome = session.call_tool(PROBE_TOOL, Map::new(), None, None).await;
        waiting.ended(&outcome);
    } else {
        let outcome = session.list_tools().await;
        waiting.ended(&outcome);
    }
}

/// One `core/ping`, given [`Limits::ping_within`] for its answer.
///
/// [`Limits::ping_within`]: crate::answering::Limits::ping_within
async fn ping_once(shared: Arc<Shared>, epoch: u64) {
    let within = lock(&shared.answers.state).limits().ping_within;
    let got = match shared.session() {
        Ok(session) => tokio::time::timeout(within, session.ping()).await,
        Err(e) => Ok(Err(e)),
    };
    let change = {
        let (mut answers, now) = answers_now(&shared);
        match got {
            Err(_) => answers.ping_missed(epoch, now),
            Ok(Ok(()) | Err(ClientError::Refused(_) | ClientError::Protocol(_))) => {
                answers.ping_answered(epoch, now)
            }
            Ok(Err(_)) => {
                answers.ping_failed(epoch);
                None
            }
        }
    };
    answers_changed(&shared, change);
    shared.answers.wake.notify_one();
}

/// Acts on a change of whether the core answers: the connection's view, and the report once it
/// answers again (module docs, "Not answering").
fn answers_changed(shared: &Shared, change: Option<Change>) {
    let Some(change) = change else { return };
    match change {
        Change::Stopped(by) => {
            tracing::info!(by = by.as_str(), "the core is connected but doesn't answer");
            session_run::run().core_silent();
        }
        Change::Answered { silent, by } => {
            tracing::info!(
                ms = u64::try_from(silent.as_millis()).unwrap_or(u64::MAX),
                by = by.as_str(),
                "the core answers again"
            );
            queue_report(not_answering_report(silent, by));
        }
    }
    if let Some(session) = &shared.session {
        let st = session.state().borrow().clone();
        push_state(shared, &st);
    }
}

/// "Not answering"'s report (Appendix M "App reports"): `core.not_answering` at the app's
/// process, `process:lil-image`, sent once the core answers again; `data` `{ms, by}`, how long
/// it hadn't and which rule told it (`oldest_call` or `ping`). Its message names no path.
pub fn not_answering_report(silent: Duration, by: By) -> Value {
    let ms = u64::try_from(silent.as_millis()).unwrap_or(u64::MAX);
    json!({
        "code": CORE_NOT_ANSWERING.code,
        "place": format!("process:{}", crate::QT_ARGV0),
        "message": format!("The core didn't answer the app for {} s.", ms / 1000),
        "data": {"ms": ms, "by": by.as_str()},
    })
}
