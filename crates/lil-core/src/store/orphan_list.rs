//! What is said of a workspace's orphans (CORE-038; Appendix M "Orphans"): its `store.orphan`
//! finding names them all, whether the workspace's opening, the doctor or a job that couldn't keep
//! its files walked it for them.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use lil_protocol::codes;
use lil_protocol::words::{counted, is_are};
use serde_json::{Value, json};

use super::{OrphanWalk, StagingHandle, Store, StoreError, WsPath};
use crate::events::Op;

/// The order of a store's lists, so the last one told is the newest.
#[derive(Debug, Default)]
pub(super) struct Lists {
    /// Held from a list's walk until it is told.
    one: tokio::sync::Mutex<()>,
    /// A list is asked for whose walk hasn't begun, which will see what is there now.
    due: AtomicBool,
}

impl Store {
    /// Tells the workspace's `store.orphan` finding, in the operation `op`, what `walk` found: the
    /// orphans; or that none is left, when everything was looked at.
    pub fn tell_orphans(&self, walk: &OrphanWalk, op: Op<'_>) {
        let OrphanWalk { orphans, skipped } = walk;
        if !orphans.is_empty() {
            let paths: Vec<&str> = orphans.iter().map(WsPath::as_str).collect();
            self.diagnostics().report(
                &codes::STORE_ORPHAN,
                op,
                &format!(
                    "{} {} listed for review",
                    counted(orphans.len(), "orphan", "orphans"),
                    is_are(orphans.len())
                ),
                json!({ "orphans": paths }),
            );
        } else if skipped.is_empty() {
            self.diagnostics().passed(&codes::STORE_ORPHAN, op);
        }
    }

    /// Walks the workspace for its orphans and tells its finding ([`Store::tell_orphans`]).
    ///
    /// # Errors
    /// `store.io` when the workspace can't be listed.
    pub async fn list_orphans(&self, op: Op<'_>) -> Result<OrphanWalk, StoreError> {
        let _one = self.orphan_lists.one.lock().await;
        self.orphan_lists.due.store(false, Ordering::SeqCst);
        let walk = self.orphan_walk().await?;
        self.tell_orphans(&walk, op);
        Ok(walk)
    }

    /// Gives the handle `h` back ([`Store::release_handle`]). When files stay in it, its folder is
    /// an orphan from now on, and the orphans are listed in the background: a large workspace takes
    /// a while, and nobody waits for it.
    pub async fn let_go(self: &Arc<Self>, h: StagingHandle) {
        // An error here is that the folder still holds files.
        if self.release_handle(h).await.is_ok()
            || self.orphan_lists.due.swap(true, Ordering::SeqCst)
        {
            return;
        }
        let store = Arc::downgrade(self);
        tokio::spawn(async move {
            let Some(store) = store.upgrade() else {
                return;
            };
            let diagnostics = store.diagnostics();
            match store.list_orphans(Op::of("workspace.list_orphans")).await {
                Ok(_) => {
                    diagnostics.passed(&codes::CORE_UPKEEP_FAILED, Op::of("workspace.list_orphans"))
                }
                Err(e) => {
                    tracing::warn!(error = %e, "the orphans can't be listed");
                    diagnostics.report(
                        &codes::CORE_UPKEEP_FAILED,
                        Op::of("workspace.list_orphans"),
                        &format!("The workspace's orphans can't be listed: {e}"),
                        Value::Null,
                    );
                }
            }
        });
    }
}
