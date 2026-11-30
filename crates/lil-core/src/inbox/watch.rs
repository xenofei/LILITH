//! The watch loop (module docs of [`super`]): which folder to watch, the seed and catch-up
//! scans, the stability wait, and taking a new file into the inbox.

use std::collections::{HashMap, HashSet};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use lil_parse::{MetaError, PngTextError, PngTextLimits, comfy_meta, read_text_chunks_from};
use lil_platform::output_watch::{
    OutputFile, OutputWatch, being_written, output_identity, scan_output,
};
use lil_platform::watcher::DirChange;
use lil_schema::media_kind_of;
use lil_schema::time::rfc3339;
use serde_json::json;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::Instant;
use tokio_util::sync::CancellationToken;

use super::entry::{self, EntryState, InboxEntry, InboxMetadata, MetadataState, Orphan, Refusal};
use super::seen::{self, SEEDED, SeenRow};
use super::{INBOX_TOPIC, Inbox, MAX_FILE, RESCAN, WatchState};
use crate::store::{CommitOp, OutputMove, Store, Writer, WsPath, is_instruction_name, path_key};
use crate::workspace::OpenWorkspace;

/// How often the loop checks for a folder to watch while it watches none.
const OFF_CHECK: Duration = Duration::from_secs(1);
/// The shortest sleep between passes while files wait.
const MIN_WAKE: Duration = Duration::from_millis(50);
/// Failed attempts at one file before it is given up (logged and marked seen).
const MAX_TRIES: u32 = 5;
/// The thumbnail tier rendered for a new entry.
const THUMB_PX: u32 = 256;

/// Runs until `stop` (module docs of [`super`]).
pub(super) async fn run(inbox: Arc<Inbox>, stop: CancellationToken) {
    let mut watching: Option<Watching> = None;
    loop {
        let target = inbox.target();
        let same = match (&watching, &target) {
            (Some(w), Some((open, folder))) => Arc::ptr_eq(&w.open, open) && w.folder == *folder,
            _ => false,
        };
        if !same {
            watching = None;
            match target {
                None => inbox.set_watch(WatchState::Off, None),
                Some((open, folder)) => {
                    inbox.set_watch(WatchState::Seeding, Some(&folder));
                    match Watching::start(open, folder.clone()).await {
                        Ok(w) => {
                            watching = Some(w);
                            inbox.set_watch(WatchState::On, Some(&folder));
                        }
                        Err(why) => {
                            tracing::warn!(folder = %folder.display(), why, "the ComfyUI inbox can't watch the output folder; it tries again later");
                            inbox.set_watch(WatchState::Off, None);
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
            w.pass(&inbox).await;
        }
    }
    inbox.set_watch(WatchState::Off, None);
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

/// A new file waiting for its stability wait.
#[derive(Debug, Clone)]
struct Pending {
    file: OutputFile,
    since: Instant,
    tries: u32,
}

/// The watch of one folder for one workspace.
struct Watching {
    open: Arc<OpenWorkspace>,
    folder: PathBuf,
    watch: Option<OutputWatch>,
    changes: Option<UnboundedReceiver<DirChange>>,
    /// The keys of `inbox_seen`.
    seen: HashSet<String>,
    pending: HashMap<String, Pending>,
    /// The entries already written, by the path key of their `original`.
    known: HashMap<String, String>,
    orphans: Vec<Orphan>,
    last_scan: Instant,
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

/// The last component of an output-relative path.
fn name_of(rel: &str) -> &str {
    rel.rsplit('/').next().unwrap_or(rel)
}

/// Every file under `folder`; none when it can't be listed (it doesn't exist yet, say).
async fn scan(folder: &Path) -> Vec<OutputFile> {
    let folder = folder.to_path_buf();
    tokio::task::spawn_blocking(move || scan_output(&folder))
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default()
}

impl Watching {
    /// The seed or catch-up scan (module docs of [`super`]).
    async fn start(open: Arc<OpenWorkspace>, folder: PathBuf) -> Result<Watching, String> {
        let seen = seen::load(&open.state).await.map_err(|e| e.to_string())?;
        let (watch, changes) = match OutputWatch::start(&folder) {
            Ok((watch, rx)) => (Some(watch), Some(rx)),
            Err(e) => {
                tracing::debug!(folder = %folder.display(), error = %e, "no folder watch yet; the rescans look");
                (None, None)
            }
        };
        let files = scan(&folder).await;
        let (known, orphans) = entry::existing(&open.store).await;
        let mut w = Watching {
            open,
            folder,
            watch,
            changes,
            seen,
            pending: HashMap::new(),
            known,
            orphans,
            last_scan: Instant::now(),
            dirty: false,
        };
        if w.seen.contains(SEEDED) {
            w.consider(files);
        } else {
            // The first run: everything already there is seen, nothing is inboxed.
            let rows: Vec<SeenRow> = files
                .iter()
                .filter(|f| !suite_output(name_of(&f.rel)))
                .map(SeenRow::of)
                .chain([SeenRow::seeded()])
                .collect();
            w.seen.extend(rows.iter().map(|r| r.key.clone()));
            seen::insert(&w.open.state, rows)
                .await
                .map_err(|e| e.to_string())?;
        }
        Ok(w)
    }

    /// Adds the new files of a scan to the pending ones; a pending file whose identity changed
    /// waits again.
    fn consider(&mut self, files: Vec<OutputFile>) {
        let now = Instant::now();
        for file in files {
            if suite_output(name_of(&file.rel)) || self.seen.contains(&file.rel) {
                continue;
            }
            match self.pending.get_mut(&file.rel) {
                Some(p) if p.file.identity == file.identity => {}
                Some(p) => {
                    p.file = file;
                    p.since = now;
                }
                None => {
                    self.pending.insert(
                        file.rel.clone(),
                        Pending {
                            file,
                            since: now,
                            tries: 0,
                        },
                    );
                }
            }
        }
    }

    /// How long the loop may sleep: until the next rescan or the next pending file's wait ends.
    fn wait(&self, stable: Duration) -> Duration {
        let rescan = RESCAN.saturating_sub(self.last_scan.elapsed());
        self.pending
            .values()
            .map(|p| stable.saturating_sub(p.since.elapsed()))
            .fold(rescan, Duration::min)
            .max(MIN_WAKE)
    }

    /// A rescan when a change came in or [`RESCAN`] has passed, then every pending file whose
    /// wait is over.
    async fn pass(&mut self, inbox: &Inbox) {
        if self.dirty || self.last_scan.elapsed() >= RESCAN {
            self.dirty = false;
            self.last_scan = Instant::now();
            if self.watch.is_none()
                && let Ok((watch, rx)) = OutputWatch::start(&self.folder)
            {
                self.watch = Some(watch);
                self.changes = Some(rx);
            }
            let files = scan(&self.folder).await;
            self.consider(files);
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
                if now != p.file.identity {
                    p.file.identity = now;
                    p.since = Instant::now();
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
                Ok(()) => {}
                Err(Retry::Changed) => {
                    p.since = Instant::now();
                    self.pending.insert(key, p);
                }
                Err(Retry::Failed(why)) => {
                    p.tries += 1;
                    if p.tries >= MAX_TRIES {
                        tracing::warn!(file = %p.file.path.display(), why, "the ComfyUI inbox gives up on a file");
                        self.mark_seen(&p.file).await;
                    } else {
                        tracing::debug!(file = %p.file.path.display(), why, "the ComfyUI inbox tries a file again");
                        p.since = Instant::now();
                        self.pending.insert(key, p);
                    }
                }
            }
        }
    }

    /// Adds `file` to `inbox_seen` (a failure is logged: the file may be taken again).
    async fn mark_seen(&mut self, file: &OutputFile) {
        self.seen.insert(file.rel.clone());
        if let Err(e) = seen::insert(&self.open.state, vec![SeenRow::of(file)]).await {
            tracing::warn!(file = %file.path.display(), error = %e, "the inbox_seen row can't be written");
        }
    }

    /// Takes the stable new `file` into the inbox: an entry (copied, or refused), its seen row,
    /// the `new` event and its thumbnail.
    async fn take(&mut self, inbox: &Inbox, file: &OutputFile) -> Result<(), Retry> {
        let store = self.open.store.clone();
        let original = file.path.display().to_string();
        // An entry already written for it (a crash before its seen row): only the row.
        if self.known.contains_key(&path_key(&original)) {
            self.mark_seen(file).await;
            return Ok(());
        }
        let name = name_of(&file.rel).to_string();
        let adopted = self.adoptable(&store, file, &name).await;
        let import_id = match &adopted {
            Some(id) => id.clone(),
            None => store.ids().id("in"),
        };
        let detected = rfc3339(store.now_utc());
        let refused = refusal(file, &name, &import_id);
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
        if refused.is_none() {
            let rel = WsPath::parse(&format!("{}/{import_id}/{name}", entry::INBOX_DIR))
                .map_err(|e| Retry::Failed(e.to_string()))?;
            let (sha256, size) = match adopted {
                Some(_) => adopted_hash(&store, &rel, file).await?,
                None => copy(&store, file, &name, &rel).await?,
            };
            let (metadata, state) = read_metadata(rel.abs(store.root())).await;
            entry.sha256 = Some(sha256.clone());
            entry.size = size;
            entry.metadata = metadata;
            entry.metadata_state = state;
            copied = Some((rel, sha256));
        }
        entry::write_new(&store, &entry)
            .await
            .map_err(|e| Retry::Failed(format!("inbox.json: {e}")))?;
        self.orphans.retain(|o| o.import_id != import_id);
        self.known.insert(path_key(&original), import_id.clone());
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

    /// An orphan folder (a crash after the copy) holding this file's bytes under its name:
    /// its id, taken instead of copying again.
    async fn adoptable(&self, store: &Store, file: &OutputFile, name: &str) -> Option<String> {
        let candidates: Vec<&Orphan> = self
            .orphans
            .iter()
            .filter(|o| o.name.eq_ignore_ascii_case(name))
            .collect();
        if candidates.is_empty() || file.link {
            return None;
        }
        let source = store.hash_outside(&file.path).await.ok()?;
        for orphan in candidates {
            let rel = WsPath::parse(&format!(
                "{}/{}/{}",
                entry::INBOX_DIR,
                orphan.import_id,
                orphan.name
            ))
            .ok()?;
            if store.hash(&rel).await.ok().flatten().as_deref() == Some(source.as_str()) {
                return Some(orphan.import_id.clone());
            }
        }
        None
    }
}

/// Why a file wasn't taken this time.
enum Retry {
    /// It changed while it was copied: it waits again.
    Changed,
    Failed(String),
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
    if WsPath::parse(&format!("{}/{import_id}/{name}", entry::INBOX_DIR)).is_err() {
        return Some(Refusal::PathInvalid);
    }
    None
}

/// Copies `file` to `rel` through a staging handle and a commit (as [`Writer::Other`]),
/// checked against the source's identity after the staging and the committed size and hash.
async fn copy(
    store: &Store,
    file: &OutputFile,
    name: &str,
    rel: &WsPath,
) -> Result<(String, u64), Retry> {
    let failed = |e: crate::store::StoreError| Retry::Failed(e.to_string());
    let handle = store.staging_handle().await.map_err(failed)?;
    let staged = store
        .stage_copy(&handle, &file.path, name, Writer::Other)
        .await;
    let (staged, sha256) = match staged {
        Ok(staged) => staged,
        Err(e) => {
            let _ = store.release_handle(handle).await;
            return Err(failed(e));
        }
    };
    let path = file.path.clone();
    let now = tokio::task::spawn_blocking(move || output_identity(&path))
        .await
        .ok()
        .and_then(Result::ok);
    if now != Some(file.identity) {
        store.discard_staged(&handle, &[(staged, sha256)]).await;
        let _ = store.release_handle(handle).await;
        return Err(Retry::Changed);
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
    if let Err(e) = store.failpoints().hit("inbox.after_copy") {
        return Err(Retry::Failed(format!("fail point inbox.after_copy: {e}")));
    }
    let Some(written) = report.outputs.first() else {
        return Err(Retry::Failed("the commit moved no output".to_string()));
    };
    if written.sha256 != sha256 || written.identity.size != file.identity.size {
        return Err(Retry::Failed(format!(
            "{} doesn't hold the bytes that were copied",
            rel.as_str()
        )));
    }
    Ok((sha256, file.identity.size))
}

/// The hash and size of an adopted orphan's file, checked against `file`'s size.
async fn adopted_hash(
    store: &Store,
    rel: &WsPath,
    file: &OutputFile,
) -> Result<(String, u64), Retry> {
    match store.hash(rel).await {
        Ok(Some(sha256)) => Ok((sha256, file.identity.size)),
        Ok(None) => Err(Retry::Failed(format!("{} is gone", rel.as_str()))),
        Err(e) => Err(Retry::Failed(e.to_string())),
    }
}

/// The metadata of the copy at `path` (Appendix H): the `prompt` text chunk of a PNG, read with
/// [`PngTextLimits::default`] and walked by [`comfy_meta`].
async fn read_metadata(path: PathBuf) -> (Option<InboxMetadata>, MetadataState) {
    tokio::task::spawn_blocking(move || {
        let Ok(file) = std::fs::File::open(lil_platform::fs::long_path(&path)) else {
            return (None, MetadataState::Unreadable);
        };
        let mut reader = BufReader::new(file);
        match read_text_chunks_from(&mut reader, &PngTextLimits::default()) {
            Err(PngTextError::NotPng) => (None, MetadataState::None),
            Err(PngTextError::TooLarge) => (None, MetadataState::TooLarge),
            Err(PngTextError::Malformed(_) | PngTextError::Io(_)) => {
                (None, MetadataState::Unreadable)
            }
            Ok(chunks) => match chunks.into_iter().find(|(k, _)| k == "prompt") {
                None => (None, MetadataState::None),
                Some((_, text)) => match comfy_meta(&text) {
                    Ok(meta) => (Some(InboxMetadata::from(meta)), MetadataState::Read),
                    Err(MetaError::TooDeep | MetaError::TooManyNodes) => {
                        (None, MetadataState::TooLarge)
                    }
                    Err(MetaError::NotAGraph) => (None, MetadataState::Unreadable),
                },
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
}
