//! The ComfyUI inbox (CORE-179, ARCH-060, CORE-130; P4b-R14, P4b-R32, P4b-R35; Appendix H
//! "ComfyUI inbox"): each stable new file under an owned engine's `<root>\output` is copied,
//! never moved, into the default workspace's `inbox/<import_id>/` as untrusted, with the
//! metadata read from its PNG text chunk; `inbox.keep` imports one into an asset and
//! `inbox.dismiss` only marks it.
//!
//! **Where it sits** (CORE-010, CORE-014, P4b-R32): a leaf that may use `tools`, `pipeline`,
//! `index`, `store`, `state`, `workspace` and `events`, never `engines`, `jobs`, `config` or
//! `interchange`. `server` makes the [`Inbox`], passes in the `watch_output` setting and the
//! stability wait ([`InboxOptions`]), tells it the owned engine's output folder through
//! [`EngineOutput`] (none until the engines exist: `watch.state` `off`), kicks it when the
//! engine becomes ready or stops ([`Inbox::kick`]), registers its tools
//! ([`register_inbox_tools`]) after the core's own registry is built, and gives the thumbnail
//! clean-up the entries' hashes ([`live_hashes`]).
//!
//! **The watch** ([`watch`]): the inbox checks the output folder again at each kick and every
//! [`RESCAN`] (and every second while it watches nothing). It watches only when the setting is
//! on, the owned engine is ready and the default workspace is open read-write. Starting the
//! watch, `watch.state` is `seeding` while the scan runs, then `on`:
//! - the first run with the watch on in a folder seeds the `state.db` table `inbox_seen` with
//!   everything already in it and inboxes nothing. The seed is of one folder: its marker row
//!   names the resolved folder ([`seen::seeded_key`], its `folder_key`), and a start on a
//!   folder it doesn't name seeds that folder afresh, with every row of the table (seen and
//!   taking rows) deleted, in one transaction. Entries already in `inbox/` stay;
//! - a later start in the same folder (the same path, even as another directory made again
//!   there) keeps the seed: its catch-up scan finds the files written while it wasn't watched,
//!   new.
//!
//! The folder is the one the owned ComfyUI saves in (`server` reads its `extra_args`). An
//! output folder that is itself a link is resolved once, at the start, to its final target;
//! links below it are still refused. The start keeps the resolved folder's canonical path
//! (every link on the way resolved) and its identity (volume and file id). That path is what
//! is listed and watched, what `watch.folder` and each entry's `original` name, and what the
//! copy's containment checks compare a final path with (it is never canonicalised again); a
//! folder that doesn't exist yet keeps the configured spelling until it does. Before and
//! after each scan (the start's included), and when a file's path turns out to lead outside
//! it, the watch checks that the folder at that path is still that directory, not a reparse
//! point, and that the configured folder still resolves to it; if not (a folder swapped for
//! a link, deleted and made again, or configured elsewhere), the watch and its pending files
//! are dropped, nothing listed is used and nothing more is opened, and it starts again at
//! once through the start above. A
//! folder that doesn't exist (yet) seeds empty (and its appearance is such a change); one
//! that can't be resolved (a link whose target is gone) or listed for another reason seeds
//! nothing, and the start is tried again after 1 s, then twice as long after each failure,
//! up to 60 s (each distinct error warned once).
//!
//! "New" means not in `inbox_seen` (keyed by the output-relative path), or another file under
//! a seen name: another file id, or, without file ids, another size or last write. A rescan
//! takes each file's size and last write from the folder listing and opens a file for its
//! file id only when its key isn't seen or those differ from its row. A new file is taken
//! once it kept the same size and identity for the stability wait ([`STABLE_WAIT`]) and no
//! other handle still writes it (a data-access open, made only after an attribute-only look
//! found no placeholder bits); a pending file the latest scan no longer lists is dropped,
//! and one whose file id changed waits for the next scan to see it again. Files named
//! `lil_<16 hex>_*` (the suite's own job outputs, CORE-130) and OS metadata files
//! (`Thumbs.db`, `desktop.ini`, `.DS_Store`, any case) are skipped, never seeded either. A
//! cloud-only placeholder (its attributes say its data isn't on this machine) is never
//! opened for its data on purpose: its attributes are read without data access before each
//! data-access open (the being-written check and the copy's open), and the opened handle is
//! checked again. It stays pending and unseen, logged once per identity, and is taken once a
//! check finds it local. Only a file that becomes cloud-only between that attribute look and
//! the open is opened for its data (whether that downloads it is up to the cloud provider).
//! A file over
//! [`MAX_FILE`], a reparse point (never followed), an instruction-file name, `inbox.json` (in
//! any case: the entry's own record), a name that isn't valid Unicode or a name the workspace
//! path rules refuse is listed with `refused` and not copied. Every name and the metadata
//! carry `untrusted: true`.
//!
//! **The copy** reads the source only through a handle that is checked first: opened without
//! following a reparse point at its last component, every link on the way followed and still
//! inside the output folder's kept canonical path, and the file id the scan saw
//! (`lil_platform::output_watch::open_source`); the SHA-256 is taken from that handle. The
//! staging copies from that same handle (`Store::stage_from_file`), which stays open until it
//! is done, so the source's path is never opened again and no folder on it can be swapped
//! meanwhile; then `Store::commit` (detection, the copy, its commit and `inbox.json` are
//! written as [`Writer::Other`](crate::store::Writer)). After the staging, the source is
//! checked the same way again and the staged copy's hash must equal the handle's. A source
//! refused at a check (a reparse point at its path) is discarded with nothing copied and
//! listed as refused `link`. A file refused without being opened (a link, a file too large,
//! an instruction-file or invalid name) is first looked at through an attribute-only open:
//! its entry is written only when its final path is inside the output folder. One whose path leads outside the output folder (a folder on the
//! way, or the folder itself, swapped for a link) is never hashed, copied or given an entry:
//! it is gone, and the folder itself is checked (above). One that is gone (missing, or
//! another file than the scan's, as when a save replaced it) isn't listed: the folder is
//! scanned again and the file there is taken as it is. At most the listed size and one byte
//! more are read,
//! and at most the listed size is staged: a source that grew waits again, and one that grew
//! at 20 attempts in a row is given up (logged and marked seen) as 5 failed attempts are.
//! After the commit, the file's taking row (`inbox_seen` key `:taking:<path>`, its file id)
//! is written, then `inbox.json`, then its `inbox_seen` row, which removes the taking row.
//! A failed attempt moves the folder it made to the trash (reason [`FAILED_REASON`]); so does
//! a watch start, for any entry folder without an `inbox.json` (a crash after the copy, fail
//! point `inbox.after_copy`), whose file isn't seen and is taken again. A crash after
//! `inbox.json` (fail point `inbox.after_record`) leaves the taking row: the file it names,
//! by file id, is adopted by the entry with its bytes under its `original`, with no second
//! entry; a link (never opened, so without a file id) is adopted by its refused `link` entry
//! when the taking row holds the size and last write it is listed with. Any other file, the
//! same bytes included, is new.
//!
//! **Retention** (P4b-R35): the inbox's own daily pass ([`retention_pass`], on the core's
//! clock) moves the folders of kept and dismissed entries to the trash through
//! `Store::trash` 30 days after `state_utc`; the trash purges them 30 days later. The watch
//! forgets the entries it moved.
//!
//! Topic [`INBOX_TOPIC`]: `{kind: "new" | "kept" | "dismissed", import_id}`, and
//! `{kind: "watching", state}` when `watch.state` changes.

mod entry;
mod seen;
mod tools;
mod watch;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use schemars::JsonSchema;
use serde::Serialize;
use serde_json::json;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

pub use entry::{
    EntryState, InboxEntry, InboxMetadata, MetadataState, Refusal, live_hashes, retention_pass,
};
pub use tools::register_inbox_tools;

use crate::events::EventBus;
use crate::store::Access;
use crate::tools::Thumbnails;
use crate::workspace::{OpenWorkspace, WorkspaceHub};

/// The topic the inbox publishes on.
pub const INBOX_TOPIC: &str = "inbox";
/// How long a new file must keep its size and identity before it is taken.
pub const STABLE_WAIT: Duration = Duration::from_secs(2);
/// How often the output folder is scanned again while it is watched (a watch can lose
/// changes) and the engine's output folder checked again.
pub const RESCAN: Duration = Duration::from_secs(10);
/// The largest file the inbox copies: 1 GiB (P4b-R35).
pub const MAX_FILE: u64 = 1 << 30;
/// Days after `state_utc` a kept or dismissed entry's folder goes to the trash (P4b-R35).
pub const KEEP_DAYS: i64 = 30;
/// How often the retention pass runs.
pub const RETENTION_PERIOD: Duration = Duration::from_secs(24 * 60 * 60);
/// The trash reason of a folder the retention pass moves.
pub const RETENTION_REASON: &str = "inbox.retention";
/// The trash reason of an entry folder without an `inbox.json` (a failed or interrupted copy).
pub const FAILED_REASON: &str = "inbox.failed";

/// The owned engine's output folder, as `server` knows it (P4b-R32): implemented over the
/// engines slot, so the inbox never names `engines`.
pub trait EngineOutput: Send + Sync {
    /// `<root>\output` of the owned ComfyUI engine while it is ready; `None` while the engines
    /// don't exist yet, for an attached engine or none, or while it isn't ready.
    fn owned_output(&self) -> Option<PathBuf>;
}

/// What `server` passes in from the configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InboxOptions {
    /// `suite.toml` `[engines.comfyui] watch_output`, read at core start.
    pub watch_output: bool,
    /// [`STABLE_WAIT`], shorter only in tests (`LIL_TEST_INBOX_STABLE_MS`).
    pub stable: Duration,
}

impl Default for InboxOptions {
    fn default() -> InboxOptions {
        InboxOptions {
            watch_output: true,
            stable: STABLE_WAIT,
        }
    }
}

/// `inbox.list`'s `watch.state`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WatchState {
    /// Nothing is watched.
    Off,
    /// The first run's seed scan, or a start's catch-up scan, runs.
    Seeding,
    /// New files are inboxed.
    On,
}

impl WatchState {
    pub fn as_str(self) -> &'static str {
        match self {
            WatchState::Off => "off",
            WatchState::Seeding => "seeding",
            WatchState::On => "on",
        }
    }
}

/// The default workspace's ComfyUI inbox (module docs).
pub struct Inbox {
    hub: Arc<WorkspaceHub>,
    events: Arc<EventBus>,
    output: Arc<dyn EngineOutput>,
    thumbs: Arc<OnceLock<Arc<dyn Thumbnails>>>,
    options: InboxOptions,
    watch: Mutex<(WatchState, Option<PathBuf>)>,
    kick: Notify,
    /// Held while an `inbox.json` is changed or its folder moved (`inbox.keep`,
    /// `inbox.dismiss`, the retention pass), so two never act on the same old bytes.
    entries: tokio::sync::Mutex<()>,
    /// The entries the retention pass moved to the trash since the watch last looked: it
    /// forgets them.
    retired: Mutex<Vec<String>>,
}

impl std::fmt::Debug for Inbox {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Inbox")
            .field("options", &self.options)
            .field("watch", &self.watch_state())
            .finish_non_exhaustive()
    }
}

impl Inbox {
    /// An inbox over `hub`'s default workspace; `thumbs` is the late-bound thumbnail service
    /// (`AssetServices.thumbs`), asked for each copied file's thumbnail once it is filled.
    pub fn new(
        hub: Arc<WorkspaceHub>,
        events: Arc<EventBus>,
        output: Arc<dyn EngineOutput>,
        thumbs: Arc<OnceLock<Arc<dyn Thumbnails>>>,
        options: InboxOptions,
    ) -> Arc<Inbox> {
        Arc::new(Inbox {
            hub,
            events,
            output,
            thumbs,
            options,
            watch: Mutex::new((WatchState::Off, None)),
            kick: Notify::new(),
            entries: tokio::sync::Mutex::new(()),
            retired: Mutex::new(Vec::new()),
        })
    }

    /// Checks the output folder again now (the engine became ready or stopped).
    pub fn kick(&self) {
        self.kick.notify_one();
    }

    /// `watch.state` and the folder watched.
    pub fn watch_state(&self) -> (WatchState, Option<PathBuf>) {
        self.watch
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Sets `watch.state`, publishing `{kind: "watching", state}` when it changes.
    fn set_watch(&self, state: WatchState, folder: Option<&Path>) {
        let changed = {
            let mut watch = self.watch.lock().unwrap_or_else(PoisonError::into_inner);
            let changed = watch.0 != state;
            *watch = (state, folder.map(Path::to_path_buf));
            changed
        };
        if changed {
            tracing::info!(state = state.as_str(), "the ComfyUI inbox's watch");
            self.events.publish(
                INBOX_TOPIC,
                json!({ "kind": "watching", "state": state.as_str() }),
            );
        }
    }

    /// The workspace and folder to watch now (module docs), if any.
    fn target(&self) -> Option<(Arc<OpenWorkspace>, PathBuf)> {
        if !self.options.watch_output {
            return None;
        }
        let folder = self.output.owned_output()?;
        let id = self.hub.default_id()?;
        let open = self
            .hub
            .opened()
            .into_iter()
            .find(|o| o.ws.id == id && !o.state.is_closed())?;
        (open.access == Access::ReadWrite).then_some((open, folder))
    }

    /// The entries the retention pass moved to the trash since the last call.
    fn take_retired(&self) -> Vec<String> {
        std::mem::take(&mut *self.retired.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Starts the watch loop and the daily retention pass; both end at `stop`.
    pub fn spawn(self: &Arc<Self>, stop: CancellationToken) {
        tokio::spawn(watch::run(self.clone(), stop.clone()));
        tokio::spawn(retention_loop(self.clone(), stop));
    }
}

/// The retention pass ([`retention_pass`]) of the default workspace, first at once, then each
/// time [`RETENTION_PERIOD`] has passed on the core's clock (checked every second).
async fn retention_loop(inbox: Arc<Inbox>, stop: CancellationToken) {
    let mut next: Option<i64> = None;
    let period = i64::try_from(RETENTION_PERIOD.as_secs()).unwrap_or(i64::MAX);
    loop {
        let open =
            inbox.hub.default_id().and_then(|id| {
                inbox.hub.opened().into_iter().find(|o| {
                    o.ws.id == id && o.access == Access::ReadWrite && !o.state.is_closed()
                })
            });
        if let Some(open) = open {
            let now = open.store.now_utc();
            if next.is_none_or(|due| now >= due) {
                next = Some(now.saturating_add(period));
                let trashed = retention_pass(&open.store, now, &inbox.entries).await;
                if !trashed.is_empty() {
                    tracing::info!(?trashed, "inbox entries moved to the trash");
                    inbox
                        .retired
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .extend(trashed);
                }
            }
        }
        tokio::select! {
            () = stop.cancelled() => break,
            () = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
    }
}
