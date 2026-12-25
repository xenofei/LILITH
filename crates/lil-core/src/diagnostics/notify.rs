//! Notifications only for what needs you (QA-115, APP-146; Appendix M "Notifications").
//!
//! - **Which findings.** A finding whose code needs you (`codes_meta`'s `needs_you`) may notify
//!   when it becomes `new` or `came_back`: one notification per finding and change of state,
//!   never one per occurrence, so an ongoing finding that happens again posts nothing. Each such
//!   change is queued, in order, from the moment Diagnostics starts, a key at most once until
//!   it is taken, and one task ([`Diagnostics::set_toasts`]) takes them in turn. It looks at the
//!   finding again when it gets to it
//!   ([`Findings::toast_due`](super::findings::Findings::toast_due)): one seen, claimed,
//!   verified or dismissed meanwhile posts nothing, and neither does one whose notification for
//!   this change is settled already (posted, refused by the notifier, or in a summary), however
//!   often it is queued again. The store keeps whether it is settled: a finding still held back
//!   when the core exits is queued again at the next start, and one settled notifies no more.
//! - **Inhibition.** A finding an open finding caused (`caused_by`, the findings module docs) is
//!   held back: its cause's notification stands for it, and it waits in Diagnostics under its
//!   cause. When the cause closes, the findings it held back are looked at again, and one still
//!   `new` or `came_back` notifies then.
//! - **Rate cap.** At most one Diagnostics notification is posted in [`RATE_CAP`]. One that
//!   would come sooner is held back, by its finding, until the cap ends; then each held finding
//!   is looked at again, and one notification posts: the one finding still due, or, when
//!   several are, one that says how many ("<n> things need you"); none when none is. A finding
//!   whose code warns of work about to be lost (`imminent_loss`: a disk about to fill, a store
//!   that can't write) passes the cap, and counts as the latest notification. Only a toast the
//!   notifier posted counts: one it didn't post (its category off, a suite window in front)
//!   leaves the cap as it was, and is not kept for later.
//! - **Claimed at once.** What recovery puts back at a workspace's open opens (or brings back)
//!   the workspace's `store.orphan` finding and claims it at once: that change never needed you,
//!   and notifies nothing.
//! - **It goes with its finding.** A finding that closes (verified fixed or dismissed) is queued
//!   as its other changes are, and its toast is taken out of the notification centre
//!   ([`RemoveToast`]), whichever run of the core posted it; the toast for several goes once
//!   nothing needs you any more.
//! - **The rest is the notifier's.** The server hands over [`PostToast`], which posts in the
//!   category `diagnostics` under the rules of every toast (APP-146): nothing while the category
//!   is off or a suite window is in front, quiet while fullscreen. Qt and QML warnings never
//!   notify (QA-118): their code doesn't need you.
//!
//! A toast's title says whether the finding is new or came back; its body is the first part of
//! its code's explanation page (QA-111), which names nothing of yours; its tag is the finding's
//! id, so a finding's next toast replaces its last. The toast for several findings is tagged
//! [`SUMMARY_TAG`].

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::future::BoxFuture;
use tokio::sync::mpsc;

use super::{Diagnostics, Finding, State, lock};

/// At most one Diagnostics notification in this long (Appendix M "Values"), but for a code with
/// `imminent_loss`.
pub const RATE_CAP: Duration = Duration::from_secs(10 * 60);
/// How often, while findings are held back by the rate cap, the task looks whether the cap has
/// ended (on the core's monotonic clock).
const HELD_POLL: Duration = Duration::from_millis(250);
/// The notification category of Diagnostics' toasts (Appendix M "Notifications").
pub const CATEGORY: &str = "diagnostics";
/// The title of a toast for a finding that became `new`.
pub const NEW_TITLE: &str = "Diagnostics: something needs you";
/// The title of a toast for a finding that came back.
pub const CAME_BACK_TITLE: &str = "Diagnostics: a problem came back";
/// The tag of the toast for several findings held back by the rate cap.
pub const SUMMARY_TAG: &str = "needs-you";
/// The body of the toast for several findings.
pub const SUMMARY_BODY: &str = "Open Diagnostics to see what needs you.";

/// A Diagnostics toast, as the notifier posts it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticsToast {
    /// The finding's id, or [`SUMMARY_TAG`] for several: the toast's tag.
    pub finding: String,
    pub title: String,
    pub body: String,
}

/// The title of the toast for `n` findings: "Diagnostics: <n> things need you".
pub fn summary_title(n: usize) -> String {
    format!("Diagnostics: {n} things need you")
}

/// Posts a Diagnostics toast under the notifier's rules (module docs); it resolves to whether
/// the toast was posted.
pub type PostToast = Arc<dyn Fn(DiagnosticsToast) -> BoxFuture<'static, bool> + Send + Sync>;

/// Takes the Diagnostics toast with this tag out of the notification centre, if it is there.
pub type RemoveToast = Arc<dyn Fn(String) -> BoxFuture<'static, ()> + Send + Sync>;

/// What a queued finding is when its turn comes.
enum Turn {
    /// Due a notification now, or once the rate cap ends.
    Due {
        finding: Box<Finding>,
        held_back: bool,
    },
    /// Closed, with its id; whether nothing needs you any more.
    Closed { id: String, last: bool },
}

/// The queue of findings that may notify, or whose notification goes (module docs): the store key of each, in order, and
/// once until it is taken.
pub(crate) struct Toasts {
    tx: mpsc::UnboundedSender<String>,
    /// Taken by [`Diagnostics::set_toasts`].
    rx: Mutex<Option<mpsc::UnboundedReceiver<String>>>,
    /// The keys queued and not taken yet.
    queued: Mutex<HashSet<String>>,
}

impl Default for Toasts {
    fn default() -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        Toasts {
            tx,
            rx: Mutex::new(Some(rx)),
            queued: Mutex::new(HashSet::new()),
        }
    }
}

impl Toasts {
    /// Queues `keys`, in order, but a key queued and not taken yet; never waits. Called under
    /// the findings' lock.
    pub fn queue(&self, keys: Vec<String>) {
        let mut queued = lock(&self.queued);
        for key in keys {
            if queued.insert(key.clone()) {
                let _ = self.tx.send(key);
            }
        }
    }

    /// `key` was taken: a later change queues it again. Called under the findings' lock, with
    /// the look at the finding that follows.
    fn taken(&self, key: &str) {
        lock(&self.queued).remove(key);
    }
}

/// The toast of `finding`.
fn toast_of(finding: &Finding) -> DiagnosticsToast {
    let title = if finding.state == State::CameBack {
        CAME_BACK_TITLE
    } else {
        NEW_TITLE
    };
    let body = lil_protocol::explanations::page(&finding.code)
        .map_or_else(|| finding.code.clone(), |page| page.happened.clone());
    DiagnosticsToast {
        finding: finding.id.clone(),
        title: title.to_string(),
        body,
    }
}

/// The one toast for the findings `due` when the rate cap ends (module docs): the finding's
/// own, or one that says how many; none for none.
fn released(due: &[Finding]) -> Option<DiagnosticsToast> {
    match due {
        [] => None,
        [one] => Some(toast_of(one)),
        several => Some(DiagnosticsToast {
            finding: SUMMARY_TAG.to_string(),
            title: summary_title(several.len()),
            body: SUMMARY_BODY.to_string(),
        }),
    }
}

/// Whether a toast that isn't `imminent` is held back at `now` (monotonic) by the rate cap,
/// the latest notification posted at `last`.
fn capped(last: Option<Duration>, now: Duration, imminent: bool) -> bool {
    !imminent && last.is_some_and(|at| now.saturating_sub(at) < RATE_CAP)
}

impl Diagnostics {
    /// Starts the notifications (module docs) on the current runtime, posting through `post`
    /// and taking one away through `remove`: the changes queued since Diagnostics started
    /// first. Only the first call counts. The task ends with Diagnostics.
    pub fn set_toasts(self: &Arc<Self>, post: PostToast, remove: RemoveToast) {
        let Some(mut rx) = lock(&self.toasts.rx).take() else {
            return;
        };
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut last: Option<Duration> = None;
            // The keys the rate cap holds back, in order: their notifications aren't settled.
            let mut held: Vec<String> = Vec::new();
            loop {
                // The next key; while some are held, an empty one now and then, to look whether
                // the cap has ended (store keys are never empty).
                let key = if held.is_empty() {
                    rx.recv().await
                } else {
                    tokio::select! {
                        key = rx.recv() => key,
                        () = tokio::time::sleep(HELD_POLL) => Some(String::new()),
                    }
                };
                let Some(key) = key else {
                    return;
                };
                // The cap ended: the held findings still due settle in one notification.
                if !held.is_empty() {
                    let Some(d) = weak.upgrade() else {
                        return;
                    };
                    let now = d.clock.monotonic();
                    if !capped(last, now, false) {
                        let due = d.change(|f, _, fx| {
                            let mut due = Vec::new();
                            for k in held.drain(..) {
                                if let Some((finding, _)) = f.toast_due(&k) {
                                    f.settle(&k, fx);
                                    due.push(finding);
                                }
                            }
                            due
                        });
                        drop(d);
                        if let Some(toast) = released(&due)
                            && post(toast).await
                        {
                            last = Some(now);
                        }
                    }
                }
                if key.is_empty() {
                    continue;
                }
                let Some(d) = weak.upgrade() else {
                    return;
                };
                let now = d.clock.monotonic();
                // Settled under the findings' lock with the look at it, unless the cap holds it.
                let turn = d.change(|f, _, fx| {
                    d.toasts.taken(&key);
                    let Some((finding, imminent)) = f.toast_due(&key) else {
                        let id = f.closed(&key)?;
                        let last = f.needs_you() == 0;
                        return Some(Turn::Closed { id, last });
                    };
                    let held_back = capped(last, now, imminent);
                    if !held_back {
                        f.settle(&key, fx);
                    }
                    Some(Turn::Due {
                        finding: Box::new(finding),
                        held_back,
                    })
                });
                drop(d);
                let (finding, held_back) = match turn {
                    None => continue,
                    Some(Turn::Closed { id, last }) => {
                        remove(id).await;
                        if last {
                            remove(SUMMARY_TAG.to_string()).await;
                        }
                        continue;
                    }
                    Some(Turn::Due { finding, held_back }) => (finding, held_back),
                };
                if held_back {
                    tracing::info!(finding = %finding.id, "a diagnostics notification is held back until the rate cap ends");
                    if !held.contains(&key) {
                        held.push(key);
                    }
                    continue;
                }
                if post(toast_of(&finding)).await {
                    last = Some(now);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::{Component, DiagnosticsSources, Place, STORE_FILE, Store};
    use crate::events::EventBus;
    use lil_platform::Clock;
    use lil_protocol::codes;
    use serde_json::Value;

    /// A finding opened and claimed at once by what reports it (recovery's put-back) queues
    /// nothing, whatever the notifications' task would find later; the same report made the
    /// ordinary way queues its change.
    #[test] // spec: QA-115, CORE-038
    fn a_report_claimed_at_once_queues_no_toast() {
        let env = lil_testkit::TestEnv::new();
        let clock: Arc<dyn Clock> = lil_testkit::FakeClock::new();
        let bus = Arc::new(EventBus::new(clock.clone()));
        let d = Diagnostics::new(
            env.env.clone(),
            clock.clone(),
            bus,
            DiagnosticsSources::default(),
            Store::open(&env.env.local_dir().join(STORE_FILE), clock),
        );
        let mut rx = lock(&d.toasts.rx).take().unwrap();
        let place = Place::new(Component::Workspace, "0123456789abcdef");
        d.report_claimed_at_once(&codes::STORE_ORPHAN, place.clone(), "put back", Value::Null);
        assert!(rx.try_recv().is_err(), "nothing queued");
        let other = Place::new(Component::Workspace, "fedcba9876543210");
        d.report(&codes::STORE_ORPHAN, other.clone(), "listed", Value::Null);
        assert_eq!(
            rx.try_recv().unwrap(),
            super::super::finding_key(codes::STORE_ORPHAN.code, &other)
        );
    }

    /// A key queued and not taken yet isn't queued again, so one change posts once; once taken,
    /// a later change queues it again.
    #[test] // spec: QA-115
    fn a_key_is_queued_once_until_it_is_taken() {
        let toasts = Toasts::default();
        let mut rx = lock(&toasts.rx).take().unwrap();
        toasts.queue(vec!["a".into(), "b".into(), "a".into()]);
        toasts.queue(vec!["b".into()]);
        assert_eq!(
            (rx.try_recv().unwrap(), rx.try_recv().unwrap()),
            ("a".into(), "b".into())
        );
        assert!(rx.try_recv().is_err(), "once each");
        toasts.taken("a");
        toasts.queue(vec!["a".into(), "b".into()]);
        assert_eq!(rx.try_recv().unwrap(), "a");
        assert!(rx.try_recv().is_err(), "b is still queued");
    }

    #[test] // spec: QA-115
    fn the_cap_holds_all_but_imminent_loss_for_ten_minutes() {
        let at = Duration::from_secs(1000);
        assert!(!capped(None, at, false), "nothing posted yet");
        assert!(capped(
            Some(at),
            at + RATE_CAP - Duration::from_millis(1),
            false
        ));
        assert!(!capped(Some(at), at + RATE_CAP, false));
        assert!(!capped(Some(at), at, true), "work about to be lost passes");
    }
}
