//! The watch loop (module docs of [`super`]): which folder to watch, the seed and catch-up
//! scans, the stability wait, and taking a new file into the inbox.

use std::collections::{HashMap, HashSet};
use std::io::{BufReader, Read as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use lil_parse::{MetaError, PngTextError, PngTextLimits, comfy_meta, read_text_chunk_from};
use lil_platform::FileIdentity;
use lil_platform::output_watch::{
    OutputFile, OutputRoot, OutputWatch, Source, being_written, open_source, output_identity,
    resolve_output, same_file, scan_output,
};
use lil_platform::watcher::DirChange;
use lil_protocol::codes;
use lil_schema::time::rfc3339;
use lil_schema::{is_os_metadata, media_kind_of};
use serde_json::json;
use sha2::{Digest as _, Sha256};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::entry::{self, EntryState, InboxEntry, InboxMetadata, Known, MetadataState, Refusal};
use super::seen::{self, SeenRow, seeded_key, taking_key};
use super::{INBOX_TOPIC, Inbox, MAX_FILE, RESCAN, WatchState};
use crate::events::Op;
use crate::store::{
    CommitOp, OutputMove, Store, StoreError, Writer, WsPath, is_instruction_name, path_key,
};
use crate::workspace::OpenWorkspace;

/// How often the loop checks for a folder to watch while it watches none.
const OFF_CHECK: Duration = Duration::from_secs(1);
/// The shortest sleep between passes while files wait.
const MIN_WAKE: Duration = Duration::from_millis(50);
/// Failed attempts at one file before it is given up (logged and marked seen).
const MAX_TRIES: u32 = 5;
/// Attempts in a row at one file that found it changed while it was read, before it is given up
/// as [`MAX_TRIES`] failures are.
const MAX_CHANGED: u32 = 20;
/// The first wait before a failed watch start is tried again; it doubles at each failure, up to
/// [`START_RETRY_MAX`].
const START_RETRY: Duration = Duration::from_secs(1);
const START_RETRY_MAX: Duration = Duration::from_secs(60);
/// The thumbnail tier rendered for a new entry.
const THUMB_PX: u32 = 256;
/// The text chunk whose ComfyUI graph the metadata comes from.
const PROMPT_CHUNK: &str = "prompt";

/// Runs until `stop` (module docs of [`super`]).
pub(super) async fn run(inbox: Arc<Inbox>, stop: CancellationToken) {
    let mut watching: Option<Watching> = None;
    let mut retry = StartRetry::default();
    loop {
        let target = inbox.target();
        let same = match (&watching, &target) {
            (Some(w), Some((open, folder))) => {
                Arc::ptr_eq(&w.open, open) && w.configured == *folder
            }
            _ => false,
        };
        if !same {
            watching = None;
            match target {
                None => {
                    retry = StartRetry::default();
                    inbox.set_watch(WatchState::Off, None);
                }
                Some((open, folder)) => {
                    let key = format!("{}|{}", open.ws.id, folder.display());
                    if retry.may_try(&key, Instant::now()) {
                        inbox.set_watch(WatchState::Seeding, Some(&folder));
                        match Watching::start(open.clone(), folder.clone()).await {
                            Ok(w) => {
                                open.store
                                    .diagnostics()
                                    .passed(&codes::INBOX_WATCH_FAILED, Op::of("inbox.watch"));
                                retry = StartRetry::default();
                                let kept = w.root.folder.clone();
                                watching = Some(w);
                                inbox.set_watch(WatchState::On, Some(&kept));
                            }
                            Err(why) => {
                                if retry.failed(&key, &why, Instant::now()) {
                                    tracing::warn!(folder = %folder.display(), why, "the ComfyUI inbox can't watch the output folder; it tries again later");
                                    let diagnostics = open.store.diagnostics();
                                    diagnostics.report(
                                        &codes::INBOX_WATCH_FAILED, Op::of("inbox.watch"),
                                        &format!("The Inbox can't watch ComfyUI's output folder; it tries again later: {why}"),
                                        json!({}),
                                    );
                                } else {
                                    tracing::debug!(folder = %folder.display(), why, "the ComfyUI inbox still can't watch the output folder");
                                }
                                inbox.set_watch(WatchState::Off, None);
                            }
                        }
                    }
                }
            }
        }
        let wait = watching
            .as_ref()
            .map_or(OFF_CHECK, |w| w.wait(inbox.options.stable));
        let changes = watching.as_mut().and_then(|w| w.changes.as_mut());
        let changed = tokio::select! {
            () = stop.cancelled() => break,
            () = inbox.kick.notified() => None,
            got = next_change(changes) => Some(got),
            () = tokio::time::sleep(wait) => None,
        };
        if let Some(w) = watching.as_mut() {
            match changed {
                Some(true) => w.dirty = true,
                // The watch ended: the rescans go on, and it starts again at the next one.
                Some(false) => {
                    w.changes = None;
                    w.watch = None;
                }
                None => {}
            }
            // The output folder changed (module docs of [`super`]): the watch and its pending
            // files are dropped, and the loop starts it again at once.
            if !w.pass(&inbox).await {
                watching = None;
            }
        }
    }
    inbox.set_watch(WatchState::Off, None);
}

/// The file name of `path`, as a finding's message names a ComfyUI output (never its folder).
fn display_name(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// Waits for the watch's next change and takes every change queued behind it: `true`, or
/// `false` when the watch has ended. Never returns without a watch.
async fn next_change(rx: Option<&mut UnboundedReceiver<DirChange>>) -> bool {
    let Some(rx) = rx else {
        return std::future::pending().await;
    };
    let got = rx.recv().await.is_some();
    while rx.try_recv().is_ok() {}
    got
}

/// When a failed watch start is tried again: [`START_RETRY`] after the first failure, twice as
/// long after each next one, up to [`START_RETRY_MAX`]. Each distinct error is warned once.
/// Another target (workspace and folder) starts afresh, and so does a start that succeeds (the
/// caller drops it then).
#[derive(Debug, Default)]
struct StartRetry {
    /// The target that failed.
    target: Option<String>,
    /// The wait after the last failure.
    delay: Duration,
    /// Not tried again before this.
    at: Option<Instant>,
    /// The errors already warned.
    warned: HashSet<String>,
}

impl StartRetry {
    /// Whether the start of `target` may be tried at `now`.
    fn may_try(&mut self, target: &str, now: Instant) -> bool {
        if self.target.as_deref() != Some(target) {
            *self = StartRetry::default();
        }
        self.at.is_none_or(|at| now >= at)
    }

    /// Records a failed start of `target` at `now` with the error `why`; whether `why` wasn't
    /// warned yet.
    fn failed(&mut self, target: &str, why: &str, now: Instant) -> bool {
        self.target = Some(target.to_string());
        self.delay = if self.delay.is_zero() {
            START_RETRY
        } else {
            (self.delay * 2).min(START_RETRY_MAX)
        };
        self.at = Some(now + self.delay);
        self.warned.insert(why.to_string())
    }
}

/// A new file waiting for its stability wait.
#[derive(Debug, Clone)]
struct Pending {
    file: OutputFile,
    since: Instant,
    /// Failed attempts.
    tries: u32,
    /// Attempts in a row that found the file changed while it was read.
    changed: u32,
    /// The identity a cloud-only wait was last logged for (once per identity).
    cloud_logged: Option<FileIdentity>,
}

impl Pending {
    fn new(file: OutputFile, since: Instant) -> Pending {
        Pending {
            file,
            since,
            tries: 0,
            changed: 0,
            cloud_logged: None,
        }
    }

    /// The file is a cloud-only placeholder with `identity` (its attributes say so): it waits,
    /// unseen, until a check finds it on this machine. Logged once per identity.
    fn wait_cloud_only(&mut self, identity: FileIdentity) {
        if self.cloud_logged != Some(identity) {
            tracing::info!(file = %self.file.path.display(), "the ComfyUI inbox waits for a cloud-only file to be on this machine; it never downloads one");
            self.cloud_logged = Some(identity);
        }
        self.since = Instant::now();
    }
}

/// The watch of one folder for one workspace.
struct Watching {
    open: Arc<OpenWorkspace>,
    /// The output folder as the engine names it.
    configured: PathBuf,
    /// What is listed, watched and named: `configured` resolved once at the start
    /// ([`resolve_output`]), its canonical path once it exists; the copy's containment checks
    /// are made against it, and each scan is checked before and after it lists the folder
    /// ([`OutputRoot::unchanged`]).
    root: OutputRoot,
    watch: Option<OutputWatch>,
    changes: Option<UnboundedReceiver<DirChange>>,
    /// The rows of `inbox_seen`, by key (shared with the blocking scan).
    seen: Arc<HashMap<String, SeenRow>>,
    pending: HashMap<String, Pending>,
    /// The entries already written, by the path key of their `original`.
    known: HashMap<String, Vec<Known>>,
    last_scan: Instant,
    /// A scan is due (a change came in, or a pending file's identity changed).
    dirty: bool,
}

/// The suite's own job outputs, `lil_<16 hex>_*` (CORE-130): never inboxed.
fn suite_output(name: &str) -> bool {
    name.strip_prefix("lil_").is_some_and(|rest| {
        rest.len() >= 17
            && rest.as_bytes()[16] == b'_'
            && rest.as_bytes()[..16].iter().all(u8::is_ascii_hexdigit)
    })
}

/// A name the inbox skips: the suite's own job outputs, and the OS metadata files that are
/// ignored everywhere (`Thumbs.db`, `desktop.ini`, `.DS_Store`, any case).
fn skipped(name: &str) -> bool {
    suite_output(name) || is_os_metadata(name)
}

/// The last component of an output-relative path.
fn name_of(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

/// Every file under `folder`: none when it doesn't exist (yet), an error when it can't be
/// listed for another reason. A file is opened for its file id only when it may be new: its
/// key isn't in `seen`, or its listed size or last write differs from its row (the names the
/// inbox skips never are).
async fn scan(
    folder: &Path,
    seen: Arc<HashMap<String, SeenRow>>,
) -> Result<Vec<OutputFile>, String> {
    let folder = folder.to_path_buf();
    let listed = tokio::task::spawn_blocking(move || {
        scan_output(&folder, |f| {
            !skipped(name_of(&f.rel)) && seen.get(&f.rel).is_none_or(|row| row.differs(&f.identity))
        })
    })
    .await
    .map_err(|e| e.to_string())?;
    match listed {
        Ok(files) => Ok(files),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("the output folder can't be listed: {e}")),
    }
}

/// Adds the new files of a scan to `pending` (module docs of [`super`]): a pending file the
/// scan no longer lists is dropped, and one listed with another identity waits again. Returns
/// the rows of seen files that are the same files with another size or last write, to be
/// written so they aren't opened again.
fn consider(
    pending: &mut HashMap<String, Pending>,
    seen: &HashMap<String, SeenRow>,
    files: Vec<OutputFile>,
    now: Instant,
) -> Vec<SeenRow> {
    let listed: HashSet<&str> = files.iter().map(|f| f.rel.as_str()).collect();
    pending.retain(|rel, _| listed.contains(rel.as_str()));
    let mut refresh = Vec::new();
    for file in files {
        if skipped(name_of(&file.rel)) {
            continue;
        }
        if let Some(row) = seen.get(&file.rel) {
            // Listed as it was: not opened, not new.
            if !file.opened || !row.is_new(&file.identity) {
                if file.opened && row.differs(&file.identity) {
                    refresh.push(SeenRow::of(&file));
                }
                continue;
            }
        }
        match pending.get_mut(&file.rel) {
            Some(p) if p.file.identity == file.identity => {}
            Some(p) => {
                p.file = file;
                p.since = now;
            }
            None => {
                pending.insert(file.rel.clone(), Pending::new(file, now));
            }
        }
    }
    refresh
}

impl Watching {
    /// The seed or catch-up scan (module docs of [`super`]) of the output folder `configured`,
    /// resolved first ([`resolve_output`]). A folder that can't be resolved or listed (other
    /// than one that doesn't exist) is an error: nothing is seeded, and the start is tried
    /// again later. The rows seeded from another folder than this one (or none) are replaced
    /// by this folder's seed.
    async fn start(open: Arc<OpenWorkspace>, configured: PathBuf) -> Result<Watching, String> {
        let seen = Arc::new(seen::load(&open.state).await.map_err(|e| e.to_string())?);
        let root = {
            let configured = configured.clone();
            tokio::task::spawn_blocking(move || resolve_output(&configured))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| format!("the output folder can't be resolved: {e}"))?
        };
        let files = scan(&root.folder, seen.clone()).await?;
        // A folder swapped while it was listed: nothing listed is used, and the start is tried
        // again.
        let still = {
            let (root, configured) = (root.clone(), configured.clone());
            tokio::task::spawn_blocking(move || root.unchanged(&configured))
                .await
                .unwrap_or(false)
        };
        if !still {
            return Err("the output folder changed while it was listed".to_string());
        }
        let (watch, changes) = match OutputWatch::start(&root.folder) {
            Ok((watch, rx)) => (Some(watch), Some(rx)),
            Err(e) => {
                tracing::debug!(folder = %root.folder.display(), error = %e, "no folder watch yet; the rescans look");
                (None, None)
            }
        };
        // A folder a failed or interrupted copy left goes to the trash; its file isn't seen,
        // so this scan takes it again.
        let (known, unfinished) = entry::existing(&open.store).await;
        for import_id in &unfinished {
            entry::discard_folder(&open.store, import_id).await;
        }
        let seeded = seeded_key(&root.key);
        let mut w = Watching {
            open,
            configured,
            root,
            watch,
            changes,
            seen,
            pending: HashMap::new(),
            known,
            last_scan: Instant::now(),
            dirty: false,
        };
        if w.seen.contains_key(&seeded) {
            let refresh = w.consider(files);
            w.remember(refresh).await;
        } else {
            // The first run in this folder: everything already there is seen, nothing is
            // inboxed, and the rows of any other folder go.
            let rows: Vec<SeenRow> = files
                .iter()
                .filter(|f| !skipped(name_of(&f.rel)))
                .map(SeenRow::of)
                .chain([SeenRow::seeded(&w.root.key)])
                .collect();
            seen::reseed(&w.open.state, rows.clone())
                .await
                .map_err(|e| e.to_string())?;
            w.seen = Arc::new(rows.into_iter().map(|r| (r.key.clone(), r)).collect());
        }
        Ok(w)
    }

    /// [`consider`] over this watch's pending files and seen rows.
    fn consider(&mut self, files: Vec<OutputFile>) -> Vec<SeenRow> {
        consider(&mut self.pending, &self.seen, files, Instant::now())
    }

    /// Writes `rows` to `inbox_seen` and the map, with their taking rows gone from both (a
    /// failure is logged: the file may be taken again).
    async fn remember(&mut self, rows: Vec<SeenRow>) {
        if rows.is_empty() {
            return;
        }
        if let Err(e) = seen::upsert(&self.open.state, rows.clone()).await {
            tracing::warn!(error = %e, "the inbox_seen rows can't be written");
            let diagnostics = self.open.store.diagnostics();
            diagnostics.report(
                &codes::CORE_UPKEEP_FAILED, Op::of("inbox.remember_seen"),
                &format!("The Inbox couldn't note which ComfyUI outputs it has seen, so it may take a file again: {e}"),
                json!({}),
            );
        } else {
            self.open
                .store
                .diagnostics()
                .passed(&codes::CORE_UPKEEP_FAILED, Op::of("inbox.remember_seen"));
        }
        let map = Arc::make_mut(&mut self.seen);
        for row in rows {
            if !row.key.starts_with(':') {
                map.remove(&taking_key(&row.key));
            }
            map.insert(row.key.clone(), row);
        }
    }

    /// Writes the taking row of `file` (module docs of [`seen`]) to `inbox_seen` and the map.
    async fn mark_taking(&mut self, file: &OutputFile) -> Result<(), String> {
        let row = SeenRow::taking(file);
        seen::upsert(&self.open.state, vec![row.clone()])
            .await
            .map_err(|e| format!("inbox_seen: {e}"))?;
        Arc::make_mut(&mut self.seen).insert(row.key.clone(), row);
        Ok(())
    }

    /// Whether an entry already written holds `file` (its size, `sha256` and `refused`): only
    /// when the taking row of its path names this very file, as a crash between the entry's
    /// `inbox.json` and its seen row leaves it: the same file id (and size and last write) for
    /// an opened file; for a link, which is never opened and so has no file id, the same size
    /// and last write as listed. Any other file with the same bytes is new.
    fn taken_before(
        &self,
        file: &OutputFile,
        sha256: Option<&str>,
        refused: Option<Refusal>,
    ) -> bool {
        let taking = self.seen.get(&taking_key(&file.rel)).is_some_and(|row| {
            if file.opened {
                !row.is_new(&file.identity)
            } else {
                file.link && !row.differs(&file.identity)
            }
        });
        taking
            && self
                .known
                .get(&path_key(&file.path.display().to_string()))
                .is_some_and(|k| {
                    k.iter()
                        .any(|k| k.holds(file.identity.size, sha256, refused))
                })
    }

    /// How long the loop may sleep: until the next rescan or the next pending file's wait ends.
    fn wait(&self, stable: Duration) -> Duration {
        if self.dirty {
            return MIN_WAKE;
        }
        let rescan = RESCAN.saturating_sub(self.last_scan.elapsed());
        self.pending
            .values()
            .map(|p| stable.saturating_sub(p.since.elapsed()))
            .fold(rescan, Duration::min)
            .max(MIN_WAKE)
    }

    /// Whether the output folder is still the one resolved at the start
    /// ([`OutputRoot::unchanged`]); a change is logged.
    async fn root_unchanged(&self) -> bool {
        let (root, configured) = (self.root.clone(), self.configured.clone());
        let unchanged = tokio::task::spawn_blocking(move || root.unchanged(&configured))
            .await
            .unwrap_or(false);
        if !unchanged {
            tracing::info!(folder = %self.configured.display(), "the ComfyUI inbox's output folder changed; its watch starts again");
        }
        unchanged
    }

    /// A rescan when one is due or [`RESCAN`] has passed, then every pending file whose wait is
    /// over. False when the output folder changed (module docs of [`super`]): checked before
    /// and after each scan, and when a file turns out to lie outside it; nothing more is
    /// opened then, and the caller drops this watch.
    async fn pass(&mut self, inbox: &Inbox) -> bool {
        // The entries the retention moved to the trash are forgotten.
        let retired = inbox.take_retired();
        if !retired.is_empty() {
            for known in self.known.values_mut() {
                known.retain(|k| !retired.contains(&k.import_id));
            }
            self.known.retain(|_, known| !known.is_empty());
        }
        if self.dirty || self.last_scan.elapsed() >= RESCAN {
            self.dirty = false;
            self.last_scan = Instant::now();
            if !self.root_unchanged().await {
                return false;
            }
            if self.watch.is_none()
                && let Ok((watch, rx)) = OutputWatch::start(&self.root.folder)
            {
                self.watch = Some(watch);
                self.changes = Some(rx);
            }
            let listed = match self.open.store.failpoints().hit("inbox.before_scan") {
                Ok(()) => scan(&self.root.folder, self.seen.clone()).await,
                Err(e) => Err(format!("fail point inbox.before_scan: {e}")),
            };
            match listed {
                // The folder swapped while it was listed: nothing listed is considered.
                Ok(_) if !self.root_unchanged().await => return false,
                Ok(files) => {
                    let refresh = self.consider(files);
                    self.remember(refresh).await;
                }
                // The pending files wait for a scan that lists the folder.
                Err(why) => {
                    tracing::debug!(folder = %self.root.folder.display(), why, "the ComfyUI inbox's rescan failed");
                }
            }
        }
        let stable = inbox.options.stable;
        let mut keys: Vec<String> = self.pending.keys().cloned().collect();
        keys.sort();
        for key in keys {
            let Some(mut p) = self.pending.remove(&key) else {
                continue;
            };
            if !p.file.link {
                let path = p.file.path.clone();
                let now = tokio::task::spawn_blocking(move || output_identity(&path))
                    .await
                    .ok()
                    .and_then(Result::ok);
                // Gone meanwhile: a rescan finds it again if it comes back.
                let Some(now) = now else {
                    continue;
                };
                // Another file at the path, or a path that leads elsewhere now: never learned
                // through the path. The next scan sees it as it is.
                if !same_file(&now, &p.file.identity) {
                    self.dirty = true;
                    continue;
                }
                // The same file, still changing: it waits again.
                if now != p.file.identity {
                    p.file.identity = now;
                    p.since = Instant::now();
                    self.pending.insert(key, p);
                    continue;
                }
                // A cloud-only placeholder is never opened for its data (that would download
                // it): it waits, unseen, until it is on this machine.
                if now.is_cloud_placeholder() {
                    p.wait_cloud_only(now);
                    self.pending.insert(key, p);
                    continue;
                }
                if p.since.elapsed() < stable {
                    self.pending.insert(key, p);
                    continue;
                }
                let path = p.file.path.clone();
                let written = tokio::task::spawn_blocking(move || being_written(&path))
                    .await
                    .unwrap_or(true);
                if written {
                    p.since = Instant::now();
                    self.pending.insert(key, p);
                    continue;
                }
            }
            match self.take(inbox, &p.file).await {
                // A file is taken once, never again: its one take settles it (QA-114). One
                // given up on is never taken again either, so its finding stays until dismissed.
                Ok(()) => self
                    .open
                    .store
                    .diagnostics()
                    .file(&p.file.path.to_string_lossy())
                    .settled(&codes::STORE_FILE_UNUSABLE, Op::of("inbox.take_output")),
                Err(Retry::Gone) => self.dirty = true,
                // Never read, and gone as far as this folder goes: the folder itself may have
                // been swapped.
                Err(Retry::Outside) => {
                    self.dirty = true;
                    if !self.root_unchanged().await {
                        return false;
                    }
                }
                Err(Retry::CloudOnly) => {
                    p.wait_cloud_only(p.file.identity);
                    self.pending.insert(key, p);
                }
                Err(Retry::Changed) => {
                    p.changed += 1;
                    if p.changed >= MAX_CHANGED {
                        tracing::warn!(file = %p.file.path.display(), "the ComfyUI inbox gives up on a file that keeps changing while it is read");
                        let diagnostics = self
                            .open
                            .store
                            .diagnostics()
                            .file(&p.file.path.to_string_lossy());
                        diagnostics.report(
                            &codes::STORE_FILE_UNUSABLE, Op::of("inbox.take_output"),
                            &format!("The Inbox gave up on the ComfyUI output {}: it kept changing while it was read.", display_name(&p.file.path)),
                            json!({}),
                        );
                        self.mark_seen(&p.file).await;
                    } else {
                        p.since = Instant::now();
                        self.pending.insert(key, p);
                    }
                }
                Err(Retry::Failed(why)) => {
                    p.changed = 0;
                    p.tries += 1;
                    if p.tries >= MAX_TRIES {
                        tracing::warn!(file = %p.file.path.display(), why, "the ComfyUI inbox gives up on a file");
                        let diagnostics = self
                            .open
                            .store
                            .diagnostics()
                            .file(&p.file.path.to_string_lossy());
                        diagnostics.report(
                            &codes::STORE_FILE_UNUSABLE,
                            Op::of("inbox.take_output"),
                            &format!(
                                "The Inbox gave up on the ComfyUI output {}: {why}",
                                display_name(&p.file.path)
                            ),
                            json!({}),
                        );
                        self.mark_seen(&p.file).await;
                    } else {
                        tracing::debug!(file = %p.file.path.display(), why, "the ComfyUI inbox tries a file again");
                        p.since = Instant::now();
                        self.pending.insert(key, p);
                    }
                }
            }
        }
        true
    }

    /// Adds `file` to `inbox_seen`.
    async fn mark_seen(&mut self, file: &OutputFile) {
        self.remember(vec![SeenRow::of(file)]).await;
    }

    /// Takes the stable new `file` into the inbox: an entry (copied, or refused), its seen row,
    /// the `new` event and its thumbnail.
    async fn take(&mut self, inbox: &Inbox, file: &OutputFile) -> Result<(), Retry> {
        let store = self.open.store.clone();
        let original = file.path.display().to_string();
        let name = name_of(&file.rel).to_string();
        let import_id = store.ids().id("in");
        let mut refused = refusal(file, &name, &import_id);
        // A refused entry is written without opening the file: an attribute-only look first
        // says it is still inside the output folder (one swapped while it was listed is not).
        if refused.is_some() {
            still_inside(&self.root.folder, file).await?;
        }
        // The bytes, read only through a checked handle (the copy, module docs of [`super`]),
        // which the staging then copies from.
        let mut sha256 = None;
        let mut source = None;
        if refused.is_none() {
            if let Err(e) = store.failpoints().hit("inbox.before_copy") {
                return Err(Retry::Failed(format!("fail point inbox.before_copy: {e}")));
            }
            match checked_hash(&self.root.folder, file).await? {
                Some((hash, handle)) => {
                    sha256 = Some(hash);
                    source = Some(handle);
                }
                None => refused = Some(Refusal::Link),
            }
        }
        // The entry already written for this very file (a crash before its seen row): only
        // the row.
        if self.taken_before(file, sha256.as_deref(), refused) {
            self.mark_seen(file).await;
            return Ok(());
        }
        let detected = rfc3339(store.now_utc());
        let mut entry = InboxEntry {
            import_id: import_id.clone(),
            source: entry::SOURCE.to_string(),
            name: name.clone(),
            original: original.clone(),
            untrusted: true,
            sha256: None,
            size: file.identity.size,
            detected_utc: detected.clone(),
            media_kind: media_kind_of(&name).as_str().to_string(),
            metadata: None,
            metadata_state: MetadataState::None,
            state: EntryState::New,
            state_utc: detected,
            kept_as: None,
            refused,
        };
        let mut copied = None;
        if let (Some(sha256), Some(source)) = (sha256, source) {
            let rel = WsPath::parse(&format!("{}/{import_id}/{name}", entry::INBOX_DIR))
                .map_err(|e| Retry::Failed(e.to_string()))?;
            let checked = Checked {
                file,
                handle: source,
                sha256: &sha256,
            };
            match copy(&store, &self.root.folder, checked, &name, &rel, &import_id).await {
                Ok(()) => {
                    let (metadata, state) = read_metadata(rel.abs(store.root())).await;
                    entry.sha256 = Some(sha256.clone());
                    entry.metadata = metadata;
                    entry.metadata_state = state;
                    copied = Some((rel, sha256));
                }
                Err(CopyFail::Link) => entry.refused = Some(Refusal::Link),
                Err(CopyFail::Retry(retry)) => return Err(retry),
            }
        }
        // The taking row first: a crash after `inbox.json` leaves the file it was taken from.
        let written = match self.mark_taking(file).await {
            Ok(()) => entry::write_new(&store, &entry)
                .await
                .map_err(|e| format!("inbox.json: {e}")),
            Err(e) => Err(e),
        };
        if let Err(why) = written {
            if folder_exists(&store, &import_id).await {
                entry::discard_folder(&store, &import_id).await;
            }
            return Err(Retry::Failed(why));
        }
        self.known
            .entry(path_key(&original))
            .or_default()
            .push(Known::of(&entry));
        if let Err(e) = store.failpoints().hit("inbox.after_record") {
            return Err(Retry::Failed(format!("fail point inbox.after_record: {e}")));
        }
        self.mark_seen(file).await;
        inbox.events.publish(
            INBOX_TOPIC,
            json!({ "kind": "new", "import_id": import_id }),
        );
        if let (Some((rel, sha256)), Some(thumbs)) = (copied, inbox.thumbs.get().cloned()) {
            tokio::spawn(async move {
                thumbs.ensure(&rel, Some(&sha256), THUMB_PX).await;
            });
        }
        Ok(())
    }
}

/// Why a file wasn't taken this time.
enum Retry {
    /// It is gone: the next scan looks again.
    Gone,
    /// Its path leads outside the output folder ([`Source::Outside`]): nothing was read, it is
    /// gone as [`Retry::Gone`] is, and the folder itself is checked.
    Outside,
    /// It changed while it was read: it waits again ([`MAX_CHANGED`] times in a row at most).
    Changed,
    /// It is a cloud-only placeholder: nothing was read, and it waits until it is local.
    CloudOnly,
    Failed(String),
}

/// Why a copy was given up.
enum CopyFail {
    /// The source was refused at its check after the staging ([`Source::Refused`]: a reparse
    /// point at its path, module docs of [`super`]): nothing was copied, and it is listed as
    /// refused `link`.
    Link,
    Retry(Retry),
}

/// Why `file` named `name` is listed and not copied (P4b-R35), if it is.
fn refusal(file: &OutputFile, name: &str, import_id: &str) -> Option<Refusal> {
    if file.link {
        return Some(Refusal::Link);
    }
    if file.identity.size > MAX_FILE {
        return Some(Refusal::TooLarge);
    }
    if is_instruction_name(name) {
        return Some(Refusal::InstructionSurface);
    }
    // `inbox.json` is the entry's own record; a lossy name is not the file's name.
    if file.lossy || name.eq_ignore_ascii_case(entry::ENTRY_FILE) {
        return Some(Refusal::PathInvalid);
    }
    if WsPath::parse(&format!("{}/{import_id}/{name}", entry::INBOX_DIR)).is_err() {
        return Some(Refusal::PathInvalid);
    }
    None
}

/// Lowercase hex.
fn hex(digest: &[u8]) -> String {
    use std::fmt::Write as _;
    digest.iter().fold(String::with_capacity(64), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

/// The SHA-256 of `file` read through a handle [`open_source`] opened (inside `root`, the
/// output folder's kept canonical path; the file the scan saw), and that handle; `None` when
/// the check refuses it ([`Source::Refused`]), [`Retry::Outside`] when its path leads outside
/// `root` ([`Source::Outside`]), [`Retry::Gone`] when the file is gone or another file is
/// there ([`Source::Gone`]), [`Retry::CloudOnly`] for a placeholder ([`Source::CloudOnly`]);
/// nothing is read in those. At most its listed size and one byte more are read: a byte more
/// is [`Retry::Changed`].
async fn checked_hash(
    root: &Path,
    file: &OutputFile,
) -> Result<Option<(String, std::fs::File)>, Retry> {
    let (root, source) = (root.to_path_buf(), file.clone());
    type Read = Option<(String, u64, std::fs::File)>;
    let read = tokio::task::spawn_blocking(move || -> std::io::Result<Result<Read, Retry>> {
        let mut handle = match open_source(&root, &source)? {
            Source::Opened(handle) => handle,
            Source::Outside => return Ok(Err(Retry::Outside)),
            Source::Refused => return Ok(Ok(None)),
            Source::CloudOnly => return Ok(Err(Retry::CloudOnly)),
            Source::Gone => return Ok(Err(Retry::Gone)),
        };
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 64 * 1024];
        let mut size = 0u64;
        let mut bounded = (&mut handle).take(source.identity.size.saturating_add(1));
        loop {
            let n = bounded.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            size += n as u64;
        }
        Ok(Ok(Some((hex(&hasher.finalize()), size, handle))))
    })
    .await
    .map_err(|e| Retry::Failed(e.to_string()))?;
    match read {
        Ok(Ok(Some((sha256, size, handle)))) if size == file.identity.size => {
            Ok(Some((sha256, handle)))
        }
        Ok(Ok(Some(_))) => Err(Retry::Changed),
        Ok(Ok(None)) => Ok(None),
        Ok(Err(retry)) => Err(retry),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(Retry::Gone),
        Err(e) => Err(Retry::Failed(e.to_string())),
    }
}

/// Whether the listed `file` still lies inside `root` (the kept folder), by an attribute-only
/// look at its path that reads no data and never follows a link at its last component
/// (`lil_platform::fs::identity_and_place`): [`Retry::Outside`] when its final path isn't under
/// `root`, [`Retry::Gone`] when nothing is there.
async fn still_inside(root: &Path, file: &OutputFile) -> Result<(), Retry> {
    let (root, path) = (root.to_path_buf(), file.path.clone());
    let looked = tokio::task::spawn_blocking(move || {
        lil_platform::fs::identity_and_place(&path)
            .map(|(_, place)| lil_platform::paths::relative_under(&root, &place).is_some())
    })
    .await
    .map_err(|e| Retry::Failed(e.to_string()))?;
    match looked {
        Ok(true) => Ok(()),
        Ok(false) => Err(Retry::Outside),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(Retry::Gone),
        Err(e) => Err(Retry::Failed(e.to_string())),
    }
}

/// A source [`checked_hash`] checked: the listed file, its open handle and the handle's
/// SHA-256.
struct Checked<'a> {
    file: &'a OutputFile,
    handle: std::fs::File,
    sha256: &'a str,
}

/// Whether the entry folder `import_id` exists.
async fn folder_exists(store: &Store, import_id: &str) -> bool {
    let dir = store.root().join(entry::INBOX_DIR).join(import_id);
    tokio::task::spawn_blocking(move || {
        std::fs::symlink_metadata(lil_platform::fs::long_path(&dir)).is_ok()
    })
    .await
    .unwrap_or(false)
}

/// Copies the `checked` source to `rel` through a staging handle, from the checked handle
/// itself (`Store::stage_from_file`: the path is never opened again, so nothing a swap put
/// there reaches the staging; at most the listed size is staged, and a source that grew is
/// [`Retry::Changed`]), and a commit (as [`Writer::Other`]); after the staging the source must
/// pass [`still_the_source`] (inside `root`). A failure after the commit moves the folder to
/// the trash.
async fn copy(
    store: &Store,
    root: &Path,
    checked: Checked<'_>,
    name: &str,
    rel: &WsPath,
    import_id: &str,
) -> Result<(), CopyFail> {
    let Checked {
        file,
        handle: source,
        sha256,
    } = checked;
    let failed = |e: StoreError| CopyFail::Retry(Retry::Failed(e.to_string()));
    let handle = store.staging_handle().await.map_err(failed)?;
    if let Err(e) = store.failpoints().hit("inbox.before_stage") {
        let _ = store.release_handle(handle).await;
        return Err(CopyFail::Retry(Retry::Failed(format!(
            "fail point inbox.before_stage: {e}"
        ))));
    }
    let staged = store
        .stage_from_file(&handle, source, file.identity.size, name, Writer::Other)
        .await;
    let (staged, staged_sha) = match staged {
        Ok(Some(staged)) => staged,
        Ok(None) => {
            let _ = store.release_handle(handle).await;
            return Err(CopyFail::Retry(Retry::Changed));
        }
        Err(e) => {
            let _ = store.release_handle(handle).await;
            return Err(failed(e));
        }
    };
    let checks = match store.failpoints().hit("inbox.after_stage") {
        Err(e) => Err(CopyFail::Retry(Retry::Failed(format!(
            "fail point inbox.after_stage: {e}"
        )))),
        Ok(()) => still_the_source(root, file, sha256, &staged_sha).await,
    };
    if let Err(fail) = checks {
        store.discard_staged(&handle, &[(staged, staged_sha)]).await;
        let _ = store.release_handle(handle).await;
        return Err(fail);
    }
    let committed = store
        .commit(CommitOp {
            outputs: vec![OutputMove {
                from: staged,
                to: rel.clone(),
            }],
            moved: Vec::new(),
            removed: Vec::new(),
            manifest: None,
            job_line: None,
            progress: None,
            who: Writer::Other,
        })
        .await;
    let _ = store.release_handle(handle).await;
    let report = committed.map_err(failed)?;
    // From here the folder exists: a failure moves it to the trash.
    let wrong = match (
        store.failpoints().hit("inbox.after_copy"),
        report.outputs.first(),
    ) {
        (Err(e), _) => Some(format!("fail point inbox.after_copy: {e}")),
        (Ok(()), None) => Some("the commit moved no output".to_string()),
        (Ok(()), Some(written))
            if written.sha256 != sha256 || written.identity.size != file.identity.size =>
        {
            Some(format!(
                "{} doesn't hold the bytes that were checked",
                rel.as_str()
            ))
        }
        (Ok(()), Some(_)) => None,
    };
    if let Some(why) = wrong {
        entry::discard_folder(store, import_id).await;
        return Err(CopyFail::Retry(Retry::Failed(why)));
    }
    Ok(())
}

/// The check after the staging: the source, opened and checked again ([`open_source`]), is
/// still the file the scan saw inside `root` (the kept canonical path), and the staged copy
/// holds the bytes the first checked handle hashed to `sha256`.
async fn still_the_source(
    root: &Path,
    file: &OutputFile,
    sha256: &str,
    staged_sha: &str,
) -> Result<(), CopyFail> {
    let (root, source) = (root.to_path_buf(), file.clone());
    let check = tokio::task::spawn_blocking(move || open_source(&root, &source)).await;
    match check {
        Ok(Ok(Source::Opened(_))) => {}
        Ok(Ok(Source::Outside)) => return Err(CopyFail::Retry(Retry::Outside)),
        Ok(Ok(Source::Refused)) => return Err(CopyFail::Link),
        Ok(Ok(Source::CloudOnly)) => return Err(CopyFail::Retry(Retry::CloudOnly)),
        Ok(Ok(Source::Gone)) => return Err(CopyFail::Retry(Retry::Gone)),
        _ => return Err(CopyFail::Retry(Retry::Changed)),
    }
    if staged_sha != sha256 {
        return Err(CopyFail::Retry(Retry::Changed));
    }
    Ok(())
}

/// The metadata of the copy at `path` (Appendix H): the `prompt` text chunk of a PNG, read with
/// [`PngTextLimits::default`] in a blocking task (bounded by `lil_parse::MAX_WALK` chunks) and
/// walked by [`comfy_meta`]. Only the `prompt` chunk's size and damage count.
async fn read_metadata(path: PathBuf) -> (Option<InboxMetadata>, MetadataState) {
    tokio::task::spawn_blocking(move || {
        let Ok(file) = std::fs::File::open(lil_platform::fs::long_path(&path)) else {
            return (None, MetadataState::Unreadable);
        };
        let mut reader = BufReader::new(file);
        match read_text_chunk_from(&mut reader, PROMPT_CHUNK, &PngTextLimits::default()) {
            Err(PngTextError::NotPng) | Ok(None) => (None, MetadataState::None),
            Err(PngTextError::TooLarge) => (None, MetadataState::TooLarge),
            Err(PngTextError::Malformed(_) | PngTextError::Io(_)) => {
                (None, MetadataState::Unreadable)
            }
            Ok(Some(text)) => match comfy_meta(&text) {
                Ok(meta) => (Some(InboxMetadata::from(meta)), MetadataState::Read),
                Err(MetaError::TooDeep | MetaError::TooManyNodes) => {
                    (None, MetadataState::TooLarge)
                }
                Err(MetaError::NotAGraph) => (None, MetadataState::Unreadable),
            },
        }
    })
    .await
    .unwrap_or((None, MetadataState::Unreadable))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test] // spec: CORE-130, CORE-179
    fn the_suites_own_job_outputs_are_told_by_name() {
        assert!(suite_output("lil_0123456789abcdef_00001_.png"));
        assert!(!suite_output("lil_0123456789abcdeg_00001_.png"));
        assert!(!suite_output("lil_0123456789abcdef.png"));
        assert!(!suite_output("ComfyUI_00001_.png"));
        assert_eq!(name_of("sub/a.png"), "a.png");
    }

    /// A listed, opened file `rel` with file id `id`.
    fn listed(rel: &str, id: u8) -> OutputFile {
        OutputFile {
            rel: rel.to_string(),
            path: PathBuf::from(r"C:\out").join(rel),
            link: false,
            lossy: false,
            opened: true,
            identity: FileIdentity {
                volume_serial: 7,
                file_id: Some([id; 16]),
                size: 10,
                last_write: 133_000_000_000_000_000,
                change_time: None,
                attributes: 0x20,
            },
        }
    }

    #[test] // spec: CORE-179
    fn consider_drops_a_pending_file_the_scan_no_longer_lists() {
        let now = Instant::now();
        let mut pending = HashMap::new();
        let seen = HashMap::new();
        consider(
            &mut pending,
            &seen,
            vec![listed("a.png", 1), listed("sub/b.png", 2)],
            now,
        );
        let mut keys: Vec<&String> = pending.keys().collect();
        keys.sort();
        assert_eq!(keys, ["a.png", "sub/b.png"]);
        // The next scan lists `sub/b.png` alone: `a.png` is dropped, `sub/b.png` waits on.
        consider(&mut pending, &seen, vec![listed("sub/b.png", 2)], now);
        assert_eq!(pending.keys().collect::<Vec<_>>(), ["sub/b.png"]);
        // An empty listing drops every pending file.
        consider(&mut pending, &seen, Vec::new(), now);
        assert!(pending.is_empty());
    }

    #[test] // spec: CORE-179
    fn consider_skips_seen_files_os_metadata_and_suite_outputs() {
        let now = Instant::now();
        let mut pending = HashMap::new();
        let seen: HashMap<String, SeenRow> = [SeenRow::of(&listed("seen.png", 3))]
            .into_iter()
            .map(|r| (r.key.clone(), r))
            .collect();
        consider(
            &mut pending,
            &seen,
            vec![
                listed("seen.png", 3),
                listed("Thumbs.db", 4),
                listed("sub/DESKTOP.INI", 5),
                listed("lil_0123456789abcdef_00001_.png", 6),
            ],
            now,
        );
        assert!(pending.is_empty(), "{:?}", pending.keys());
        // Another file under the seen name (another file id) is new.
        consider(&mut pending, &seen, vec![listed("seen.png", 9)], now);
        assert_eq!(pending.keys().collect::<Vec<_>>(), ["seen.png"]);
    }

    #[test] // spec: CORE-179
    fn a_failed_watch_start_backs_off_and_warns_once_per_error() {
        let t0 = Instant::now();
        let mut retry = StartRetry::default();
        assert!(retry.may_try("ws|out", t0));
        // 1 s, then doubling, up to 60 s.
        let mut at = t0;
        let mut waits = Vec::new();
        let mut warned = Vec::new();
        for i in 0..9 {
            let why = if i < 4 { "damaged" } else { "denied" };
            warned.push(retry.failed("ws|out", why, at));
            let wait = retry.at.unwrap() - at;
            waits.push(wait.as_secs());
            assert!(!retry.may_try("ws|out", at + wait - Duration::from_millis(1)));
            assert!(retry.may_try("ws|out", at + wait));
            at += wait;
        }
        assert_eq!(waits, [1, 2, 4, 8, 16, 32, 60, 60, 60]);
        assert_eq!(
            warned,
            [true, false, false, false, true, false, false, false, false],
            "each distinct error is warned once"
        );
        // Another target starts afresh.
        assert!(retry.may_try("ws|elsewhere", at));
        retry.failed("ws|elsewhere", "damaged", at);
        assert_eq!(retry.at.unwrap() - at, START_RETRY);
    }
}
