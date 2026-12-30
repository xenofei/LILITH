//! How the core begins to serve: the router with what it answers from, then the pipe.

use std::io;
use std::sync::Arc;

use tokio::runtime::Handle;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::register::{DesktopParts, Modules};
use super::start::Core;
use super::watch::AppTracker;
use crate::confirm::Confirm;
use crate::diagnostics::Diagnostics;
use crate::events::spawn_watched;
use crate::rpc::RpcRouter;
use crate::tools::Dispatcher;
use crate::tools::backup_tools::Backups;
use crate::transport::{Listener, Router, ServerStats, serve_with};

/// The router of every connection, and what follows the connections.
pub(super) fn router(
    core: Core<'_>,
    dispatcher: Dispatcher,
    modules: &Modules,
    confirm: &Arc<Confirm>,
    desktop: &DesktopParts,
    backups: &Arc<Backups>,
    diagnostics: &Arc<Diagnostics>,
) -> Arc<dyn Router> {
    let Core {
        cfg,
        pipe,
        telemetry,
        ..
    } = core;
    // The backup operations and the secret store: `backup/password`'s guard (Appendix L). A
    // test channel's store is in memory, so no test core reaches Credential Manager (OPS-090).
    let backup_operations = cfg.backup.operations.clone();
    let backup_secrets = cfg.backup.secrets.clone();
    let mut router = RpcRouter::new(cfg, pipe, dispatcher, confirm.clone())
        .with_caps(modules.caps.clone())
        .with_desktop(desktop.settings.clone())
        .with_thumbs(modules.thumbs.clone())
        .with_backup(backup_operations, backup_secrets)
        .with_backups(backups.clone())
        .with_observer(desktop.ui_apps.clone())
        .with_observer(modules.holds.clone())
        .with_observer(modules.interchange.clone())
        .with_observer(diagnostics.clone())
        .with_observer(Arc::new(AppTracker::new(telemetry.clone())));
    if cfg.test_tools {
        router = router.with_observer(modules.test_holds.clone());
    }
    Arc::new(router)
}

/// Hides the backup drives whose key never arrived, then serves the pipe in a task of its own
/// until the returned token is cancelled, and starts the backups' retries.
pub(super) async fn serve(
    core: Core<'_>,
    listener: Listener,
    router: Arc<dyn Router>,
    backups: &Arc<Backups>,
) -> (CancellationToken, JoinHandle<io::Result<()>>) {
    let Core {
        cfg,
        events,
        hub,
        lifecycle,
        ..
    } = core;
    // A new backup drive whose recovery sheet an earlier core never knew to reach the app that
    // asked is hidden before any call can back up to it, list or restore from it, and its add's
    // key released here when it is in the suite state.db; a workspace's key waits for that
    // workspace's read-write open, which releases it before the workspace serves anything (the
    // hub's keys hook, tried again every minute by `retry_keys`), so no retry replays the
    // add's stored `ok`. Once the core serves, the drive is checked, as
    // restic's password command asks the core (Appendix L "The recovery sheet").
    let unseen = backups.hide_unseen(hub).await;
    let stats = Arc::new(ServerStats::default());
    let stop = CancellationToken::new();
    let serving = tokio::spawn(serve_with(
        listener,
        router,
        stats,
        stop.clone(),
        cfg.pipe_instance_fault.clone(),
    ));
    {
        let (backups, hub, until) = (backups.clone(), hub.clone(), lifecycle.drain_token());
        let (rt, sink) = (Handle::current(), events.diagnostics_sink());
        spawn_watched(&rt, sink, "backup.retry_keys", async move {
            backups.retry_keys(&hub, &until).await;
        });
    }
    {
        // The left drives' retry runs for as long as the core serves: a live undo may leave one
        // too.
        let (backups, hub, until) = (backups.clone(), hub.clone(), lifecycle.drain_token());
        let (rt, sink) = (Handle::current(), events.diagnostics_sink());
        spawn_watched(&rt, sink, "backup.retry_left", async move {
            backups.undo_unseen(unseen).await;
            backups.retry_left(&hub, &until).await;
        });
    }
    (stop, serving)
}
